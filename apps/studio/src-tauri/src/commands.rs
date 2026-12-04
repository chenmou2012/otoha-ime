//! Otoha Studio Tauri 命令纯透传层：全部非 UI 命令经 `otohactl` 子进程执行。
//!
//! 许可证：GPL-3.0-or-later

use crate::{ctl, prefs, tray::sync_tray};
use serde_json::{Value, json};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

async fn sync_tray_async(app: &AppHandle) {
    let app_h = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_h)).await;
}

async fn ctl_ok(args: &[&str], stdin_json: Option<&Value>) -> Result<Value, String> {
    let body = match stdin_json {
        Some(v) => Some(serde_json::to_string(v).map_err(|e| e.to_string())?),
        None => None,
    };
    ctl::run_json(args, body.as_deref())
        .await
        .map_err(|e| e.to_string())
}

/// 单次聚合获取引擎状态、配置、模型、方案、服务托管态、更新目录与遥测预览。
#[tauri::command]
pub async fn get_studio_snapshot() -> Result<Value, String> {
    ctl_ok(&["snapshot"], None).await
}

#[tauri::command]
pub async fn get_status() -> Result<Value, String> {
    ctl_ok(&["status"], None).await
}

#[tauri::command]
pub async fn get_config() -> Result<Value, String> {
    ctl_ok(&["config", "get"], None).await
}

#[tauri::command]
pub async fn update_config(app: AppHandle, patch: Value) -> Result<Value, String> {
    let res = ctl_ok(&["config", "patch", "--stdin"], Some(&patch)).await?;
    sync_tray_async(&app).await;
    Ok(res)
}

#[tauri::command]
pub async fn list_models() -> Result<Value, String> {
    ctl_ok(&["model", "list"], None).await
}

#[tauri::command]
pub async fn switch_model(app: AppHandle, model_id: String) -> Result<Value, String> {
    let res = ctl_ok(&["model", "switch", "--", &model_id], None).await?;
    let _ = app.emit("otoha-updater-changed", ());
    sync_tray_async(&app).await;
    Ok(res)
}

#[tauri::command]
pub async fn import_model(app: AppHandle, source_path: String) -> Result<Value, String> {
    let res = ctl_ok(&["model", "import", "--", &source_path], None).await?;
    let _ = app.emit("otoha-updater-changed", ());
    sync_tray_async(&app).await;
    Ok(res)
}

#[tauri::command]
pub async fn list_schemes() -> Result<Value, String> {
    ctl_ok(&["scheme", "list"], None).await
}

#[tauri::command]
pub async fn get_custom_keymap() -> Result<Value, String> {
    ctl_ok(&["scheme", "keymap", "get"], None).await
}

#[tauri::command]
pub async fn save_custom_keymap(app: AppHandle, keymap: Value) -> Result<Value, String> {
    let res = ctl_ok(&["scheme", "keymap", "set", "--stdin"], Some(&keymap)).await?;
    sync_tray_async(&app).await;
    Ok(res)
}

#[tauri::command]
pub async fn get_user_phrases() -> Result<Value, String> {
    ctl_ok(&["phrases", "list"], None).await
}

#[tauri::command]
pub async fn save_user_phrases(phrases: Value) -> Result<Value, String> {
    ctl_ok(&["phrases", "save", "--stdin"], Some(&phrases)).await
}

