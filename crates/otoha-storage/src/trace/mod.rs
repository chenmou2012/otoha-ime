//! 本地 OpenPGP 加密输入诊断语料采集器（纯内存缓冲、敏感词拦截、后台非阻塞加密落盘与一键清空）。
//!
//! 许可证：GPL-3.0-or-later
//! 安全不变式：
//! 1. 仅在 `otoha-runtime`（零网络进程）内加密，绝不将明文发送给任何外部进程或网络；
//! 2. 落盘前先经用户配置的隐私敏感词 `contains` 拦截，再经用户 OpenPGP 公钥加密，绝不明文落盘；
//! 3. 开启隐私模式（ZDR）时立即暂停采集并物理清零全部内存缓冲（不落盘）；
//! 4. 支持一键彻底删除全部密文分片与空日期目录。

pub mod filter;
pub mod pgp_crypto;

pub use filter::{
    ContextEncoderTrace, TraceCandidateItem, TraceCommit, TraceCompose, TraceEnv,
    TraceHypothesisItem, TraceIntermediateStep, TraceRecordV1, TraceRingText, TraceSurrounding,
    TraceTabCycleStep,
};
pub use pgp_crypto::{ValidatedRecipientKey, validate_recipient_public_key};

use crate::paths::default_data_dir;
use otoha_protocol::{
    messages::{ComposeRequest, TraceCommitEvent},
    types::{RuntimeConfig, TraceCaptureConfig, TraceStatus},
};
use otoha_rt::{composer::ComposeOutcome, model_spec::RUNTIME_VERSION};

/// 当前已激活模型包的元数据摘要（供守护进程与诊断采集器共享）。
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
    pub inference_backend: String,
}
use anyhow::{Context, Result, anyhow, ensure};
use chrono::Utc;
use filter::{prepare_blocked_keywords, record_matches_blocked_keywords};
use pgp_crypto::encrypt_jsonl_for_recipient;
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, SyncSender, TrySendError},
    },
    time::{Duration, Instant, SystemTime},
};
use uuid::Uuid;
use zeroize::Zeroize;

/// 默认触发加密落盘的内存回合数阈值。
const FLUSH_BATCH_RECORDS: usize = 32;
/// 默认触发加密落盘的估算明文字节阈值（128 KiB）。
const FLUSH_BATCH_BYTES: usize = 128 * 1024;
/// 默认最长未落盘间隔（5 分钟）。
const FLUSH_MAX_INTERVAL: Duration = Duration::from_secs(300);
/// 后台队列容量（非阻塞投递，队列满时计数丢弃，绝不阻塞打字热路径）。
const BG_CHANNEL_CAP: usize = 256;
/// 单句允许记录的中间步骤上限，防止异常长句占用过多内存。
const MAX_INTERMEDIATE_STEPS: usize = 48;
/// 单句允许记录的 Tab 轮换轨迹上限。
const MAX_TAB_CYCLE_STEPS: usize = 32;

/// 返回默认加密诊断密文根目录（Linux: `~/.local/share/otoha/traces`，Windows: `%LOCALAPPDATA%\Otoha\traces`）。
pub fn default_trace_dir() -> PathBuf {
    default_data_dir().join("traces")
}

struct PendingTurn {
    turn_seq: u64,
    app: Option<String>,
    input_scheme: String,
    fuzzy_mask: u64,
    traditional_chinese: bool,
    env: TraceEnv,
    surrounding_text: Option<TraceSurrounding>,
    ring_text: Option<TraceRingText>,
    causal_context_encoder: Option<ContextEncoderTrace>,
    compose: TraceCompose,
}

impl Drop for PendingTurn {
    fn drop(&mut self) {
        if let Some(a) = &mut self.app {
            a.zeroize();
        }
        if let Some(s) = &mut self.surrounding_text {
            if let Some(l) = &mut s.left {
                l.zeroize();
            }
            if let Some(r) = &mut s.right {
                r.zeroize();
            }
        }
        if let Some(r) = &mut self.ring_text {
            r.history_before.zeroize();
            r.draft_before.zeroize();
            r.history_after.zeroize();
            r.draft_after.zeroize();
        }
        self.causal_context_encoder = None;
        self.compose.raw.zeroize();
        self.compose.full_raw.zeroize();
        self.compose.confirmed.zeroize();
        if let Some(dp) = &mut self.compose.display_preedit {
            dp.zeroize();
        }
        for c in &mut self.compose.candidates {
            c.text.zeroize();
            if let Some(ct) = &mut c.canonical_text {
                ct.zeroize();
            }
            c.preedit.zeroize();
            c.comment.zeroize();
        }
        for h in &mut self.compose.neural_hypotheses {
            h.text.zeroize();
        }
        for t in &mut self.compose.tab_cycles_trace {
            t.top1_text.zeroize();
            t.top1_comment.zeroize();
        }
        for s in &mut self.compose.intermediate_steps {
            s.raw.zeroize();
            s.confirmed.zeroize();
            if let Some(dp) = &mut s.display_preedit {
                dp.zeroize();
            }
            for c in &mut s.top_candidates {
                c.zeroize();
            }
        }
    }
}

struct RecorderState {
    active: bool,
    paused_by_privacy: bool,
    record_intermediate: bool,
    lowered_keywords: Vec<String>,
    pending_turns: HashMap<u64, PendingTurn>,
}

#[derive(Default)]
struct BgMetrics {
    buffered_records: usize,
    buffered_bytes: usize,
    last_flush_at: Option<String>,
    last_error: Option<String>,
}

enum BgCmd {
    Enqueue(Box<TraceRecordV1>),
    UpdateConfig {
        recipient: Option<Arc<ValidatedRecipientKey>>,
        lowered_keywords: Vec<String>,
        max_disk_mib: u32,
    },
    Flush(Option<mpsc::SyncSender<Result<()>>>),
    DiscardAll(Option<mpsc::SyncSender<()>>),
    ClearDisk(mpsc::SyncSender<Result<()>>),
    Shutdown(mpsc::SyncSender<()>),
}

/// 跨线程安全的加密诊断语料采集与后台加密落盘管理器。
pub struct TraceRecorder {
    storage_dir: PathBuf,
    state: Mutex<RecorderState>,
    bg_metrics: Arc<Mutex<BgMetrics>>,
    blocked_by_keyword_total: Arc<AtomicU64>,
    dropped_queue_full_total: Arc<AtomicU64>,
    written_records_total: Arc<AtomicU64>,
    next_turn_seq: AtomicU64,
    bg_tx: SyncSender<BgCmd>,
}

