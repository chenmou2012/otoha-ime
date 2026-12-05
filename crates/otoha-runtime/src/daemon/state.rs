//! 守护进程共享状态、单一原子活跃模型包快照（`ActivePack`）与抢占任务队列。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    composer::{ComposeLruCache, SessionComposeState},
    config::ConfigStore,
    inference::{LoadedPack, Model},
    learning::LearningStore,
    lexicon::{Lexicon, LexiconInfo, stack::LexiconStack},
    engine::rules::{OrpRuleStack, OrpScriptHealth},
    package::{
        manifest::{LexiconPolicy, RecommendedDecoding},
        rules::LexiconRulesOverlay,
    },
    package::store::update_model_symlink,
    pinyin::{PinyinEngine, load_custom_double_pinyin, scheme_uses_semicolon_by_def},
    protocol::{ComposeRequest, ComposeResult, PredictRequest, PredictResult, VERSION},
    stats::StatsStore,
    trace::TraceRecorder,
    user_dict::UserPhraseStore,
};
use anyhow::Result;
use serde_json::json;
use sha2::{Digest, Sha256};
use zeroize::Zeroize;
use std::{
    collections::HashMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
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

/// 低优先级、可被实时击键抢占丢弃的焦点切入前文预热任务（释放时自动物理擦除前文文本）。
pub struct WarmupJob {
    pub session: u64,
    pub context_before_cursor: String,
}

impl Drop for WarmupJob {
    fn drop(&mut self) {
        self.context_before_cursor.zeroize();
    }
}

pub struct Job {
    pub payload: JobPayload,
    pub sink: Arc<dyn ReplySink>,
    pub cancelled: Arc<AtomicBool>,
    pub client_alive: Arc<AtomicBool>,
    pub received_at: Instant,
    pub private: bool,
}

impl Drop for Job {
    fn drop(&mut self) {
        match &mut self.payload {
            JobPayload::Predict(req) => {
                if let Some(ctx) = req.context_before_cursor.as_mut() {
                    ctx.zeroize();
                }
            }
            JobPayload::Compose(req) => {
                if let Some(ctx) = req.context_before_cursor.as_mut() {
                    ctx.zeroize();
                }
                if let Some(tc) = req.trace_context.as_mut() {
                    if let Some(l) = tc.host_surrounding_left.as_mut() {
                        l.zeroize();
                    }
                    if let Some(r) = tc.host_surrounding_right.as_mut() {
                        r.zeroize();
                    }
                    tc.ring_history_before.zeroize();
                    tc.ring_draft_before.zeroize();
                    tc.ring_history_after.zeroize();
                    tc.ring_draft_after.zeroize();
                }
            }
        }
    }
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
    /// 当前运行中的神经推理后端标识（`"native"` 或 `"ort"`）。
    pub inference_backend: String,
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
        inference_backend: model.backend_name().to_owned(),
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
    /// 单槽低优先级焦点预热任务：任何实时组句/预测任务到达时立即抢占丢弃，绝不阻塞击键。
    pub pending_warmup: Arc<Mutex<Option<WarmupJob>>>,
    pub pending_swap: Arc<Mutex<Option<ModelSwap>>>,
    pub cache: Arc<Mutex<ComposeLruCache>>,
    pub compose_sessions: Arc<Mutex<HashMap<u64, SessionComposeState>>>,
    /// 全局前文缓存清零代数（隐私模式切换或模型热切换时递增，推理线程立即擦除全部会话 KV）。
    pub ctx_clear_epoch: Arc<AtomicU64>,
    /// 待清除的单个会话前文缓存队列（失焦、隐私会话或断开连接时入队）。
    pub ctx_clear_sessions: Arc<Mutex<Vec<u64>>>,
    pub config_store: Arc<ConfigStore>,
    pub stats_store: Arc<StatsStore>,
    pub learning_store: Arc<LearningStore>,
    pub trace_recorder: Arc<TraceRecorder>,
    pub user_phrases: Arc<UserPhraseStore>,
    pub active_pack: Arc<RwLock<Option<ActivePack>>>,
    /// 已启用的 OLP v1.0 扩展词库栈（无启用扩展词库时为 `None`，零查询开销）。
    pub active_lexicon_stack: Arc<RwLock<Option<Arc<LexiconStack>>>>,
    /// 已启用的 ORP v1.0 规则栈（无启用规则包时为空，零脚本开销）。
    pub active_rule_stack: Arc<RwLock<Arc<OrpRuleStack>>>,
    pub custom_keymap_path: PathBuf,
    pub user_models_dir: PathBuf,
    pub user_lexicons_dir: PathBuf,
    pub user_rules_dir: PathBuf,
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

    /// 导出当前活跃 ORP 规则栈的脚本熔断健康快照。
    pub fn snapshot_rule_health(&self) -> Vec<OrpScriptHealth> {
        self.active_rule_stack.read().unwrap().health_snapshot()
    }

    /// 按当前配置中的 `enabled_lexicon_packs`、`enabled_rule_packs` 与 `rule_pack_settings`
    /// 原子重建活跃 OLP 词库栈与 ORP 规则栈并清空组句缓存（单个损坏包记录警告并跳过，绝不阻塞主线程）。
    pub fn reload_extension_stacks(&self) {
        let (_, cfg) = self.config_store.snapshot();

        // 1. 重建 OLP 多层词库栈（仅在用户启用至少 1 个 OLP 包时构建，否则置 None 保持零开销）
        let next_lex_stack = if cfg.enabled_lexicon_packs.is_empty() {
            None
        } else {
            let embedded = self
                .active_pack
                .read()
                .unwrap()
                .as_ref()
                .map(|p| p.lexicon.clone());
            let mut stack = match embedded {
                Some(emb) => LexiconStack::from_embedded_v1(emb),
                None => LexiconStack::empty(),
            };
            let mut mounted_any = false;
            for (idx, lex_id) in cfg.enabled_lexicon_packs.iter().enumerate() {
                let dir = self.user_lexicons_dir.join(lex_id);
                if !dir.is_dir() {
                    continue;
                }
                let prio = 1000i32.saturating_sub((idx as i32) * 10);
                match stack.mount_olp_dir(&dir, None, Some(prio), 0.0, true, false) {
                    Ok(_) => mounted_any = true,
                    Err(e) => {
                        eprintln!("警告：挂载 OLP 扩展词库 {lex_id} 失败，已跳过：{e}");
                    }
                }
            }
            mounted_any.then(|| Arc::new(stack))
        };
        *self.active_lexicon_stack.write().unwrap() = next_lex_stack;

        // 2. 重建 ORP 规则栈
        let mut next_rule_stack = OrpRuleStack::empty();
        for (idx, rule_id) in cfg.enabled_rule_packs.iter().enumerate() {
            let dir = self.user_rules_dir.join(rule_id);
            if !dir.is_dir() {
                continue;
            }
            let prio = 1000i32.saturating_sub((idx as i32) * 10);
            let overrides: HashMap<String, serde_json::Value> = cfg
                .rule_pack_settings
                .get(rule_id)
                .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                .unwrap_or_default();
            let empty_toggles = HashMap::new();
            if let Err(e) =
                next_rule_stack.mount_orp_dir(&dir, Some(prio), &overrides, &empty_toggles)
            {
                eprintln!("警告：挂载 ORP 规则包 {rule_id} 失败，已跳过：{e}");
            }
        }
        *self.active_rule_stack.write().unwrap() = Arc::new(next_rule_stack);
        self.clear_all_caches();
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

    /// 结合当前活跃模型清单与用户配置刷新实际生效解码参数与运行中后端，供 Studio 与 CLI 展示。
    pub fn sync_decoding_derived_flags(&self) {
        let (_, cfg) = self.config_store.snapshot();
        let (rec, eff_backend) = {
            let guard = self.active_pack.read().unwrap();
            match guard.as_ref() {
                Some(p) => (
                    p.recommended_decoding.clone(),
                    p.meta.inference_backend.clone(),
                ),
                None => (None, String::new()),
            }
        };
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
        self.config_store.sync_decoding_derived_fields(
            eff_beam,
            rec_beam,
            eff_gap,
            eff_margin,
            eff_backend,
        );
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
            // 按与推理线程一致的加锁顺序（queue.0 -> pending_swap）写入热切换槽，杜绝条件变量丢唤醒竞态。
            let _q = self.queue.0.lock().unwrap();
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
        self.sync_decoding_derived_flags();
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

    /// 通知推理线程清除并擦除指定会话的前文增量 KV 缓存（失焦、断开或进入隐私上下文时调用）。
    pub fn clear_context_session(&self, session: u64) {
        {
            let _q = self.queue.0.lock().unwrap();
            let mut pw = self.pending_warmup.lock().unwrap();
            if pw.as_ref().is_some_and(|w| w.session == session) {
                let _ = pw.take();
            }
            let mut q = self.ctx_clear_sessions.lock().unwrap();
            if !q.contains(&session) {
                q.push(session);
            }
        }
        self.queue.1.notify_one();
    }

    pub fn clear_all_caches(&self) {
        self.cache.lock().unwrap().clear_zeroize();
        let mut sessions = self.compose_sessions.lock().unwrap();
        for st in sessions.values_mut() {
            st.clear_zeroize();
        }
        sessions.clear();
        {
            let _q = self.queue.0.lock().unwrap();
            let _ = self.pending_warmup.lock().unwrap().take();
            self.ctx_clear_epoch.fetch_add(1, Ordering::Release);
            self.ctx_clear_sessions.lock().unwrap().clear();
        }
        self.queue.1.notify_one();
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
                    config: if attach_cfg {
                        Some(cfg_now.redacted_for_frontend())
                    } else {
                        None
                    },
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
                    config: if attach_cfg {
                        Some(cfg_now.redacted_for_frontend())
                    } else {
                        None
                    },
                    model_version: Some(meta.model_version),
                    vocabulary_version: Some(meta.vocabulary_version),
                },
            );
        }
    }
}

