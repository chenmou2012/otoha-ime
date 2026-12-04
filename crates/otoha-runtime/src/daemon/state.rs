//! 守护进程共享状态、单一原子活跃模型包快照（`ActivePack`）与抢占任务队列。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    composer::{ComposeLruCache, SessionComposeState},
    config::ConfigStore,
    inference::{LoadedPack, Model},
    learning::LearningStore,
    lexicon::{Lexicon, LexiconInfo},
    package::{
        manifest::{LexiconPolicy, RecommendedDecoding},
        rules::LexiconRulesOverlay,
    },
    package::store::update_model_symlink,
    pinyin::{PinyinEngine, load_custom_double_pinyin, scheme_uses_semicolon_by_def},
    protocol::{ComposeRequest, ComposeResult, PredictRequest, PredictResult, VERSION},
    stats::StatsStore,
    user_dict::UserPhraseStore,
};
use anyhow::Result;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, RwLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub const LRU_CAPACITY: usize = 256;

/// 写入单行 JSON 响应到客户端写句柄。
pub fn reply_writer<W: Write>(stream: &Arc<Mutex<W>>, v: &impl serde::Serialize) {
    if let Ok(mut b) = serde_json::to_vec(v) {
        b.push(b'\n');
        if let Ok(mut w) = stream.lock() {
            let _ = w.write_all(&b);
            let _ = w.flush();
        }
    }
}

pub trait ReplySink: Send + Sync {
    fn send_bytes(&self, bytes: &[u8]);
}

impl<W: Write + Send> ReplySink for Mutex<W> {
    fn send_bytes(&self, bytes: &[u8]) {
        if let Ok(mut w) = self.lock() {
            let _ = w.write_all(bytes);
            let _ = w.flush();
        }
    }
}

pub struct ChannelSink(pub Mutex<Option<mpsc::SyncSender<Vec<u8>>>>);

impl ReplySink for ChannelSink {
    fn send_bytes(&self, bytes: &[u8]) {
        if let Ok(mut guard) = self.0.lock()
            && let Some(tx) = guard.take()
        {
            let _ = tx.send(bytes.to_vec());
        }
    }
}

pub fn send_json(sink: &Arc<dyn ReplySink>, v: &impl serde::Serialize) {
    if let Ok(mut b) = serde_json::to_vec(v) {
        b.push(b'\n');
        sink.send_bytes(&b);
    }
}

pub enum JobPayload {
    Predict(PredictRequest),
    Compose(ComposeRequest),
}

pub struct Job {
    pub payload: JobPayload,
    pub sink: Arc<dyn ReplySink>,
    pub cancelled: Arc<AtomicBool>,
    pub client_alive: Arc<AtomicBool>,
    pub received_at: Instant,
    pub private: bool,
}

impl Job {
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed) || !self.client_alive.load(Ordering::Relaxed)
    }
}

/// 当前已激活模型包的元数据摘要。
#[derive(Clone, Default)]
pub struct ActiveModelMeta {
    pub ready: bool,
    pub model_id: String,
    pub display_name: String,
    pub spec_version: String,
    pub min_runtime_version: String,
    pub model_version: String,
    pub vocabulary_version: String,
    pub format_version: u32,
    pub step: u64,
}

/// 单一原子活跃模型包快照：将元数据、内嵌词库、拼音切分器、叠加规则与词库策略收敛为同一对象。
///
/// 待机模式即 `Option<ActivePack>::None`，杜绝模型元数据与词库状态撕裂。
pub struct ActivePack {
    pub meta: ActiveModelMeta,
    pub lexicon: Arc<Lexicon>,
    pub pinyin: PinyinEngine,
    pub rules: LexiconRulesOverlay,
    pub policy: LexiconPolicy,
    pub recommended_decoding: Option<RecommendedDecoding>,
}

pub struct ModelSwap {
    pub model: Box<Model>,
    pub pack: ActivePack,
    pub applied_tx: mpsc::SyncSender<()>,
}

pub fn compute_vocab_version(model: &Model) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&json!({
            "tokens": model.manifest.tokens,
            "syllables": model.manifest.syllables,
        }))?)
    ))
}

pub fn build_active_meta(model_id: String, model: &Model) -> Result<ActiveModelMeta> {
    Ok(ActiveModelMeta {
        ready: true,
        model_id,
        display_name: model.manifest.metadata.display_name.clone(),
        spec_version: model.manifest.spec_version.clone(),
        min_runtime_version: model.manifest.min_runtime_version.clone(),
        model_version: model.manifest.checkpoint_sha256.clone(),
        vocabulary_version: compute_vocab_version(model)?,
        format_version: 2,
        step: model.manifest.step,
    })
}