impl TraceRecorder {
    /// 创建并启动后台加密落盘线程（即使初始关闭也仅阻塞等待消息，零 CPU/磁盘占用）。
    pub fn open(storage_dir: PathBuf, initial_cfg: &RuntimeConfig) -> Self {
        let initial_recipient = Self::try_parse_recipient(&initial_cfg.trace_capture);
        let initial_keywords = prepare_blocked_keywords(&initial_cfg.trace_capture.blocked_keywords);
        let initial_active =
            initial_cfg.trace_capture_active() && initial_recipient.is_some();
        let paused_by_privacy =
            initial_cfg.trace_capture.enabled && initial_cfg.privacy_mode;

        let bg_metrics = Arc::new(Mutex::new(BgMetrics::default()));
        let blocked_total = Arc::new(AtomicU64::new(0));
        let written_total = Arc::new(AtomicU64::new(0));
        let (tx, rx) = mpsc::sync_channel::<BgCmd>(BG_CHANNEL_CAP);

        let bg_dir = storage_dir.clone();
        let bg_metrics_ref = bg_metrics.clone();
        let bg_blocked = blocked_total.clone();
        let bg_written = written_total.clone();
        let bg_max_mib = initial_cfg.trace_capture.max_disk_mib;
        let bg_keywords = initial_keywords.clone();
        std::thread::Builder::new()
            .name("otoha-trace-pgp".into())
            .spawn(move || {
                run_bg_writer(
                    bg_dir,
                    rx,
                    initial_recipient,
                    bg_keywords,
                    bg_max_mib,
                    bg_metrics_ref,
                    bg_blocked,
                    bg_written,
                );
            })
            .expect("启动加密语料后台线程失败");

        Self {
            storage_dir,
            state: Mutex::new(RecorderState {
                active: initial_active,
                paused_by_privacy,
                record_intermediate: initial_cfg.trace_capture.record_intermediate_composes,
                lowered_keywords: initial_keywords,
                pending_turns: HashMap::new(),
            }),
            bg_metrics,
            blocked_by_keyword_total: blocked_total,
            dropped_queue_full_total: Arc::new(AtomicU64::new(0)),
            written_records_total: written_total,
            next_turn_seq: AtomicU64::new(1),
            bg_tx: tx,
        }
    }

    fn try_parse_recipient(tc: &TraceCaptureConfig) -> Option<Arc<ValidatedRecipientKey>> {
        if tc.recipient_public_key.trim().is_empty() {
            return None;
        }
        validate_recipient_public_key(tc.recipient_public_key.as_bytes())
            .ok()
            .map(Arc::new)
    }

    /// 响应配置更新：同步公钥、敏感词列表、配额与隐私/启停状态。
    pub fn reconfigure(&self, cfg: &RuntimeConfig, discard_buffer_on_disable: bool) {
        let recipient = Self::try_parse_recipient(&cfg.trace_capture);
        let lowered_keywords = prepare_blocked_keywords(&cfg.trace_capture.blocked_keywords);
        let next_active = cfg.trace_capture_active() && recipient.is_some();
        let paused_by_privacy = cfg.trace_capture.enabled && cfg.privacy_mode;

        let was_active = {
            let mut st = self.state.lock().unwrap();
            let prev = st.active;
            st.active = next_active;
            st.paused_by_privacy = paused_by_privacy;
            st.record_intermediate = cfg.trace_capture.record_intermediate_composes;
            st.lowered_keywords = lowered_keywords.clone();
            if !next_active {
                st.pending_turns.clear();
            }
            prev
        };

        // 先同步最新敏感词与配额（确保即将落盘的缓冲也会应用最新敏感词）
        let _ = self.bg_tx.send(BgCmd::UpdateConfig {
            recipient,
            lowered_keywords,
            max_disk_mib: cfg.trace_capture.max_disk_mib,
        });

        if cfg.privacy_mode {
            // 切入隐私模式（ZDR）：立即丢弃并物理清零内存缓冲，绝不落盘
            let (ack_tx, ack_rx) = mpsc::sync_channel(1);
            if self.bg_tx.send(BgCmd::DiscardAll(Some(ack_tx))).is_ok() {
                let _ = ack_rx.recv_timeout(Duration::from_secs(3));
            }
        } else if was_active && !next_active {
            if discard_buffer_on_disable {
                let (ack_tx, ack_rx) = mpsc::sync_channel(1);
                if self.bg_tx.send(BgCmd::DiscardAll(Some(ack_tx))).is_ok() {
                    let _ = ack_rx.recv_timeout(Duration::from_secs(3));
                }
            } else {
                let _ = self.flush_blocking();
            }
        }
    }

    /// 隐私模式激活时的紧急止血：清空并物理擦除全部待聚合回合与后台明文队列（绝不落盘）。
    pub fn on_privacy_pause(&self) {
        {
            let mut st = self.state.lock().unwrap();
            st.active = false;
            st.paused_by_privacy = true;
            st.pending_turns.clear();
        }
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        if self.bg_tx.send(BgCmd::DiscardAll(Some(ack_tx))).is_ok() {
            let _ = ack_rx.recv_timeout(Duration::from_secs(3));
        }
    }

