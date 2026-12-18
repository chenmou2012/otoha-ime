//! Otoha Studio Tauri 命令直连层：经本地 Unix Socket 直接与 `otoha-runtime` 守护进程通信（零子进程、零网络依赖）。
//!
//! 许可证：GPL-3.0-or-later

use crate::{ctl, prefs, tray::sync_tray};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};

const RPC_SHORT: Duration = Duration::from_secs(5);
const RPC_MEDIUM: Duration = Duration::from_secs(30);
const RPC_STREAM: Duration = Duration::from_secs(20 * 60);

async fn sync_tray_async(app: &AppHandle) {
    let app_h = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_h)).await;
}

async fn rpc_ok(req: Value, timeout: Duration) -> Result<Value, String> {
    ctl::rpc(req, timeout).await.map_err(|e| e.to_string())
}

fn unwrap_snapshot(val: Value) -> Result<Value, String> {
    val.get("snapshot")
        .cloned()
        .ok_or_else(|| "守护进程未返回更新状态快照".to_owned())
}

fn emit_progress_done(app: &AppHandle, kind: &str, target_id: &str) {
    let _ = app.emit(
        "otoha-update-progress",
        json!({
            "kind": kind,
            "target_id": target_id,
            "stage": "done",
            "mirror_name": "",
            "downloaded_bytes": 0,
            "total_bytes": 0,
            "percent": 100.0,
            "message": "",
        }),
    );
}

/// 单次聚合获取引擎状态、配置、模型、SAE 补丁、词库/规则包、方案、服务托管态、更新目录与遥测预览。
#[tauri::command]
pub async fn get_studio_snapshot() -> Result<Value, String> {
    let studio_version = env!("CARGO_PKG_VERSION");
    match ctl::rpc(json!({"type": "get_studio_snapshot", "tray": false}), RPC_SHORT).await {
        Ok(mut val) => {
            if let Some(obj) = val.as_object_mut() {
                obj.insert("studio_version".to_owned(), json!(studio_version));
            }
            Ok(val)
        }
        Err(_) => Ok(json!({
            "ok": true,
            "runtime_online": false,
            "studio_version": studio_version,
            "status": Value::Null,
            "config": Value::Null,
            "models": Value::Null,
            "sae_patches": Value::Null,
            "lexicon_packs": Value::Null,
            "rule_packs": Value::Null,
            "schemes": Value::Null,
            "service": ctl::offline_service_status(),
            "updater": Value::Null,
            "telemetry_preview": Value::Null,
            "learning": Value::Null,
        })),
    }
}

#[tauri::command]
pub async fn get_status() -> Result<Value, String> {
    rpc_ok(json!({"type": "status"}), RPC_SHORT).await
}

#[tauri::command]
pub async fn get_config() -> Result<Value, String> {
    rpc_ok(json!({"type": "get_config"}), RPC_SHORT).await
}

#[tauri::command]
pub async fn update_config(app: AppHandle, patch: Value) -> Result<Value, String> {
    let res = rpc_ok(json!({"type": "update_config", "patch": patch}), RPC_MEDIUM).await?;
    sync_tray_async(&app).await;
    Ok(res)
}

#[tauri::command]
pub async fn list_models() -> Result<Value, String> {
    rpc_ok(json!({"type": "list_models"}), RPC_SHORT).await
}

#[tauri::command]
pub async fn switch_model(app: AppHandle, model_id: String) -> Result<Value, String> {
    let res = rpc_ok(
        json!({"type": "switch_model", "model_id": model_id}),
        RPC_MEDIUM,
    )
    .await?;
    let _ = app.emit("otoha-updater-changed", ());
    sync_tray_async(&app).await;
    Ok(res)
}

#[tauri::command]
pub async fn import_model(app: AppHandle, source_path: String) -> Result<Value, String> {
    let res = rpc_ok(
        json!({"type": "import_model", "source_path": source_path}),
        RPC_MEDIUM,
    )
    .await?;
    let _ = app.emit("otoha-updater-changed", ());
    sync_tray_async(&app).await;
    Ok(res)
}

