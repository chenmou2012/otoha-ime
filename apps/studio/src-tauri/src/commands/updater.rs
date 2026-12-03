//! 面向在线更新、签名目录、模型下载热切换、公告与匿名心跳的 Tauri 命令。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    ipc,
    tray::sync_tray,
    updater::{
        UpdaterService,
        platform::{launch_windows_uninstaller as platform_launch_uninstaller, open_https_url},
        types::{
            ConsentSubmission, HeartbeatPayload, UpdateProgressEvent, UpdaterSettingsPatch,
            UpdaterStateSnapshot,
        },
    },
    worker::{endpoint, query_runtime_identity, sync_remote_feature_flags_blocking},
};
use serde_json::{Value, json};
use std::{fs, sync::Arc, time::Duration};
use tauri::{AppHandle, Emitter, State};

async fn sync_tray_async(app: &AppHandle) {
    let app_h = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_h)).await;
}

/// 执行一轮完整的更新检测、远程特性开关同步、可选匿名心跳及自动模型热更新 / Windows 安装包预下载。
pub(crate) async fn perform_update_cycle(
    app: AppHandle,
    updater: Arc<UpdaterService>,
    force_manual: bool,
) -> Result<UpdaterStateSnapshot, String> {
    let (runtime_online, active_model_id, runtime_ver) =
        tauri::async_runtime::spawn_blocking(query_runtime_identity)
            .await
            .map_err(|e| e.to_string())?;

    let outcome = updater
        .check_now(&active_model_id, &runtime_ver, force_manual)
        .await
        .map_err(|e| e.to_string())?;

    // 若守护进程在线，立即同步已验签目录中的远程特性开关
    if runtime_online {
        let upd_ff = Arc::clone(&updater);
        let synced = tauri::async_runtime::spawn_blocking(move || {
            let ep = endpoint();
            sync_remote_feature_flags_blocking(&ep, &upd_ff)
        })
        .await
        .unwrap_or(false);
        if synced {
            let _ = app.emit("otoha-state-changed", ());
        }
    }

    let _ = app.emit("otoha-updater-changed", ());
    sync_tray_async(&app).await;

    // 命中可自动热更新的新模型且推理守护进程在线时，后台下载、校验并原子切换
    if runtime_online && let Some(model) = outcome.auto_model_target {
        let model_id = model.model_id.clone();
        let app_prog = app.clone();
        match updater
            .download_model_to_cache(&model_id, &runtime_ver, move |ev| {
                let _ = app_prog.emit("otoha-update-progress", ev);
            })
            .await
        {
            Ok((_entry, omp_path, busy_guard)) => {
                let _ = app.emit(
                    "otoha-update-progress",
                    UpdateProgressEvent {
                        kind: "model".to_owned(),
                        target_id: model_id.clone(),
                        stage: "importing".to_owned(),
                        mirror_name: String::new(),
                        downloaded_bytes: model.size_bytes,
                        total_bytes: model.size_bytes,
                        percent: 100.0,
                        message: format!("正在解包并热切换模型 {model_id}..."),
                    },
                );
                let ep = endpoint();
                let omp_str = omp_path.to_string_lossy().to_string();
                let mid_c = model_id.clone();
                let swap_res = tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
                    let imp = ipc::import_model(&ep, &omp_str).map_err(|e| e.to_string())?;
                    if !imp["ok"].as_bool().unwrap_or(false) {
                        return Err(imp["error"]
                            .as_str()
                            .unwrap_or("导入模型失败")
                            .to_owned());
                    }
                    let sw = ipc::switch_model(&ep, &mid_c).map_err(|e| e.to_string())?;
                    if !sw["ok"].as_bool().unwrap_or(false) {
                        return Err(sw["error"]
                            .as_str()
                            .unwrap_or("热切换模型失败")
                            .to_owned());
                    }
                    Ok(())
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);

                let _ = fs::remove_file(&omp_path);
                drop(busy_guard);
                match swap_res {
                    Ok(()) => {
                        updater.record_auto_model_swap(
                            (!active_model_id.is_empty()).then_some(active_model_id.clone()),
                            &model_id,
                        );
                        let _ = app.emit(
                            "otoha-update-progress",
                            UpdateProgressEvent {
                                kind: "model".to_owned(),
                                target_id: model_id.clone(),
                                stage: "done".to_owned(),
                                mirror_name: String::new(),
                                downloaded_bytes: model.size_bytes,
                                total_bytes: model.size_bytes,
                                percent: 100.0,
                                message: format!("已自动热更新至模型 {model_id}"),
                            },
                        );
                        let _ = app.emit("otoha-state-changed", ());
                        let _ = app.emit("otoha-updater-changed", ());
                        sync_tray_async(&app).await;
                    }
                    Err(e) => {
                        updater.record_auto_model_failure(&model_id, &e);
                        let _ = app.emit(
                            "otoha-update-progress",
                            UpdateProgressEvent {
                                kind: "model".to_owned(),
                                target_id: model_id.clone(),
                                stage: "error".to_owned(),
                                mirror_name: String::new(),
                                downloaded_bytes: 0,
                                total_bytes: model.size_bytes,
                                percent: 0.0,
                                message: format!("自动更新模型 {model_id} 失败：{e}"),
                            },
                        );
                        let _ = app.emit("otoha-updater-changed", ());
                    }
                }
            }
            Err(e) => {
                updater.record_auto_model_failure(&model_id, &e.to_string());
                let _ = app.emit(
                    "otoha-update-progress",
                    UpdateProgressEvent {
                        kind: "model".to_owned(),
                        target_id: model_id.clone(),
                        stage: "error".to_owned(),
                        mirror_name: String::new(),
                        downloaded_bytes: 0,
                        total_bytes: model.size_bytes,
                        percent: 0.0,
                        message: format!("自动下载模型 {model_id} 失败：{e}"),
                    },
                );
                let _ = app.emit("otoha-updater-changed", ());
            }
        }
    }

    // Windows 端若允许后台预下载程序安装包，静默下载并校验，待用户确认后提权安装
    if let Some((rel, asset)) = outcome.auto_app_target {
        let app_prog = app.clone();
        match updater
            .download_app_installer(&rel.version, move |ev| {
                let _ = app_prog.emit("otoha-update-progress", ev);
            })
            .await
        {
            Ok(_) => {
                let _ = app.emit(
                    "otoha-update-progress",
                    UpdateProgressEvent {
                        kind: "app".to_owned(),
                        target_id: rel.version.clone(),
                        stage: "done".to_owned(),
                        mirror_name: String::new(),
                        downloaded_bytes: asset.size_bytes,
                        total_bytes: asset.size_bytes,
                        percent: 100.0,
                        message: format!("v{} 安装包已下载并校验就绪", rel.version),
                    },
                );
                let _ = app.emit("otoha-updater-changed", ());
                sync_tray_async(&app).await;
            }
            Err(e) => {
                let _ = app.emit(
                    "otoha-update-progress",
                    UpdateProgressEvent {
                        kind: "app".to_owned(),
                        target_id: rel.version.clone(),
                        stage: "error".to_owned(),
                        mirror_name: String::new(),
                        downloaded_bytes: 0,
                        total_bytes: asset.size_bytes,
                        percent: 0.0,
                        message: format!("预下载 v{} 安装包失败：{e}", rel.version),
                    },
                );
                let _ = app.emit("otoha-updater-changed", ());
            }
        }
    }

    Ok(updater.snapshot())
}