    /// 记录一次组句请求与后端解码输出（在发出 `ComposeResult` 回包之后调用，不阻塞客户端）。
    #[allow(clippy::too_many_arguments)]
    pub fn on_compose(
        &self,
        req: &ComposeRequest,
        outcome: &ComposeOutcome,
        meta: &ActiveModelMeta,
        cfg: &RuntimeConfig,
        elapsed_ms: f64,
        private: bool,
    ) {
        if private
            || !cfg.trace_capture_active()
            || req.app.as_deref().is_some_and(|a| cfg.is_stats_excluded(a))
        {
            if private || req.app.as_deref().is_some_and(|a| cfg.is_stats_excluded(a)) {
                self.clear_session(req.session);
            }
            return;
        }
        let mut st = self.state.lock().unwrap();
        if !st.active {
            return;
        }
        let record_intermediate = st.record_intermediate;
        let is_new_turn = !st.pending_turns.contains_key(&req.session)
            || (req.seg_start == 0 && req.trace_context.is_some() && req.cycle_index == 0);
        let turn_seq = if is_new_turn {
            self.next_turn_seq.fetch_add(1, Ordering::Relaxed)
        } else {
            st.pending_turns
                .get(&req.session)
                .map(|t| t.turn_seq)
                .unwrap_or_else(|| self.next_turn_seq.fetch_add(1, Ordering::Relaxed))
        };

        let active_scheme = req
            .scheme
            .as_deref()
            .filter(|s| !s.is_empty() && *s != "otoha")
            .unwrap_or(&cfg.input_scheme)
            .to_owned();

        let env = TraceEnv {
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            runtime_version: RUNTIME_VERSION.to_owned(),
            model_id: meta.model_id.clone(),
            model_version: meta.model_version.clone(),
            vocabulary_version: meta.vocabulary_version.clone(),
            inference_backend: meta.inference_backend.clone(),
        };

        let candidates: Vec<TraceCandidateItem> = outcome
            .candidates
            .iter()
            .take(16)
            .map(|c| TraceCandidateItem {
                text: c.text.clone(),
                canonical_text: c.canonical_text.clone(),
                preedit: c.preedit.clone(),
                source: c.source.clone(),
                underline_bytes: c.underline_bytes,
                comment: c.comment.clone(),
            })
            .collect();
        let neural_hypotheses: Vec<TraceHypothesisItem> = outcome
            .neural_hypotheses
            .as_ref()
            .map(|hyps| {
                hyps.iter()
                    .take(16)
                    .map(|h| TraceHypothesisItem {
                        text: h.text.clone(),
                        score: h.score,
                        path_index: h.path_index,
                    })
                    .collect()
            })
            .unwrap_or_default();

        if !st.pending_turns.contains_key(&req.session)
            && st.pending_turns.len() >= 128
            && let Some(oldest_sid) = st
                .pending_turns
                .iter()
                .min_by_key(|(_, t)| t.turn_seq)
                .map(|(&sid, _)| sid)
        {
            st.pending_turns.remove(&oldest_sid);
        }
        let entry = st.pending_turns.entry(req.session).or_insert_with(|| PendingTurn {
            turn_seq,
            app: req.app.clone(),
            input_scheme: active_scheme.clone(),
            fuzzy_mask: 0,
            traditional_chinese: cfg.traditional_chinese,
            env: env.clone(),
            surrounding_text: None,
            ring_text: None,
            causal_context_encoder: None,
            compose: TraceCompose::default(),
        });

        if is_new_turn {
            entry.turn_seq = turn_seq;
            entry.app = req.app.clone();
            entry.input_scheme = active_scheme;
            entry.fuzzy_mask = 0;
            entry.traditional_chinese = cfg.traditional_chinese;
            entry.env = env;
            entry.surrounding_text = None;
            entry.ring_text = None;
            entry.causal_context_encoder = None;
            entry.compose.neural_hypotheses.clear();
            entry.compose.tab_cycles_trace.clear();
            entry.compose.intermediate_steps.clear();
            if let Some(tc) = &req.trace_context {
                entry.surrounding_text = Some(TraceSurrounding {
                    present: tc.has_host_surrounding,
                    left: tc.host_surrounding_left.clone(),
                    right: tc.host_surrounding_right.clone(),
                });
                entry.ring_text = Some(TraceRingText {
                    history_before: tc.ring_history_before.clone(),
                    draft_before: tc.ring_draft_before.clone(),
                    history_after: tc.ring_history_after.clone(),
                    draft_after: tc.ring_draft_after.clone(),
                    draft_state_before: tc.draft_state_before.clone(),
                    draft_state_after: tc.draft_state_after.clone(),
                    arbitration_rule: tc.arbitration_rule.clone(),
                    host_ever_echoed: tc.host_ever_echoed,
                    bs_streak: tc.bs_streak,
                    miss_streak: tc.miss_streak,
                });
            }
        }

        if let Some(ctx_trace) = &outcome.context_trace {
            entry.causal_context_encoder = Some(ctx_trace.clone());
        } else if entry.causal_context_encoder.is_none()
            && let Some(raw_ctx) = req.context_before_cursor.as_deref()
        {
            let mut tr = ContextEncoderTrace::default();
            tr.context_before_cursor = raw_ctx.to_owned();
            entry.causal_context_encoder = Some(tr);
        }

        if req.cycle_index > 0 {
            if entry.compose.tab_cycles_trace.len() < MAX_TAB_CYCLE_STEPS
                && let Some(top1) = candidates.first()
            {
                entry.compose.tab_cycles_trace.push(TraceTabCycleStep {
                    cycle_index: req.cycle_index,
                    top1_text: top1.text.clone(),
                    top1_comment: top1.comment.clone(),
                });
            }
        } else if record_intermediate && entry.compose.intermediate_steps.len() < MAX_INTERMEDIATE_STEPS
        {
            entry.compose.intermediate_steps.push(TraceIntermediateStep {
                raw: req.raw.clone(),
                seg_start: req.seg_start,
                confirmed: req.confirmed.clone(),
                display_preedit: outcome.display_preedit.clone(),
                top_candidates: candidates.iter().take(5).map(|c| c.text.clone()).collect(),
                compute_ms: outcome.compute_ms,
            });
        }

        entry.compose.raw = req.raw.clone();
        entry.compose.full_raw = req.full_raw.clone();
        entry.compose.confirmed = req.confirmed.clone();
        entry.compose.display_preedit = outcome.display_preedit.clone();
        entry.compose.beam_width = cfg.effective_beam_width;
        entry.compose.compute_ms = outcome.compute_ms;
        entry.compose.elapsed_ms = elapsed_ms;
        entry.compose.ran_neural = outcome.ran_neural;
        entry.compose.all_cache_hit = outcome.all_cache_hit;
        entry.compose.ran_multipath = outcome.ran_multipath;
        entry.compose.beam_steps_total = outcome.beam_steps_total;
        entry.compose.beam_steps_pruned = outcome.beam_steps_pruned;
        entry.compose.top1_margin = outcome.top1_margin;
        entry.compose.candidates = candidates;
        if !neural_hypotheses.is_empty() {
            entry.compose.neural_hypotheses = neural_hypotheses;
        } else if req.cycle_index == 0 && req.seg_start == 0 && !outcome.ran_neural {
            // 回退至非神经路径（如删回零前文单音节、纯声母或工具前缀）时清除上一击键残留的旧神经假说
            entry.compose.neural_hypotheses.clear();
        }
    }

