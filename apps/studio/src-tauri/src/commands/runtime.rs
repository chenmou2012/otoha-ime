//! 面向本地 `otoha-runtime` 引擎与 Studio 本地界面的 Tauri 命令。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    ipc,
    tray::sync_tray,
    updater::UpdaterService,
    worker::{endpoint, restart_worker_blocking, studio_ui_prefs_path},
};
#[cfg(windows)]
use crate::weasel::sync_windows_weasel_style;
use anyhow::Result as AnyhowResult;
use serde_json::{Value, json};
use std::{fs, sync::Arc};
use tauri::{AppHandle, Emitter, State};

async fn run_ipc<F>(f: F) -> Result<Value, String>
where
    F: FnOnce(&str) -> AnyhowResult<Value> + Send + 'static,
{
    let ep = endpoint();
    tauri::async_runtime::spawn_blocking(move || f(&ep))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

async fn sync_tray_async(app: &AppHandle) {
    let app_h = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_h)).await;
}

#[tauri::command]
pub async fn get_status() -> Result<Value, String> {
    run_ipc(ipc::get_status).await
}

#[tauri::command]
pub async fn get_config() -> Result<Value, String> {
    run_ipc(ipc::get_config).await
}

#[tauri::command]
pub async fn update_config(app: AppHandle, patch: Value) -> Result<Value, String> {
    #[cfg(windows)]
    let should_sync_weasel =
        patch.get("inline_preedit").is_some() || patch.get("candidate_nav_mode").is_some();
    let res = run_ipc(move |ep| ipc::update_config(ep, patch)).await?;
    #[cfg(windows)]
    if should_sync_weasel {
        let cfg_val = res.get("config").cloned();
        drop(tauri::async_runtime::spawn_blocking(move || {
            if let Some(cfg) = cfg_val {
                let inline_preedit = cfg["inline_preedit"].as_bool().unwrap_or(false);
                let horizontal =
                    cfg["candidate_nav_mode"].as_str().unwrap_or("horizontal") != "vertical";
                sync_windows_weasel_style(inline_preedit, horizontal);
            }
        }));
    }
    sync_tray_async(&app).await;
    Ok(res)
}

#[tauri::command]
pub async fn list_models() -> Result<Value, String> {
    run_ipc(ipc::list_models).await
}

#[tauri::command]
pub async fn switch_model(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
    model_id: String,
) -> Result<Value, String> {
    let mid_for_pin = model_id.clone();
    let res = run_ipc(move |ep| ipc::switch_model(ep, &model_id)).await?;
    if res["ok"].as_bool().unwrap_or(false) {
        updater.note_manual_model_switch(&mid_for_pin);
        let _ = app.emit("otoha-updater-changed", ());
    }
    sync_tray_async(&app).await;
    Ok(res)
}

#[tauri::command]
pub async fn import_model(app: AppHandle, source_path: String) -> Result<Value, String> {
    let res = run_ipc(move |ep| ipc::import_model(ep, &source_path)).await?;
    sync_tray_async(&app).await;
    Ok(res)
}

#[tauri::command]
pub async fn list_schemes() -> Result<Value, String> {
    run_ipc(ipc::list_schemes).await
}

#[tauri::command]
pub async fn get_custom_keymap() -> Result<Value, String> {
    run_ipc(ipc::get_custom_keymap).await
}

#[tauri::command]
pub async fn save_custom_keymap(app: AppHandle, keymap: Value) -> Result<Value, String> {
    let res = run_ipc(move |ep| ipc::save_custom_keymap(ep, keymap)).await?;
    sync_tray_async(&app).await;
    Ok(res)
}

#[tauri::command]
pub async fn get_user_phrases() -> Result<Value, String> {
    run_ipc(ipc::get_user_phrases).await
}

#[tauri::command]
pub async fn save_user_phrases(phrases: Value) -> Result<Value, String> {
    run_ipc(move |ep| ipc::save_user_phrases(ep, phrases)).await
}

#[tauri::command]
pub async fn import_user_phrases(raw_text: String, merge: bool) -> Result<Value, String> {
    run_ipc(move |ep| ipc::import_user_phrases(ep, &raw_text, merge)).await
}

#[tauri::command]
pub async fn get_stats(range: String) -> Result<Value, String> {
    run_ipc(move |ep| ipc::get_stats(ep, &range)).await
}

#[tauri::command]
pub async fn export_stats(range: String, format: String) -> Result<Value, String> {
    run_ipc(move |ep| ipc::export_stats(ep, &range, &format)).await
}

#[tauri::command]
pub async fn reset_stats() -> Result<Value, String> {
    run_ipc(ipc::reset_stats).await
}

#[tauri::command]
pub async fn run_diagnostics() -> Result<Value, String> {
    run_ipc(ipc::run_diagnostics).await
}

#[tauri::command]
pub async fn restart_worker(app: AppHandle) -> Result<Value, String> {
    let message = tauri::async_runtime::spawn_blocking(restart_worker_blocking)
        .await
        .map_err(|e| e.to_string())??;
    sync_tray_async(&app).await;
    Ok(json!({ "ok": true, "message": message }))
}

#[tauri::command]
pub async fn load_studio_ui_prefs() -> Result<Value, String> {
    let path = studio_ui_prefs_path();
    tauri::async_runtime::spawn_blocking(move || {
        let Ok(bytes) = fs::read(&path) else {
            return Ok(json!(null));
        };
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn save_studio_ui_prefs(prefs: Value) -> Result<Value, String> {
    let path = studio_ui_prefs_path();
    tauri::async_runtime::spawn_blocking(move || -> Result<Value, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("json.new");
        let mut data = serde_json::to_vec_pretty(&prefs).map_err(|e| e.to_string())?;
        data.push(b'\n');
        fs::write(&tmp, &data).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
        Ok(json!({ "ok": true }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn refresh_tray(app: AppHandle) {
    sync_tray_async(&app).await;
}