#[tauri::command]
pub async fn get_updater_state(
    updater: State<'_, Arc<UpdaterService>>,
) -> Result<UpdaterStateSnapshot, String> {
    Ok(updater.snapshot())
}

#[tauri::command]
pub async fn submit_network_consent(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
    consent: ConsentSubmission,
) -> Result<UpdaterStateSnapshot, String> {
    let snap = updater.submit_consent(consent).map_err(|e| e.to_string())?;
    let _ = app.emit("otoha-updater-changed", ());
    if snap.settings.update_check_enabled && snap.endpoint_configured {
        let app_c = app.clone();
        let upd_c = Arc::clone(&updater);
        tauri::async_runtime::spawn(async move {
            let _ = perform_update_cycle(app_c, upd_c, false).await;
        });
    }
    Ok(snap)
}

#[tauri::command]
pub async fn update_updater_settings(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
    patch: UpdaterSettingsPatch,
) -> Result<UpdaterStateSnapshot, String> {
    let snap = updater.update_settings(patch).map_err(|e| e.to_string())?;
    let _ = app.emit("otoha-updater-changed", ());
    sync_tray_async(&app).await;
    Ok(snap)
}

#[tauri::command]
pub async fn reset_telemetry_id(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
) -> Result<UpdaterStateSnapshot, String> {
    let snap = updater.reset_telemetry_id().map_err(|e| e.to_string())?;
    let _ = app.emit("otoha-updater-changed", ());
    Ok(snap)
}

