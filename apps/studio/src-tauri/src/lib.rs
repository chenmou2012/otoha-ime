//! Otoha Studio Tauri 2 主后端入口：零网络依赖的纯薄 GUI 外壳，控制面逻辑统一委托 `otohactl`。
//!
//! 许可证：GPL-3.0-or-later

pub mod ctl;
pub mod prefs;

mod commands;
mod tray;

use crate::tray::{setup_tray, sync_tray};
use tauri::{Emitter, Manager};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let start_minimized = std::env::args().any(|a| a == "--minimized");

    tauri::Builder::default()
        .setup(move |app| {
            if start_minimized
                && let Some(win) = app.get_webview_window("main")
            {
                let _ = win.hide();
            }

            setup_tray(app)?;

            // 启动阶段委托 `otohactl service ensure` 保障本地推理引擎在线，不再维护独立后台轮询循环
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let _ = ctl::run_json(&["service", "ensure"], None).await;
                    let h2 = handle.clone();
                    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&h2)).await;
                    let _ = handle.emit("otoha-state-changed", ());
                });
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            // 默认关闭窗口直接退出释放 WebView 内存；仅在用户开启「最小化到系统托盘」时隐藏至托盘
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && prefs::should_minimize_to_tray()
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_studio_snapshot,
            commands::get_status,
            commands::get_config,
            commands::update_config,
            commands::list_models,
            commands::switch_model,
            commands::import_model,
            commands::list_lexicon_packs,
            commands::import_lexicon_pack,
            commands::download_lexicon_pack,
            commands::remove_lexicon_pack,
            commands::list_rule_packs,
            commands::import_rule_pack,
            commands::download_rule_pack,
            commands::remove_rule_pack,
            commands::list_schemes,
            commands::get_custom_keymap,
            commands::save_custom_keymap,
            commands::get_user_phrases,
            commands::save_user_phrases,
            commands::import_user_phrases,
            commands::get_stats,
            commands::export_stats,
            commands::reset_stats,
            commands::get_learning_status,
            commands::list_learned_entries,
            commands::forget_learned_entry,
            commands::clear_learning_data,
            commands::list_app_modes,
            commands::set_app_mode_override,
            commands::reset_app_mode,
            commands::run_diagnostics,
            commands::restart_worker,
            commands::load_studio_ui_prefs,
            commands::save_studio_ui_prefs,
            commands::refresh_tray,
            commands::get_updater_state,
            commands::submit_network_consent,
            commands::update_updater_settings,
            commands::reset_telemetry_id,
            commands::preview_telemetry_payload,
            commands::check_updates_now,
            commands::download_and_install_model,
            commands::rollback_previous_model,
            commands::unpin_model,
            commands::download_app_update,
            commands::apply_windows_app_update,
            commands::launch_windows_uninstaller,
            commands::dismiss_announcement,
            commands::open_external_url,
            commands::save_share_card_file,
            commands::open_share_card_dir,
            commands::get_trace_status,
            commands::validate_trace_public_key,
            commands::validate_trace_public_key_bytes,
            commands::flush_trace_now,
            commands::clear_trace_data,
            commands::open_trace_dir,
        ])
        .build(tauri::generate_context!())
        .expect("构建 Otoha Studio 桌面应用失败")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                tray::show_main_window(app);
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}