pub fn enqueue_job(shared: &RuntimeState, job: Job) {
    // 统一按 queue.0 -> pending_warmup 顺序加锁，在写入实时任务的同时原子丢弃低优先级预热任务。
    let displaced = {
        let mut pending = shared.queue.0.lock().unwrap();
        let _ = shared.pending_warmup.lock().unwrap().take();
        pending.replace(job)
    };
    if let Some(prev) = displaced {
        prev.cancelled.store(true, Ordering::Relaxed);
        reply_superseded(&prev, shared);
    }
    shared.queue.1.notify_one();
}

/// 投递低优先级异步前文预热任务；若已有实时组句任务排队则直接丢弃，永不干扰击键。
pub fn enqueue_warmup(shared: &RuntimeState, warmup: WarmupJob) {
    let pending_guard = shared.queue.0.lock().unwrap();
    if pending_guard.is_some() {
        return;
    }
    *shared.pending_warmup.lock().unwrap() = Some(warmup);
    drop(pending_guard);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_test_runtime_state(tag: &str) -> (RuntimeState, PathBuf) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "otoha-daemon-state-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let config_store = Arc::new(ConfigStore::load(dir.join("config.json"), String::new()));
        let (_, cfg) = config_store.snapshot();
        let stats_store = Arc::new(StatsStore::open(&dir.join("stats.sqlite3")).unwrap());
        let learning_store = Arc::new(LearningStore::open(dir.join("learning.db"), true));
        let trace_recorder = Arc::new(TraceRecorder::open(dir.join("traces"), &cfg));
        let user_phrases = Arc::new(UserPhraseStore::load(dir.join("phrases.json")));
        let state = RuntimeState {
            endpoint: "test".into(),
            queue: Arc::new((Mutex::new(None), Condvar::new())),
            pending_warmup: Arc::new(Mutex::new(None)),
            pending_swap: Arc::new(Mutex::new(None)),
            cache: Arc::new(Mutex::new(ComposeLruCache::new(8))),
            compose_sessions: Arc::new(Mutex::new(HashMap::new())),
            ctx_clear_epoch: Arc::new(AtomicU64::new(0)),
            ctx_clear_sessions: Arc::new(Mutex::new(Vec::new())),
            config_store,
            stats_store,
            learning_store,
            trace_recorder,
            user_phrases,
            active_pack: Arc::new(RwLock::new(None)),
            active_lexicon_stack: Arc::new(RwLock::new(None)),
            active_rule_stack: Arc::new(RwLock::new(Arc::new(OrpRuleStack::empty()))),
            custom_keymap_path: dir.join("custom.json"),
            user_models_dir: dir.join("models"),
            user_lexicons_dir: dir.join("lexicons"),
            user_rules_dir: dir.join("rules"),
            model_search_dirs: Vec::new(),
            model_symlink: None,
            active_clients: Arc::new(AtomicUsize::new(0)),
            shutdown_flag: Arc::new(AtomicBool::new(false)),
            started_at: Instant::now(),
        };
        (state, dir)
    }

    #[test]
    fn clear_context_session_drops_matching_pending_warmup_only() {
        let (state, dir) = make_test_runtime_state("warmup-clear");
        enqueue_warmup(
            &state,
            WarmupJob {
                session: 42,
                context_before_cursor: "敏感前文".into(),
            },
        );
        // 清理其他会话时不应影响会话 42 的预热槽
        state.clear_context_session(99);
        assert!(state.pending_warmup.lock().unwrap().is_some());

        // 清理会话 42 时必须立即丢弃对应预热任务，避免后台线程在清零后反而重放旧前文
        state.clear_context_session(42);
        assert!(state.pending_warmup.lock().unwrap().is_none());
        assert!(state.ctx_clear_sessions.lock().unwrap().contains(&42));

        state.learning_store.shutdown_flush();
        state.trace_recorder.shutdown_flush();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