    /// 收到回合终结事件（候选上屏、标点顶屏、Enter 直出英文、Esc 中止或失焦中断）时合入回合记录，
    /// 经隐私敏感词拦截后非阻塞投递至后台 OpenPGP 加密线程。
    pub fn on_commit(
        &self,
        event: TraceCommitEvent,
        meta: &ActiveModelMeta,
        cfg: &RuntimeConfig,
        session_private: bool,
    ) {
        if session_private
            || !cfg.trace_capture_active()
            || event
                .app
                .as_deref()
                .is_some_and(|a| cfg.is_stats_excluded(a))
        {
            self.clear_session(event.session);
            return;
        }

        let (record, lowered_keywords) = {
            let mut st = self.state.lock().unwrap();
            if !st.active {
                st.pending_turns.remove(&event.session);
                return;
            }
            let pending = st.pending_turns.remove(&event.session);
            let now = Utc::now();
            let (turn_seq, app, scheme, fuzzy_mask, trad, env, surr, ring, ctx_enc, compose) =
                match pending {
                    Some(p) => (
                        p.turn_seq,
                        event.app.clone().or_else(|| p.app.clone()),
                        if !event.input_scheme.is_empty() && event.input_scheme != "otoha" {
                            event.input_scheme.clone()
                        } else {
                            p.input_scheme.clone()
                        },
                        p.fuzzy_mask,
                        p.traditional_chinese,
                        p.env.clone(),
                        p.surrounding_text.clone(),
                        p.ring_text.clone(),
                        p.causal_context_encoder.clone(),
                        p.compose.clone(),
                    ),
                    None => (
                        self.next_turn_seq.fetch_add(1, Ordering::Relaxed),
                        event.app.clone(),
                        if !event.input_scheme.is_empty() && event.input_scheme != "otoha" {
                            event.input_scheme.clone()
                        } else {
                            cfg.input_scheme.clone()
                        },
                        0,
                        cfg.traditional_chinese,
                        TraceEnv {
                            os: std::env::consts::OS.to_owned(),
                            arch: std::env::consts::ARCH.to_owned(),
                            runtime_version: RUNTIME_VERSION.to_owned(),
                            model_id: meta.model_id.clone(),
                            model_version: meta.model_version.clone(),
                            vocabulary_version: meta.vocabulary_version.clone(),
                            inference_backend: meta.inference_backend.clone(),
                        },
                        None,
                        None,
                        None,
                        TraceCompose::default(),
                    ),
                };

            if app.as_deref().is_some_and(|a| cfg.is_stats_excluded(a)) {
                return;
            }

            let rec = TraceRecordV1 {
                schema_version: 1,
                timestamp_utc: now.to_rfc3339(),
                timestamp_ms: now.timestamp_millis(),
                env,
                session: event.session,
                turn_seq,
                app,
                input_scheme: scheme,
                fuzzy_mask,
                traditional_chinese: trad,
                surrounding_text: surr,
                ring_text: ring,
                causal_context_encoder: ctx_enc,
                compose,
                commit: TraceCommit {
                    kind: event.commit_kind,
                    text: event.committed_text,
                    canonical_text: event.canonical_text,
                    candidate_index: event.candidate_index,
                    was_top1: event.was_top1,
                    keystrokes: event.keystrokes,
                    backspaces: event.backspaces,
                    tab_cycles: event.tab_cycles,
                    tab_rescued: event.tab_rescued,
                    pieces: event.pieces,
                },
            };
            (rec, st.lowered_keywords.clone())
        };

        // 第一道隐私敏感词拦截：命中即整条丢弃并物理清零（Drop 自动 zeroize）
        if record_matches_blocked_keywords(&record, &lowered_keywords) {
            self.blocked_by_keyword_total
                .fetch_add(1, Ordering::Relaxed);
            drop(record);
            return;
        }

        match self.bg_tx.try_send(BgCmd::Enqueue(Box::new(record))) {
            Ok(()) => {}
            Err(TrySendError::Full(cmd)) => {
                drop(cmd);
                self.dropped_queue_full_total
                    .fetch_add(1, Ordering::Relaxed);
            }
            Err(TrySendError::Disconnected(cmd)) => {
                drop(cmd);
            }
        }
    }

    /// 清理单个会话的未完回合缓存（失焦、隐私切换或连接断开时调用）。
    pub fn clear_session(&self, session: u64) {
        if let Ok(mut st) = self.state.lock() {
            st.pending_turns.remove(&session);
        }
    }

