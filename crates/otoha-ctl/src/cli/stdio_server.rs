//! `otohactl serve-stdio` 长驻 NDJSON 管道服务器（供 Otoha Studio 复用单进程与本地控制面）。
//!
//! 协议：
//! - 每行读取一个 JSON 请求：`{ "id": u64, "argv": [...], "stdin_json": ..., "stdin_text": ..., "stream": bool }`
//! - 流式进度行（仅 `stream == true` 时）：`{ "id": u64, "event": "progress", "data": {...} }`
//! - 最终结果行：`{ "id": u64, "ok": true, "data": {...} }` 或 `{ "id": u64, "ok": false, "code": "...", "error": "..." }`
//! - 当父进程关闭 `stdin`（EOF）时优雅退出（退出码 0）。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    Cli, Commands,
    handlers::{ExecIo, ProgressSink, dispatch_with_io},
};
use crate::error::{CtlError, CtlResult};
use clap::Parser;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader},
    sync::{Arc, Mutex},
};

/// 单行请求体最大字节上限（4 MiB，防止畸形输入引发无界内存增长）。
const MAX_STDIO_LINE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Deserialize)]
struct StdioRequest {
    id: u64,
    argv: Vec<String>,
    #[serde(default)]
    stdin_json: Option<Value>,
    #[serde(default)]
    stdin_text: Option<String>,
    #[serde(default)]
    stream: bool,
}

