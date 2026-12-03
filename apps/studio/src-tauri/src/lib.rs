//! Otoha Studio Tauri 2 主后端入口：应用初始化、后台巡检与命令注册。
//!
//! 许可证：GPL-3.0-or-later

pub mod ipc;
pub mod runtime_guard;
pub mod updater;

mod commands;
mod tray;
mod weasel;
mod worker;

use crate::{
    commands::updater::perform_update_cycle,
    tray::{setup_tray, sync_tray},
    updater::UpdaterService,
    worker::{endpoint, sync_remote_feature_flags_blocking},
};
use std::{sync::Arc, time::Duration};
use tauri::{Emitter, Manager};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let start_minimized = std::env::args().any(|a| a == "--minimized");
    let updater = Arc::new(UpdaterService::new().expect("初始化 Otoha 更新服务失败"));

    tauri::Builder::default()
        .manage(updater.clone())
        .setup(move |app| {
            if start_minimized
                && let Some(win) = app.get_webview_window("main")
            {
                let _ = win.hide();
            }

            // 后台周期性更新与特性开关检测循环：启动 30 秒后首检，其后每 10 分钟轮询一次（带 ETag 304 协商）；未获用户同意前不发起请求。
            {
                let app_bg = app.handle().clone();
                let upd_bg = updater.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    loop {
                        if upd_bg.is_update_check_allowed() {
                            let _ = perform_update_cycle(app_bg.clone(), upd_bg.clone(), false).await;
                        }
                        tokio::time::sleep(Duration::from_secs(10 * 60)).await;
                    }
                });
            }

            setup_tray(app)?;

            // 启动阶段跨平台巡检 otoha-runtime：离线时自动拉起，连续失败超过 3 次触发系统通知；就绪后立即同步远程特性开关。
            {
                let handle = app.handle().clone();
                let upd_boot = updater.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let ep = endpoint();
                    let outcome = runtime_guard::ensure_runtime_on_startup_blocking(&ep);
                    let flag_synced = matches!(
                        outcome,
                        runtime_guard::BootstrapOutcome::AlreadyOnline
                            | runtime_guard::BootstrapOutcome::Started { .. }
                    ) && sync_remote_feature_flags_blocking(&ep, &upd_boot);
                    match outcome {
                        runtime_guard::BootstrapOutcome::AlreadyOnline if !flag_synced => {}
                        _ => {
                            sync_tray(&handle);
                            let _ = handle.emit("otoha-state-changed", ());
                        }
                    }
                });
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            // 关闭窗口默认隐藏到系统托盘，保持后台状态同步。
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::runtime::get_status,
            commands::runtime::get_config,
            commands::runtime::update_config,
            commands::runtime::list_models,
            commands::runtime::switch_model,
            commands::runtime::import_model,
            commands::runtime::list_schemes,
            commands::runtime::get_custom_keymap,
            commands::runtime::save_custom_keymap,
            commands::runtime::get_user_phrases,
            commands::runtime::save_user_phrases,
            commands::runtime::import_user_phrases,
            commands::runtime::get_stats,
            commands::runtime::export_stats,
            commands::runtime::reset_stats,
            commands::runtime::run_diagnostics,
            commands::runtime::restart_worker,
            commands::runtime::load_studio_ui_prefs,
            commands::runtime::save_studio_ui_prefs,
            commands::runtime::refresh_tray,
            commands::updater::get_updater_state,
            commands::updater::submit_network_consent,
            commands::updater::update_updater_settings,
            commands::updater::reset_telemetry_id,
            commands::updater::preview_telemetry_payload,
            commands::updater::check_updates_now,
            commands::updater::download_and_install_model,
            commands::updater::rollback_previous_model,
            commands::updater::unpin_model,
            commands::updater::download_app_update,
            commands::updater::apply_windows_app_update,
            commands::updater::launch_windows_uninstaller,
            commands::updater::dismiss_announcement,
            commands::updater::open_external_url,
        ])
        .run(tauri::generate_context!())
        .expect("启动 Otoha Studio 桌面应用失败");
}
