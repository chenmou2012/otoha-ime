//! `otohactl` 薄型命令派发层：将子命令直接映射为 `otoha-runtime` Unix Socket RPC 或本地 Linux `systemd --user` 操作。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    AppModeCmd, Cli, Commands, ConfigCmd, KeymapCmd, LearningCmd, LexiconCmd, ModelCmd,
    ModelPatchCmd, OutputMode, PhrasesCmd, PrivacyCmd, RuleCmd, SchemeCmd, ServiceCmd, StatsCmd,
    TelemetryCmd, TraceCmd, UpdateCmd, emit_progress, emit_result,
};
use crate::{
    error::{CtlError, CtlResult},
    ipc::{call_rpc, call_rpc_stream},
    service::{self, BootstrapOutcome},
};
use otoha_protocol::types::{ConsentSubmission, TRACE_CONSENT_MANIFEST_VERSION};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read},
    time::Duration,
};

const RPC_SHORT: Duration = Duration::from_secs(5);
const RPC_MEDIUM: Duration = Duration::from_secs(30);
const RPC_STREAM: Duration = Duration::from_secs(20 * 60);

fn read_stdin_string() -> CtlResult<String> {
    let mut buf = String::new();
    io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| CtlError::invalid_argument(format!("读取标准输入失败：{e}")))?;
    Ok(buf)
}

fn read_stdin_json() -> CtlResult<Value> {
    let raw = read_stdin_string()?;
    serde_json::from_str(&raw)
        .map_err(|e| CtlError::invalid_argument(format!("解析标准输入 JSON 失败：{e}")))
}

fn resolve_target_model_id(ep: &str, explicit: Option<String>) -> CtlResult<String> {
    if let Some(id) = explicit
        && !id.trim().is_empty()
    {
        return Ok(id.trim().to_owned());
    }
    let st = call_rpc(ep, &json!({"type": "status"}), RPC_SHORT)?;
    let mid = st
        .get("model_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    if mid.is_empty() {
        return Err(CtlError::invalid_argument(
            "当前无活跃模型，请通过 --model <MODEL_ID> 显式指定目标 OMP 模型",
        ));
    }
    Ok(mid)
}

