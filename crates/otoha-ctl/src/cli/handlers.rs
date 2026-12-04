//! `otohactl` 各子命令执行分发实现。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    AppModeCmd, Cli, Commands, ConfigCmd, KeymapCmd, LearningCmd, ModelCmd, OutputMode, PhrasesCmd,
    PrivacyCmd, SchemeCmd, ServiceCmd, StatsCmd, TelemetryCmd, TimerCmd, UpdateCmd, emit_progress,
    emit_result,
};
use crate::{
    config_bridge,
    error::{CtlError, CtlResult},
    ipc, learning_bridge, paths, service,
    updater::{
        UpdaterService,
        platform::{
            can_auto_update_app, launch_windows_uninstaller, linux_upgrade_command_hint,
        },
        types::{ConsentSubmission, UpdaterSettingsPatch},
    },
    workflow,
};
use serde_json::{Value, json};
use std::io::{self, Read};

fn read_stdin_string() -> CtlResult<String> {
    let mut buf = String::new();
    io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| CtlError::invalid_argument(format!("读取标准输入失败：{e}")))?;
    Ok(buf)
}

fn read_stdin_json<T: serde::de::DeserializeOwned>() -> CtlResult<T> {
    let raw = read_stdin_string()?;
    serde_json::from_str(&raw)
        .map_err(|e| CtlError::invalid_argument(format!("解析标准输入 JSON 失败：{e}")))
}

fn map_ipc_err(e: anyhow::Error) -> CtlError {
    CtlError::runtime_offline(e.to_string())
}

fn build_updater(endpoint: &str) -> CtlResult<UpdaterService> {
    UpdaterService::new(endpoint.to_owned()).map_err(CtlError::from_anyhow)
}

