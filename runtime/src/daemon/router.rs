//! 守护进程客户端连接主循环与 IPC 消息分发路由。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    config::normalize_input_scheme,
    daemon::{
        diagnostics::build_diagnostics,
        state::{
            ActiveModelMeta, ChannelSink, Job, JobPayload, ReplySink, RuntimeState,
            cancel_client_job, enqueue_job, reply_writer,
        },
    },
    inference::{LoadedPack, list_models_multi},
    ipc::wake_server_endpoint,
    model_spec::RUNTIME_VERSION,
    package::store::{find_model_dir_by_id, install_omp_into},
    pinyin::{
        list_builtin_scheme_metas, load_custom_double_pinyin, save_custom_double_pinyin,
    },
    protocol::{ComposeResult, Message, PredictResult, VERSION},
    user_dict::UserPhraseStore,
};
use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Instant,
};
use zeroize::Zeroize;

/// 处理单个已建立的本地 IPC 客户端会话，直至连接关闭或收到 `shutdown`。
pub fn handle_client<R: Read, W: Write + Send + 'static>(
    reader: R,
    writer: Arc<Mutex<W>>,
    shared: Arc<RuntimeState>,
    sync_predict_reply: bool,
) {
    let sink: Arc<dyn ReplySink> = writer.clone();
    let mut reader = BufReader::new(reader);
    let mut sessions: HashMap<u64, bool> = HashMap::new();
    let client_alive = Arc::new(AtomicBool::new(true));
    let mut last_job_cancel: Option<Arc<AtomicBool>> = None;

    // 单行请求上限设为 4 MiB，既可承载大批量用户自定义短语导入，又防止恶意长帧耗尽内存。
    const MAX_REQUEST_LINE_BYTES: usize = 4 * 1024 * 1024;
    loop {
        let mut bytes = Vec::new();
        match reader
            .by_ref()
            .take((MAX_REQUEST_LINE_BYTES + 1) as u64)
            .read_until(b'\n', &mut bytes)
        {
            Ok(0) | Err(_) => break,
            _ => {}
        }
        if bytes.len() > MAX_REQUEST_LINE_BYTES || bytes.last() != Some(&b'\n') {
            break;
        }
        let Ok(message) = serde_json::from_slice::<Message>(&bytes) else {
            bytes.zeroize();
            continue;
        };
        bytes.zeroize();
        match message {
            Message::Predict { request } => {
                let (_, cfg) = shared.config_store.snapshot();
                let app_excluded = request
                    .app
                    .as_deref()
                    .is_some_and(|a| cfg.is_excluded(a));
                let session_private = *sessions.entry(request.session).or_insert(false);
                let private = session_private || app_excluded;
                if !cfg.enabled || private {
                    let (cfg_ver, cfg_now) = shared.config_store.snapshot();
                    let meta = shared.snapshot_meta();
                    let attach_cfg = request.client_config_version != cfg_ver;
                    reply_writer(
                        &writer,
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
                            config: if attach_cfg { Some(cfg_now) } else { None },
                            model_version: Some(meta.model_version),
                            vocabulary_version: Some(meta.vocabulary_version),
                        },
                    );
                    continue;
                }
                dispatch_job(
                    &shared,
                    &writer,
                    &sink,
                    &client_alive,
                    &mut last_job_cancel,
                    JobPayload::Predict(request),
                    private,
                    sync_predict_reply,
                );
            }
            Message::Compose { request } => {
                let (cfg_ver, cfg) = shared.config_store.snapshot();
                let app_excluded = request
                    .app
                    .as_deref()
                    .is_some_and(|a| cfg.is_excluded(a));
                let session_private = *sessions.entry(request.session).or_insert(false);
                let private = session_private || app_excluded;
                if private {
                    shared.clear_session_compose(request.session);
                    let meta = shared.snapshot_meta();
                    let attach_cfg = request.client_config_version != cfg_ver;
                    reply_writer(
                        &writer,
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
                            config: if attach_cfg { Some(cfg) } else { None },
                            model_version: Some(meta.model_version),
                            vocabulary_version: Some(meta.vocabulary_version),
                        },
                    );
                    continue;
                }
                dispatch_job(
                    &shared,
                    &writer,
                    &sink,
                    &client_alive,
                    &mut last_job_cancel,
                    JobPayload::Compose(request),
                    private,
                    sync_predict_reply,
                );
            }
            Message::SessionClear { session } => {
                shared.clear_session_compose(session);
            }
            Message::Cancel { session } => {
                sessions.entry(session).or_insert(false);
                cancel_client_job(&shared, &mut last_job_cancel);
            }
            Message::CommitStats { mut event } => {
                let (_, cfg) = shared.config_store.snapshot();
                let session_private = *sessions.get(&event.session).unwrap_or(&false);
                let app_stats_excluded = event
                    .app
                    .as_deref()
                    .is_some_and(|a| cfg.is_stats_excluded(a));
                shared.clear_session_compose(event.session);
                if cfg.stats_enabled && !session_private && !app_stats_excluded && event.chars <= 256 {
                    if event.input_scheme.is_empty() || event.input_scheme == "otoha" {
                        event.input_scheme = cfg.input_scheme.clone();
                    } else {
                        event.input_scheme = normalize_input_scheme(&event.input_scheme);
                    }
                    let meta = shared.snapshot_meta();
                    shared.stats_store.record_commit_event(&meta.model_id, &event);
                }
            }
            Message::KeyTelemetry { event } => {
                let (_, cfg) = shared.config_store.snapshot();
                let session_private = *sessions.get(&event.session).unwrap_or(&false);
                let app_stats_excluded = event
                    .app
                    .as_deref()
                    .is_some_and(|a| cfg.is_stats_excluded(a));
                if cfg.stats_enabled && !session_private && !app_stats_excluded {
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
            Message::Privacy {
                session,
                sensitive,
                excluded,
            } => {
                let is_private = sensitive || excluded;
                sessions.insert(session, is_private);
                if is_private {
                    // 先取消在途推理再清缓存，避免清缓存时被正在持锁的推理任务阻塞。
                    cancel_client_job(&shared, &mut last_job_cancel);
                    shared.clear_all_caches();
                }
            }
            Message::Status => {
                let (cfg_ver, cfg) = shared.config_store.snapshot();
                let meta = shared.snapshot_meta();
                let (lex_info, _) = shared.snapshot_lexicon_info();
                reply_writer(
                    &writer,
                    &json!({
                        "type": "status",
                        "runtime_version": RUNTIME_VERSION,
                        "model_ready": meta.ready,
                        "lexicon_ready": lex_info.is_some(),
                        "lexicon": lex_info,
                        "model_id": meta.model_id,
                        "display_name": meta.display_name,
                        "spec_version": meta.spec_version,
                        "min_runtime_version": meta.min_runtime_version,
                        "model_version": meta.model_version,
                        "vocabulary_version": meta.vocabulary_version,
                        "format_version": meta.format_version,
                        "step": meta.step,
                        "enabled": cfg.enabled,
                        "input_scheme": cfg.input_scheme,
                        "scheme_uses_semicolon": cfg.scheme_uses_semicolon,
                        "traditional_chinese": cfg.traditional_chinese,
                        "config_version": cfg_ver,
                        "stats_enabled": cfg.stats_enabled,
                        "partial_completion_enabled": cfg.partial_completion_enabled,
                        "abbr_pinyin_enabled": cfg.abbr_pinyin_enabled,
                        "sentence_cycle_key": cfg.sentence_cycle_key,
                        "sentence_cycle_diff_badge": cfg.sentence_cycle_diff_badge,
                        "sentence_cycle_hint_margin": cfg.sentence_cycle_hint_margin,
                        "sentence_cycle_hint_delay_ms": cfg.sentence_cycle_hint_delay_ms,
                    }),
                );
            }
            Message::GetConfig => {
                let (cfg_ver, cfg) = shared.config_store.snapshot();
                let meta = shared.snapshot_meta();
                reply_writer(
                    &writer,
                    &json!({
                        "type": "config",
                        "config_version": cfg_ver,
                        "config": cfg,
                        "model_id": meta.model_id,
                        "model_version": meta.model_version,
                        "vocabulary_version": meta.vocabulary_version,
                    }),
                );
            }
            Message::UpdateConfig { patch } => {
                let prev = shared.config_store.snapshot().1;
                match shared.config_store.apply_patch(patch) {
                    Ok((_ver, _cfg)) => {
                        shared.sync_scheme_semicolon_flag();
                        let (cfg_ver, cfg) = shared.config_store.snapshot();
                        if cfg.enabled != prev.enabled
                            || cfg.beam_width != prev.beam_width
                            || (cfg.beam_prune_gap - prev.beam_prune_gap).abs() > 1e-5
                            || cfg.max_segmentation_paths != prev.max_segmentation_paths
                            || cfg.abbr_pinyin_enabled != prev.abbr_pinyin_enabled
                            || cfg.fuzzy_pinyin != prev.fuzzy_pinyin
                            || cfg.input_scheme != prev.input_scheme
                        {
                            shared.clear_all_caches();
                        }
                        reply_writer(
                            &writer,
                            &json!({"type": "config", "ok": true, "config_version": cfg_ver, "config": cfg}),
                        );
                    }
                    Err(e) => reply_writer(
                        &writer,
                        &json!({"type": "config", "ok": false, "error": e.to_string()}),
                    ),
                }
            }
            Message::ListModels => {
                let meta = shared.snapshot_meta();
                let models = list_models_multi(
                    &shared.model_search_dirs,
                    &meta.model_id,
                    &meta.model_version,
                );
                reply_writer(
                    &writer,
                    &json!({"type": "models", "active_model_id": meta.model_id, "models": models}),
                );
            }
            Message::SwitchModel { model_id } => {
                let safe = !model_id.is_empty()
                    && !model_id.contains('/')
                    && !model_id.contains('\\')
                    && !model_id.contains("..");
                if !safe {
                    reply_writer(
                        &writer,
                        &json!({"type": "switch_model", "ok": false, "error": "非法模型标识"}),
                    );
                    continue;
                }
                let result = (|| -> Result<ActiveModelMeta> {
                    let target_dir = find_model_dir_by_id(&shared.model_search_dirs, &model_id)
                        .ok_or_else(|| anyhow::anyhow!("未找到指定模型目录：{model_id}"))?;
                    let pack = LoadedPack::load(&target_dir)?;
                    shared.apply_swap_blocking(pack, model_id.clone(), &target_dir)
                })();
                match result {
                    Ok(meta) => reply_writer(
                        &writer,
                        &json!({
                            "type": "switch_model",
                            "ok": true,
                            "model_id": meta.model_id,
                            "display_name": meta.display_name,
                            "spec_version": meta.spec_version,
                            "min_runtime_version": meta.min_runtime_version,
                            "model_version": meta.model_version,
                            "vocabulary_version": meta.vocabulary_version,
                            "format_version": meta.format_version,
                            "step": meta.step,
                        }),
                    ),
                    Err(e) => reply_writer(
                        &writer,
                        &json!({"type": "switch_model", "ok": false, "error": e.to_string()}),
                    ),
                }
            }
            Message::ImportModel { source_path } => {
                let res = (|| -> Result<(String, bool)> {
                    let src = PathBuf::from(source_path.trim());
                    ensure!(
                        src.exists(),
                        "所选路径不存在，请提供有效的 .omp 模型包文件或解压后的 OMP 模型目录"
                    );
                    let (pack, model_id, dst) = install_omp_into(&src, &shared.user_models_dir)?;
                    let was_standby = !shared.is_model_ready();
                    if was_standby {
                        shared.apply_swap_blocking(pack, model_id.clone(), &dst)?;
                    }
                    Ok((model_id, was_standby))
                })();
                match res {
                    Ok((id, auto_activated)) => reply_writer(
                        &writer,
                        &json!({
                            "type": "import_model",
                            "ok": true,
                            "model_id": id,
                            "auto_activated": auto_activated,
                        }),
                    ),
                    Err(e) => reply_writer(
                        &writer,
                        &json!({"type": "import_model", "ok": false, "error": e.to_string()}),
                    ),
                }
            }
            Message::ListSchemes => {
                let (_, cfg) = shared.config_store.snapshot();
                let guard = shared.active_pack.read().unwrap();
                let schemes = match guard.as_ref() {
                    Some(p) => p.pinyin.list_schemes().to_vec(),
                    None => {
                        let custom = load_custom_double_pinyin(&shared.custom_keymap_path);
                        list_builtin_scheme_metas(&custom)
                    }
                };
                drop(guard);
                reply_writer(
                    &writer,
                    &json!({
                        "type": "schemes",
                        "ok": true,
                        "active_scheme": cfg.input_scheme,
                        "schemes": schemes,
                    }),
                );
            }
            Message::GetCustomKeymap => {
                let guard = shared.active_pack.read().unwrap();
                let def = match guard.as_ref() {
                    Some(p) => p.pinyin.custom_def().clone(),
                    None => load_custom_double_pinyin(&shared.custom_keymap_path),
                };
                drop(guard);
                reply_writer(
                    &writer,
                    &json!({"type": "custom_keymap", "ok": true, "keymap": def}),
                );
            }
            Message::SaveCustomKeymap { keymap } => {
                match save_custom_double_pinyin(&shared.custom_keymap_path, keymap) {
                    Ok(saved) => {
                        if let Some(p) = shared.active_pack.write().unwrap().as_mut() {
                            p.pinyin.reload_custom(&p.lexicon, saved.clone());
                        }
                        shared.sync_scheme_semicolon_flag();
                        shared.clear_all_caches();
                        reply_writer(
                            &writer,
                            &json!({"type": "custom_keymap", "ok": true, "keymap": saved}),
                        );
                    }
                    Err(e) => reply_writer(
                        &writer,
                        &json!({"type": "custom_keymap", "ok": false, "error": e.to_string()}),
                    ),
                }
            }
            Message::GetUserPhrases => {
                let list = shared.user_phrases.list();
                reply_writer(
                    &writer,
                    &json!({"type": "user_phrases", "ok": true, "phrases": list}),
                );
            }
            Message::SaveUserPhrases { phrases } => match shared.user_phrases.replace_all(phrases) {
                Ok(saved) => reply_writer(
                    &writer,
                    &json!({"type": "user_phrases", "ok": true, "phrases": saved}),
                ),
                Err(e) => reply_writer(
                    &writer,
                    &json!({"type": "user_phrases", "ok": false, "error": e.to_string()}),
                ),
            },
            Message::ImportUserPhrases { raw_text, merge } => {
                let imported = UserPhraseStore::parse_import_text(&raw_text);
                let imported_count = imported.len();
                let mut next = if merge {
                    shared.user_phrases.list()
                } else {
                    Vec::new()
                };
                next.extend(imported);
                match shared.user_phrases.replace_all(next) {
                    Ok(saved) => reply_writer(
                        &writer,
                        &json!({
                            "type": "user_phrases",
                            "ok": true,
                            "imported_count": imported_count,
                            "phrases": saved,
                        }),
                    ),
                    Err(e) => reply_writer(
                        &writer,
                        &json!({"type": "user_phrases", "ok": false, "error": e.to_string()}),
                    ),
                }
            }
            Message::GetStats { range } => match shared.stats_store.query_report(&range) {
                Ok(report) => reply_writer(&writer, &json!({"type": "stats", "report": report})),
                Err(e) => reply_writer(
                    &writer,
                    &json!({"type": "stats", "ok": false, "error": e.to_string()}),
                ),
            },
            Message::ExportStats { range, format } => {
                match shared.stats_store.export_report(&range, &format) {
                    Ok(content) => reply_writer(
                        &writer,
                        &json!({"type": "export_stats", "ok": true, "format": format, "content": content}),
                    ),
                    Err(e) => reply_writer(
                        &writer,
                        &json!({"type": "export_stats", "ok": false, "error": e.to_string()}),
                    ),
                }
            }
            Message::ResetStats => match shared.stats_store.reset_all() {
                Ok(()) => reply_writer(&writer, &json!({"type": "reset_stats", "ok": true})),
                Err(e) => reply_writer(
                    &writer,
                    &json!({"type": "reset_stats", "ok": false, "error": e.to_string()}),
                ),
            },
            Message::Diagnostics => {
                reply_writer(&writer, &build_diagnostics(&shared));
            }
            Message::Shutdown => {
                shared.shutdown_flag.store(true, Ordering::SeqCst);
                shared.stats_store.shutdown_flush();
                shared.clear_all_caches();
                shared.queue.1.notify_all();
                reply_writer(&writer, &json!({"type": "shutdown", "ok": true}));
                wake_server_endpoint(shared.endpoint.clone());
                break;
            }
        }
    }
    client_alive.store(false, Ordering::Relaxed);
    cancel_client_job(&shared, &mut last_job_cancel);
    for sid in sessions.keys() {
        shared.clear_session_compose(*sid);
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