pub fn dispatch(cli: Cli) -> CtlResult<()> {
    let mode = cli.output_mode();
    let ep = cli.resolved_endpoint();
    match cli.command {
        Commands::Snapshot { tray } => {
            let val = call_rpc(
                &ep,
                &json!({"type": "get_studio_snapshot", "tray": tray}),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        Commands::Status => {
            let val = call_rpc(&ep, &json!({"type": "status"}), RPC_SHORT)?;
            let summary = if !mode.is_machine() {
                let ver = val["runtime_version"].as_str().unwrap_or("?");
                let ready = val["model_ready"].as_bool().unwrap_or(false);
                let mid = val["model_id"].as_str().unwrap_or("(待机)");
                let patch = val["active_sae_patch_id"]
                    .as_str()
                    .map(|p| format!(" · SAE补丁 {p}"))
                    .unwrap_or_default();
                Some(format!(
                    "otoha-runtime v{ver} · {} · 模型 {mid}{patch}",
                    if ready { "在线" } else { "待机" }
                ))
            } else {
                None
            };
            emit_result(mode, &val, summary.as_deref());
            Ok(())
        }
        Commands::Doctor => {
            let svc = service::query_service_status(&ep);
            let diag = call_rpc(&ep, &json!({"type": "diagnostics"}), RPC_SHORT).ok();
            #[cfg(target_os = "linux")]
            let frontend_checks = service::linux::collect_linux_fcitx5_doctor_checks();
            #[cfg(not(target_os = "linux"))]
            let frontend_checks: Vec<Value> = Vec::new();
            let val = json!({
                "ok": true,
                "service": svc,
                "diagnostics": diag,
                "frontend_checks": frontend_checks,
            });
            emit_result(mode, &val, None);
            Ok(())
        }
        Commands::Service { action } => handle_service(&ep, mode, action),
        Commands::Model { action } => handle_model(&ep, mode, action),
        Commands::Lexicon { action } => handle_lexicon(&ep, mode, action),
        Commands::Rule { action } => handle_rule(&ep, mode, action),
        Commands::Config { action } => handle_config(&ep, mode, action),
        Commands::Scheme { action } => handle_scheme(&ep, mode, action),
        Commands::Phrases { action } => handle_phrases(&ep, mode, action),
        Commands::Stats { action } => handle_stats(&ep, mode, action),
        Commands::Privacy { action } => handle_privacy(&ep, mode, action),
        Commands::Learning { action } => handle_learning(&ep, mode, action),
        Commands::Trace { action } => handle_trace(&ep, mode, action),
        Commands::Update { action } => handle_update(&ep, mode, action),
    }
}

fn handle_service(ep: &str, mode: OutputMode, action: ServiceCmd) -> CtlResult<()> {
    match action {
        ServiceCmd::Ensure { quiet } => {
            let outcome = service::ensure_runtime(ep, quiet);
            let ok = !matches!(outcome, BootstrapOutcome::FailedNotified { .. });
            let val = json!({
                "ok": ok,
                "result": outcome,
                "service": service::query_service_status(ep),
            });
            if !ok {
                return Err(CtlError::runtime_offline(
                    val["result"]["last_error"]
                        .as_str()
                        .unwrap_or("无法拉起 otoha-runtime"),
                ));
            }
            emit_result(mode, &val, None);
            Ok(())
        }
        ServiceCmd::Start => {
            if crate::ipc::get_status(ep).is_err() {
                service::spawn_platform_worker(ep).map_err(CtlError::from_anyhow)?;
            }
            let st = service::query_service_status(ep);
            emit_result(
                mode,
                &json!({"ok": true, "message": "otoha-runtime 已就绪", "service": st}),
                Some("otoha-runtime 已就绪"),
            );
            Ok(())
        }
        ServiceCmd::Stop => {
            let msg = service::stop_runtime(ep).map_err(CtlError::from_anyhow)?;
            let st = service::query_service_status(ep);
            emit_result(
                mode,
                &json!({"ok": true, "message": msg, "service": st}),
                Some(&msg),
            );
            Ok(())
        }
        ServiceCmd::Restart => {
            let msg = service::restart_runtime(ep).map_err(CtlError::from_anyhow)?;
            let st = service::query_service_status(ep);
            emit_result(
                mode,
                &json!({"ok": true, "message": msg, "service": st}),
                Some(&msg),
            );
            Ok(())
        }
        ServiceCmd::Status => {
            let st = service::query_service_status(ep);
            let val = json!({"ok": true, "service": st});
            emit_result(mode, &val, None);
            Ok(())
        }
        ServiceCmd::Install => {
            let msg = service::install_services().map_err(CtlError::from_anyhow)?;
            let st = service::query_service_status(ep);
            emit_result(
                mode,
                &json!({"ok": true, "message": msg, "service": st}),
                Some(&msg),
            );
            Ok(())
        }
        ServiceCmd::Uninstall => {
            let msg = service::uninstall_services().map_err(CtlError::from_anyhow)?;
            let st = service::query_service_status(ep);
            emit_result(
                mode,
                &json!({"ok": true, "message": msg, "service": st}),
                Some(&msg),
            );
            Ok(())
        }
        ServiceCmd::ReloadFrontend { restart } => {
            let msg = service::reload_frontend(restart).map_err(CtlError::from_anyhow)?;
            emit_result(
                mode,
                &json!({"ok": true, "message": msg}),
                Some(&msg),
            );
            Ok(())
        }
    }
}

fn handle_model(ep: &str, mode: OutputMode, action: ModelCmd) -> CtlResult<()> {
    match action {
        ModelCmd::List => {
            let val = call_rpc(ep, &json!({"type": "list_models"}), RPC_SHORT)?;
            emit_result(mode, &val, None);
            Ok(())
        }
        ModelCmd::Remote => {
            let snap = call_rpc(ep, &json!({"type": "updater_status"}), RPC_SHORT)?;
            let models = snap["snapshot"]["catalog"]["models"].clone();
            emit_result(mode, &json!({"ok": true, "models": models}), None);
            Ok(())
        }
        ModelCmd::Import { path, switch } => {
            let mut val = call_rpc(
                ep,
                &json!({"type": "import_model", "source_path": path}),
                RPC_MEDIUM,
            )?;
            if switch
                && val["auto_activated"].as_bool() != Some(true)
                && let Some(mid) = val["model_id"].as_str().map(str::to_owned)
            {
                let sw = call_rpc(
                    ep,
                    &json!({"type": "switch_model", "model_id": mid}),
                    RPC_MEDIUM,
                )?;
                val["switched"] = json!(true);
                val["switch_result"] = sw;
            }
            emit_result(mode, &val, None);
            Ok(())
        }
        ModelCmd::Install {
            model_id,
            no_switch,
        } => {
            let stream = mode != OutputMode::Json;
            let val = call_rpc_stream(
                ep,
                &json!({
                    "type": "updater_download_model",
                    "model_id": model_id,
                    "auto_switch": !no_switch,
                    "stream": stream,
                }),
                RPC_STREAM,
                |ev| emit_progress(mode, &ev),
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        ModelCmd::Switch { model_id } => {
            let val = call_rpc(
                ep,
                &json!({"type": "switch_model", "model_id": model_id}),
                RPC_MEDIUM,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        ModelCmd::Rollback => {
            let val = call_rpc(ep, &json!({"type": "updater_rollback_model"}), RPC_MEDIUM)?;
            emit_result(mode, &val, None);
            Ok(())
        }
        ModelCmd::Unpin => {
            let val = call_rpc(ep, &json!({"type": "updater_unpin_model"}), RPC_SHORT)?;
            emit_result(mode, &val, None);
            Ok(())
        }
        ModelCmd::Patch { action } => handle_model_patch(ep, mode, action),
    }
}

fn handle_model_patch(ep: &str, mode: OutputMode, action: ModelPatchCmd) -> CtlResult<()> {
    match action {
        ModelPatchCmd::List { model } => {
            let val = call_rpc(
                ep,
                &json!({"type": "list_sae_patches", "model_id": model}),
                RPC_SHORT,
            )?;
            let summary = if !mode.is_machine() {
                let items = val["patches"].as_array();
                if let Some(arr) = items
                    && !arr.is_empty()
                {
                    let lines: Vec<String> = arr
                        .iter()
                        .map(|p| {
                            let mark = if p["active"].as_bool().unwrap_or(false) {
                                "*"
                            } else {
                                " "
                            };
                            format!(
                                "[{mark}] {} / {} ({}, {} features, {} B)",
                                p["model_id"].as_str().unwrap_or("?"),
                                p["patch_id"].as_str().unwrap_or("?"),
                                p["source"].as_str().unwrap_or("?"),
                                p["total_features"].as_u64().unwrap_or(0),
                                p["size_bytes"].as_u64().unwrap_or(0),
                            )
                        })
                        .collect();
                    Some(lines.join("\n"))
                } else {
                    Some("当前未安装任何 SAE 特征补丁".to_owned())
                }
            } else {
                None
            };
            emit_result(mode, &val, summary.as_deref());
            Ok(())
        }
        ModelPatchCmd::Import {
            path,
            model,
            no_activate,
        } => {
            let model_id = model.unwrap_or_default();
            let val = call_rpc(
                ep,
                &json!({
                    "type": "import_sae_patch",
                    "model_id": model_id,
                    "source_path": path,
                    "auto_activate": !no_activate,
                }),
                RPC_MEDIUM,
            )?;
            let summary = if !mode.is_machine() {
                let p = &val["patch"];
                Some(format!(
                    "已导入 SAE 补丁 {} 到模型 {}（active={}）",
                    p["patch_id"].as_str().unwrap_or("?"),
                    p["model_id"].as_str().unwrap_or("?"),
                    p["active"].as_bool().unwrap_or(false)
                ))
            } else {
                None
            };
            emit_result(mode, &val, summary.as_deref());
            Ok(())
        }
        ModelPatchCmd::Use { patch_id, model } => {
            let model_id = resolve_target_model_id(ep, model)?;
            let val = call_rpc(
                ep,
                &json!({
                    "type": "activate_sae_patch",
                    "model_id": model_id,
                    "patch_id": patch_id,
                }),
                RPC_SHORT,
            )?;
            emit_result(
                mode,
                &val,
                Some(&format!("已为模型 {model_id} 激活 SAE 补丁 {patch_id}")),
            );
            Ok(())
        }
        ModelPatchCmd::Disable { model } => {
            let model_id = resolve_target_model_id(ep, model)?;
            let val = call_rpc(
                ep,
                &json!({
                    "type": "activate_sae_patch",
                    "model_id": model_id,
                    "patch_id": Value::Null,
                }),
                RPC_SHORT,
            )?;
            emit_result(
                mode,
                &val,
                Some(&format!("已停用模型 {model_id} 的 SAE 特征补丁")),
            );
            Ok(())
        }
        ModelPatchCmd::Remove { patch_id, model } => {
            let model_id = resolve_target_model_id(ep, model)?;
            let val = call_rpc(
                ep,
                &json!({
                    "type": "remove_sae_patch",
                    "model_id": model_id,
                    "patch_id": patch_id,
                }),
                RPC_SHORT,
            )?;
            emit_result(
                mode,
                &val,
                Some(&format!("已删除模型 {model_id} 的外部 SAE 补丁 {patch_id}")),
            );
            Ok(())
        }
    }
}

fn handle_lexicon(ep: &str, mode: OutputMode, action: LexiconCmd) -> CtlResult<()> {
    match action {
        LexiconCmd::List => {
            let val = call_rpc(ep, &json!({"type": "list_lexicon_packs"}), RPC_SHORT)?;
            emit_result(mode, &val, None);
            Ok(())
        }
        LexiconCmd::Remote => {
            let snap = call_rpc(ep, &json!({"type": "updater_status"}), RPC_SHORT)?;
            emit_result(
                mode,
                &json!({"ok": true, "lexicons": snap["snapshot"]["catalog"]["lexicons"]}),
                None,
            );
            Ok(())
        }
        LexiconCmd::Import { path, no_enable } => {
            let val = call_rpc(
                ep,
                &json!({
                    "type": "import_lexicon_pack",
                    "source_path": path,
                    "auto_enable": !no_enable,
                }),
                RPC_MEDIUM,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        LexiconCmd::Install {
            lexicon_id,
            no_enable,
        } => {
            let stream = mode != OutputMode::Json;
            let val = call_rpc_stream(
                ep,
                &json!({
                    "type": "updater_download_lexicon",
                    "lexicon_id": lexicon_id,
                    "auto_enable": !no_enable,
                    "stream": stream,
                }),
                RPC_STREAM,
                |ev| emit_progress(mode, &ev),
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        LexiconCmd::Remove { lexicon_id } => {
            let val = call_rpc(
                ep,
                &json!({"type": "remove_lexicon_pack", "lexicon_id": lexicon_id}),
                RPC_MEDIUM,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
    }
}

fn handle_rule(ep: &str, mode: OutputMode, action: RuleCmd) -> CtlResult<()> {
    match action {
        RuleCmd::List => {
            let val = call_rpc(ep, &json!({"type": "list_rule_packs"}), RPC_SHORT)?;
            emit_result(mode, &val, None);
            Ok(())
        }
        RuleCmd::Remote => {
            let snap = call_rpc(ep, &json!({"type": "updater_status"}), RPC_SHORT)?;
            emit_result(
                mode,
                &json!({"ok": true, "rules": snap["snapshot"]["catalog"]["rules"]}),
                None,
            );
            Ok(())
        }
        RuleCmd::Import { path, no_enable } => {
            let val = call_rpc(
                ep,
                &json!({
                    "type": "import_rule_pack",
                    "source_path": path,
                    "auto_enable": !no_enable,
                }),
                RPC_MEDIUM,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        RuleCmd::Install { rule_id, no_enable } => {
            let stream = mode != OutputMode::Json;
            let val = call_rpc_stream(
                ep,
                &json!({
                    "type": "updater_download_rule",
                    "rule_id": rule_id,
                    "auto_enable": !no_enable,
                    "stream": stream,
                }),
                RPC_STREAM,
                |ev| emit_progress(mode, &ev),
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        RuleCmd::Remove { rule_id } => {
            let val = call_rpc(
                ep,
                &json!({"type": "remove_rule_pack", "rule_id": rule_id}),
                RPC_MEDIUM,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
    }
}

fn handle_config(ep: &str, mode: OutputMode, action: ConfigCmd) -> CtlResult<()> {
    match action {
        ConfigCmd::Get { key } => {
            let val = call_rpc(ep, &json!({"type": "get_config"}), RPC_SHORT)?;
            if let Some(k) = key {
                let field = val["config"].get(&k).cloned().unwrap_or(Value::Null);
                emit_result(mode, &json!({"ok": true, "key": k, "value": field}), None);
            } else {
                emit_result(mode, &val, None);
            }
            Ok(())
        }
        ConfigCmd::Set { key, value } => {
            let parsed_val: Value =
                serde_json::from_str(&value).unwrap_or(Value::String(value));
            let mut map = serde_json::Map::new();
            map.insert(key, parsed_val);
            let val = call_rpc(
                ep,
                &json!({"type": "update_config", "patch": Value::Object(map)}),
                RPC_MEDIUM,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        ConfigCmd::Patch { stdin } => {
            if !stdin {
                return Err(CtlError::invalid_argument(
                    "请使用 --stdin 从标准输入传入 JSON 配置补丁",
                ));
            }
            let patch = read_stdin_json()?;
            let val = call_rpc(
                ep,
                &json!({"type": "update_config", "patch": patch}),
                RPC_MEDIUM,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
    }
}

fn handle_scheme(ep: &str, mode: OutputMode, action: SchemeCmd) -> CtlResult<()> {
    match action {
        SchemeCmd::List => {
            let val = call_rpc(ep, &json!({"type": "list_schemes"}), RPC_SHORT)?;
            emit_result(mode, &val, None);
            Ok(())
        }
        SchemeCmd::Use { scheme_id } => {
            let val = call_rpc(
                ep,
                &json!({"type": "update_config", "patch": {"input_scheme": scheme_id}}),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        SchemeCmd::Keymap { action } => match action {
            KeymapCmd::Get => {
                let val = call_rpc(ep, &json!({"type": "get_custom_keymap"}), RPC_SHORT)?;
                emit_result(mode, &val, None);
                Ok(())
            }
            KeymapCmd::Set { stdin } => {
                if !stdin {
                    return Err(CtlError::invalid_argument("请使用 --stdin 传入键位 JSON"));
                }
                let keymap = read_stdin_json()?;
                let val = call_rpc(
                    ep,
                    &json!({"type": "save_custom_keymap", "keymap": keymap}),
                    RPC_SHORT,
                )?;
                emit_result(mode, &val, None);
                Ok(())
            }
        },
    }
}

fn handle_phrases(ep: &str, mode: OutputMode, action: PhrasesCmd) -> CtlResult<()> {
    match action {
        PhrasesCmd::List => {
            let val = call_rpc(ep, &json!({"type": "get_user_phrases"}), RPC_SHORT)?;
            emit_result(mode, &val, None);
            Ok(())
        }
        PhrasesCmd::Save { stdin } => {
            if !stdin {
                return Err(CtlError::invalid_argument("请使用 --stdin 传入短语 JSON 数组"));
            }
            let phrases = read_stdin_json()?;
            let val = call_rpc(
                ep,
                &json!({"type": "save_user_phrases", "phrases": phrases}),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        PhrasesCmd::Import { stdin, merge } => {
            if !stdin {
                return Err(CtlError::invalid_argument("请使用 --stdin 传入短语文本"));
            }
            let raw_text = read_stdin_string()?;
            let val = call_rpc(
                ep,
                &json!({"type": "import_user_phrases", "raw_text": raw_text, "merge": merge}),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
    }
}

fn handle_stats(ep: &str, mode: OutputMode, action: StatsCmd) -> CtlResult<()> {
    match action {
        StatsCmd::Show { range } => {
            let val = call_rpc(ep, &json!({"type": "get_stats", "range": range}), RPC_SHORT)?;
            emit_result(mode, &val, None);
            Ok(())
        }
        StatsCmd::Export { range, format } => {
            let val = call_rpc(
                ep,
                &json!({"type": "export_stats", "range": range, "format": format}),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        StatsCmd::Reset => {
            let val = call_rpc(ep, &json!({"type": "reset_stats"}), RPC_SHORT)?;
            emit_result(mode, &val, Some("已清空本地脱敏打字统计"));
            Ok(())
        }
    }
}

fn handle_privacy(ep: &str, mode: OutputMode, action: PrivacyCmd) -> CtlResult<()> {
    match action {
        PrivacyCmd::Status => {
            let val = call_rpc(ep, &json!({"type": "get_learning_status"}), RPC_SHORT)?;
            emit_result(mode, &val, None);
            Ok(())
        }
        PrivacyCmd::On => {
            let val = call_rpc(
                ep,
                &json!({"type": "update_config", "patch": {"privacy_mode": true}}),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, Some("已开启全局严格无痕隐私模式（ZDR）"));
            Ok(())
        }
        PrivacyCmd::Off => {
            let val = call_rpc(
                ep,
                &json!({"type": "update_config", "patch": {"privacy_mode": false}}),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, Some("已关闭全局隐私模式"));
            Ok(())
        }
    }
}

fn handle_learning(ep: &str, mode: OutputMode, action: LearningCmd) -> CtlResult<()> {
    match action {
        LearningCmd::Status => {
            let val = call_rpc(ep, &json!({"type": "get_learning_status"}), RPC_SHORT)?;
            emit_result(mode, &val, None);
            Ok(())
        }
        LearningCmd::Enable => {
            let val = call_rpc(
                ep,
                &json!({"type": "update_config", "patch": {"learning_enabled": true}}),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, Some("已启用用户输入习惯学习"));
            Ok(())
        }
        LearningCmd::Disable => {
            let val = call_rpc(
                ep,
                &json!({"type": "update_config", "patch": {"learning_enabled": false}}),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, Some("已停用用户输入习惯学习"));
            Ok(())
        }
        LearningCmd::List {
            query,
            limit,
            offset,
        } => {
            let val = call_rpc(
                ep,
                &json!({
                    "type": "list_learned_entries",
                    "query": query,
                    "limit": limit,
                    "offset": offset,
                }),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        LearningCmd::Forget { pinyin_key, word } => {
            let val = call_rpc(
                ep,
                &json!({
                    "type": "forget_learned_entry",
                    "pinyin_key": pinyin_key,
                    "word": word,
                }),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        LearningCmd::Clear { include_stats, yes } => {
            if !yes && !mode.is_machine() {
                return Err(CtlError::invalid_argument(
                    "清除操作不可逆，请追加 --yes / -y 确认",
                ));
            }
            let val = call_rpc(
                ep,
                &json!({
                    "type": "clear_learning",
                    "include_stats": include_stats,
                }),
                RPC_MEDIUM,
            )?;
            emit_result(mode, &val, Some("已物理清除全部自动学习记录"));
            Ok(())
        }
        LearningCmd::AppModes { action } => match action {
            AppModeCmd::List => {
                let val = call_rpc(ep, &json!({"type": "list_app_modes"}), RPC_SHORT)?;
                emit_result(mode, &val, None);
                Ok(())
            }
            AppModeCmd::Set { app, mode: m } => {
                let app_trimmed = app.trim().to_owned();
                if app_trimmed.is_empty() {
                    return Err(CtlError::invalid_argument("应用标识不能为空"));
                }
                let normalized_mode = m.trim().to_ascii_lowercase();
                if !matches!(normalized_mode.as_str(), "zh" | "en") {
                    return Err(CtlError::invalid_argument(format!(
                        "非法初始模式：{m}（仅支持 zh 或 en）"
                    )));
                }
                let cur = call_rpc(ep, &json!({"type": "get_config"}), RPC_SHORT)?;
                let mut overrides = cur["config"]["app_mode_overrides"]
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                overrides.insert(app_trimmed, Value::String(normalized_mode));
                let val = call_rpc(
                    ep,
                    &json!({
                        "type": "update_config",
                        "patch": { "app_mode_overrides": Value::Object(overrides) }
                    }),
                    RPC_SHORT,
                )?;
                emit_result(mode, &val, None);
                Ok(())
            }
            AppModeCmd::Reset { app } => {
                let val = call_rpc(
                    ep,
                    &json!({"type": "reset_app_mode", "app": app}),
                    RPC_SHORT,
                )?;
                emit_result(mode, &val, None);
                Ok(())
            }
        },
    }
}

fn handle_trace(ep: &str, mode: OutputMode, action: TraceCmd) -> CtlResult<()> {
    match action {
        TraceCmd::Status => {
            let val = call_rpc(ep, &json!({"type": "get_trace_status"}), RPC_SHORT)?;
            emit_result(mode, &val, None);
            Ok(())
        }
        TraceCmd::ValidateKey { file, stdin } => {
            let armored = if stdin {
                read_stdin_string()?
            } else if let Some(path) = file {
                fs::read_to_string(&path)
                    .map_err(|e| CtlError::invalid_argument(format!("读取公钥文件失败：{e}")))?
            } else {
                return Err(CtlError::invalid_argument("请提供 --file <PATH> 或 --stdin"));
            };
            let val = call_rpc(
                ep,
                &json!({"type": "validate_trace_public_key", "armored_key": armored}),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        TraceCmd::Enable { pubkey_file } => {
            let armored = fs::read_to_string(&pubkey_file)
                .map_err(|e| CtlError::invalid_argument(format!("读取公钥文件失败：{e}")))?;
            let _ = call_rpc(
                ep,
                &json!({"type": "validate_trace_public_key", "armored_key": armored}),
                RPC_SHORT,
            )?;
            let now_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let now_rfc3339 = format_rfc3339_utc(now_secs);
            let val = call_rpc(
                ep,
                &json!({
                    "type": "update_config",
                    "patch": {
                        "trace_capture": {
                            "enabled": true,
                            "recipient_public_key": armored,
                            "consent_manifest_version": TRACE_CONSENT_MANIFEST_VERSION,
                            "consented_at": now_rfc3339,
                        }
                    }
                }),
                RPC_MEDIUM,
            )?;
            emit_result(mode, &val, Some("已启用 OpenPGP 加密诊断语料采集"));
            Ok(())
        }
        TraceCmd::Disable { discard_buffer } => {
            let val = call_rpc(
                ep,
                &json!({
                    "type": "update_config",
                    "patch": {
                        "trace_capture": {
                            "enabled": false,
                            "discard_buffer": discard_buffer,
                        }
                    }
                }),
                RPC_MEDIUM,
            )?;
            emit_result(mode, &val, Some("已关闭加密诊断语料采集"));
            Ok(())
        }
        TraceCmd::Flush => {
            let val = call_rpc(ep, &json!({"type": "flush_trace_now"}), RPC_MEDIUM)?;
            emit_result(mode, &val, Some("已立即加密落盘当前诊断缓冲"));
            Ok(())
        }
        TraceCmd::Clear { yes } => {
            if !yes && !mode.is_machine() {
                return Err(CtlError::invalid_argument(
                    "物理删除全部密文文件不可逆，请追加 --yes 确认",
                ));
            }
            let val = call_rpc(ep, &json!({"type": "clear_trace_data"}), RPC_MEDIUM)?;
            emit_result(mode, &val, Some("已物理删除全部加密诊断密文文件"));
            Ok(())
        }
    }
}

fn handle_update(ep: &str, mode: OutputMode, action: UpdateCmd) -> CtlResult<()> {
    match action {
        UpdateCmd::Status => {
            let val = call_rpc(ep, &json!({"type": "updater_status"}), RPC_SHORT)?;
            emit_result(mode, &val, None);
            Ok(())
        }
        UpdateCmd::Consent {
            stdin,
            allow_check,
            allow_telemetry,
            auto_model,
            if_undecided,
        } => {
            if if_undecided {
                let st = call_rpc(ep, &json!({"type": "updater_status"}), RPC_SHORT)?;
                if st["snapshot"]["settings"]["consent_decided"].as_bool() == Some(true) {
                    emit_result(mode, &st, Some("用户已完成联网授权决策，跳过覆盖"));
                    return Ok(());
                }
            }
            let consent: ConsentSubmission = if stdin {
                serde_json::from_value(read_stdin_json()?)
                    .map_err(|e| CtlError::invalid_argument(format!("解析授权 JSON 失败：{e}")))?
            } else {
                ConsentSubmission {
                    update_check_enabled: allow_check,
                    telemetry_enabled: allow_telemetry,
                    auto_update_model: auto_model,
                }
            };
            let val = call_rpc(
                ep,
                &json!({"type": "updater_submit_consent", "consent": consent}),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, Some("已保存联网更新授权偏好"));
            Ok(())
        }
        UpdateCmd::Deny { if_undecided } => {
            if if_undecided {
                let st = call_rpc(ep, &json!({"type": "updater_status"}), RPC_SHORT)?;
                if st["snapshot"]["settings"]["consent_decided"].as_bool() == Some(true) {
                    emit_result(mode, &st, Some("用户已完成联网授权决策，跳过覆盖"));
                    return Ok(());
                }
            }
            let val = call_rpc(
                ep,
                &json!({
                    "type": "updater_submit_consent",
                    "consent": {
                        "update_check_enabled": false,
                        "telemetry_enabled": false,
                        "auto_update_model": false,
                    }
                }),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, Some("已切换至完全离线模式"));
            Ok(())
        }
        UpdateCmd::Settings { stdin } => {
            if !stdin {
                return Err(CtlError::invalid_argument(
                    "请使用 --stdin 传入更新设置补丁 JSON",
                ));
            }
            let patch = read_stdin_json()?;
            let val = call_rpc(
                ep,
                &json!({"type": "updater_update_settings", "patch": patch}),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        UpdateCmd::Check => {
            let val = call_rpc_stream(
                ep,
                &json!({
                    "type": "updater_check_now",
                    "force": true,
                    "apply_auto": false,
                    "stream": mode != OutputMode::Json,
                }),
                RPC_MEDIUM,
                |ev| emit_progress(mode, &ev),
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        UpdateCmd::Run { force } => {
            let val = call_rpc_stream(
                ep,
                &json!({
                    "type": "updater_check_now",
                    "force": force,
                    "apply_auto": true,
                    "stream": mode != OutputMode::Json,
                }),
                RPC_STREAM,
                |ev| emit_progress(mode, &ev),
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        UpdateCmd::Progress => {
            let val = call_rpc(ep, &json!({"type": "updater_progress"}), RPC_SHORT)?;
            emit_result(mode, &val, None);
            Ok(())
        }
        UpdateCmd::Announcements => {
            let val = call_rpc(ep, &json!({"type": "updater_status"}), RPC_SHORT)?;
            emit_result(
                mode,
                &json!({
                    "ok": true,
                    "active_announcements": val["snapshot"]["active_announcements"],
                    "all_matching_announcements": val["snapshot"]["all_matching_announcements"],
                }),
                None,
            );
            Ok(())
        }
        UpdateCmd::DismissAnnouncement { id } => {
            let val = call_rpc(
                ep,
                &json!({"type": "updater_dismiss_announcement", "id": id}),
                RPC_SHORT,
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        UpdateCmd::DownloadApp { version } => {
            let val = call_rpc_stream(
                ep,
                &json!({
                    "type": "updater_download_app",
                    "version": version,
                    "stream": mode != OutputMode::Json,
                }),
                RPC_STREAM,
                |ev| emit_progress(mode, &ev),
            )?;
            emit_result(mode, &val, None);
            Ok(())
        }
        UpdateCmd::Apply {
            version,
            relaunch_studio,
        } => {
            let ver = if let Some(v) = version {
                v
            } else {
                let st = call_rpc(ep, &json!({"type": "updater_status"}), RPC_SHORT)?;
                st["snapshot"]["staged_app_update"]["version"]
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        CtlError::invalid_argument(
                            "未指定版本号且当前没有已暂存的程序升级包",
                        )
                    })?
            };
            let val = call_rpc(
                ep,
                &json!({
                    "type": "updater_apply_app",
                    "version": ver,
                    "relaunch_studio": relaunch_studio,
                }),
                RPC_MEDIUM,
            )?;
            emit_result(mode, &val, val["message"].as_str());
            Ok(())
        }
        UpdateCmd::Telemetry { action } => match action {
            TelemetryCmd::Status => {
                let val = call_rpc(ep, &json!({"type": "updater_status"}), RPC_SHORT)?;
                emit_result(
                    mode,
                    &json!({
                        "ok": true,
                        "telemetry_enabled": val["snapshot"]["settings"]["telemetry_enabled"],
                        "client_id": val["snapshot"]["settings"]["client_id"],
                        "last_telemetry_utc_day": val["snapshot"]["settings"]["last_telemetry_utc_day"],
                    }),
                    None,
                );
                Ok(())
            }
            TelemetryCmd::Enable => {
                let val = call_rpc(
                    ep,
                    &json!({"type": "updater_update_settings", "patch": {"telemetry_enabled": true}}),
                    RPC_SHORT,
                )?;
                if val["snapshot"]["settings"]["telemetry_enabled"].as_bool() != Some(true) {
                    return Err(CtlError::consent_required(
                        "开启匿名活跃统计前需先启用在线更新检测（请先运行 otohactl update consent --allow-check --allow-telemetry）",
                    ));
                }
                emit_result(mode, &val, Some("已开启每日一次 6 字段匿名活跃统计"));
                Ok(())
            }
            TelemetryCmd::Disable => {
                let val = call_rpc(
                    ep,
                    &json!({"type": "updater_update_settings", "patch": {"telemetry_enabled": false}}),
                    RPC_SHORT,
                )?;
                emit_result(mode, &val, Some("已关闭匿名活跃统计并清除本机随机 ID"));
                Ok(())
            }
            TelemetryCmd::ResetId => {
                let val = call_rpc(ep, &json!({"type": "updater_reset_telemetry_id"}), RPC_SHORT)?;
                emit_result(mode, &val, Some("已重置本机匿名随机 UUIDv4"));
                Ok(())
            }
            TelemetryCmd::Preview => {
                let val = call_rpc(ep, &json!({"type": "updater_preview_telemetry"}), RPC_SHORT)?;
                emit_result(mode, &val, None);
                Ok(())
            }
        },
    }
}

/// 将 Unix 秒级时间戳格式化为 RFC3339 UTC 字符串（零外部日期库依赖，Howard Hinnant 算法）。
fn format_rfc3339_utc(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::format_rfc3339_utc;

    #[test]
    fn format_rfc3339_utc_handles_epoch_leap_day_and_modern_dates() {
        assert_eq!(format_rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_rfc3339_utc(1_709_164_800), "2024-02-29T00:00:00Z");
        assert_eq!(format_rfc3339_utc(1_709_251_199), "2024-02-29T23:59:59Z");
        assert_eq!(format_rfc3339_utc(1_766_016_000), "2025-12-18T00:00:00Z");
    }
}
