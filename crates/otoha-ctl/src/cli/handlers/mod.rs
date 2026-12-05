//! `otohactl` 各子命令执行分发门面（按业务域拆分子模块，并支持普通 CLI 与 `serve-stdio` 双执行上下文）。
//!
//! 许可证：GPL-3.0-or-later

mod config;
mod learning;
mod model;
mod pack;
mod service;
mod trace;
mod update;

use super::{Cli, Commands, OutputMode, emit_progress, emit_result};
use crate::{
    error::{CtlError, CtlResult},
    ipc,
    service as svc,
    updater::{UpdaterService, types::UpdateProgressEvent},
    workflow,
};
use serde_json::Value;
use std::io::{self, Read};

/// 流式进度回调句柄（供 `serve-stdio` 将下载与校验进度实时推送到 stdout）。
pub type ProgressSink = Box<dyn Fn(&UpdateProgressEvent) + Send + Sync>;

/// 单次命令执行 I/O 抽象：默认绑定标准输入输出，在 `serve-stdio` 长驻模式下劫持输入与结果输出。
#[derive(Default)]
pub struct ExecIo {
    stdin_override: Option<String>,
    capture_mode: bool,
    pub captured_result: Option<Value>,
    progress_sink: Option<ProgressSink>,
}

impl ExecIo {
    /// 普通 CLI 模式（读写进程标准流）。
    pub fn stdio() -> Self {
        Self::default()
    }

    /// `serve-stdio` 管道模式（从请求体注入可选 stdin，并将结果与流式进度回传给调用方）。
    pub fn for_stdio_pipe(
        stdin_override: Option<String>,
        progress_sink: Option<ProgressSink>,
    ) -> Self {
        Self {
            stdin_override,
            capture_mode: true,
            captured_result: None,
            progress_sink,
        }
    }

    pub fn read_stdin_string(&mut self) -> CtlResult<String> {
        if let Some(s) = self.stdin_override.take() {
            return Ok(s);
        }
        if self.capture_mode {
            return Err(CtlError::invalid_argument(
                "serve-stdio 请求缺少必需的 stdin 载荷",
            ));
        }
        let mut buf = String::new();
        io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| CtlError::invalid_argument(format!("读取标准输入失败：{e}")))?;
        Ok(buf)
    }

    pub fn read_stdin_bytes(&mut self, max_bytes: u64) -> CtlResult<Vec<u8>> {
        if let Some(s) = self.stdin_override.take() {
            let bytes = s.into_bytes();
            if bytes.len() as u64 > max_bytes {
                return Err(CtlError::invalid_argument("输入载荷超出大小上限"));
            }
            return Ok(bytes);
        }
        if self.capture_mode {
            return Err(CtlError::invalid_argument(
                "serve-stdio 请求缺少必需的 stdin 载荷",
            ));
        }
        let mut buf = Vec::new();
        io::stdin()
            .take(max_bytes.saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|e| CtlError::invalid_argument(format!("读取标准输入失败：{e}")))?;
        if buf.len() as u64 > max_bytes {
            return Err(CtlError::invalid_argument("输入载荷超出大小上限"));
        }
        Ok(buf)
    }

    pub fn read_stdin_json<T: serde::de::DeserializeOwned>(&mut self) -> CtlResult<T> {
        let raw = self.read_stdin_string()?;
        serde_json::from_str(&raw)
            .map_err(|e| CtlError::invalid_argument(format!("解析标准输入 JSON 失败：{e}")))
    }

    pub fn emit_result(&mut self, mode: OutputMode, data: &Value, human_summary: Option<&str>) {
        if self.capture_mode {
            self.captured_result = Some(data.clone());
        } else {
            emit_result(mode, data, human_summary);
        }
    }

    pub fn emit_progress(&self, mode: OutputMode, ev: &UpdateProgressEvent) {
        if let Some(ref sink) = self.progress_sink {
            sink(ev);
        } else {
            emit_progress(mode, ev);
        }
    }
}

pub(super) fn map_ipc_err(e: anyhow::Error) -> CtlError {
    CtlError::runtime_offline(e.to_string())
}

pub(super) fn build_updater(endpoint: &str) -> CtlResult<UpdaterService> {
    UpdaterService::new(endpoint.to_owned()).map_err(CtlError::from_anyhow)
}