#[tauri::command]
pub async fn preview_telemetry_payload(
    updater: State<'_, Arc<UpdaterService>>,
) -> Result<HeartbeatPayload, String> {
    let (_online, active_model_id, _rt) =
        tauri::async_runtime::spawn_blocking(query_runtime_identity)
            .await
            .map_err(|e| e.to_string())?;
    Ok(updater.preview_telemetry_payload(&active_model_id))
}

#[tauri::command]
pub async fn check_updates_now(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
) -> Result<UpdaterStateSnapshot, String> {
    perform_update_cycle(app, Arc::clone(&updater), true).await
}

#[tauri::command]
pub async fn download_and_install_model(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
    model_id: String,
    auto_switch: bool,
) -> Result<UpdaterStateSnapshot, String> {
    let (online, _active_mid, runtime_ver) =
        tauri::async_runtime::spawn_blocking(query_runtime_identity)
            .await
            .map_err(|e| e.to_string())?;
    if !online {
        return Err("OtohaRuntime 后台离线，请先启动或重启后台服务后再安装模型".to_owned());
    }

    let app_prog = app.clone();
    let (entry, omp_path, busy_guard) = updater
        .download_model_to_cache(&model_id, &runtime_ver, move |ev| {
            let _ = app_prog.emit("otoha-update-progress", ev);
        })
        .await
        .map_err(|e| e.to_string())?;

    let _ = app.emit(
        "otoha-update-progress",
        UpdateProgressEvent {
            kind: "model".to_owned(),
            target_id: model_id.clone(),
            stage: "importing".to_owned(),
            mirror_name: String::new(),
            downloaded_bytes: entry.size_bytes,
            total_bytes: entry.size_bytes,
            percent: 100.0,
            message: format!("正在解包并校验 {}...", entry.display_name),
        },
    );

    let ep = endpoint();
    let omp_str = omp_path.to_string_lossy().to_string();
    let mid_c = model_id.clone();
    let join_res = tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let imp = ipc::import_model(&ep, &omp_str).map_err(|e| e.to_string())?;
        if !imp["ok"].as_bool().unwrap_or(false) {
            return Err(imp["error"].as_str().unwrap_or("导入模型失败").to_owned());
        }
        if auto_switch {
            let sw = ipc::switch_model(&ep, &mid_c).map_err(|e| e.to_string())?;
            if !sw["ok"].as_bool().unwrap_or(false) {
                return Err(sw["error"].as_str().unwrap_or("启用模型失败").to_owned());
            }
        }
        Ok(())
    })
    .await;

    let _ = fs::remove_file(&omp_path);
    drop(busy_guard);
    join_res.map_err(|e| e.to_string())??;

    if auto_switch {
        updater.note_manual_model_switch(&model_id);
    }
    let _ = app.emit(
        "otoha-update-progress",
        UpdateProgressEvent {
            kind: "model".to_owned(),
            target_id: model_id.clone(),
            stage: "done".to_owned(),
            mirror_name: String::new(),
            downloaded_bytes: entry.size_bytes,
            total_bytes: entry.size_bytes,
            percent: 100.0,
            message: if auto_switch {
                format!("模型 {} 已安装并热激活", entry.display_name)
            } else {
                format!("模型 {} 已安装至本地仓库", entry.display_name)
            },
        },
    );
    let _ = app.emit("otoha-state-changed", ());
    let _ = app.emit("otoha-updater-changed", ());
    sync_tray_async(&app).await;
    Ok(updater.snapshot())
}