/// 将 `LoadedPack` 拆解为推理线程独占的 `Model` 与供多读共享的 `ActivePack` 快照。
pub fn unpack_loaded_pack(
    pack: LoadedPack,
    model_id: String,
    custom_keymap_path: &Path,
) -> Result<(Model, ActivePack)> {
    let meta = build_active_meta(model_id, &pack.model)?;
    let custom_def = load_custom_double_pinyin(custom_keymap_path);
    let pinyin = PinyinEngine::build(&pack.lexicon, custom_def);
    let recommended_decoding = pack.model.manifest.recommended_decoding.clone();
    let active_pack = ActivePack {
        meta,
        lexicon: pack.lexicon,
        pinyin,
        rules: pack.rules,
        policy: pack.policy,
        recommended_decoding,
    };
    Ok((pack.model, active_pack))
}

/// 守护进程跨线程共享状态容器。
pub struct RuntimeState {
    pub endpoint: String,
    pub queue: Arc<(Mutex<Option<Job>>, Condvar)>,
    pub pending_swap: Arc<Mutex<Option<ModelSwap>>>,
    pub cache: Arc<Mutex<ComposeLruCache>>,
    pub compose_sessions: Arc<Mutex<HashMap<u64, SessionComposeState>>>,
    pub config_store: Arc<ConfigStore>,
    pub stats_store: Arc<StatsStore>,
    pub learning_store: Arc<LearningStore>,
    pub user_phrases: Arc<UserPhraseStore>,
    pub active_pack: Arc<RwLock<Option<ActivePack>>>,
    pub custom_keymap_path: PathBuf,
    pub user_models_dir: PathBuf,
    pub model_search_dirs: Vec<PathBuf>,
    pub model_symlink: Option<PathBuf>,
    pub active_clients: Arc<AtomicUsize>,
    pub shutdown_flag: Arc<AtomicBool>,
    pub started_at: Instant,
}

impl RuntimeState {
    /// 读取当前激活模型包的元数据快照（待机态返回 `ready: false` 的默认元信息）。
    pub fn snapshot_meta(&self) -> ActiveModelMeta {
        self.active_pack
            .read()
            .unwrap()
            .as_ref()
            .map(|p| p.meta.clone())
            .unwrap_or_default()
    }

    /// 读取当前激活模型包的词库摘要与规则叠加标志。
    pub fn snapshot_lexicon_info(&self) -> (Option<LexiconInfo>, bool) {
        let guard = self.active_pack.read().unwrap();
        match guard.as_ref() {
            Some(p) => (Some(p.lexicon.info()), !p.rules.is_empty()),
            None => (None, false),
        }
    }

    pub fn is_model_ready(&self) -> bool {
        self.active_pack.read().unwrap().is_some()
    }

    pub fn sync_scheme_semicolon_flag(&self) {
        let (_, cfg) = self.config_store.snapshot();
        let guard = self.active_pack.read().unwrap();
        let uses = match guard.as_ref() {
            Some(p) => p.pinyin.scheme_uses_semicolon(&cfg.input_scheme),
            None => {
                let custom = load_custom_double_pinyin(&self.custom_keymap_path);
                scheme_uses_semicolon_by_def(&cfg.input_scheme, &custom)
            }
        };
        drop(guard);
        self.config_store.set_scheme_uses_semicolon(uses);
    }

    /// 结合当前活跃模型清单与用户配置刷新实际生效解码参数，供 Studio 与 CLI 展示。
    pub fn sync_decoding_derived_flags(&self) {
        let (_, cfg) = self.config_store.snapshot();
        let rec = self
            .active_pack
            .read()
            .unwrap()
            .as_ref()
            .and_then(|p| p.recommended_decoding.clone());
        let rec_beam = rec
            .as_ref()
            .and_then(|r| r.beam_width)
            .map(|w| w.clamp(1, 16))
            .unwrap_or(5);
        let rec_gap = rec
            .as_ref()
            .and_then(|r| r.beam_prune_gap)
            .filter(|g| g.is_finite())
            .map(|g| g.clamp(0.0, 12.0))
            .unwrap_or(5.5);
        let rec_margin = rec
            .as_ref()
            .and_then(|r| r.second_sentence_margin)
            .filter(|m| m.is_finite())
            .map(|m| m.clamp(0.0, 3.0))
            .unwrap_or(1.1);
        let eff_beam = if cfg.beam_width > 0 {
            cfg.beam_width.clamp(1, 16)
        } else {
            rec_beam
        };
        let eff_gap = if cfg.beam_prune_gap_auto {
            rec_gap
        } else {
            cfg.beam_prune_gap
        };
        let eff_margin = if cfg.second_sentence_margin_auto {
            rec_margin
        } else {
            cfg.second_sentence_margin
        };
        self.config_store
            .sync_decoding_derived_fields(eff_beam, rec_beam, eff_gap, eff_margin);
    }