fn parse_cli_scalar_value(raw: &str) -> Value {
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

fn sync_timer_best_effort(enabled: bool) {
    let _ = service::sync_update_timer(enabled);
}

pub(super) async fn dispatch(cli: Cli) -> CtlResult<()> {
    let mode = cli.output_mode();
    let ep = cli.resolved_endpoint();

    match cli.command {
        Commands::Snapshot { tray } => {
            let updater = build_updater(&ep)?;
            let snap = workflow::collect_snapshot(&ep, &updater, tray);
            emit_result(mode, &snap, None);
            Ok(())
        }
        Commands::Status => {
            let st = ipc::get_status(&ep).map_err(map_ipc_err)?;
            let privacy_tag = if st["privacy_mode"].as_bool().unwrap_or(false) {
                " | 隐私无痕(ZDR): 开启"
            } else {
                ""
            };
            let summary = format!(
                "otoha-runtime 在线 | 模型: {} | 方案: {} | 引擎: {}{}",
                st["model_id"].as_str().filter(|s| !s.is_empty()).unwrap_or("未安装"),
                st["input_scheme"].as_str().unwrap_or("full_pinyin"),
                if st["enabled"].as_bool().unwrap_or(false) { "已启用" } else { "已暂停" },
                privacy_tag,
            );
            emit_result(mode, &st, Some(&summary));
            Ok(())
        }
        Commands::Doctor => {
            let updater = build_updater(&ep)?;
            let report = workflow::run_doctor(&ep, &updater);
            let human = if mode == OutputMode::Human {
                let mut lines = Vec::new();
                lines.push(format!(
                    "Otoha 环境体检（{}）",
                    if report["ok"].as_bool().unwrap_or(false) { "正常" } else { "存在异常" }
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
            emit_result(mode, &report, human.as_deref());
            Ok(())
        }
        Commands::Service { action } => handle_service(mode, &ep, action),
        Commands::Model { action } => handle_model(mode, &ep, action).await,
        Commands::Config { action } => handle_config(mode, &ep, action),
        Commands::Scheme { action } => handle_scheme(mode, &ep, action),
        Commands::Phrases { action } => handle_phrases(mode, &ep, action),
        Commands::Stats { action } => handle_stats(mode, &ep, action),
        Commands::Privacy { action } => handle_privacy(mode, &ep, action),
        Commands::Learning { action } => handle_learning(mode, &ep, action),
        Commands::Update { action } => handle_update(mode, &ep, action).await,
    }
}

fn handle_service(mode: OutputMode, ep: &str, action: ServiceCmd) -> CtlResult<()> {
    match action {
        ServiceCmd::Ensure { quiet } => {
            let state_path = paths::default_updater_state_path();
            let outcome = service::ensure_runtime(ep, &state_path, quiet);
            let ok = !matches!(outcome, service::BootstrapOutcome::FailedNotified { .. });
            let val = json!({
                "ok": ok,
                "result": outcome,
            });
            if !ok {
                let msg = val["result"]["last_error"]
                    .as_str()
                    .unwrap_or("拉起 otoha-runtime 失败")
                    .to_owned();
                return Err(CtlError::runtime_offline(msg));
            }
            emit_result(mode, &val, Some("otoha-runtime 已就绪"));
            Ok(())
        }
        ServiceCmd::Start => {
            if ipc::get_status(ep).is_ok() {
                let val = json!({"ok": true, "message": "otoha-runtime 已在运行"});
                emit_result(mode, &val, Some("otoha-runtime 已在运行"));
                return Ok(());
            }
            service::spawn_platform_worker(ep).map_err(CtlError::from_anyhow)?;
            let val = json!({"ok": true, "message": "已启动 otoha-runtime"});
            emit_result(mode, &val, Some("已启动 otoha-runtime"));
            Ok(())
        }
        ServiceCmd::Stop => {
            let msg = service::stop_runtime(ep).map_err(CtlError::from_anyhow)?;
            emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
            Ok(())
        }
        ServiceCmd::Restart => {
            let msg = service::restart_runtime(ep).map_err(CtlError::from_anyhow)?;
            emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
            Ok(())
        }
        ServiceCmd::Status => {
            let st = service::query_service_status(ep);
            let val = serde_json::to_value(&st).map_err(|e| CtlError::internal(e.to_string()))?;
            let human = format!(
                "平台: {} ({}) | runtime: {} | 服务: {}/{} | 定时更新: {}/{}",
                st.platform,
                st.manager,
                if st.runtime_online { "在线" } else { "离线" },
                if st.runtime_service_installed { "已装" } else { "未装" },
                if st.runtime_service_enabled { "已启" } else { "未启" },
                if st.update_timer_installed { "已装" } else { "未装" },
                if st.update_timer_enabled { "已启" } else { "未启" },
            );
            emit_result(mode, &val, Some(&human));
            Ok(())
        }
        ServiceCmd::Install { enable_timer } => {
            let cfg_path = paths::default_config_path();
            let (_, upd_cfg) = config_bridge::load_updater_config(ep, &cfg_path);
            let should_enable_timer =
                enable_timer || (upd_cfg.consent_decided && upd_cfg.update_check_enabled);
            let msg = service::install_services(should_enable_timer)
                .map_err(CtlError::from_anyhow)?;
            emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
            Ok(())
        }
        ServiceCmd::Uninstall => {
            let msg = service::uninstall_services().map_err(CtlError::from_anyhow)?;
            emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
            Ok(())
        }
        ServiceCmd::UninstallApp => {
            launch_windows_uninstaller().map_err(CtlError::from_anyhow)?;
            let msg = "已拉起 Otoha Windows 卸载程序";
            emit_result(mode, &json!({"ok": true, "message": msg}), Some(msg));
            Ok(())
        }
    }
}

async fn handle_model(mode: OutputMode, ep: &str, action: ModelCmd) -> CtlResult<()> {
    match action {
        ModelCmd::List => {
            let res = ipc::list_models(ep).map_err(map_ipc_err)?;
            let human = if mode == OutputMode::Human {
                let mut lines = Vec::new();
                if let Some(arr) = res["models"].as_array() {
                    if arr.is_empty() {
                        lines.push("当前未安装任何本地模型包。".to_owned());
                    } else {
                        for m in arr {
                            let mark = if m["active"].as_bool().unwrap_or(false) { "*" } else { " " };
                            let id = m["id"].as_str().unwrap_or("");
                            let name = m["display_name"].as_str().unwrap_or(id);
                            lines.push(format!("{mark} {id}  ({name})"));
                        }
                    }
                }
                Some(lines.join("\n"))
            } else {
                None
            };
            emit_result(mode, &res, human.as_deref());
            Ok(())
        }
        ModelCmd::Remote => {
            let updater = build_updater(ep)?;
            let snap = updater.snapshot();
            let models = snap
                .catalog
                .as_ref()
                .map(|c| serde_json::to_value(&c.models).unwrap_or(Value::Null))
                .unwrap_or(Value::Null);
            let val = json!({
                "ok": true,
                "catalog_loaded": snap.catalog.is_some(),
                "models": models,
            });
            let human = if mode == OutputMode::Human {
                if let Some(cat) = &snap.catalog {
                    let mut lines = Vec::new();
                    for m in &cat.models.releases {
                        let pref = if m.preferred { " [官方首选]" } else { "" };
                        lines.push(format!(
                            "  {} ({} · {}){} - {}",
                            m.model_id, m.track, m.version, pref, m.display_name
                        ));
                    }
                    Some(lines.join("\n"))
                } else {
                    Some("本地尚无已验签目录，请先运行 otohactl update check".to_owned())
                }
            } else {
                None
            };
            emit_result(mode, &val, human.as_deref());
            Ok(())
        }
        ModelCmd::Import { path, switch } => {
            let mut res = ipc::import_model(ep, &path).map_err(map_ipc_err)?;
            if !res["ok"].as_bool().unwrap_or(false) {
                return Err(CtlError::internal(
                    res["error"].as_str().unwrap_or("导入模型失败"),
                ));
            }
            let auto_activated = res["auto_activated"].as_bool().unwrap_or(false);
            let mut switched = auto_activated;
            if let Some(mid) = res["model_id"].as_str().filter(|s| !s.is_empty()) {
                if switch && !auto_activated {
                    let sw = ipc::switch_model(ep, mid).map_err(map_ipc_err)?;
                    if !sw["ok"].as_bool().unwrap_or(false) {
                        return Err(CtlError::internal(
                            sw["error"].as_str().unwrap_or("热激活导入模型失败"),
                        ));
                    }
                    switched = true;
                }
                if switched
                    && let Ok(updater) = build_updater(ep)
                {
                    updater.note_manual_model_switch(mid);
                }
            }
            if let Some(obj) = res.as_object_mut() {
                obj.insert("switched".to_owned(), json!(switched));
            }
            emit_result(mode, &res, Some("模型包已导入"));
            Ok(())
        }
        ModelCmd::Install {
            model_id,
            no_switch,
        } => {
            let updater = build_updater(ep)?;
            let snap = workflow::download_and_install_model(
                ep,
                &updater,
                model_id.as_deref(),
                !no_switch,
                |ev| emit_progress(mode, &ev),
            )
            .await?;
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            emit_result(mode, &val, Some("在线模型下载与安装完成"));
            Ok(())
        }
        ModelCmd::Switch { model_id } => {
            let res = ipc::switch_model(ep, &model_id).map_err(map_ipc_err)?;
            if !res["ok"].as_bool().unwrap_or(false) {
                return Err(CtlError::internal(
                    res["error"].as_str().unwrap_or("切换模型失败"),
                ));
            }
            if let Ok(updater) = build_updater(ep) {
                updater.note_manual_model_switch(&model_id);
            }
            let msg = format!("已热切换至模型 {model_id}");
            emit_result(mode, &res, Some(&msg));
            Ok(())
        }
        ModelCmd::Rollback => {
            let updater = build_updater(ep)?;
            let snap = workflow::rollback_previous_model(ep, &updater)?;
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            emit_result(mode, &val, Some("已回滚至上一版本模型"));
            Ok(())
        }
        ModelCmd::Unpin => {
            let updater = build_updater(ep)?;
            let snap = updater.unpin_model().map_err(CtlError::from_anyhow)?;
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            emit_result(mode, &val, Some("已解除模型钉选，恢复自动跟随官方首选"));
            Ok(())
        }
    }
}

fn handle_config(mode: OutputMode, ep: &str, action: ConfigCmd) -> CtlResult<()> {
    let cfg_path = paths::default_config_path();
    match action {
        ConfigCmd::Get { key } => {
            let (online, cfg) = config_bridge::load_runtime_config(ep, &cfg_path);
            let cfg_val =
                serde_json::to_value(&cfg).map_err(|e| CtlError::internal(e.to_string()))?;
            if let Some(k) = key {
                let item = cfg_val.get(&k).cloned().ok_or_else(|| {
                    CtlError::invalid_argument(format!("配置中不存在字段：{k}"))
                })?;
                let out = json!({"ok": true, "key": k, "value": item, "runtime_online": online});
                emit_result(mode, &out, Some(&item.to_string()));
                return Ok(());
            }
            if online && let Ok(raw) = ipc::get_config(ep) {
                emit_result(mode, &raw, None);
                return Ok(());
            }
            let out = json!({
                "type": "config",
                "ok": true,
                "runtime_online": online,
                "config_version": 0,
                "config": cfg_val,
            });
            emit_result(mode, &out, None);
            Ok(())
        }
        ConfigCmd::Set { key, value } => {
            const VALID_CONFIG_PATCH_KEYS: &[&str] = &[
                "enabled",
                "input_scheme",
                "fuzzy_pinyin",
                "beam_width",
                "beam_prune_gap",
                "max_segmentation_paths",
                "second_sentence_margin",
                "max_word_candidates",
                "partial_completion_enabled",
                "abbr_pinyin_enabled",
                "sentence_cycle_key",
                "sentence_cycle_diff_badge",
                "sentence_cycle_hint_margin",
                "sentence_cycle_hint_delay_ms",
                "traditional_chinese",
                "punct_auto_commit",
                "punct_auto_commit_keys",
                "smart_number_punct",
                "comma_period_paging",
                "select_char_brackets",
                "candidate_nav_mode",
                "candidate_page_size",
                "inline_preedit",
                "candidate_underline",
                "tools_enabled",
                "stats_enabled",
                "learning_enabled",
                "privacy_mode",
                "auto_app_mode_enabled",
                "app_mode_overrides",
                "excluded_apps",
                "stats_excluded_apps",
                "classic_short_lexicon_enabled",
                "classic_short_lexicon_max_chars",
                "updater",
            ];
            let trimmed_key = key.trim();
            if !VALID_CONFIG_PATCH_KEYS.contains(&trimmed_key) {
                return Err(CtlError::invalid_argument(format!(
                    "未知或不可写配置项：{trimmed_key}"
                )));
            }
            let parsed = parse_cli_scalar_value(&value);
            let mut map = serde_json::Map::new();
            map.insert(trimmed_key.to_owned(), parsed);
            let (_, resp) = config_bridge::patch_runtime_config(ep, &cfg_path, Value::Object(map))
                .map_err(CtlError::from_anyhow)?;
            let msg = format!("已更新配置项 {trimmed_key}");
            emit_result(mode, &resp, Some(&msg));
            Ok(())
        }
        ConfigCmd::Patch { stdin } => {
            if !stdin {
                return Err(CtlError::invalid_argument(
                    "config patch 需要通过 --stdin 传入 JSON 补丁",
                ));
            }
            let patch: Value = read_stdin_json()?;
            let (_, resp) = config_bridge::patch_runtime_config(ep, &cfg_path, patch)
                .map_err(CtlError::from_anyhow)?;
            emit_result(mode, &resp, Some("已应用配置补丁"));
            Ok(())
        }
    }
}

fn handle_scheme(mode: OutputMode, ep: &str, action: SchemeCmd) -> CtlResult<()> {
    match action {
        SchemeCmd::List => {
            let res = ipc::list_schemes(ep).map_err(map_ipc_err)?;
            emit_result(mode, &res, None);
            Ok(())
        }
        SchemeCmd::Use { scheme_id } => {
            const VALID_SCHEMES: &[&str] = &[
                "full_pinyin",
                "flypy",
                "zrm",
                "mspy",
                "sogou",
                "abc",
                "ziguang",
                "jiajia",
                "custom",
            ];
            let normalized = scheme_id.trim().to_ascii_lowercase();
            if !VALID_SCHEMES.contains(&normalized.as_str()) {
                return Err(CtlError::invalid_argument(format!(
                    "未知输入方案：{scheme_id}（可选值：{}）",
                    VALID_SCHEMES.join(", ")
                )));
            }
            let cfg_path = paths::default_config_path();
            let (_, resp) = config_bridge::patch_runtime_config(
                ep,
                &cfg_path,
                json!({ "input_scheme": normalized }),
            )
            .map_err(CtlError::from_anyhow)?;
            let msg = format!("已切换输入方案为 {normalized}");
            emit_result(mode, &resp, Some(&msg));
            Ok(())
        }
        SchemeCmd::Keymap { action } => match action {
            KeymapCmd::Get => {
                let res = ipc::get_custom_keymap(ep).map_err(map_ipc_err)?;
                ensure_ipc_ok(&res, "读取自定义双拼键位失败")?;
                emit_result(mode, &res, None);
                Ok(())
            }
            KeymapCmd::Set { stdin } => {
                if !stdin {
                    return Err(CtlError::invalid_argument(
                        "scheme keymap set 需要通过 --stdin 传入键位 JSON",
                    ));
                }
                let km: otoha_protocol::DoublePinyinDef = read_stdin_json()?;
                let km_val = serde_json::to_value(&km)
                    .map_err(|e| CtlError::invalid_argument(format!("序列化键位 JSON 失败：{e}")))?;
                let res = ipc::save_custom_keymap(ep, km_val).map_err(map_ipc_err)?;
                ensure_ipc_ok(&res, "保存自定义双拼键位失败")?;
                emit_result(mode, &res, Some("已保存自定义双拼键位"));
                Ok(())
            }
        },
    }
}

fn ensure_ipc_ok(res: &Value, default_msg: &str) -> CtlResult<()> {
    if res.get("ok").and_then(Value::as_bool) == Some(false) {
        let msg = res["error"].as_str().unwrap_or(default_msg);
        return Err(CtlError::internal(msg));
    }
    Ok(())
}

fn handle_phrases(mode: OutputMode, ep: &str, action: PhrasesCmd) -> CtlResult<()> {
    match action {
        PhrasesCmd::List => {
            let res = ipc::get_user_phrases(ep).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "读取用户短语失败")?;
            emit_result(mode, &res, None);
            Ok(())
        }
        PhrasesCmd::Save { stdin } => {
            if !stdin {
                return Err(CtlError::invalid_argument(
                    "phrases save 需要通过 --stdin 传入短语 JSON 数组",
                ));
            }
            let raw_val: Value = read_stdin_json()?;
            let arr_val = if raw_val.is_array() {
                raw_val
            } else if let Some(inner) = raw_val.get("phrases").filter(|v| v.is_array()) {
                inner.clone()
            } else {
                return Err(CtlError::invalid_argument(
                    "phrases save 仅接受短语 JSON 数组或 {\"phrases\": [...]}",
                ));
            };
            let parsed: Vec<otoha_protocol::UserPhrase> = serde_json::from_value(arr_val)
                .map_err(|e| CtlError::invalid_argument(format!("解析用户短语 JSON 失败：{e}")))?;
            let validated = serde_json::to_value(&parsed)
                .map_err(|e| CtlError::internal(e.to_string()))?;
            let res = ipc::save_user_phrases(ep, validated).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "保存用户短语失败")?;
            emit_result(mode, &res, Some("已保存用户短语"));
            Ok(())
        }
        PhrasesCmd::Import { stdin, merge } => {
            if !stdin {
                return Err(CtlError::invalid_argument(
                    "phrases import 需要通过 --stdin 传入短语文本",
                ));
            }
            let raw_text = read_stdin_string()?;
            let res = ipc::import_user_phrases(ep, &raw_text, merge).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "导入用户短语失败")?;
            emit_result(mode, &res, Some("已导入用户短语"));
            Ok(())
        }
    }
}

fn handle_stats(mode: OutputMode, ep: &str, action: StatsCmd) -> CtlResult<()> {
    match action {
        StatsCmd::Show { range } => {
            let res = ipc::get_stats(ep, &range).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "查询打字统计失败")?;
            emit_result(mode, &res, None);
            Ok(())
        }
        StatsCmd::Export { range, format } => {
            let res = ipc::export_stats(ep, &range, &format).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "导出打字统计失败")?;
            emit_result(mode, &res, None);
            Ok(())
        }
        StatsCmd::Reset => {
            let res = ipc::reset_stats(ep).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "清空打字统计失败")?;
            emit_result(mode, &res, Some("已清空本地脱敏打字统计"));
            Ok(())
        }
    }
}