#[tauri::command]
pub async fn rollback_previous_model(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
) -> Result<UpdaterStateSnapshot, String> {
    let prev = updater
        .snapshot()
        .settings
        .previous_model_id
        .ok_or_else(|| "没有可回滚的上一版本模型记录".to_owned())?;
    let ep = endpoint();
    let prev_c = prev.clone();
    let sw = tauri::async_runtime::spawn_blocking(move || ipc::switch_model(&ep, &prev_c))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    if !sw["ok"].as_bool().unwrap_or(false) {
        return Err(sw["error"].as_str().unwrap_or("回滚模型失败").to_owned());
    }
    updater.note_manual_model_switch(&prev);
    let _ = app.emit("otoha-state-changed", ());
    let _ = app.emit("otoha-updater-changed", ());
    sync_tray_async(&app).await;
    Ok(updater.snapshot())
}

#[tauri::command]
pub async fn unpin_model(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
) -> Result<UpdaterStateSnapshot, String> {
    let snap = updater.unpin_model().map_err(|e| e.to_string())?;
    let _ = app.emit("otoha-updater-changed", ());
    Ok(snap)
}

#[tauri::command]
pub async fn download_app_update(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
    version: String,
) -> Result<UpdaterStateSnapshot, String> {
    let app_prog = app.clone();
    let staged = updater
        .download_app_installer(&version, move |ev| {
            let _ = app_prog.emit("otoha-update-progress", ev);
        })
        .await
        .map_err(|e| e.to_string())?;
    let _ = app.emit(
        "otoha-update-progress",
        UpdateProgressEvent {
            kind: "app".to_owned(),
            target_id: staged.version.clone(),
            stage: "done".to_owned(),
            mirror_name: String::new(),
            downloaded_bytes: staged.size_bytes,
            total_bytes: staged.size_bytes,
            percent: 100.0,
            message: format!("v{} 安装包已下载并完成校验", staged.version),
        },
    );
    let _ = app.emit("otoha-updater-changed", ());
    sync_tray_async(&app).await;
    Ok(updater.snapshot())
}

#[tauri::command]
pub async fn apply_windows_app_update(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
    version: String,
) -> Result<Value, String> {
    updater
        .apply_staged_windows_update(&version)
        .map_err(|e| e.to_string())?;
    // 升级程序拉起后主动退出 Studio，避免安装包等待强杀文件句柄
    let app_exit = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        app_exit.exit(0);
    });
    Ok(json!({ "ok": true, "message": "已启动 Windows 安装升级程序" }))
}

#[tauri::command]
pub async fn launch_windows_uninstaller(app: AppHandle) -> Result<Value, String> {
    platform_launch_uninstaller().map_err(|e| e.to_string())?;
    let app_exit = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        app_exit.exit(0);
    });
    Ok(json!({ "ok": true, "message": "已拉起 Otoha Windows 卸载程序" }))
}

#[tauri::command]
pub async fn dismiss_announcement(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
    id: String,
) -> Result<UpdaterStateSnapshot, String> {
    let snap = updater
        .dismiss_announcement(&id)
        .map_err(|e| e.to_string())?;
    let _ = app.emit("otoha-updater-changed", ());
    Ok(snap)
}

#[tauri::command]
pub async fn open_external_url(url: String) -> Result<Value, String> {
    open_https_url(&url).map_err(|e| e.to_string())?;
    Ok(json!({ "ok": true }))
}