    /// 将新校验通过的模型包原子投递给推理线程，并阻塞等待切换完成，消除读写状态窗口。
    pub fn apply_swap_blocking(
        &self,
        mut pack: LoadedPack,
        model_id: String,
        target_dir: &Path,
    ) -> Result<ActiveModelMeta> {
        let (_, cfg) = self.config_store.snapshot();
        pack.model.apply_runtime_config(&cfg);
        let (model, active_pack) =
            unpack_loaded_pack(pack, model_id.clone(), &self.custom_keymap_path)?;
        let meta = active_pack.meta.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        {
            let mut slot = self.pending_swap.lock().unwrap();
            *slot = Some(ModelSwap {
                model: Box::new(model),
                pack: active_pack,
                applied_tx: tx,
            });
        }
        self.queue.1.notify_one();
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| anyhow::anyhow!("推理工作线程未在超时内完成模型热切换"))?;
        let _ = self.config_store.set_active_model_id(model_id);
        if let Some(link) = &self.model_symlink {
            update_model_symlink(link, target_dir);
        }
        Ok(meta)
    }

    pub fn clear_session_compose(&self, session: u64) {
        if let Some(mut st) = self.compose_sessions.lock().unwrap().remove(&session) {
            st.clear_zeroize();
        }
    }

    pub fn clear_all_caches(&self) {
        self.cache.lock().unwrap().clear_zeroize();
        let mut sessions = self.compose_sessions.lock().unwrap();
        for st in sessions.values_mut() {
            st.clear_zeroize();
        }
        sessions.clear();
    }
}

pub fn reply_superseded(job: &Job, shared: &RuntimeState) {
    if !job.client_alive.load(Ordering::Relaxed) {
        return;
    }
    let (cfg_ver, cfg_now) = shared.config_store.snapshot();
    let meta = shared.snapshot_meta();
    match &job.payload {
        JobPayload::Predict(req) => {
            let attach_cfg = req.client_config_version != cfg_ver;
            send_json(
                &job.sink,
                &PredictResult {
                    version: VERSION,
                    session: req.session,
                    request: req.request,
                    hypotheses: vec![],
                    elapsed_ms: job.received_at.elapsed().as_secs_f64() * 1000.0,
                    error: Some("superseded".into()),
                    config_version: Some(cfg_ver),
                    config: if attach_cfg { Some(cfg_now) } else { None },
                    model_version: Some(meta.model_version),
                    vocabulary_version: Some(meta.vocabulary_version),
                },
            );
        }
        JobPayload::Compose(req) => {
            let attach_cfg = req.client_config_version != cfg_ver;
            send_json(
                &job.sink,
                &ComposeResult {
                    version: VERSION,
                    session: req.session,
                    request: req.request,
                    candidates: vec![],
                    display_preedit: None,
                    prev_syllable_cut: None,
                    sentence_count: 0,
                    hint_eligible: false,
                    hint_delay_ms: cfg_now.sentence_cycle_hint_delay_ms,
                    is_partial: false,
                    top1_margin: None,
                    elapsed_ms: job.received_at.elapsed().as_secs_f64() * 1000.0,
                    error: Some("superseded".into()),
                    config_version: Some(cfg_ver),
                    config: if attach_cfg { Some(cfg_now) } else { None },
                    model_version: Some(meta.model_version),
                    vocabulary_version: Some(meta.vocabulary_version),
                },
            );
        }
    }
}

pub fn enqueue_job(shared: &RuntimeState, job: Job) {
    let displaced = {
        let mut pending = shared.queue.0.lock().unwrap();
        pending.replace(job)
    };
    if let Some(prev) = displaced {
        prev.cancelled.store(true, Ordering::Relaxed);
        reply_superseded(&prev, shared);
    }
    shared.queue.1.notify_one();
}

pub fn cancel_client_job(shared: &RuntimeState, last_cancel: &mut Option<Arc<AtomicBool>>) {
    if let Some(flag) = last_cancel.take() {
        flag.store(true, Ordering::Relaxed);
    }
    let displaced = {
        let mut pending = shared.queue.0.lock().unwrap();
        if pending.as_ref().is_some_and(Job::is_cancelled) {
            pending.take()
        } else {
            None
        }
    };
    if let Some(prev) = displaced {
        reply_superseded(&prev, shared);
    }
    shared.queue.1.notify_one();
}