async fn handle_update(mode: OutputMode, ep: &str, action: UpdateCmd) -> CtlResult<()> {
    match action {
        UpdateCmd::Status => {
            let updater = build_updater(ep)?;
            let snap = updater.snapshot();
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            let human = format!(
                "版本 v{} | 授权: {} | 更新检测: {} | 通道: {} | 目录序号: {} | 新版本: {}",
                snap.app_version,
                if snap.settings.consent_decided { "已选择" } else { "未选择" },
                if snap.settings.update_check_enabled { "开启" } else { "关闭" },
                snap.settings.channel,
                snap.verified_catalog_seq,
                snap.preferred_app_release
                    .as_ref()
                    .filter(|_| snap.app_update_available)
                    .map(|r| r.version.as_str())
                    .unwrap_or("无"),
            );
            emit_result(mode, &val, Some(&human));
            Ok(())
        }
        UpdateCmd::Consent {
            stdin,
            allow_check,
            allow_telemetry,
            auto_model,
        } => {
            let req = if stdin {
                read_stdin_json::<ConsentSubmission>()?
            } else {
                ConsentSubmission {
                    update_check_enabled: allow_check,
                    telemetry_enabled: allow_check && allow_telemetry,
                    auto_update_model: auto_model,
                }
            };
            let updater = build_updater(ep)?;
            let snap = updater
                .submit_consent(req)
                .map_err(CtlError::from_anyhow)?;
            sync_timer_best_effort(snap.settings.update_check_enabled);
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            let msg = if snap.settings.update_check_enabled {
                "已开启签名更新检测并同步后台定时器"
            } else {
                "已设为完全离线模式并停用后台定时器"
            };
            emit_result(mode, &val, Some(msg));
            Ok(())
        }
        UpdateCmd::Deny => {
            let updater = build_updater(ep)?;
            let snap = updater
                .submit_consent(ConsentSubmission {
                    update_check_enabled: false,
                    telemetry_enabled: false,
                    auto_update_model: None,
                })
                .map_err(CtlError::from_anyhow)?;
            sync_timer_best_effort(false);
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            emit_result(mode, &val, Some("已设为完全离线模式并停用定时更新任务"));
            Ok(())
        }
        UpdateCmd::Settings { stdin } => {
            if !stdin {
                return Err(CtlError::invalid_argument(
                    "update settings 需要通过 --stdin 传入设置补丁 JSON",
                ));
            }
            let patch: UpdaterSettingsPatch = read_stdin_json()?;
            let toggle_timer = patch.update_check_enabled;
            let updater = build_updater(ep)?;
            let snap = updater
                .update_settings(patch)
                .map_err(CtlError::from_anyhow)?;
            if let Some(en) = toggle_timer {
                sync_timer_best_effort(en);
            }
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            emit_result(mode, &val, Some("已更新联网与更新偏好设置"));
            Ok(())
        }
        UpdateCmd::Check => {
            let updater = build_updater(ep)?;
            let report = workflow::run_update_cycle(ep, &updater, true, false, false, |ev| {
                emit_progress(mode, &ev);
            })
            .await?;
            let val = serde_json::to_value(&report.snapshot)
                .map_err(|e| CtlError::internal(e.to_string()))?;
            let msg = if report.snapshot.app_update_available
                && let Some(rel) = &report.snapshot.preferred_app_release
            {
                format!("更新目录检查完成：发现新版本 v{}", rel.version)
            } else {
                "更新目录检查完成：当前已是最新".to_owned()
            };
            emit_result(mode, &val, Some(&msg));
            Ok(())
        }
        UpdateCmd::Run { force } => {
            let updater = build_updater(ep)?;
            let report = workflow::run_update_cycle(ep, &updater, force, true, false, |ev| {
                emit_progress(mode, &ev);
            })
            .await?;
            let val = serde_json::to_value(&report.snapshot)
                .map_err(|e| CtlError::internal(e.to_string()))?;
            let msg = if report.skipped_no_consent {
                "未开启联网更新，已跳过".to_owned()
            } else if let Some(mid) = &report.auto_swapped_model_id {
                format!("更新完成：已自动热切换至模型 {mid}")
            } else if let Some(ver) = &report.staged_app_version {
                format!("更新完成：v{ver} 安装包已下载并校验就绪")
            } else {
                "更新检查与同步完成".to_owned()
            };
            emit_result(mode, &val, Some(&msg));
            Ok(())
        }
        UpdateCmd::Tick => {
            // 定时器冷唤醒快速路径：先只读主配置，未授权且无需旧文件迁移时直接退出码 0（零网络、零唤醒 runtime）
            let cfg_path = paths::default_config_path();
            let state_path = paths::default_updater_state_path();
            let legacy_path = paths::legacy_studio_updater_path_for(&cfg_path);
            if state_path.is_file() || !legacy_path.is_file() {
                let cfg = config_bridge::load_config_from_disk_readonly(&cfg_path);
                if !cfg.updater.consent_decided || !cfg.updater.update_check_enabled {
                    let val = json!({
                        "ok": true,
                        "skipped": true,
                        "reason": "no_consent",
                        "skipped_no_consent": true,
                        "skipped_busy": false,
                        "auto_swapped_model_id": Value::Null,
                        "staged_app_version": Value::Null,
                        "feature_flags_synced": false,
                        "app_update_available": false,
                    });
                    emit_result(mode, &val, Some("未开启联网更新，已静默跳过"));
                    return Ok(());
                }
            }
            let updater = build_updater(ep)?;
            let report = workflow::run_update_tick(ep, &updater).await?;
            let skipped = report.skipped_no_consent || report.skipped_busy;
            let reason = if report.skipped_no_consent {
                Value::String("no_consent".to_owned())
            } else if report.skipped_busy {
                Value::String("busy".to_owned())
            } else {
                Value::Null
            };
            let val = json!({
                "ok": true,
                "skipped": skipped,
                "reason": reason,
                "skipped_no_consent": report.skipped_no_consent,
                "skipped_busy": report.skipped_busy,
                "auto_swapped_model_id": report.auto_swapped_model_id,
                "staged_app_version": report.staged_app_version,
                "feature_flags_synced": report.feature_flags_synced,
                "app_update_available": report.snapshot.app_update_available,
            });
            emit_result(mode, &val, Some("定时更新检查已完成"));
            Ok(())
        }
        UpdateCmd::Announcements => {
            let updater = build_updater(ep)?;
            let snap = updater.snapshot();
            let val = json!({
                "ok": true,
                "active": snap.active_announcements,
                "all": snap.all_matching_announcements,
            });
            emit_result(mode, &val, None);
            Ok(())
        }
        UpdateCmd::DismissAnnouncement { id } => {
            let updater = build_updater(ep)?;
            let snap = updater
                .dismiss_announcement(&id)
                .map_err(CtlError::from_anyhow)?;
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            emit_result(mode, &val, Some("已关闭该公告"));
            Ok(())
        }
        UpdateCmd::DownloadApp { version } => {
            let updater = build_updater(ep)?;
            let (_staged, snap) =
                workflow::download_app_update(&updater, &version, |ev| emit_progress(mode, &ev))
                    .await?;
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            emit_result(mode, &val, Some(&format!("v{version} 安装包已下载并校验完成")));
            Ok(())
        }
        UpdateCmd::Apply {
            version,
            relaunch_studio,
        } => {
            if !can_auto_update_app() {
                let hint = if cfg!(target_os = "macos") {
                    "请下载新版安装包或运行 frontends/macos/install.sh 升级"
                } else {
                    linux_upgrade_command_hint()
                };
                if mode.is_machine() {
                    return Err(CtlError::unsupported(format!(
                        "当前平台请使用系统途径升级：{hint}"
                    )));
                }
                emit_result(
                    mode,
                    &json!({"ok": true, "manual_upgrade_hint": hint}),
                    Some(&format!("请使用系统途径升级：{hint}")),
                );
                return Ok(());
            }
            let updater = build_updater(ep)?;
            let target_ver = match version {
                Some(v) => v,
                None => updater
                    .snapshot()
                    .staged_app_update
                    .map(|s| s.version)
                    .ok_or_else(|| {
                        CtlError::invalid_argument("当前没有已就绪的安装包，请先指定版本号下载")
                    })?,
            };
            updater
                .apply_staged_windows_update(&target_ver, relaunch_studio)
                .map_err(CtlError::from_anyhow)?;
            let msg = format!("已启动 Windows v{target_ver} 安装升级程序");
            emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
            Ok(())
        }
        UpdateCmd::Timer { action } => match action {
            TimerCmd::Status => {
                let st = service::query_service_status(ep);
                let val = json!({
                    "ok": true,
                    "manager": st.manager,
                    "installed": st.update_timer_installed,
                    "enabled": st.update_timer_enabled,
                });
                let human = format!(
                    "后台定时更新（{}）：{} / {}",
                    st.manager,
                    if st.update_timer_installed { "已安装" } else { "未安装" },
                    if st.update_timer_enabled { "已启用" } else { "已停用" },
                );
                emit_result(mode, &val, Some(&human));
                Ok(())
            }
            TimerCmd::Enable => {
                let msg = service::sync_update_timer(true).map_err(CtlError::from_anyhow)?;
                emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
                Ok(())
            }
            TimerCmd::Disable => {
                let msg = service::sync_update_timer(false).map_err(CtlError::from_anyhow)?;
                emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
                Ok(())
            }
        },
        UpdateCmd::Telemetry { action } => match action {
            TelemetryCmd::Status => {
                let updater = build_updater(ep)?;
                let snap = updater.snapshot();
                let val = json!({
                    "ok": true,
                    "telemetry_enabled": snap.settings.telemetry_enabled,
                    "client_id": snap.settings.client_id,
                    "last_telemetry_utc_day": snap.settings.last_telemetry_utc_day,
                });
                emit_result(mode, &val, None);
                Ok(())
            }
            TelemetryCmd::Enable => {
                let updater = build_updater(ep)?;
                let snap = updater
                    .update_settings(UpdaterSettingsPatch {
                        update_check_enabled: Some(true),
                        telemetry_enabled: Some(true),
                        ..Default::default()
                    })
                    .map_err(CtlError::from_anyhow)?;
                sync_timer_best_effort(true);
                let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
                emit_result(mode, &val, Some("已开启匿名活跃统计"));
                Ok(())
            }
            TelemetryCmd::Disable => {
                let updater = build_updater(ep)?;
                let snap = updater
                    .update_settings(UpdaterSettingsPatch {
                        telemetry_enabled: Some(false),
                        ..Default::default()
                    })
                    .map_err(CtlError::from_anyhow)?;
                let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
                emit_result(mode, &val, Some("已关闭匿名活跃统计并清除本地匿名 ID"));
                Ok(())
            }
            TelemetryCmd::ResetId => {
                let updater = build_updater(ep)?;
                let snap = updater
                    .reset_telemetry_id()
                    .map_err(CtlError::from_anyhow)?;
                let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
                emit_result(mode, &val, Some("已重置本地匿名 UUID"));
                Ok(())
            }
            TelemetryCmd::Preview => {
                let updater = build_updater(ep)?;
                let (_online, active_mid, _rt) = ipc::query_runtime_identity(ep);
                let payload = updater.preview_telemetry_payload(&active_mid);
                let val = serde_json::to_value(&payload)
                    .map_err(|e| CtlError::internal(e.to_string()))?;
                emit_result(mode, &val, None);
                Ok(())
            }
        },
    }
}

