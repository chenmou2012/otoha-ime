//! Otoha Studio Tauri 2 主后端入口：零网络依赖的纯薄 GUI 外壳，直连 `otoha-runtime` 本地 Unix Socket。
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

            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let _ = ctl::ensure_runtime_online().await;
                    let h2 = handle.clone();
                    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&h2)).await;
                    let _ = handle.emit("otoha-state-changed", ());
                });
            }

            Ok(())
        })
        .on_window_event(|window, event| {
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
            commands::list_sae_patches,
            commands::import_sae_patch,
            commands::activate_sae_patch,
            commands::remove_sae_patch,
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
            commands::apply_app_update,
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
        .run(|app_handle, event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen {
                has_visible_windows: false,
                ..
            } = event
            {
                crate::tray::show_main_window(app_handle);
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app_handle, event);
        });
}