pub(super) fn parse_cli_scalar_value(raw: &str) -> Value {
    let t = raw.trim();
    if t == "true" {
        return Value::Bool(true);
    }
    if t == "false" {
        return Value::Bool(false);
    }
    if t == "null" {
        return Value::Null;
    }
    if let Ok(n) = t.parse::<i64>() {
        return Value::Number(n.into());
    }
    if let Ok(f) = t.parse::<f64>()
        && f.is_finite()
        && t.contains('.')
        && let Some(num) = serde_json::Number::from_f64(f)
    {
        return Value::Number(num);
    }
    if ((t.starts_with('{') && t.ends_with('}')) || (t.starts_with('[') && t.ends_with(']')))
        && let Ok(v) = serde_json::from_str::<Value>(t)
    {
        return v;
    }
    Value::String(raw.to_owned())
}

pub(super) fn sync_timer_best_effort(enabled: bool) {
    let _ = svc::sync_update_timer(enabled);
}

pub(super) fn ensure_ipc_ok(res: &Value, default_msg: &str) -> CtlResult<()> {
    if res.get("ok").and_then(Value::as_bool) == Some(false) {
        let msg = res["error"].as_str().unwrap_or(default_msg);
        return Err(CtlError::internal(msg));
    }
    Ok(())
}

pub(in crate::cli) async fn dispatch(cli: Cli) -> CtlResult<()> {
    let mut io = ExecIo::stdio();
    dispatch_with_io(cli, &mut io).await
}

pub(in crate::cli) async fn dispatch_with_io(cli: Cli, io: &mut ExecIo) -> CtlResult<()> {
    let mode = if io.capture_mode {
        if cli.json_stream {
            OutputMode::JsonStream
        } else {
            OutputMode::Json
        }
    } else {
        cli.output_mode()
    };
    let ep = cli.resolved_endpoint();

    match cli.command {
        Commands::Snapshot { tray } => {
            let updater = build_updater(&ep)?;
            let snap = workflow::collect_snapshot(&ep, &updater, tray);
            io.emit_result(mode, &snap, None);
            Ok(())
        }
        Commands::Status => {
            let st = ipc::get_status(&ep).map_err(map_ipc_err)?;
            let privacy_tag = if st["privacy_mode"].as_bool().unwrap_or(false) {
                " | 隐私无痕(ZDR): 开启"
            } else {
                ""
            };
            let backend_tag = st["inference_backend"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|b| format!(" | 后端: {b}"))
                .unwrap_or_default();
            let summary = format!(
                "otoha-runtime 在线 | 模型: {}{} | 方案: {} | 引擎: {}{}",
                st["model_id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("未安装"),
                backend_tag,
                st["input_scheme"].as_str().unwrap_or("full_pinyin"),
                if st["enabled"].as_bool().unwrap_or(false) {
                    "已启用"
                } else {
                    "已暂停"
                },
                privacy_tag,
            );
            io.emit_result(mode, &st, Some(&summary));
            Ok(())
        }
        Commands::Doctor => {
            let updater = build_updater(&ep)?;
            let report = workflow::run_doctor(&ep, &updater);
            let human = if mode == OutputMode::Human {
                let mut lines = Vec::new();
                lines.push(format!(
                    "Otoha 环境体检（{}）",
                    if report["ok"].as_bool().unwrap_or(false) {
                        "正常"
                    } else {
                        "存在异常"
                    }
                ));
                if let Some(arr) = report["checks"].as_array() {
                    for c in arr {
                        let st = c["status"].as_str().unwrap_or("info");
                        let title = c["title"]
                            .as_str()
                            .or_else(|| c["label"].as_str())
                            .unwrap_or("");
                        let detail = c["detail"].as_str().unwrap_or("");
                        lines.push(format!("  [{st}] {title}: {detail}"));
                    }
                }
                Some(lines.join("\n"))
            } else {
                None
            };
            io.emit_result(mode, &report, human.as_deref());
            Ok(())
        }
        Commands::Service { action } => service::handle_service(mode, &ep, action, io),
        Commands::Model { action } => model::handle_model(mode, &ep, action, io).await,
        Commands::Lexicon { action } => pack::handle_lexicon(mode, &ep, action, io).await,
        Commands::Rule { action } => pack::handle_rule(mode, &ep, action, io).await,
        Commands::Config { action } => config::handle_config(mode, &ep, action, io),
        Commands::Scheme { action } => config::handle_scheme(mode, &ep, action, io),
        Commands::Phrases { action } => config::handle_phrases(mode, &ep, action, io),
        Commands::Stats { action } => config::handle_stats(mode, &ep, action, io),
        Commands::Privacy { action } => learning::handle_privacy(mode, &ep, action, io),
        Commands::Learning { action } => learning::handle_learning(mode, &ep, action, io),
        Commands::Trace { action } => trace::handle_trace(mode, &ep, action, io),
        Commands::Update { action } => update::handle_update(mode, &ep, action, io).await,
        Commands::ServeStdio => Err(CtlError::invalid_argument(
            "serve-stdio 必须作为顶层子命令运行",
        )),
    }
}