fn handle_privacy(mode: OutputMode, ep: &str, action: PrivacyCmd) -> CtlResult<()> {
    let cfg_path = paths::default_config_path();
    let db_path = paths::default_learning_db_path();
    match action {
        PrivacyCmd::Status => {
            let st = learning_bridge::get_learning_status(ep, &cfg_path, &db_path);
            let val = json!({
                "ok": true,
                "privacy_mode": st.privacy_mode,
                "learning_enabled": st.learning_enabled,
                "status": st,
            });
            let human = format!(
                "隐私模式（严格无痕 ZDR）：{} | 习惯学习：{} | 本地学习库：{}（已生效 {} / 待确认 {}）",
                if st.privacy_mode { "已开启" } else { "关闭" },
                if st.learning_enabled { "已启用" } else { "已停用" },
                if st.db_exists { "存在" } else { "无文件" },
                st.active_count,
                st.observing_count,
            );
            emit_result(mode, &val, Some(&human));
            Ok(())
        }
        PrivacyCmd::On => {
            let (online, resp) =
                config_bridge::patch_runtime_config(ep, &cfg_path, json!({ "privacy_mode": true }))
                    .map_err(CtlError::from_anyhow)?;
            let val = json!({
                "ok": true,
                "runtime_online": online,
                "privacy_mode": true,
                "config": resp.get("config").cloned().unwrap_or(Value::Null),
            });
            emit_result(
                mode,
                &val,
                Some("已开启严格无痕隐私模式（ZDR）：不读不写学习库、暂停统计并清空跨会话缓存"),
            );
            Ok(())
        }
        PrivacyCmd::Off => {
            let (online, resp) = config_bridge::patch_runtime_config(
                ep,
                &cfg_path,
                json!({ "privacy_mode": false }),
            )
            .map_err(CtlError::from_anyhow)?;
            let val = json!({
                "ok": true,
                "runtime_online": online,
                "privacy_mode": false,
                "config": resp.get("config").cloned().unwrap_or(Value::Null),
            });
            emit_result(mode, &val, Some("已关闭隐私模式，恢复既有学习记录与配置"));
            Ok(())
        }
    }
}