#[tauri::command]
pub async fn import_user_phrases(raw_text: String, merge: bool) -> Result<Value, String> {
    let args: &[&str] = if merge {
        &["phrases", "import", "--stdin", "--merge"]
    } else {
        &["phrases", "import", "--stdin"]
    };
    ctl::run_json(args, Some(&raw_text))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_stats(range: String) -> Result<Value, String> {
    ctl_ok(&["stats", "show", "--range", &range], None).await
}

#[tauri::command]
pub async fn export_stats(range: String, format: String) -> Result<Value, String> {
    ctl_ok(
        &["stats", "export", "--range", &range, "--format", &format],
        None,
    )
    .await
}

#[tauri::command]
pub async fn reset_stats() -> Result<Value, String> {
    ctl_ok(&["stats", "reset"], None).await
}

#[tauri::command]
pub async fn get_learning_status() -> Result<Value, String> {
    ctl_ok(&["learning", "status"], None).await
}

#[tauri::command]
pub async fn list_learned_entries(
    query: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<Value, String> {
    let mut args: Vec<String> = vec!["learning".into(), "list".into()];
    if let Some(q) = query.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) {
        args.push("--query".into());
        args.push(q);
    }
    if let Some(lim) = limit {
        args.push("--limit".into());
        args.push(lim.to_string());
    }
    if let Some(off) = offset {
        args.push("--offset".into());
        args.push(off.to_string());
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    ctl_ok(&refs, None).await
}

#[tauri::command]
pub async fn forget_learned_entry(
    app: AppHandle,
    pinyin_key: String,
    word: String,
) -> Result<Value, String> {
    let res = ctl_ok(&["learning", "forget", "--", &pinyin_key, &word], None).await?;
    sync_tray_async(&app).await;
    Ok(res)
}

#[tauri::command]
pub async fn clear_learning_data(app: AppHandle, include_stats: bool) -> Result<Value, String> {
    let args: &[&str] = if include_stats {
        &["learning", "clear", "--include-stats", "--yes"]
    } else {
        &["learning", "clear", "--yes"]
    };
    let res = ctl_ok(args, None).await?;
    sync_tray_async(&app).await;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn list_app_modes() -> Result<Value, String> {
    ctl_ok(&["learning", "app-modes", "list"], None).await
}

#[tauri::command]
pub async fn set_app_mode_override(
    app: AppHandle,
    target_app: String,
    mode: String,
) -> Result<Value, String> {
    let res = ctl_ok(&["learning", "app-modes", "set", "--", &target_app, &mode], None).await?;
    sync_tray_async(&app).await;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn reset_app_mode(app: AppHandle, target_app: Option<String>) -> Result<Value, String> {
    let res = if let Some(name) = target_app.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        ctl_ok(&["learning", "app-modes", "reset", "--", name], None).await?
    } else {
        ctl_ok(&["learning", "app-modes", "reset"], None).await?
    };
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
}

#[tauri::command]
pub async fn run_diagnostics() -> Result<Value, String> {
    ctl_ok(&["doctor"], None).await
}

#[tauri::command]
pub async fn restart_worker(app: AppHandle) -> Result<Value, String> {
    let res = ctl_ok(&["service", "restart"], None).await?;
    sync_tray_async(&app).await;
    let _ = app.emit("otoha-state-changed", ());
    Ok(res)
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
    ctl_ok(&["update", "status"], None).await
}

#[tauri::command]
pub async fn submit_network_consent(app: AppHandle, consent: Value) -> Result<Value, String> {
    let snap = ctl_ok(&["update", "consent", "--stdin"], Some(&consent)).await?;
    let _ = app.emit("otoha-updater-changed", ());
    if snap["settings"]["update_check_enabled"]
        .as_bool()
        .unwrap_or(false)
        && snap["endpoint_configured"].as_bool().unwrap_or(false)
    {
        let app_c = app.clone();
        tauri::async_runtime::spawn(async move {
            let app_prog = app_c.clone();
            if let Err(err) = ctl::run_json_stream(&["update", "run"], None, move |ev| {
                let _ = app_prog.emit("otoha-update-progress", ev);
            })
            .await
            {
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
            let _ = app_c.emit("otoha-state-changed", ());
            let _ = app_c.emit("otoha-updater-changed", ());
            sync_tray_async(&app_c).await;
        });
    }
    Ok(snap)
}

#[tauri::command]
pub async fn update_updater_settings(app: AppHandle, patch: Value) -> Result<Value, String> {
    let snap = ctl_ok(&["update", "settings", "--stdin"], Some(&patch)).await?;
    let _ = app.emit("otoha-updater-changed", ());
    sync_tray_async(&app).await;
    Ok(snap)
}

#[tauri::command]
pub async fn reset_telemetry_id(app: AppHandle) -> Result<Value, String> {
    let snap = ctl_ok(&["update", "telemetry", "reset-id"], None).await?;
    let _ = app.emit("otoha-updater-changed", ());
    Ok(snap)
}

#[tauri::command]
pub async fn preview_telemetry_payload() -> Result<Value, String> {
    ctl_ok(&["update", "telemetry", "preview"], None).await
}

#[tauri::command]
pub async fn check_updates_now(app: AppHandle) -> Result<Value, String> {
    let app_prog = app.clone();
    let res = ctl::run_json_stream(&["update", "run", "--force"], None, move |ev| {
        let _ = app_prog.emit("otoha-update-progress", ev);
    })
    .await;
    match res {
        Ok(snap) => {
            let _ = app.emit("otoha-state-changed", ());
            let _ = app.emit("otoha-updater-changed", ());
            sync_tray_async(&app).await;
            Ok(snap)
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
    let args: Vec<&str> = if auto_switch {
        vec!["model", "install", &model_id]
    } else {
        vec!["model", "install", &model_id, "--no-switch"]
    };
    let app_prog = app.clone();
    let res = ctl::run_json_stream(&args, None, move |ev| {
        let _ = app_prog.emit("otoha-update-progress", ev);
    })
    .await;
    match res {
        Ok(snap) => {
            let _ = app.emit("otoha-state-changed", ());
            let _ = app.emit("otoha-updater-changed", ());
            sync_tray_async(&app).await;
            Ok(snap)
        }
        Err(e) => {
            let _ = app.emit("otoha-updater-changed", ());
            Err(e.to_string())
        }
    }
}

#[tauri::command]
pub async fn rollback_previous_model(app: AppHandle) -> Result<Value, String> {
    let snap = ctl_ok(&["model", "rollback"], None).await?;
    let _ = app.emit("otoha-state-changed", ());
    let _ = app.emit("otoha-updater-changed", ());
    sync_tray_async(&app).await;
    Ok(snap)
}

#[tauri::command]
pub async fn unpin_model(app: AppHandle) -> Result<Value, String> {
    let snap = ctl_ok(&["model", "unpin"], None).await?;
    let _ = app.emit("otoha-updater-changed", ());
    Ok(snap)
}

#[tauri::command]
pub async fn download_app_update(app: AppHandle, version: String) -> Result<Value, String> {
    let app_prog = app.clone();
    let res = ctl::run_json_stream(&["update", "download-app", &version], None, move |ev| {
        let _ = app_prog.emit("otoha-update-progress", ev);
    })
    .await;
    match res {
        Ok(snap) => {
            let _ = app.emit("otoha-updater-changed", ());
            sync_tray_async(&app).await;
            Ok(snap)
        }
        Err(e) => {
            let _ = app.emit("otoha-updater-changed", ());
            Err(e.to_string())
        }
    }
}

#[tauri::command]
pub async fn apply_windows_app_update(app: AppHandle, version: String) -> Result<Value, String> {
    let res = ctl_ok(
        &["update", "apply", &version, "--relaunch-studio"],
        None,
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
pub async fn launch_windows_uninstaller(app: AppHandle) -> Result<Value, String> {
    let res = ctl_ok(&["service", "uninstall-app"], None).await?;
    let app_exit = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        app_exit.exit(0);
    });
    Ok(res)
}

#[tauri::command]
pub async fn dismiss_announcement(app: AppHandle, id: String) -> Result<Value, String> {
    let snap = ctl_ok(&["update", "dismiss-announcement", &id], None).await?;
    let _ = app.emit("otoha-updater-changed", ());
    Ok(snap)
}

#[tauri::command]
pub async fn open_external_url(url: String) -> Result<Value, String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://")
        || trimmed.len() > 1024
        || trimmed.chars().any(char::is_control)
    {
        return Err("仅允许打开合法的 https:// 外部链接".to_owned());
    }
    #[cfg(windows)]
    {
        use std::{os::windows::ffi::OsStrExt, ptr};
        use windows_sys::Win32::UI::{
            Shell::ShellExecuteW,
            WindowsAndMessaging::SW_SHOWNORMAL,
        };
        let to_w = |s: &str| -> Vec<u16> {
            std::ffi::OsStr::new(s)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        };
        let w_open = to_w("open");
        let w_url = to_w(trimmed);
        let rc = unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                w_open.as_ptr(),
                w_url.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if (rc as isize) <= 32 {
            return Err(format!("打开链接失败（错误码 {}）", rc as isize));
        }
    }
    #[cfg(target_os = "macos")]
    {
        let mut child = std::process::Command::new("open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| format!("无法调用 open 打开链接：{e}"))?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let mut child = std::process::Command::new("xdg-open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| format!("无法调用 xdg-open 打开链接：{e}"))?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    Ok(json!({ "ok": true }))
}