    /// 立即将内存中待落盘缓冲加密落盘并等待完成。
    pub fn flush_blocking(&self) -> Result<()> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.bg_tx
            .send(BgCmd::Flush(Some(tx)))
            .map_err(|_| anyhow!("加密语料后台线程已退出"))?;
        rx.recv_timeout(Duration::from_secs(15))
            .map_err(|_| anyhow!("等待加密语料落盘超时"))?
    }

    /// 一键物理删除全部密文分片并清零全部内存缓冲。
    pub fn clear_all_blocking(&self) -> Result<()> {
        if let Ok(mut st) = self.state.lock() {
            st.pending_turns.clear();
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.bg_tx
            .send(BgCmd::ClearDisk(tx))
            .map_err(|_| anyhow!("加密语料后台线程已退出"))?;
        let res = rx
            .recv_timeout(Duration::from_secs(15))
            .map_err(|_| anyhow!("等待清空加密语料超时"))?;
        if res.is_ok() {
            self.blocked_by_keyword_total.store(0, Ordering::Relaxed);
            self.dropped_queue_full_total.store(0, Ordering::Relaxed);
            self.written_records_total.store(0, Ordering::Relaxed);
        }
        res
    }

    /// 守护进程优雅退出前将剩余非隐私内存缓冲加密落盘并关闭后台线程。
    pub fn shutdown_flush(&self) {
        if let Ok(mut st) = self.state.lock() {
            st.pending_turns.clear();
        }
        let (tx, rx) = mpsc::sync_channel(1);
        if self.bg_tx.send(BgCmd::Shutdown(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(10));
        }
    }

    /// 查询当前运行态、公钥指纹与磁盘密文占用（绝不暴露任何明文或敏感词原文）。
    pub fn status(&self, cfg: &RuntimeConfig) -> TraceStatus {
        let (active, paused_by_privacy) = {
            let st = self.state.lock().unwrap();
            (st.active, st.paused_by_privacy)
        };
        let (buffered_records, buffered_bytes, last_flush_at, last_error) = {
            let m = self.bg_metrics.lock().unwrap();
            (
                m.buffered_records,
                m.buffered_bytes,
                m.last_flush_at.clone(),
                m.last_error.clone(),
            )
        };
        let (disk_files, disk_bytes) = scan_trace_disk_usage(&self.storage_dir);
        TraceStatus {
            enabled: cfg.trace_capture.enabled,
            active,
            paused_by_privacy,
            recipient_fingerprint: cfg.trace_capture.recipient_fingerprint.clone(),
            recipient_uid: cfg.trace_capture.recipient_uid.clone(),
            recipient_key_alg: cfg.trace_capture.recipient_key_alg.clone(),
            consented_at: cfg.trace_capture.consented_at.clone(),
            consent_manifest_version: cfg.trace_capture.consent_manifest_version,
            max_disk_mib: cfg.trace_capture.max_disk_mib,
            record_intermediate_composes: cfg.trace_capture.record_intermediate_composes,
            blocked_keyword_count: cfg.trace_capture.blocked_keywords.len(),
            buffered_records,
            buffered_bytes,
            blocked_by_keyword_total: self.blocked_by_keyword_total.load(Ordering::Relaxed),
            dropped_queue_full_total: self.dropped_queue_full_total.load(Ordering::Relaxed),
            written_records_total: self.written_records_total.load(Ordering::Relaxed),
            disk_files,
            disk_bytes,
            storage_dir: self.storage_dir.display().to_string(),
            last_flush_at,
            last_error,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_bg_writer(
    storage_dir: PathBuf,
    rx: mpsc::Receiver<BgCmd>,
    mut recipient: Option<Arc<ValidatedRecipientKey>>,
    mut lowered_keywords: Vec<String>,
    mut max_disk_mib: u32,
    metrics: Arc<Mutex<BgMetrics>>,
    blocked_total: Arc<AtomicU64>,
    written_total: Arc<AtomicU64>,
) {
    let mut buffer: Vec<TraceRecordV1> = Vec::new();
    let mut est_bytes: usize = 0;
    let mut first_buffered_at: Option<Instant> = None;
    let mut file_seq: u64 = 0;

    let sync_metrics = |buf_len: usize, bytes: usize, flush_at: Option<String>, err: Option<Option<String>>| {
        if let Ok(mut m) = metrics.lock() {
            m.buffered_records = buf_len;
            m.buffered_bytes = bytes;
            if let Some(ts) = flush_at {
                m.last_flush_at = Some(ts);
            }
            if let Some(e) = err {
                m.last_error = e;
            }
        }
    };

    let flush_buf = |buf: &mut Vec<TraceRecordV1>,
                     bytes: &mut usize,
                     first_at: &mut Option<Instant>,
                     seq: &mut u64,
                     recip: &Option<Arc<ValidatedRecipientKey>>,
                     kws: &[String],
                     quota_mib: u32|
     -> Result<()> {
        if buf.is_empty() {
            *bytes = 0;
            *first_at = None;
            sync_metrics(0, 0, None, None);
            return Ok(());
        }
        let Some(key) = recip.as_ref() else {
            // 无有效接收方公钥时绝不明文落盘，直接清零丢弃
            buf.clear();
            *bytes = 0;
            *first_at = None;
            sync_metrics(0, 0, None, Some(Some("缺少有效 OpenPGP 公钥，已丢弃内存缓冲".into())));
            return Err(anyhow!("缺少有效 OpenPGP 公钥，拒绝落盘"));
        };

        // 第二道隐私敏感词拦截：落盘前按最新敏感词列表再过滤一次
        let mut plaintext = Vec::with_capacity((*bytes).min(512 * 1024));
        let mut kept_count = 0u64;
        for rec in buf.drain(..) {
            if record_matches_blocked_keywords(&rec, kws) {
                blocked_total.fetch_add(1, Ordering::Relaxed);
                drop(rec);
                continue;
            }
            if let Ok(mut line) = serde_json::to_vec(&rec) {
                plaintext.extend_from_slice(&line);
                plaintext.push(b'\n');
                line.zeroize();
                kept_count += 1;
            }
            drop(rec);
        }
        *bytes = 0;
        *first_at = None;

        if plaintext.is_empty() {
            sync_metrics(0, 0, None, Some(None));
            return Ok(());
        }

        *seq = seq.wrapping_add(1);
        let now = Utc::now();
        let date_dir = storage_dir.join(now.format("%Y-%m-%d").to_string());
        let short_id = &Uuid::new_v4().simple().to_string()[..8];
        let base_name = format!(
            "otoha-trace-{}-{:04}-{}",
            now.format("%Y%m%dT%H%M%SZ"),
            *seq,
            short_id
        );
        let inner_name = format!("{base_name}.jsonl");
        let ciphertext_res = encrypt_jsonl_for_recipient(key, &inner_name, &plaintext);
        // 加密完成后立即物理擦除明文字节（无论成功或失败）
        plaintext.zeroize();
        let ciphertext = match ciphertext_res {
            Ok(ct) => ct,
            Err(e) => {
                sync_metrics(0, 0, None, Some(Some(format!("OpenPGP 加密失败：{e:#}"))));
                return Err(e);
            }
        };

        let write_res = write_encrypted_chunk(&storage_dir, &date_dir, &format!("{base_name}.jsonl.pgp"), &ciphertext);
        match write_res {
            Ok(()) => {
                written_total.fetch_add(kept_count, Ordering::Relaxed);
                enforce_disk_quota(&storage_dir, u64::from(quota_mib) * 1024 * 1024);
                sync_metrics(0, 0, Some(now.to_rfc3339()), Some(None));
                Ok(())
            }
            Err(e) => {
                sync_metrics(0, 0, None, Some(Some(format!("密文写入失败：{e:#}"))));
                Err(e)
            }
        }
    };

    loop {
        let msg = rx.recv_timeout(Duration::from_secs(30));
        match msg {
            Ok(BgCmd::Enqueue(rec)) => {
                let approx = estimate_record_bytes(&rec);
                if first_buffered_at.is_none() {
                    first_buffered_at = Some(Instant::now());
                }
                buffer.push(*rec);
                est_bytes = est_bytes.saturating_add(approx);
                if buffer.len() >= FLUSH_BATCH_RECORDS || est_bytes >= FLUSH_BATCH_BYTES {
                    let _ = flush_buf(
                        &mut buffer,
                        &mut est_bytes,
                        &mut first_buffered_at,
                        &mut file_seq,
                        &recipient,
                        &lowered_keywords,
                        max_disk_mib,
                    );
                } else {
                    sync_metrics(buffer.len(), est_bytes, None, None);
                }
            }
            Ok(BgCmd::UpdateConfig {
                recipient: next_r,
                lowered_keywords: next_kw,
                max_disk_mib: next_mib,
            }) => {
                recipient = next_r;
                lowered_keywords = next_kw;
                max_disk_mib = next_mib.clamp(16, 4096);
            }
            Ok(BgCmd::Flush(ack)) => {
                let res = flush_buf(
                    &mut buffer,
                    &mut est_bytes,
                    &mut first_buffered_at,
                    &mut file_seq,
                    &recipient,
                    &lowered_keywords,
                    max_disk_mib,
                );
                if let Some(tx) = ack {
                    let _ = tx.send(res);
                }
            }
            Ok(BgCmd::DiscardAll(ack)) => {
                buffer.clear();
                est_bytes = 0;
                first_buffered_at = None;
                sync_metrics(0, 0, None, Some(None));
                if let Some(tx) = ack {
                    let _ = tx.send(());
                }
            }
            Ok(BgCmd::ClearDisk(ack)) => {
                buffer.clear();
                est_bytes = 0;
                first_buffered_at = None;
                let res = delete_all_trace_files(&storage_dir);
                sync_metrics(
                    0,
                    0,
                    None,
                    Some(res.as_ref().err().map(|e| format!("清空密文目录失败：{e:#}"))),
                );
                let _ = ack.send(res);
            }
            Ok(BgCmd::Shutdown(ack)) => {
                let _ = flush_buf(
                    &mut buffer,
                    &mut est_bytes,
                    &mut first_buffered_at,
                    &mut file_seq,
                    &recipient,
                    &lowered_keywords,
                    max_disk_mib,
                );
                let _ = ack.send(());
                return;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(t0) = first_buffered_at
                    && t0.elapsed() >= FLUSH_MAX_INTERVAL
                {
                    let _ = flush_buf(
                        &mut buffer,
                        &mut est_bytes,
                        &mut first_buffered_at,
                        &mut file_seq,
                        &recipient,
                        &lowered_keywords,
                        max_disk_mib,
                    );
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = flush_buf(
                    &mut buffer,
                    &mut est_bytes,
                    &mut first_buffered_at,
                    &mut file_seq,
                    &recipient,
                    &lowered_keywords,
                    max_disk_mib,
                );
                return;
            }
        }
    }
}

fn estimate_record_bytes(rec: &TraceRecordV1) -> usize {
    let mut n = 384usize;
    if let Some(s) = &rec.surrounding_text {
        n += s.left.as_ref().map_or(0, String::len);
        n += s.right.as_ref().map_or(0, String::len);
    }
    if let Some(r) = &rec.ring_text {
        n += r.history_before.len()
            + r.draft_before.len()
            + r.history_after.len()
            + r.draft_after.len();
    }
    if let Some(c) = &rec.causal_context_encoder {
        n += c.context_before_cursor.len() + c.token_ids.len() * 12;
    }
    n += rec.compose.raw.len()
        + rec.compose.full_raw.len()
        + rec.compose.candidates.len() * 64
        + rec.compose.intermediate_steps.len() * 128
        + rec.commit.text.len();
    n
}

fn ensure_private_dir_no_symlink(dir: &Path) -> Result<()> {
    if let Ok(meta) = fs::symlink_metadata(dir) {
        ensure!(
            !meta.file_type().is_symlink() && meta.is_dir(),
            "拒绝写入符号链接或非目录路径：{}",
            dir.display()
        );
    } else {
        fs::create_dir_all(dir)
            .with_context(|| format!("创建加密语料目录失败：{}", dir.display()))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn write_encrypted_chunk(
    root_dir: &Path,
    date_dir: &Path,
    file_name: &str,
    ciphertext: &[u8],
) -> Result<()> {
    ensure_private_dir_no_symlink(root_dir)?;
    ensure_private_dir_no_symlink(date_dir)?;
    let final_path = date_dir.join(file_name);
    let tmp_path = date_dir.join(format!(".{file_name}.tmp"));
    let mut opts = OpenOptions::new();
    // 原子排他创建临时文件，杜绝检查与打开之间的符号链接竞态
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(&tmp_path)
        .with_context(|| format!("创建密文临时文件失败：{}", tmp_path.display()))?;
    let write_res = (|| -> Result<()> {
        f.write_all(ciphertext)?;
        f.sync_all()?;
        drop(f);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp_path, &final_path).with_context(|| {
            format!(
                "原子替换密文文件失败：{} -> {}",
                tmp_path.display(),
                final_path.display()
            )
        })?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

/// 扫描密文根目录下的 `.jsonl.pgp` 文件数与总字节数（不跟随符号链接）。
pub fn scan_trace_disk_usage(root_dir: &Path) -> (u64, u64) {
    let Ok(root_meta) = fs::symlink_metadata(root_dir) else {
        return (0, 0);
    };
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return (0, 0);
    }
    let mut files = 0u64;
    let mut bytes = 0u64;
    let Ok(entries) = fs::read_dir(root_dir) else {
        return (0, 0);
    };
    for ent in entries.flatten() {
        let p = ent.path();
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        if m.file_type().is_symlink() {
            continue;
        }
        if m.is_file() && p.to_string_lossy().ends_with(".jsonl.pgp") {
            files += 1;
            bytes = bytes.saturating_add(m.len());
        } else if m.is_dir()
            && let Ok(sub) = fs::read_dir(&p)
        {
            for sent in sub.flatten() {
                let sp = sent.path();
                if let Ok(sm) = fs::symlink_metadata(&sp)
                    && !sm.file_type().is_symlink()
                    && sm.is_file()
                    && sp.to_string_lossy().ends_with(".jsonl.pgp")
                {
                    files += 1;
                    bytes = bytes.saturating_add(sm.len());
                }
            }
        }
    }
    (files, bytes)
}

fn enforce_disk_quota(root_dir: &Path, max_bytes: u64) {
    let Ok(root_meta) = fs::symlink_metadata(root_dir) else {
        return;
    };
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return;
    }
    let mut items: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    let mut total = 0u64;
    if let Ok(entries) = fs::read_dir(root_dir) {
        for ent in entries.flatten() {
            let p = ent.path();
            let Ok(m) = fs::symlink_metadata(&p) else {
                continue;
            };
            if m.file_type().is_symlink() {
                continue;
            }
            if m.is_file() && p.to_string_lossy().ends_with(".jsonl.pgp") {
                total = total.saturating_add(m.len());
                items.push((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), p));
            } else if m.is_dir()
                && let Ok(sub) = fs::read_dir(&p)
            {
                for sent in sub.flatten() {
                    let sp = sent.path();
                    if let Ok(sm) = fs::symlink_metadata(&sp)
                        && !sm.file_type().is_symlink()
                        && sm.is_file()
                        && sp.to_string_lossy().ends_with(".jsonl.pgp")
                    {
                        total = total.saturating_add(sm.len());
                        items.push((sm.modified().unwrap_or(SystemTime::UNIX_EPOCH), sm.len(), sp));
                    }
                }
            }
        }
    }
    if total <= max_bytes {
        return;
    }
    items.sort_by_key(|(mtime, _, _)| *mtime);
    for (_, sz, p) in items {
        if total <= max_bytes {
            break;
        }
        if fs::remove_file(&p).is_ok() {
            total = total.saturating_sub(sz);
            if let Some(parent) = p.parent()
                && parent != root_dir
            {
                let _ = fs::remove_dir(parent);
            }
        }
    }
}

/// 物理删除密文根目录下的全部 `.jsonl.pgp` 与 `.tmp` 文件及空日期目录（拒绝跟随符号链接）。
pub fn delete_all_trace_files(root_dir: &Path) -> Result<()> {
    let Ok(root_meta) = fs::symlink_metadata(root_dir) else {
        return Ok(());
    };
    ensure!(
        !root_meta.file_type().is_symlink(),
        "拒绝删除符号链接目录：{}",
        root_dir.display()
    );
    if !root_meta.is_dir() {
        return Ok(());
    }
    for ent in fs::read_dir(root_dir)? {
        let ent = ent?;
        let p = ent.path();
        let m = fs::symlink_metadata(&p)?;
        if m.file_type().is_symlink() {
            continue;
        }
        if m.is_file() {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name.ends_with(".jsonl.pgp") || name.ends_with(".tmp") {
                fs::remove_file(&p)?;
            }
        } else if m.is_dir() {
            for sent in fs::read_dir(&p)? {
                let sent = sent?;
                let sp = sent.path();
                let sm = fs::symlink_metadata(&sp)?;
                if !sm.file_type().is_symlink() && sm.is_file() {
                    let name = sp.file_name().and_then(|s| s.to_str()).unwrap_or("");
                    if name.ends_with(".jsonl.pgp") || name.ends_with(".tmp") {
                        fs::remove_file(&sp)?;
                    }
                }
            }
            let _ = fs::remove_dir(&p);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use otoha_protocol::messages::{ComposeTraceContext, ComposedCandidate, Hypothesis};
    use otoha_protocol::types::TRACE_CONSENT_MANIFEST_VERSION;
    use pgp_crypto::tests::{decrypt_with_test_secret, generate_test_keypair};

    fn make_enabled_config(pub_armored: &str, keywords: Vec<String>) -> RuntimeConfig {
        let info = validate_recipient_public_key(pub_armored.as_bytes()).unwrap().info;
        let mut cfg = RuntimeConfig::default();
        cfg.trace_capture.enabled = true;
        cfg.trace_capture.recipient_public_key = info.armored_public_key;
        cfg.trace_capture.recipient_fingerprint = info.fingerprint;
        cfg.trace_capture.recipient_uid = info.primary_uid;
        cfg.trace_capture.recipient_key_alg = info.encryption_subkey_alg;
        cfg.trace_capture.consented_at = Some("2026-12-10T12:00:00Z".into());
        cfg.trace_capture.consent_manifest_version = TRACE_CONSENT_MANIFEST_VERSION;
        cfg.trace_capture.blocked_keywords = keywords;
        cfg.sanitize();
        cfg
    }

    fn sample_compose_req(raw: &str, surr_left: &str) -> ComposeRequest {
        ComposeRequest {
            version: 1,
            session: 42,
            request: 1,
            raw: raw.into(),
            seg_start: 0,
            confirmed: String::new(),
            full_raw: raw.into(),
            cycle_index: 0,
            allow_hint: false,
            scheme: Some("full_pinyin".into()),
            app: Some("wechat".into()),
            client_config_version: 1,
            context_before_cursor: Some(surr_left.into()),
            trace_context: Some(Box::new(ComposeTraceContext {
                has_host_surrounding: true,
                host_surrounding_left: Some(surr_left.into()),
                host_surrounding_right: Some("后文参考".into()),
                ring_history_before: "历史轮次".into(),
                ring_draft_before: "草稿前".into(),
                ring_history_after: "历史轮次".into(),
                ring_draft_after: surr_left.into(),
                draft_state_before: "exact".into(),
                draft_state_after: "exact".into(),
                arbitration_rule: "host_overwrite".into(),
                host_ever_echoed: true,
                bs_streak: 0,
                miss_streak: 0,
            })),
        }
    }

    fn sample_outcome(cand_text: &str, ctx_text: &str) -> ComposeOutcome {
        ComposeOutcome {
            candidates: vec![ComposedCandidate {
                text: cand_text.into(),
                comment: String::new(),
                preedit: "kai hui".into(),
                start: 0,
                end: 6,
                source: "otoha_neural".into(),
                underline_bytes: cand_text.len(),
                canonical_text: None,
                learned_pinyin_key: None,
                learned_word: None,
            }],
            display_preedit: Some("kai'hui".into()),
            prev_syllable_cut: Some(3),
            sentence_count: 1,
            hint_eligible: false,
            hint_delay_ms: 400,
            is_partial: false,
            top1_margin: Some(1.5),
            ran_neural: true,
            all_cache_hit: false,
            ran_multipath: false,
            compute_ms: 2.3,
            beam_steps_total: 6,
            beam_steps_pruned: 1,
            context_trace: Some(ContextEncoderTrace {
                model_has_context_v2: true,
                context_before_cursor: ctx_text.into(),
                token_ids: vec![10, 11],
                tokens_readable: vec!["明".into(), "天".into()],
                lcp_reused_len: 0,
                delta_encoded_len: 2,
                total_ctx_slots: 3,
                hysteresis_reset: false,
                context_hash: 99,
            }),
            neural_hypotheses: Some(vec![Hypothesis {
                text: cand_text.into(),
                score: -0.5,
                path_index: 0,
            }]),
        }
    }

    #[test]
    fn trace_recorder_encrypts_blocks_keywords_respects_privacy_and_clears_all() {
        let (secret, pub_armored) = generate_test_keypair();
        let dir = std::env::temp_dir().join(format!("otoha-trace-test-{}", Uuid::new_v4()));
        let cfg = make_enabled_config(&pub_armored, vec!["绝密代号".into(), "SecretToken".into()]);
        let rec = TraceRecorder::open(dir.clone(), &cfg);
        let meta = ActiveModelMeta {
            ready: true,
            model_id: "otoha-test".into(),
            inference_backend: "native".into(),
            ..Default::default()
        };

        // 1. 正常回合应加密落盘并完整还原全部字段
        let req1 = sample_compose_req("kaihui", "明天上午十点");
        let out1 = sample_outcome("开会", "明天上午十点");
        rec.on_compose(&req1, &out1, &meta, &cfg, 3.0, false);
        rec.on_commit(
            TraceCommitEvent {
                session: 42,
                app: Some("wechat".into()),
                input_scheme: "full_pinyin".into(),
                commit_kind: "candidate".into(),
                committed_text: "开会".into(),
                was_top1: true,
                candidate_index: Some(0),
                keystrokes: 7,
                ..Default::default()
            },
            &meta,
            &cfg,
            false,
        );

        // 2. 命中敏感词（忽略大小写或中文）应被拦截禁止落盘
        let req2 = sample_compose_req("mima", "内部消息 secrettoken=1");
        let out2 = sample_outcome("密码", "内部消息 secrettoken=1");
        rec.on_compose(&req2, &out2, &meta, &cfg, 2.0, false);
        rec.on_commit(
            TraceCommitEvent {
                session: 42,
                app: Some("wechat".into()),
                input_scheme: "full_pinyin".into(),
                commit_kind: "candidate".into(),
                committed_text: "密码".into(),
                ..Default::default()
            },
            &meta,
            &cfg,
            false,
        );

        // 3. 落盘前再新增敏感词，已缓冲但未落盘的回合在刷盘时也应被二次拦截
        let req3 = sample_compose_req("kaifa", "讨论待拦截词");
        let out3 = sample_outcome("开发", "讨论待拦截词");
        rec.on_compose(&req3, &out3, &meta, &cfg, 2.0, false);
        rec.on_commit(
            TraceCommitEvent {
                session: 42,
                app: Some("wechat".into()),
                input_scheme: "full_pinyin".into(),
                commit_kind: "candidate".into(),
                committed_text: "开发".into(),
                ..Default::default()
            },
            &meta,
            &cfg,
            false,
        );
        let mut cfg2 = cfg.clone();
        cfg2.trace_capture.blocked_keywords.push("待拦截词".into());
        cfg2.sanitize();
        rec.reconfigure(&cfg2, false);

        rec.flush_blocking().unwrap();
        let st = rec.status(&cfg2);
        assert_eq!(st.written_records_total, 1);
        assert_eq!(st.blocked_by_keyword_total, 2);
        assert_eq!(st.disk_files, 1);
        assert!(st.disk_bytes > 0);

        // 读取磁盘密文文件，验证无明文且私钥解密后仅含第 1 条正常记录
        let mut pgp_files = Vec::new();
        for ent in fs::read_dir(&dir).unwrap().flatten() {
            if ent.path().is_dir() {
                for sent in fs::read_dir(ent.path()).unwrap().flatten() {
                    if sent.path().to_string_lossy().ends_with(".jsonl.pgp") {
                        pgp_files.push(sent.path());
                    }
                }
            }
        }
        assert_eq!(pgp_files.len(), 1);
        let raw_disk = fs::read(&pgp_files[0]).unwrap();
        assert!(!raw_disk.windows("明天上午十点".len()).any(|w| w == "明天上午十点".as_bytes()));
        let decrypted = String::from_utf8(decrypt_with_test_secret(&secret, &raw_disk)).unwrap();
        let lines: Vec<&str> = decrypted.lines().collect();
        assert_eq!(lines.len(), 1);
        let parsed: TraceRecordV1 = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(parsed.app.as_deref(), Some("wechat"));
        assert_eq!(parsed.surrounding_text.as_ref().unwrap().left.as_deref(), Some("明天上午十点"));
        assert_eq!(parsed.surrounding_text.as_ref().unwrap().right.as_deref(), Some("后文参考"));
        assert_eq!(parsed.ring_text.as_ref().unwrap().arbitration_rule, "host_overwrite");
        assert_eq!(parsed.causal_context_encoder.as_ref().unwrap().tokens_readable, vec!["明", "天"]);
        assert_eq!(parsed.commit.text, "开会");

        // 4. 开启隐私模式立即清零未落盘缓冲不写盘
        rec.on_compose(&req1, &out1, &meta, &cfg2, 2.0, false);
        rec.on_commit(
            TraceCommitEvent {
                session: 42,
                app: Some("wechat".into()),
                committed_text: "隐私丢弃".into(),
                ..Default::default()
            },
            &meta,
            &cfg2,
            false,
        );
        let mut cfg_priv = cfg2.clone();
        cfg_priv.privacy_mode = true;
        cfg_priv.sanitize();
        rec.reconfigure(&cfg_priv, false);
        let st_priv = rec.status(&cfg_priv);
        assert!(st_priv.paused_by_privacy);
        assert_eq!(st_priv.buffered_records, 0);
        assert_eq!(st_priv.disk_files, 1);

        // 5. 一键清空彻底删除所有磁盘密文与目录
        rec.clear_all_blocking().unwrap();
        let st_cleared = rec.status(&cfg_priv);
        assert_eq!(st_cleared.disk_files, 0);
        assert_eq!(st_cleared.disk_bytes, 0);
        assert_eq!(st_cleared.written_records_total, 0);

        rec.shutdown_flush();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_turn_clears_stale_context_and_hypotheses_from_abandoned_turn() {
        let dir = std::env::temp_dir().join(format!(
            "otoha-trace-turn-reset-{}",
            Uuid::new_v4().simple()
        ));
        let (secret, pub_armored) = generate_test_keypair();
        let cfg = make_enabled_config(&pub_armored, vec![]);
        let rec = TraceRecorder::open(dir.clone(), &cfg);
        let meta = ActiveModelMeta {
            ready: true,
            model_id: "otoha-test".into(),
            model_version: "1.0.0".into(),
            vocabulary_version: "1.0.0".into(),
            spec_version: "omp/1.0".into(),
            min_runtime_version: "0.4.0".into(),
            inference_backend: "native".into(),
            ..Default::default()
        };

        // 第 1 轮（未上屏即被放弃）：带因果上下文与神经假说
        let req1 = sample_compose_req("kaihui", "上一轮机密上下文");
        let out1 = sample_outcome("开会", "上一轮机密上下文");
        rec.on_compose(&req1, &out1, &meta, &cfg, 2.0, false);

        // 第 2 轮同会话开启新回合（无因果上下文且非神经单字路径）
        let mut req2 = sample_compose_req("a", "");
        req2.context_before_cursor = None;
        req2.trace_context = Some(Box::new(ComposeTraceContext {
            has_host_surrounding: false,
            host_surrounding_left: None,
            host_surrounding_right: None,
            ring_history_before: String::new(),
            ring_draft_before: String::new(),
            ring_history_after: String::new(),
            ring_draft_after: String::new(),
            draft_state_before: "empty".into(),
            draft_state_after: "empty".into(),
            arbitration_rule: "empty".into(),
            host_ever_echoed: false,
            bs_streak: 0,
            miss_streak: 0,
        }));
        let mut out2 = sample_outcome("啊", "");
        out2.context_trace = None;
        out2.neural_hypotheses = None;
        out2.ran_neural = false;
        rec.on_compose(&req2, &out2, &meta, &cfg, 0.5, false);

        rec.on_commit(
            TraceCommitEvent {
                session: 42,
                app: Some("wechat".into()),
                input_scheme: "full_pinyin".into(),
                commit_kind: "candidate".into(),
                committed_text: "啊".into(),
                ..Default::default()
            },
            &meta,
            &cfg,
            false,
        );
        rec.flush_blocking().unwrap();

        let mut pgp_files = Vec::new();
        for ent in fs::read_dir(&dir).unwrap().flatten() {
            if ent.path().is_dir() {
                for sent in fs::read_dir(ent.path()).unwrap().flatten() {
                    if sent.path().to_string_lossy().ends_with(".jsonl.pgp") {
                        pgp_files.push(sent.path());
                    }
                }
            }
        }
        assert_eq!(pgp_files.len(), 1);
        let raw_disk = fs::read(&pgp_files[0]).unwrap();
        let decrypted = String::from_utf8(decrypt_with_test_secret(&secret, &raw_disk)).unwrap();
        let parsed: TraceRecordV1 = serde_json::from_str(decrypted.lines().next().unwrap()).unwrap();
        assert_eq!(parsed.commit.text, "啊");
        assert!(
            parsed.causal_context_encoder.is_none(),
            "新回合不应残留上一放弃回合的因果上下文快照"
        );
        assert!(
            parsed.compose.neural_hypotheses.is_empty(),
            "新回合非神经路径不应残留上一放弃回合的神经假说"
        );

        // 第 2 轮同会话未携带 trace_context（模拟在同回合内退格回零前文单音节），旧神经假说也必须被清空
        let mut req3 = sample_compose_req("kaihui", "同一轮前文");
        req3.trace_context = None;
        let out3 = sample_outcome("开会", "同一轮前文");
        rec.on_compose(&req3, &out3, &meta, &cfg, 2.0, false);

        let mut req3_bs = sample_compose_req("a", "同一轮前文");
        req3_bs.trace_context = None;
        let mut out3_bs = sample_outcome("啊", "同一轮前文");
        out3_bs.context_trace = None;
        out3_bs.neural_hypotheses = None;
        out3_bs.ran_neural = false;
        rec.on_compose(&req3_bs, &out3_bs, &meta, &cfg, 0.4, false);

        rec.on_commit(
            TraceCommitEvent {
                session: 42,
                app: Some("wechat".into()),
                input_scheme: "full_pinyin".into(),
                commit_kind: "candidate".into(),
                committed_text: "啊".into(),
                ..Default::default()
            },
            &meta,
            &cfg,
            false,
        );
        rec.flush_blocking().unwrap();

        let mut pgp_files2 = Vec::new();
        for ent in fs::read_dir(&dir).unwrap().flatten() {
            if ent.path().is_dir() {
                for sent in fs::read_dir(ent.path()).unwrap().flatten() {
                    if sent.path().to_string_lossy().ends_with(".jsonl.pgp") {
                        pgp_files2.push(sent.path());
                    }
                }
            }
        }
        pgp_files2.sort();
        let latest_disk = fs::read(pgp_files2.last().unwrap()).unwrap();
        let latest_dec = String::from_utf8(decrypt_with_test_secret(&secret, &latest_disk)).unwrap();
        let parsed2: TraceRecordV1 =
            serde_json::from_str(latest_dec.lines().last().unwrap()).unwrap();
        assert_eq!(parsed2.commit.text, "啊");
        assert!(
            parsed2.compose.neural_hypotheses.is_empty(),
            "同回合退格回非神经路径后不应残留旧神经假说"
        );

        rec.shutdown_flush();
        let _ = fs::remove_dir_all(&dir);
    }
}