fn handle_learning(mode: OutputMode, ep: &str, action: LearningCmd) -> CtlResult<()> {
    let cfg_path = paths::default_config_path();
    let db_path = paths::default_learning_db_path();
    let stats_path = paths::default_stats_db_path();
    match action {
        LearningCmd::Status => {
            let st = learning_bridge::get_learning_status(ep, &cfg_path, &db_path);
            let val = json!({ "ok": true, "status": st });
            let human = format!(
                "习惯学习：{}（隐私模式：{}）| 已生效 {} 条 · 待确认 {} 条 | 墓碑 {} 条 | 体积 {} B",
                if st.learning_enabled { "启用" } else { "停用" },
                if st.privacy_mode { "开启" } else { "关闭" },
                st.active_count,
                st.observing_count,
                st.tombstone_count,
                st.db_bytes,
            );
            emit_result(mode, &val, Some(&human));
            Ok(())
        }
        LearningCmd::Enable => {
            let (online, resp) = config_bridge::patch_runtime_config(
                ep,
                &cfg_path,
                json!({ "learning_enabled": true }),
            )
            .map_err(CtlError::from_anyhow)?;
            let val = json!({
                "ok": true,
                "runtime_online": online,
                "learning_enabled": true,
                "config": resp.get("config").cloned().unwrap_or(Value::Null),
            });
            emit_result(mode, &val, Some("已启用用户输入习惯学习"));
            Ok(())
        }
        LearningCmd::Disable => {
            let (online, resp) = config_bridge::patch_runtime_config(
                ep,
                &cfg_path,
                json!({ "learning_enabled": false }),
            )
            .map_err(CtlError::from_anyhow)?;
            let val = json!({
                "ok": true,
                "runtime_online": online,
                "learning_enabled": false,
                "config": resp.get("config").cloned().unwrap_or(Value::Null),
            });
            emit_result(mode, &val, Some("已停用用户输入习惯学习"));
            Ok(())
        }
        LearningCmd::List {
            query,
            limit,
            offset,
        } => {
            let resp = learning_bridge::list_learned_entries(
                ep,
                &cfg_path,
                &db_path,
                query.as_deref(),
                limit,
                offset,
            )
            .map_err(CtlError::from_anyhow)?;
            let human = if mode == OutputMode::Human {
                if resp["privacy_mode"].as_bool().unwrap_or(false) {
                    Some("当前处于隐私无痕模式，不读取自动学习词条。".to_owned())
                } else if let Some(arr) = resp["entries"].as_array() {
                    if arr.is_empty() {
                        Some("暂无匹配的自动学习词条。".to_owned())
                    } else {
                        let mut lines = vec![format!(
                            "共 {} 条（当前展示 {} 条）：",
                            resp["total"].as_u64().unwrap_or(0),
                            arr.len()
                        )];
                        for item in arr {
                            let stage = if item["stage"].as_str() == Some("active") {
                                "已生效"
                            } else {
                                "待确认"
                            };
                            let exp = item["explicit_count"].as_u64().unwrap_or(0);
                            let req = item["required_count"].as_u64().unwrap_or(2);
                            let rej = item["reject_count"].as_u64().unwrap_or(0);
                            lines.push(format!(
                                "  {:<12} {:<16} [{}] 确认={}/{} 回退={} 来源={}",
                                item["word"].as_str().unwrap_or(""),
                                item["pinyin_key"].as_str().unwrap_or(""),
                                stage,
                                exp,
                                req,
                                rej,
                                item["origin"].as_str().unwrap_or(""),
                            ));
                        }
                        Some(lines.join("\n"))
                    }
                } else {
                    None
                }
            } else {
                None
            };
            emit_result(mode, &resp, human.as_deref());
            Ok(())
        }
        LearningCmd::Forget { pinyin_key, word } => {
            let resp = learning_bridge::forget_learned_entry(
                ep,
                &cfg_path,
                &db_path,
                &pinyin_key,
                &word,
            )
            .map_err(CtlError::from_anyhow)?;
            let msg = if resp["removed"].as_bool().unwrap_or(false) {
                format!("已遗忘词条「{word}」（{pinyin_key}）并阻止自动再次学回")
            } else {
                format!("未找到已学词条「{word}」，已写入防复活墓碑")
            };
            emit_result(mode, &resp, Some(&msg));
            Ok(())
        }
        LearningCmd::Clear { include_stats, yes } => {
            if !mode.is_machine() && !yes {
                use std::io::Write;
                let extra = if include_stats {
                    "及本地零明文打字统计（stats.sqlite3）"
                } else {
                    "（将保留手动自定义短语）"
                };
                eprint!("确认物理清除全部个人习惯学习记录{extra}？[y/N] ");
                let _ = io::stderr().flush();
                let mut line = String::new();
                let _ = io::stdin().read_line(&mut line);
                let ans = line.trim().to_ascii_lowercase();
                if ans != "y" && ans != "yes" {
                    return Err(CtlError::invalid_argument("已取消清除操作"));
                }
            }
            let resp = learning_bridge::clear_learning(
                ep,
                &cfg_path,
                &db_path,
                &stats_path,
                include_stats,
            )
            .map_err(CtlError::from_anyhow)?;
            let msg = if include_stats {
                "已物理清除全部个人学习记录与本地打字统计（已保留手动自定义短语）"
            } else {
                "已物理清除全部个人学习记录（已保留手动自定义短语）"
            };
            emit_result(mode, &resp, Some(msg));
            Ok(())
        }
        LearningCmd::AppModes { action } => match action {
            AppModeCmd::List => {
                let resp = learning_bridge::list_app_modes(ep, &cfg_path, &db_path)
                    .map_err(CtlError::from_anyhow)?;
                let human = if mode == OutputMode::Human {
                    let entries = resp["entries"].as_array().cloned().unwrap_or_default();
                    if entries.is_empty() {
                        Some("暂无已记录或手动固定的应用初始中英文规则。".to_owned())
                    } else {
                        let mut lines = vec![format!(
                            "按应用初始中英文（自动学习：{}，共 {} 个应用）：",
                            if resp["auto_app_mode_enabled"].as_bool().unwrap_or(true) {
                                "开启"
                            } else {
                                "关闭"
                            },
                            entries.len(),
                        )];
                        for item in &entries {
                            let app = item["app"].as_str().unwrap_or("");
                            let eff = if item["effective_mode"].as_str() == Some("en") {
                                "英文"
                            } else {
                                "中文"
                            };
                            let src = match item["override_mode"].as_str() {
                                Some("en") => "手动固定英文",
                                Some("zh") => "手动固定中文",
                                _ => match item["learned_mode"].as_str() {
                                    Some("en") => "自动学习→英文",
                                    Some("zh") => "自动学习→中文",
                                    _ => "样本积累中",
                                },
                            };
                            let en_pct = (item["en_ratio"].as_f64().unwrap_or(0.0) * 100.0).round();
                            lines.push(format!("  {app:<24} 生效={eff}  [{src}]  英文占比={en_pct:.0}%"));
                        }
                        Some(lines.join("\n"))
                    }
                } else {
                    None
                };
                emit_result(mode, &resp, human.as_deref());
                Ok(())
            }
            AppModeCmd::Set { app, mode: target } => {
                let resp =
                    learning_bridge::set_app_mode_override(ep, &cfg_path, &app, &target)
                        .map_err(CtlError::from_anyhow)?;
                let label = match target.trim().to_ascii_lowercase().as_str() {
                    "en" => "固定初始英文",
                    "zh" => "固定初始中文",
                    _ => "恢复自动学习",
                };
                let msg = format!("已将应用「{}」设为{label}", app.trim());
                emit_result(mode, &resp, Some(&msg));
                Ok(())
            }
            AppModeCmd::Reset { app } => {
                let resp = learning_bridge::reset_app_mode(ep, &cfg_path, &db_path, app.as_deref())
                    .map_err(CtlError::from_anyhow)?;
                let msg = match app.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(name) => format!("已重置应用「{name}」的自动学习中英文统计"),
                    None => "已重置全部应用的自动学习中英文统计（手动固定偏好已保留）".to_owned(),
                };
                emit_result(mode, &resp, Some(&msg));
                Ok(())
            }
        },
    }
}