fn write_stdout_line(stdout_lock: &Arc<Mutex<std::io::Stdout>>, line: &Value) {
    use std::io::Write;
    if let Ok(mut out) = stdout_lock.lock() {
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}

/// 读取单行有界字节（遇到 `\n` 停止；超过上限返回错误并继续丢弃该行残余字节）。
fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> io::Result<Option<Result<String, String>>> {
    let mut buf = Vec::new();
    let mut overflow = false;
    loop {
        let avail = reader.fill_buf()?;
        if avail.is_empty() {
            if buf.is_empty() && !overflow {
                return Ok(None);
            }
            break;
        }
        let newline_pos = avail.iter().position(|&b| b == b'\n');
        let consume_len = match newline_pos {
            Some(pos) => pos + 1,
            None => avail.len(),
        };
        if !overflow {
            if buf.len() + consume_len > max_bytes {
                overflow = true;
                buf.clear();
            } else {
                buf.extend_from_slice(&avail[..consume_len]);
            }
        }
        reader.consume(consume_len);
        if newline_pos.is_some() {
            break;
        }
    }
    if overflow {
        return Ok(Some(Err(format!(
            "单行请求超过最大上限（{} KiB）",
            max_bytes / 1024
        ))));
    }
    match String::from_utf8(buf) {
        Ok(s) => Ok(Some(Ok(s))),
        Err(_) => Ok(Some(Err("请求行包含非法 UTF-8 字节".to_owned()))),
    }
}

async fn handle_single_request(
    req: StdioRequest,
    default_endpoint: Option<&str>,
    stdout_lock: &Arc<Mutex<std::io::Stdout>>,
) {
    let req_id = req.id;
    let stdin_override = match (req.stdin_text, req.stdin_json) {
        (Some(t), _) => Some(t),
        (None, Some(v)) => Some(v.to_string()),
        (None, None) => None,
    };

    let mut full_argv = Vec::with_capacity(req.argv.len() + 4);
    full_argv.push("otohactl".to_owned());
    full_argv.push(if req.stream {
        "--json-stream".to_owned()
    } else {
        "--json".to_owned()
    });
    let has_ep_flag = req
        .argv
        .iter()
        .any(|a| a == "--endpoint" || a.starts_with("--endpoint="));
    if !has_ep_flag && let Some(ep) = default_endpoint {
        full_argv.push("--endpoint".to_owned());
        full_argv.push(ep.to_owned());
    }
    full_argv.extend(req.argv);

    let parsed = match Cli::try_parse_from(&full_argv) {
        Ok(c) => c,
        Err(e) => {
            let err = CtlError::invalid_argument(format!("解析子命令失败：{e}"));
            write_stdout_line(
                stdout_lock,
                &json!({
                    "id": req_id,
                    "ok": false,
                    "code": err.code.as_str(),
                    "error": err.message,
                }),
            );
            return;
        }
    };

    if matches!(parsed.command, Commands::ServeStdio) {
        let err = CtlError::invalid_argument("禁止在 serve-stdio 内部嵌套调用 serve-stdio");
        write_stdout_line(
            stdout_lock,
            &json!({
                "id": req_id,
                "ok": false,
                "code": err.code.as_str(),
                "error": err.message,
            }),
        );
        return;
    }

    if matches!(
        parsed.command,
        Commands::Trace {
            action: super::TraceCmd::Enable { .. }
        }
    ) {
        let err = CtlError::invalid_argument(
            "trace enable 需要交互终端倒计时确认，请在 Studio 中经 config patch 启用",
        );
        write_stdout_line(
            stdout_lock,
            &json!({
                "id": req_id,
                "ok": false,
                "code": err.code.as_str(),
                "error": err.message,
            }),
        );
        return;
    }

    let progress_sink: Option<ProgressSink> = if req.stream {
        let out_ref = Arc::clone(stdout_lock);
        Some(Box::new(move |ev| {
            write_stdout_line(
                &out_ref,
                &json!({
                    "id": req_id,
                    "event": "progress",
                    "data": ev,
                }),
            );
        }))
    } else {
        None
    };

    let mut io = ExecIo::for_stdio_pipe(stdin_override, progress_sink);
    match dispatch_with_io(parsed, &mut io).await {
        Ok(()) => {
            let data = io.captured_result.unwrap_or_else(|| json!({ "ok": true }));
            write_stdout_line(
                stdout_lock,
                &json!({
                    "id": req_id,
                    "ok": true,
                    "data": data,
                }),
            );
        }
        Err(err) => {
            write_stdout_line(
                stdout_lock,
                &json!({
                    "id": req_id,
                    "ok": false,
                    "code": err.code.as_str(),
                    "error": err.message,
                }),
            );
        }
    }
}

/// 运行长驻 `serve-stdio` 循环直至 `stdin` 关闭。
pub(super) async fn run_serve_stdio(default_endpoint: Option<String>) -> CtlResult<()> {
    let stdout_lock = Arc::new(Mutex::new(std::io::stdout()));
    let (tx, mut rx) = tokio::sync::mpsc::channel::<io::Result<Result<String, String>>>(8);

    std::thread::Builder::new()
        .name("otohactl-stdio-reader".into())
        .spawn(move || {
            let stdin = io::stdin();
            let mut reader = BufReader::new(stdin.lock());
            loop {
                match read_bounded_line(&mut reader, MAX_STDIO_LINE_BYTES) {
                    Ok(None) => break,
                    Ok(Some(item)) => {
                        if tx.blocking_send(Ok(item)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.blocking_send(Err(e));
                        break;
                    }
                }
            }
        })
        .map_err(|e| CtlError::internal(format!("启动 serve-stdio 读线程失败：{e}")))?;

    while let Some(item) = rx.recv().await {
        match item {
            Ok(Err(msg)) => {
                write_stdout_line(
                    &stdout_lock,
                    &json!({
                        "id": 0,
                        "ok": false,
                        "code": "INVALID_ARGUMENT",
                        "error": msg,
                    }),
                );
            }
            Ok(Ok(line)) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match serde_json::from_str::<StdioRequest>(trimmed) {
                    Ok(req) => {
                        handle_single_request(req, default_endpoint.as_deref(), &stdout_lock).await;
                    }
                    Err(e) => {
                        let fallback_id = serde_json::from_str::<Value>(trimmed)
                            .ok()
                            .and_then(|v| v.get("id").and_then(Value::as_u64))
                            .unwrap_or(0);
                        write_stdout_line(
                            &stdout_lock,
                            &json!({
                                "id": fallback_id,
                                "ok": false,
                                "code": "INVALID_ARGUMENT",
                                "error": format!("解析 serve-stdio 请求失败：{e}"),
                            }),
                        );
                    }
                }
            }
            Err(e) => {
                return Err(CtlError::internal(format!(
                    "读取 serve-stdio 标准输入失败：{e}"
                )));
            }
        }
    }
    Ok(())
}
