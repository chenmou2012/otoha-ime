//! 输入法热路径消息处理：组句/预测调度、隐私模式隔离与无明文提交统计。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    config::normalize_input_scheme,
    daemon::state::{
        ChannelSink, Job, JobPayload, ReplySink, RuntimeState, WarmupJob, cancel_client_job,
        enqueue_job, enqueue_warmup, reply_writer,
    },
    protocol::{
        CommitLearnEvent, CommitStatsEvent, ComposeRequest, ComposeResult, KeyTelemetryEvent,
        PredictRequest, PredictResult, TraceCommitEvent, VERSION,
    },
};
use otoha_protocol::messages::validate_compose;
use zeroize::Zeroize;
use std::{
    collections::HashMap,
    io::Write,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Instant,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_predict<W: Write + Send + 'static>(
    request: PredictRequest,
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
    sink: &Arc<dyn ReplySink>,
    sessions: &mut HashMap<u64, bool>,
    client_alive: &Arc<AtomicBool>,
    last_job_cancel: &mut Option<Arc<AtomicBool>>,
    sync_predict_reply: bool,
) {
    let (_, cfg) = shared.config_store.snapshot();
    let app_excluded = request.app.as_deref().is_some_and(|a| cfg.is_excluded(a));
    let session_private = *sessions.entry(request.session).or_insert(false);
    let private = session_private || app_excluded;
    if !cfg.enabled || private {
        let (cfg_ver, cfg_now) = shared.config_store.snapshot();
        let meta = shared.snapshot_meta();
        let attach_cfg = request.client_config_version != cfg_ver;
        reply_writer(
            writer,
            &PredictResult {
                version: VERSION,
                session: request.session,
                request: request.request,
                hypotheses: vec![],
                elapsed_ms: 0.0,
                error: Some(if !cfg.enabled {
                    "disabled".into()
                } else {
                    "private".into()
                }),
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
        return;
    }
    dispatch_job(
        shared,
        writer,
        sink,
        client_alive,
        last_job_cancel,
        JobPayload::Predict(request),
        private,
        sync_predict_reply,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_compose<W: Write + Send + 'static>(
    request: ComposeRequest,
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
    sink: &Arc<dyn ReplySink>,
    sessions: &mut HashMap<u64, bool>,
    client_alive: &Arc<AtomicBool>,
    last_job_cancel: &mut Option<Arc<AtomicBool>>,
    sync_predict_reply: bool,
) {
    let (cfg_ver, cfg) = shared.config_store.snapshot();
    if let Err(err) = validate_compose(&request) {
        let meta = shared.snapshot_meta();
        let attach_cfg = request.client_config_version != cfg_ver;
        reply_writer(
            writer,
            &ComposeResult {
                version: VERSION,
                session: request.session,
                request: request.request,
                candidates: vec![],
                display_preedit: None,
                prev_syllable_cut: None,
                sentence_count: 0,
                hint_eligible: false,
                hint_delay_ms: cfg.sentence_cycle_hint_delay_ms,
                is_partial: false,
                top1_margin: None,
                elapsed_ms: 0.0,
                error: Some(err.into()),
                config_version: Some(cfg_ver),
                config: if attach_cfg {
                    Some(cfg.redacted_for_frontend())
                } else {
                    None
                },
                model_version: Some(meta.model_version),
                vocabulary_version: Some(meta.vocabulary_version),
            },
        );
        return;
    }
    let app_excluded = request.app.as_deref().is_some_and(|a| cfg.is_excluded(a));
    let session_private = *sessions.entry(request.session).or_insert(false);
    let private = session_private || app_excluded;
    if private {
        shared.clear_session_compose(request.session);
        shared.clear_context_session(request.session);
        shared.trace_recorder.clear_session(request.session);
        let meta = shared.snapshot_meta();
        let attach_cfg = request.client_config_version != cfg_ver;
        reply_writer(
            writer,
            &ComposeResult {
                version: VERSION,
                session: request.session,
                request: request.request,
                candidates: vec![],
                display_preedit: None,
                prev_syllable_cut: None,
                sentence_count: 0,
                hint_eligible: false,
                hint_delay_ms: cfg.sentence_cycle_hint_delay_ms,
                is_partial: false,
                top1_margin: None,
                elapsed_ms: 0.0,
                error: Some("private".into()),
                config_version: Some(cfg_ver),
                config: if attach_cfg {
                    Some(cfg.redacted_for_frontend())
                } else {
                    None
                },
                model_version: Some(meta.model_version),
                vocabulary_version: Some(meta.vocabulary_version),
            },
        );
        return;
    }
    dispatch_job(
        shared,
        writer,
        sink,
        client_alive,
        last_job_cancel,
        JobPayload::Compose(request),
        private,
        sync_predict_reply,
    );
}

/// 处理焦点切入异步前文预热：过总开关、隐私与长度校验后投递至可被实时击键抢占的低优先级预热槽。
pub(super) fn handle_context_warmup(
    session: u64,
    app: Option<String>,
    mut context_before_cursor: String,
    shared: &RuntimeState,
    sessions: &HashMap<u64, bool>,
) {
    let (_, cfg) = shared.config_store.snapshot();
    let app_excluded = app.as_deref().is_some_and(|a| cfg.is_excluded(a));
    let session_private = *sessions.get(&session).unwrap_or(&false);
    if !cfg.enabled
        || !cfg.context_disambiguation_active()
        || session_private
        || app_excluded
        || context_before_cursor.is_empty()
        || context_before_cursor.len() > 1024
    {
        context_before_cursor.zeroize();
        return;
    }
    enqueue_warmup(
        shared,
        WarmupJob {
            session,
            context_before_cursor,
        },
    );
}

pub(super) fn handle_commit_stats(
    mut event: CommitStatsEvent,
    shared: &RuntimeState,
    sessions: &HashMap<u64, bool>,
) {
    let (_, cfg) = shared.config_store.snapshot();
    let session_private = *sessions.get(&event.session).unwrap_or(&false);
    let app_stats_excluded = event
        .app
        .as_deref()
        .is_some_and(|a| cfg.is_stats_excluded(a));
    shared.clear_session_compose(event.session);
    if cfg.stats_active() && !session_private && !app_stats_excluded && event.chars <= 256 {
        if event.input_scheme.is_empty() || event.input_scheme == "otoha" {
            event.input_scheme = cfg.input_scheme.clone();
        } else {
            event.input_scheme = normalize_input_scheme(&event.input_scheme);
        }
        let meta = shared.snapshot_meta();
        shared.stats_store.record_commit_event(&meta.model_id, &event);
    }
}

pub(super) fn handle_commit_learn(
    event: CommitLearnEvent,
    shared: &RuntimeState,
    sessions: &HashMap<u64, bool>,
) {
    let (_, cfg) = shared.config_store.snapshot();
    let session_private = *sessions.get(&event.session).unwrap_or(&false);
    let app_excluded = event.app.as_deref().is_some_and(|a| cfg.is_excluded(a));
    shared.clear_session_compose(event.session);
    if !cfg.learning_active() || session_private || app_excluded {
        shared.learning_store.clear_session_context(event.session);
        return;
    }
    let pack_guard = shared.active_pack.read().unwrap();
    let lex_ref = pack_guard.as_ref().map(|p| p.lexicon.as_ref());
    let fuzzy_ref = cfg.fuzzy_pinyin.is_active().then_some(&cfg.fuzzy_pinyin);
    shared
        .learning_store
        .record_commit(&event, lex_ref, fuzzy_ref);
    drop(pack_guard);

    // 非隐私上屏后若挂载了订阅 `on_commit` 的 ORP 规则包，安全触发一次钩子
    let rule_stack = shared.active_rule_stack.read().unwrap().clone();
    if !rule_stack.is_empty() && !cfg.privacy_mode {
        let now = chrono::Local::now();
        let focused_app = event.app.clone().unwrap_or_default();
        let app_category =
            crate::engine::compose::extensions::classify_app_category(&focused_app).to_owned();
        let env = crate::engine::rules::OrpRuntimeEnv {
            focused_app,
            app_category,
            surrounding_before: String::new(),
            allow_surrounding_globally: false,
            timestamp_ms: now.timestamp_millis(),
            local_date: now.format("%Y-%m-%d").to_string(),
            local_time: now.format("%H:%M:%S").to_string(),
            mode: if cfg.traditional_chinese {
                "zh_hant".to_owned()
            } else {
                "zh_hans".to_owned()
            },
            scheme: cfg.input_scheme.clone(),
        };
        let committed_text: String = event.pieces.iter().map(|p| p.text.as_str()).collect();
        let primary_src = event
            .pieces
            .first()
            .map(|p| p.source.clone())
            .unwrap_or_else(|| "lexicon".to_owned());
        let raw_input: String = event.pieces.iter().map(|p| p.preedit.as_str()).collect();
        let lex_stack_opt = shared.active_lexicon_stack.read().unwrap().clone();
        let _ = rule_stack.run_on_commit(
            &env,
            &crate::engine::rules::OrpCommitInput {
                text: committed_text,
                source: primary_src,
                raw_input,
            },
            lex_stack_opt,
        );
    }
}

pub(super) fn handle_key_telemetry(
    event: KeyTelemetryEvent,
    shared: &RuntimeState,
    sessions: &HashMap<u64, bool>,
) {
    let (_, cfg) = shared.config_store.snapshot();
    let session_private = *sessions.get(&event.session).unwrap_or(&false);
    let app_stats_excluded = event
        .app
        .as_deref()
        .is_some_and(|a| cfg.is_stats_excluded(a));
    if cfg.stats_active() && !session_private && !app_stats_excluded {
        let scheme = if event.input_scheme.is_empty() || event.input_scheme == "otoha" {
            cfg.input_scheme.clone()
        } else {
            normalize_input_scheme(&event.input_scheme)
        };
        let meta = shared.snapshot_meta();
        shared.stats_store.record_abort(
            &meta.model_id,
            &scheme,
            event.keystrokes,
            event.backspaces,
            event.aborts,
        );
    }
}

pub(super) fn handle_trace_commit(
    event: TraceCommitEvent,
    shared: &RuntimeState,
    sessions: &HashMap<u64, bool>,
) {
    let (_, cfg) = shared.config_store.snapshot();
    let session_private = *sessions.get(&event.session).unwrap_or(&false);
    let meta = shared.snapshot_meta();
    shared
        .trace_recorder
        .on_commit(event, &meta, &cfg, session_private);
}

pub(super) fn handle_privacy(
    session: u64,
    sensitive: bool,
    excluded: bool,
    shared: &RuntimeState,
    sessions: &mut HashMap<u64, bool>,
    last_job_cancel: &mut Option<Arc<AtomicBool>>,
) {
    let is_private = sensitive || excluded;
    sessions.insert(session, is_private);
    if is_private {
        // 先取消在途推理再清缓存，避免清缓存时被正在持锁的推理任务阻塞。
        cancel_client_job(shared, last_job_cancel);
        shared.clear_all_caches();
        shared.learning_store.clear_session_context(session);
        shared.trace_recorder.clear_session(session);
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_job<W: Write + Send + 'static>(
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
    sink: &Arc<dyn ReplySink>,
    client_alive: &Arc<AtomicBool>,
    last_job_cancel: &mut Option<Arc<AtomicBool>>,
    payload: JobPayload,
    private: bool,
    sync_predict_reply: bool,
) {
    if let Some(prev_flag) = last_job_cancel.take() {
        prev_flag.store(true, Ordering::Relaxed);
    }
    let cancel_flag = Arc::new(AtomicBool::new(false));
    *last_job_cancel = Some(cancel_flag.clone());
    let now = Instant::now();
    if sync_predict_reply {
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
        let ch_sink: Arc<dyn ReplySink> = Arc::new(ChannelSink(Mutex::new(Some(tx))));
        enqueue_job(
            shared,
            Job {
                payload,
                sink: ch_sink,
                cancelled: cancel_flag,
                client_alive: client_alive.clone(),
                received_at: now,
                private,
            },
        );
        if let Ok(reply_bytes) = rx.recv()
            && let Ok(mut w) = writer.lock()
        {
            let _ = w.write_all(&reply_bytes);
            let _ = w.flush();
        }
    } else {
        enqueue_job(
            shared,
            Job {
                payload,
                sink: sink.clone(),
                cancelled: cancel_flag,
                client_alive: client_alive.clone(),
                received_at: now,
                private,
            },
        );
    }
}
