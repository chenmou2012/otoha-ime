//! 守护进程客户端连接主循环与 IPC 消息分发入口。
//!
//! 许可证：GPL-3.0-or-later

mod admin;
mod session;
mod updater_rpc;

use crate::{
    daemon::state::{ReplySink, RuntimeState, cancel_client_job, reply_writer},
    ipc::wake_server_endpoint,
    protocol::Message,
};
use serde_json::json;
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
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
            bytes.zeroize();
            break;
        }
        let message = match serde_json::from_slice::<Message>(&bytes) {
            Ok(m) => {
                bytes.zeroize();
                m
            }
            Err(err) => {
                let is_oneway_event = serde_json::from_slice::<serde_json::Value>(&bytes)
                    .ok()
                    .and_then(|v| v.get("type").and_then(|t| t.as_str()).map(str::to_owned))
                    .is_some_and(|ty| {
                        matches!(
                            ty.as_str(),
                            "context_warmup"
                                | "session_clear"
                                | "cancel"
                                | "commit_stats"
                                | "commit_learn"
                                | "key_telemetry"
                                | "trace_commit"
                                | "app_mode_event"
                                | "app_mode_manual"
                                | "privacy"
                        )
                    });
                bytes.zeroize();
                if !is_oneway_event {
                    reply_writer(
                        &writer,
                        &json!({
                            "type": "error",
                            "ok": false,
                            "code": "INVALID_ARGUMENT",
                            "error": format!("无效的 IPC 请求：{err}"),
                        }),
                    );
                }
                continue;
            }
        };

        match message {
            Message::Predict { request } => session::handle_predict(
                request,
                &shared,
                &writer,
                &sink,
                &mut sessions,
                &client_alive,
                &mut last_job_cancel,
                sync_predict_reply,
            ),
            Message::Compose { request } => session::handle_compose(
                request,
                &shared,
                &writer,
                &sink,
                &mut sessions,
                &client_alive,
                &mut last_job_cancel,
                sync_predict_reply,
            ),
            Message::ContextWarmup {
                session,
                app,
                context_before_cursor,
            } => session::handle_context_warmup(
                session,
                app,
                context_before_cursor,
                &shared,
                &sessions,
            ),
            Message::SessionClear { session } => {
                shared.clear_session_compose(session);
                shared.clear_context_session(session);
                shared.learning_store.clear_session_context(session);
                shared.trace_recorder.clear_session(session);
            }
            Message::Cancel { session } => {
                sessions.entry(session).or_insert(false);
                cancel_client_job(&shared, &mut last_job_cancel);
            }
            Message::CommitStats { event } => {
                session::handle_commit_stats(event, &shared, &sessions);
            }
            Message::CommitLearn { event } => {
                session::handle_commit_learn(event, &shared, &sessions);
            }
            Message::KeyTelemetry { event } => {
                session::handle_key_telemetry(event, &shared, &sessions);
            }
            Message::TraceCommit { event } => {
                session::handle_trace_commit(event, &shared, &sessions);
            }
            Message::AppModeEvent { app, mode, strong } => {
                let (_, cfg) = shared.config_store.snapshot();
                if cfg.auto_app_mode_active() && !app.trim().is_empty() && !cfg.is_excluded(&app) {
                    let is_en = mode.eq_ignore_ascii_case("en");
                    let is_zh = mode.eq_ignore_ascii_case("zh");
                    if is_en || is_zh {
                        shared
                            .learning_store
                            .record_app_mode_event(&app, is_en, strong);
                    }
                }
            }
            Message::AppModeManual { app, mode } => {
                let (_, cfg) = shared.config_store.snapshot();
                let is_en = mode.eq_ignore_ascii_case("en");
                let is_zh = mode.eq_ignore_ascii_case("zh");
                if is_en || is_zh {
                    shared
                        .learning_store
                        .record_manual_app_mode(&app, is_en, &cfg);
                }
            }
            Message::Privacy {
                session,
                sensitive,
                excluded,
            } => {
                session::handle_privacy(
                    session,
                    sensitive,
                    excluded,
                    &shared,
                    &mut sessions,
                    &mut last_job_cancel,
                );
            }
            Message::Shutdown => {
                shared.shutdown_flag.store(true, Ordering::SeqCst);
                shared.stats_store.shutdown_flush();
                shared.learning_store.shutdown_flush();
                shared.trace_recorder.shutdown_flush();
                shared.clear_all_caches();
                shared.queue.1.notify_all();
                reply_writer(&writer, &json!({ "type": "shutdown", "ok": true }));
                wake_server_endpoint(shared.endpoint.clone());
                break;
            }
            other => admin::handle_admin_message(other, &shared, &writer),
        }
    }

    client_alive.store(false, Ordering::Relaxed);
    cancel_client_job(&shared, &mut last_job_cancel);
    for sid in sessions.keys() {
        shared.clear_session_compose(*sid);
        shared.clear_context_session(*sid);
        shared.learning_store.clear_session_context(*sid);
        shared.trace_recorder.clear_session(*sid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::state::tests::make_test_runtime_state;
    use std::io::Cursor;

    #[test]
    fn malformed_rpc_replies_invalid_argument_while_oneway_stays_silent() {
        let (state, dir) = make_test_runtime_state("router-malformed");
        let shared = Arc::new(state);
        let input = concat!(
            "{not valid json}\n",
            "{\"type\":\"update_config\",\"patch\":{\"beam_width\":\"bad\"}}\n",
            "{\"type\":\"commit_stats\",\"event\":{\"chars\":\"bad\"}}\n",
            "{\"type\":\"status\"}\n",
        );
        let reader = Cursor::new(input.as_bytes());
        let writer = Arc::new(Mutex::new(Vec::<u8>::new()));

        handle_client(reader, writer.clone(), shared.clone(), true);

        let raw_out = String::from_utf8(writer.lock().unwrap().clone()).unwrap();
        let lines: Vec<serde_json::Value> = raw_out
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 3, "应返回 2 条错误响应 + 1 条 status，忽略 1 条单向事件：{lines:?}");
        assert_eq!(lines[0]["ok"], false);
        assert_eq!(lines[0]["code"], "INVALID_ARGUMENT");
        assert_eq!(lines[1]["ok"], false);
        assert_eq!(lines[1]["code"], "INVALID_ARGUMENT");
        assert_eq!(lines[2]["type"], "status");

        shared.learning_store.shutdown_flush();
        shared.trace_recorder.shutdown_flush();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