#[tauri::command]
pub async fn list_sae_patches(model_id: Option<String>) -> Result<Value, String> {
    rpc_ok(
        json!({"type": "list_sae_patches", "model_id": model_id}),
        RPC_SHORT,
    )
    .await
}

#[tauri::command]
pub async fn import_sae_patch(
    app: AppHandle,
    model_id: String,
    source_path: String,
    auto_activate: bool,
) -> Result<Value, String> {
    let res = rpc_ok(
        json!({
            "type": "import_sae_patch",
            "model_id": model_id,
            "source_path": source_path,
            "auto_activate": auto_activate,
        }),
        RPC_MEDIUM,
    )
    .await?;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn activate_sae_patch(
    app: AppHandle,
    model_id: String,
    patch_id: Option<String>,
) -> Result<Value, String> {
    let res = rpc_ok(
        json!({
            "type": "activate_sae_patch",
            "model_id": model_id,
            "patch_id": patch_id,
        }),
        RPC_SHORT,
    )
    .await?;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn remove_sae_patch(
    app: AppHandle,
    model_id: String,
    patch_id: String,
) -> Result<Value, String> {
    let res = rpc_ok(
        json!({
            "type": "remove_sae_patch",
            "model_id": model_id,
            "patch_id": patch_id,
        }),
        RPC_SHORT,
    )
    .await?;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn list_lexicon_packs() -> Result<Value, String> {
    rpc_ok(json!({"type": "list_lexicon_packs"}), RPC_SHORT).await
}

#[tauri::command]
pub async fn import_lexicon_pack(
    app: AppHandle,
    source_path: String,
    auto_enable: bool,
) -> Result<Value, String> {
    let res = rpc_ok(
        json!({
            "type": "import_lexicon_pack",
            "source_path": source_path,
            "auto_enable": auto_enable,
        }),
        RPC_MEDIUM,
    )
    .await?;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn download_lexicon_pack(
    app: AppHandle,
    lexicon_id: String,
    auto_enable: bool,
) -> Result<Value, String> {
    let app_prog = app.clone();
    let res = ctl::rpc_stream(
        json!({
            "type": "updater_download_lexicon",
            "lexicon_id": lexicon_id,
            "auto_enable": auto_enable,
            "stream": true,
        }),
        RPC_STREAM,
        move |ev| {
            let _ = app_prog.emit("otoha-update-progress", ev);
        },
    )
    .await;
    emit_progress_done(&app, "lexicon", &lexicon_id);
    match res {
        Ok(val) => {
            let _ = app.emit("otoha-state-changed", ());
            let _ = app.emit("otoha-updater-changed", ());
            Ok(val)
        }
        Err(e) => {
            let _ = app.emit("otoha-updater-changed", ());
            Err(e.to_string())
        }
    }
}

#[tauri::command]
pub async fn remove_lexicon_pack(app: AppHandle, lexicon_id: String) -> Result<Value, String> {
    let res = rpc_ok(
        json!({"type": "remove_lexicon_pack", "lexicon_id": lexicon_id}),
        RPC_MEDIUM,
    )
    .await?;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn list_rule_packs() -> Result<Value, String> {
    rpc_ok(json!({"type": "list_rule_packs"}), RPC_SHORT).await
}

#[tauri::command]
pub async fn import_rule_pack(
    app: AppHandle,
    source_path: String,
    auto_enable: bool,
) -> Result<Value, String> {
    let res = rpc_ok(
        json!({
            "type": "import_rule_pack",
            "source_path": source_path,
            "auto_enable": auto_enable,
        }),
        RPC_MEDIUM,
    )
    .await?;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn download_rule_pack(
    app: AppHandle,
    rule_id: String,
    auto_enable: bool,
) -> Result<Value, String> {
    let app_prog = app.clone();
    let res = ctl::rpc_stream(
        json!({
            "type": "updater_download_rule",
            "rule_id": rule_id,
            "auto_enable": auto_enable,
            "stream": true,
        }),
        RPC_STREAM,
        move |ev| {
            let _ = app_prog.emit("otoha-update-progress", ev);
        },
    )
    .await;
    emit_progress_done(&app, "rule", &rule_id);
    match res {
        Ok(val) => {
            let _ = app.emit("otoha-state-changed", ());
            let _ = app.emit("otoha-updater-changed", ());
            Ok(val)
        }
        Err(e) => {
            let _ = app.emit("otoha-updater-changed", ());
            Err(e.to_string())
        }
    }
}

#[tauri::command]
pub async fn remove_rule_pack(app: AppHandle, rule_id: String) -> Result<Value, String> {
    let res = rpc_ok(
        json!({"type": "remove_rule_pack", "rule_id": rule_id}),
        RPC_MEDIUM,
    )
    .await?;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn list_schemes() -> Result<Value, String> {
    rpc_ok(json!({"type": "list_schemes"}), RPC_SHORT).await
}

#[tauri::command]
pub async fn get_custom_keymap() -> Result<Value, String> {
    rpc_ok(json!({"type": "get_custom_keymap"}), RPC_SHORT).await
}

#[tauri::command]
pub async fn save_custom_keymap(app: AppHandle, keymap: Value) -> Result<Value, String> {
    let res = rpc_ok(
        json!({"type": "save_custom_keymap", "keymap": keymap}),
        RPC_SHORT,
    )
    .await?;
    sync_tray_async(&app).await;
    Ok(res)
}

#[tauri::command]
pub async fn get_user_phrases() -> Result<Value, String> {
    rpc_ok(json!({"type": "get_user_phrases"}), RPC_SHORT).await
}

#[tauri::command]
pub async fn save_user_phrases(phrases: Value) -> Result<Value, String> {
    rpc_ok(
        json!({"type": "save_user_phrases", "phrases": phrases}),
        RPC_SHORT,
    )
    .await
}

#[tauri::command]
pub async fn import_user_phrases(raw_text: String, merge: bool) -> Result<Value, String> {
    rpc_ok(
        json!({"type": "import_user_phrases", "raw_text": raw_text, "merge": merge}),
        RPC_MEDIUM,
    )
    .await
}

#[tauri::command]
pub async fn get_stats(range: String) -> Result<Value, String> {
    rpc_ok(json!({"type": "get_stats", "range": range}), RPC_SHORT).await
}

#[tauri::command]
pub async fn export_stats(range: String, format: String) -> Result<Value, String> {
    rpc_ok(
        json!({"type": "export_stats", "range": range, "format": format}),
        RPC_SHORT,
    )
    .await
}

#[tauri::command]
pub async fn reset_stats() -> Result<Value, String> {
    rpc_ok(json!({"type": "reset_stats"}), RPC_SHORT).await
}

#[tauri::command]
pub async fn get_learning_status() -> Result<Value, String> {
    rpc_ok(json!({"type": "get_learning_status"}), RPC_SHORT).await
}

#[tauri::command]
pub async fn list_learned_entries(
    query: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<Value, String> {
    rpc_ok(
        json!({
            "type": "list_learned_entries",
            "query": query,
            "limit": limit,
            "offset": offset,
        }),
        RPC_SHORT,
    )
    .await
}

#[tauri::command]
pub async fn forget_learned_entry(
    app: AppHandle,
    pinyin_key: String,
    word: String,
) -> Result<Value, String> {
    let res = rpc_ok(
        json!({
            "type": "forget_learned_entry",
            "pinyin_key": pinyin_key,
            "word": word,
        }),
        RPC_SHORT,
    )
    .await?;
    sync_tray_async(&app).await;
    Ok(res)
}

#[tauri::command]
pub async fn clear_learning_data(app: AppHandle, include_stats: bool) -> Result<Value, String> {
    let res = rpc_ok(
        json!({"type": "clear_learning", "include_stats": include_stats}),
        RPC_MEDIUM,
    )
    .await?;
    sync_tray_async(&app).await;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn list_app_modes() -> Result<Value, String> {
    rpc_ok(json!({"type": "list_app_modes"}), RPC_SHORT).await
}

pub(crate) fn merge_app_mode_overrides(
    existing: Option<&serde_json::Map<String, Value>>,
    target_app: &str,
    mode: &str,
) -> Result<serde_json::Map<String, Value>, String> {
    let app_key = target_app.trim();
    if app_key.is_empty() || app_key.len() > 128 || app_key.chars().any(char::is_control) {
        return Err("无效的应用标识".to_owned());
    }
    let normalized_mode = mode.trim().to_ascii_lowercase();
    let mut overrides = existing.cloned().unwrap_or_default();
    match normalized_mode.as_str() {
        "auto" => {
            overrides.retain(|k, _| k.trim() != app_key);
        }
        "zh" | "en" => {
            overrides.retain(|k, _| k.trim() != app_key);
            overrides.insert(app_key.to_owned(), Value::String(normalized_mode));
        }
        _ => {
            return Err("不支持的应用初始模式（仅允许 auto / zh / en）".to_owned());
        }
    }
    Ok(overrides)
}

#[tauri::command]
pub async fn set_app_mode_override(
    app: AppHandle,
    target_app: String,
    mode: String,
) -> Result<Value, String> {
    let current = rpc_ok(json!({"type": "get_config"}), RPC_SHORT).await?;
    let existing = current
        .get("config")
        .and_then(|c| c.get("app_mode_overrides"))
        .and_then(Value::as_object);
    let overrides = merge_app_mode_overrides(existing, &target_app, &mode)?;
    let mut res = rpc_ok(
        json!({
            "type": "update_config",
            "patch": { "app_mode_overrides": Value::Object(overrides) }
        }),
        RPC_SHORT,
    )
    .await?;
    res["app"] = json!(target_app.trim());
    res["mode"] = json!(mode.trim().to_ascii_lowercase());
    sync_tray_async(&app).await;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn reset_app_mode(app: AppHandle, target_app: Option<String>) -> Result<Value, String> {
    let res = rpc_ok(
        json!({"type": "reset_app_mode", "app": target_app}),
        RPC_SHORT,
    )
    .await?;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn run_diagnostics() -> Result<Value, String> {
    rpc_ok(json!({"type": "diagnostics"}), RPC_SHORT).await
}

#[tauri::command]
pub async fn restart_worker(app: AppHandle) -> Result<Value, String> {
    let msg = ctl::restart_runtime_service()
        .await
        .map_err(|e| e.to_string())?;
    sync_tray_async(&app).await;
    let _ = app.emit("otoha-state-changed", ());
    Ok(json!({ "ok": true, "message": msg }))
}

#[tauri::command]
pub async fn load_studio_ui_prefs() -> Result<Value, String> {
    Ok(prefs::load_prefs_value().unwrap_or(Value::Null))
}

#[tauri::command]
pub async fn save_studio_ui_prefs(prefs: Value) -> Result<Value, String> {
    crate::prefs::save_prefs_value(&prefs)?;
    Ok(json!({ "ok": true }))
}

#[tauri::command]
pub async fn refresh_tray(app: AppHandle) -> Result<(), String> {
    sync_tray_async(&app).await;
    Ok(())
}

#[tauri::command]
pub async fn get_updater_state() -> Result<Value, String> {
    let res = rpc_ok(json!({"type": "updater_status"}), RPC_SHORT).await?;
    unwrap_snapshot(res)
}

#[tauri::command]
pub async fn submit_network_consent(app: AppHandle, consent: Value) -> Result<Value, String> {
    let res = rpc_ok(
        json!({"type": "updater_submit_consent", "consent": consent}),
        RPC_SHORT,
    )
    .await?;
    let snap = unwrap_snapshot(res)?;
    let _ = app.emit("otoha-updater-changed", ());
    if snap["settings"]["update_check_enabled"]
        .as_bool()
        .unwrap_or(false)
        && snap["endpoint_configured"].as_bool().unwrap_or(false)
    {
        let app_c = app.clone();
        tauri::async_runtime::spawn(async move {
            let app_prog = app_c.clone();
            match ctl::rpc_stream(
                json!({
                    "type": "updater_check_now",
                    "force": false,
                    "apply_auto": true,
                    "stream": true,
                }),
                RPC_STREAM,
                move |ev| {
                    let _ = app_prog.emit("otoha-update-progress", ev);
                },
            )
            .await
            {
                Ok(_) => emit_progress_done(&app_c, "catalog", ""),
                Err(err) => {
                    let _ = app_c.emit(
                        "otoha-update-progress",
                        json!({
                            "kind": "catalog",
                            "target_id": "",
                            "stage": "error",
                            "mirror_name": "",
                            "downloaded_bytes": 0,
                            "total_bytes": 0,
                            "percent": 0.0,
                            "message": err.to_string(),
                        }),
                    );
                }
            }
            let _ = app_c.emit("otoha-state-changed", ());
            let _ = app_c.emit("otoha-updater-changed", ());
            sync_tray_async(&app_c).await;
        });
    }
    Ok(snap)
}

#[tauri::command]
pub async fn update_updater_settings(app: AppHandle, patch: Value) -> Result<Value, String> {
    let res = rpc_ok(
        json!({"type": "updater_update_settings", "patch": patch}),
        RPC_SHORT,
    )
    .await?;
    let snap = unwrap_snapshot(res)?;
    let _ = app.emit("otoha-updater-changed", ());
    sync_tray_async(&app).await;
    Ok(snap)
}

#[tauri::command]
pub async fn reset_telemetry_id(app: AppHandle) -> Result<Value, String> {
    let res = rpc_ok(json!({"type": "updater_reset_telemetry_id"}), RPC_SHORT).await?;
    let snap = unwrap_snapshot(res)?;
    let _ = app.emit("otoha-updater-changed", ());
    Ok(snap)
}

#[tauri::command]
pub async fn preview_telemetry_payload() -> Result<Value, String> {
    let res = rpc_ok(json!({"type": "updater_preview_telemetry"}), RPC_SHORT).await?;
    res.get("payload")
        .cloned()
        .ok_or_else(|| "守护进程未返回遥测预览载荷".to_owned())
}

#[tauri::command]
pub async fn check_updates_now(app: AppHandle) -> Result<Value, String> {
    let app_prog = app.clone();
    let res = ctl::rpc_stream(
        json!({
            "type": "updater_check_now",
            "force": true,
            "apply_auto": true,
            "stream": true,
        }),
        RPC_STREAM,
        move |ev| {
            let _ = app_prog.emit("otoha-update-progress", ev);
        },
    )
    .await;
    match res {
        Ok(val) => {
            let _ = app.emit("otoha-state-changed", ());
            let _ = app.emit("otoha-updater-changed", ());
            sync_tray_async(&app).await;
            unwrap_snapshot(val)
        }
        Err(e) => {
            let _ = app.emit("otoha-updater-changed", ());
            Err(e.to_string())
        }
    }
}

#[tauri::command]
pub async fn download_and_install_model(
    app: AppHandle,
    model_id: String,
    auto_switch: bool,
) -> Result<Value, String> {
    let app_prog = app.clone();
    let res = ctl::rpc_stream(
        json!({
            "type": "updater_download_model",
            "model_id": model_id,
            "auto_switch": auto_switch,
            "stream": true,
        }),
        RPC_STREAM,
        move |ev| {
            let _ = app_prog.emit("otoha-update-progress", ev);
        },
    )
    .await;
    match res {
        Ok(val) => {
            let _ = app.emit("otoha-state-changed", ());
            let _ = app.emit("otoha-updater-changed", ());
            sync_tray_async(&app).await;
            unwrap_snapshot(val)
        }
        Err(e) => {
            let _ = app.emit("otoha-updater-changed", ());
            Err(e.to_string())
        }
    }
}

#[tauri::command]
pub async fn rollback_previous_model(app: AppHandle) -> Result<Value, String> {
    let res = rpc_ok(json!({"type": "updater_rollback_model"}), RPC_MEDIUM).await?;
    let snap = unwrap_snapshot(res)?;
    let _ = app.emit("otoha-state-changed", ());
    let _ = app.emit("otoha-updater-changed", ());
    sync_tray_async(&app).await;
    Ok(snap)
}

#[tauri::command]
pub async fn unpin_model(app: AppHandle) -> Result<Value, String> {
    let res = rpc_ok(json!({"type": "updater_unpin_model"}), RPC_SHORT).await?;
    let snap = unwrap_snapshot(res)?;
    let _ = app.emit("otoha-updater-changed", ());
    Ok(snap)
}

#[tauri::command]
pub async fn download_app_update(app: AppHandle, version: String) -> Result<Value, String> {
    let app_prog = app.clone();
    let res = ctl::rpc_stream(
        json!({
            "type": "updater_download_app",
            "version": version,
            "stream": true,
        }),
        RPC_STREAM,
        move |ev| {
            let _ = app_prog.emit("otoha-update-progress", ev);
        },
    )
    .await;
    match res {
        Ok(val) => {
            let _ = app.emit("otoha-updater-changed", ());
            sync_tray_async(&app).await;
            unwrap_snapshot(val)
        }
        Err(e) => {
            let _ = app.emit("otoha-updater-changed", ());
            Err(e.to_string())
        }
    }
}

#[tauri::command]
pub async fn apply_app_update(app: AppHandle, version: String) -> Result<Value, String> {
    let res = rpc_ok(
        json!({
            "type": "updater_apply_app",
            "version": version,
            "relaunch_studio": true,
        }),
        Duration::from_secs(300),
    )
    .await?;
    let app_exit = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        app_exit.exit(0);
    });
    Ok(res)
}

#[tauri::command]
pub async fn dismiss_announcement(app: AppHandle, id: String) -> Result<Value, String> {
    let res = rpc_ok(
        json!({"type": "updater_dismiss_announcement", "id": id}),
        RPC_SHORT,
    )
    .await?;
    let snap = unwrap_snapshot(res)?;
    let _ = app.emit("otoha-updater-changed", ());
    Ok(snap)
}

pub(crate) fn validate_external_url(url: &str) -> Result<&str, String> {
    let trimmed = url.trim();
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return Err("仅允许打开合法的 https:// 外部链接".to_owned());
    };
    if trimmed.len() > 1024
        || rest.is_empty()
        || rest.starts_with('/')
        || rest.starts_with('?')
        || rest.starts_with('#')
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("仅允许打开合法的 https:// 外部链接".to_owned());
    }
    Ok(trimmed)
}

#[tauri::command]
pub async fn open_external_url(url: String) -> Result<Value, String> {
    let trimmed = validate_external_url(&url)?;
    #[cfg(target_os = "macos")]
    let mut child = std::process::Command::new("open")
        .arg(trimmed)
        .spawn()
        .map_err(|e| format!("无法调用 open 打开链接：{e}"))?;
    #[cfg(windows)]
    let mut child = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", trimmed])
        .spawn()
        .map_err(|e| format!("无法打开外部链接：{e}"))?;
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut child = std::process::Command::new("xdg-open")
        .arg(trimmed)
        .spawn()
        .map_err(|e| format!("无法调用 xdg-open 打开链接：{e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(json!({ "ok": true }))
}

const MAX_SHARE_CARD_BYTES: usize = 8 * 1024 * 1024;
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

fn validate_share_card_payload(filename: &str, bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() || bytes.len() > MAX_SHARE_CARD_BYTES {
        return Err("分享卡片体积超出允许范围（需在 1 B 至 8 MiB 之间）".to_owned());
    }
    if filename.len() < 5
        || filename.len() > 120
        || filename.starts_with('.')
        || filename.contains("..")
        || !filename
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
    {
        return Err("分享卡片文件名包含非法字符".to_owned());
    }
    if filename.ends_with(".png") {
        if !bytes.starts_with(PNG_MAGIC) {
            return Err("PNG 文件头校验失败".to_owned());
        }
    } else if filename.ends_with(".svg") {
        let text = std::str::from_utf8(bytes).map_err(|_| "SVG 内容不是合法 UTF-8".to_owned())?;
        if !text.trim_start().starts_with("<svg") {
            return Err("SVG 文件头校验失败".to_owned());
        }
    } else {
        return Err("仅允许导出 .png 或 .svg 分享卡片".to_owned());
    }
    Ok(())
}

fn resolve_share_card_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let base = app
        .path()
        .picture_dir()
        .or_else(|_| app.path().download_dir())
        .or_else(|_| app.path().home_dir())
        .map_err(|e| format!("无法定位系统图片或下载目录：{e}"))?;
    Ok(base.join("Otoha"))
}

fn write_unique_share_card(dir: &Path, filename: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    validate_share_card_payload(filename, bytes)?;
    fs::create_dir_all(dir).map_err(|e| format!("创建分享卡片目录失败：{e}"))?;

    let (stem, ext) = filename
        .rsplit_once('.')
        .ok_or_else(|| "缺少文件扩展名".to_owned())?;

    for idx in 1u32..=999 {
        let cand_name = if idx == 1 {
            filename.to_owned()
        } else {
            format!("{stem}-{idx}.{ext}")
        };
        let target = dir.join(&cand_name);
        match OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                    let _ = fs::remove_file(&target);
                    return Err(format!("写入分享卡片文件失败：{e}"));
                }
                return Ok(target);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("创建分享卡片文件失败：{e}")),
        }
    }
    Err("目标目录同名分享卡片数量过多，请清理后重试".to_owned())
}

#[tauri::command]
pub async fn save_share_card_file(
    app: AppHandle,
    filename: String,
    bytes: Vec<u8>,
) -> Result<Value, String> {
    let dir = resolve_share_card_dir(&app)?;
    let saved = tauri::async_runtime::spawn_blocking(move || {
        write_unique_share_card(&dir, &filename, &bytes)
    })
    .await
    .map_err(|e| format!("后台保存任务异常：{e}"))??;
    Ok(json!({
        "ok": true,
        "path": saved.to_string_lossy(),
        "dir": saved.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
    }))
}

#[tauri::command]
pub async fn open_share_card_dir(app: AppHandle) -> Result<Value, String> {
    let dir = resolve_share_card_dir(&app)?;
    fs::create_dir_all(&dir).map_err(|e| format!("创建分享卡片目录失败：{e}"))?;
    open_local_dir(&dir)?;
    Ok(json!({ "ok": true, "dir": dir.to_string_lossy() }))
}

fn open_local_dir(dir: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut child = std::process::Command::new("open")
        .arg(dir)
        .spawn()
        .map_err(|e| format!("无法打开访达：{e}"))?;
    #[cfg(windows)]
    let mut child = std::process::Command::new("explorer")
        .arg(dir)
        .spawn()
        .map_err(|e| format!("无法打开资源管理器：{e}"))?;
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut child = std::process::Command::new("xdg-open")
        .arg(dir)
        .spawn()
        .map_err(|e| format!("无法打开文件管理器：{e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[tauri::command]
pub async fn get_trace_status() -> Result<Value, String> {
    rpc_ok(json!({"type": "get_trace_status"}), RPC_SHORT).await
}

#[tauri::command]
pub async fn validate_trace_public_key(armored_key: String) -> Result<Value, String> {
    rpc_ok(
        json!({"type": "validate_trace_public_key", "armored_key": armored_key}),
        RPC_SHORT,
    )
    .await
}

#[tauri::command]
pub async fn validate_trace_public_key_bytes(bytes: Vec<u8>) -> Result<Value, String> {
    if bytes.is_empty() || bytes.len() > 256 * 1024 {
        return Err("OpenPGP 公钥文件体积超出允许范围（需在 1 B 至 256 KiB 之间）".to_owned());
    }
    let armored = String::from_utf8(bytes)
        .map_err(|_| "请导入 ASCII Armored 格式的 OpenPGP 公钥（.asc / .pub）".to_owned())?;
    rpc_ok(
        json!({"type": "validate_trace_public_key", "armored_key": armored}),
        RPC_SHORT,
    )
    .await
}

#[tauri::command]
pub async fn flush_trace_now(app: AppHandle) -> Result<Value, String> {
    let res = rpc_ok(json!({"type": "flush_trace_now"}), RPC_MEDIUM).await?;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn clear_trace_data(app: AppHandle) -> Result<Value, String> {
    let res = rpc_ok(json!({"type": "clear_trace_data"}), RPC_MEDIUM).await?;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn open_trace_dir() -> Result<Value, String> {
    let st = rpc_ok(json!({"type": "get_trace_status"}), RPC_SHORT).await?;
    let raw_dir = st["status"]["storage_dir"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "无法解析本机加密诊断密文目录路径".to_owned())?;
    let dir = PathBuf::from(raw_dir);
    if let Ok(meta) = fs::symlink_metadata(&dir)
        && meta.file_type().is_symlink()
    {
        return Err("拒绝打开符号链接目录".to_owned());
    }
    fs::create_dir_all(&dir).map_err(|e| format!("创建密文目录失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    open_local_dir(&dir)?;
    Ok(json!({ "ok": true, "dir": dir.to_string_lossy() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn share_card_validation_and_unique_save_work() {
        let valid_png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        let valid_svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>";

        assert!(validate_share_card_payload("otoha-stats-30d.png", valid_png).is_ok());
        assert!(validate_share_card_payload("otoha-stats-30d.svg", valid_svg).is_ok());
        assert!(validate_share_card_payload("../evil.png", valid_png).is_err());
        assert!(validate_share_card_payload("a/b.png", valid_png).is_err());
        assert!(validate_share_card_payload("bad.exe", valid_png).is_err());
        assert!(validate_share_card_payload("fake.png", b"not-a-png").is_err());
        assert!(validate_share_card_payload("fake.svg", b"<html></html>").is_err());
        assert!(validate_share_card_payload("empty.png", b"").is_err());

        assert!(validate_external_url("https://github.com/sakura-madoromi/otoha-ime").is_ok());
        assert!(validate_external_url("  https://otoha-api.xyber-nova.space/docs  ").is_ok());
        assert!(validate_external_url("https://").is_err());
        assert!(validate_external_url("https:///path").is_err());
        assert!(validate_external_url("https://?q=1").is_err());
        assert!(validate_external_url("https://#frag").is_err());
        assert!(validate_external_url("https://example.com/a b").is_err());
        assert!(validate_external_url("https://example.com/\nfoo").is_err());
        assert!(validate_external_url("http://example.com").is_err());
        assert!(validate_external_url("file:///etc/passwd").is_err());

        let tmp = std::env::temp_dir().join(format!(
            "otoha_share_card_test_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let p1 = write_unique_share_card(&tmp, "otoha-stats.png", valid_png).unwrap();
        let p2 = write_unique_share_card(&tmp, "otoha-stats.png", valid_png).unwrap();
        assert_eq!(p1.file_name().unwrap(), "otoha-stats.png");
        assert_eq!(p2.file_name().unwrap(), "otoha-stats-2.png");
        assert_eq!(fs::read(&p1).unwrap(), valid_png);
        assert_eq!(fs::read(&p2).unwrap(), valid_png);

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let victim = tmp.join("victim.txt");
            fs::write(&victim, b"keep").unwrap();
            let link_path = tmp.join("otoha-stats-3.png");
            symlink(&victim, &link_path).unwrap();
            let p3 = write_unique_share_card(&tmp, "otoha-stats.png", valid_png).unwrap();
            assert_eq!(p3.file_name().unwrap(), "otoha-stats-4.png");
            assert_eq!(fs::read(&victim).unwrap(), b"keep");
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn merge_app_mode_overrides_preserves_other_entries() {
        let mut initial = serde_json::Map::new();
        initial.insert("firefox".to_owned(), json!("zh"));
        initial.insert("kitty".to_owned(), json!("en"));

        let added = merge_app_mode_overrides(Some(&initial), "code", "en").unwrap();
        assert_eq!(added.get("firefox").and_then(Value::as_str), Some("zh"));
        assert_eq!(added.get("kitty").and_then(Value::as_str), Some("en"));
        assert_eq!(added.get("code").and_then(Value::as_str), Some("en"));

        let removed = merge_app_mode_overrides(Some(&added), "kitty", "auto").unwrap();
        assert_eq!(removed.get("firefox").and_then(Value::as_str), Some("zh"));
        assert!(!removed.contains_key("kitty"));
        assert_eq!(removed.get("code").and_then(Value::as_str), Some("en"));

        assert!(merge_app_mode_overrides(Some(&added), " ", "en").is_err());
        assert!(merge_app_mode_overrides(Some(&added), "code", "invalid").is_err());
    }
}
