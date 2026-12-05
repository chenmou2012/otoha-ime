//! Otoha Studio 系统托盘菜单构建、状态刷新与点击事件分发（全部状态经 `otohactl` 获取）。
//!
//! 许可证：GPL-3.0-or-later

use crate::ctl;
use serde_json::json;
#[cfg(not(target_os = "macos"))]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
use tauri::{
    App, AppHandle, Emitter, Manager,
    image::Image,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::TrayIconBuilder,
};

const TRAY_ID: &str = "otoha-tray";
const MODEL_PREFIX: &str = "model:";
const SCHEME_PREFIX: &str = "scheme:";

pub(crate) fn scheme_display_name(id: &str) -> &str {
    match id {
        "full_pinyin" => "全拼",
        "flypy" => "小鹤双拼",
        "zrm" => "自然码双拼",
        "mspy" => "微软双拼",
        "sogou" => "搜狗双拼",
        "abc" => "智能 ABC",
        "ziguang" => "紫光双拼",
        "jiajia" => "拼音加加",
        "custom" => "自定义双拼",
        other => other,
    }
}

pub(crate) fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn toggle_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        if win.is_visible().unwrap_or(false) {
            let _ = win.hide();
        } else {
            show_main_window(app);
        }
    }
}

pub(crate) fn build_tray_menu(app: &AppHandle) -> tauri::Result<(Menu<tauri::Wry>, String)> {
    // 单次调用 `otohactl snapshot --tray --json` 一次性获取状态、模型与更新提示
    let snap = ctl::run_json_blocking(&["snapshot", "--tray"], None).ok();
    let online = snap
        .as_ref()
        .and_then(|s| s["runtime_online"].as_bool())
        .unwrap_or(false);
    let status = snap.as_ref().and_then(|s| s.get("status"));
    let models_res = snap.as_ref().and_then(|s| s.get("models"));
    let updater = snap.as_ref().and_then(|s| s.get("updater"));

    let model_ready = status
        .and_then(|s| s["model_ready"].as_bool())
        .unwrap_or(false);
    let enabled = status.and_then(|s| s["enabled"].as_bool()).unwrap_or(false);
    let partial_enabled = status
        .and_then(|s| s["partial_completion_enabled"].as_bool())
        .unwrap_or(true);
    let traditional = status
        .and_then(|s| s["traditional_chinese"].as_bool())
        .unwrap_or(false);
    let privacy_mode = status
        .and_then(|s| s["privacy_mode"].as_bool())
        .or_else(|| snap.as_ref().and_then(|s| s["privacy_mode"].as_bool()))
        .unwrap_or(false);
    let active_scheme = status
        .and_then(|s| s["input_scheme"].as_str())
        .unwrap_or("full_pinyin");
    let active_model = status
        .and_then(|s| s["model_id"].as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("未安装模型包");

    let status_label = if !online {
        "状态：OtohaRuntime 离线".to_string()
    } else if !model_ready {
        format!("待机中 · 未安装模型包 · {}", scheme_display_name(active_scheme))
    } else if privacy_mode {
        format!(
            "隐私无痕中（ZDR） · {} · {}",
            scheme_display_name(active_scheme),
            active_model
        )
    } else if enabled {
        format!(
            "运行中 · {} · {}",
            scheme_display_name(active_scheme),
            active_model
        )
    } else {
        format!("神经已暂停 · {}", scheme_display_name(active_scheme))
    };

    let runtime_version = status
        .and_then(|s| s["runtime_version"].as_str())
        .map(str::trim)
        .unwrap_or("");
    let app_version = env!("CARGO_PKG_VERSION");
    let runtime_mismatch_item = (online
        && !runtime_version.is_empty()
        && runtime_version != app_version)
        .then(|| {
            MenuItem::with_id(
                app,
                "restart_worker_mismatch",
                format!("后台引擎为 v{runtime_version}，点击重启对齐 v{app_version}"),
                true,
                None::<&str>,
            )
        })
        .transpose()?;

    let status_item = MenuItem::with_id(app, "status_line", &status_label, false, None::<&str>)?;
    let open_item = MenuItem::with_id(app, "open", "打开 Otoha Studio", true, None::<&str>)?;
    let update_banner_item = updater
        .and_then(|u| {
            if !u["app_update_available"].as_bool().unwrap_or(false) {
                return None;
            }
            let rel_ver = u["preferred_app_release"]["version"].as_str()?;
            let staged_match = u["staged_app_update"]["version"].as_str() == Some(rel_ver);
            let suffix = if staged_match {
                "（已就绪，点击升级）"
            } else {
                "（点击查看）"
            };
            Some(format!("发现新版本 v{rel_ver}{suffix}"))
        })
        .map(|label| MenuItem::with_id(app, "open_updates", &label, true, None::<&str>))
        .transpose()?;

    let sep1 = PredefinedMenuItem::separator(app)?;
    let toggle_privacy = CheckMenuItem::with_id(
        app,
        "toggle_privacy",
        "隐私模式（严格无痕 ZDR）",
        true,
        privacy_mode,
        None::<&str>,
    )?;
    let toggle_enabled = CheckMenuItem::with_id(
        app,
        "toggle_enabled",
        "启用神经整句推理",
        online,
        enabled,
        None::<&str>,
    )?;
    let toggle_partial = CheckMenuItem::with_id(
        app,
        "toggle_partial",
        "未完音节续写预览",
        online,
        partial_enabled,
        None::<&str>,
    )?;
    let toggle_trad = CheckMenuItem::with_id(
        app,
        "toggle_trad",
        "繁体中文输出",
        online,
        traditional,
        None::<&str>,
    )?;

    let scheme_submenu = Submenu::new(app, "输入方案（热切）", online)?;
    for (sid, label) in [
        ("full_pinyin", "全拼"),
        ("flypy", "小鹤双拼"),
        ("zrm", "自然码双拼"),
        ("mspy", "微软双拼"),
        ("sogou", "搜狗双拼"),
        ("abc", "智能 ABC 双拼"),
        ("ziguang", "紫光双拼"),
        ("jiajia", "拼音加加双拼"),
        ("custom", "自定义双拼"),
    ] {
        let active = active_scheme == sid;
        let item = CheckMenuItem::with_id(
            app,
            format!("{SCHEME_PREFIX}{sid}"),
            label,
            online && !active,
            active,
            None::<&str>,
        )?;
        scheme_submenu.append(&item)?;
    }

    let model_submenu = Submenu::new(app, "切换模型包", online)?;
    if let Some(list) = models_res.and_then(|m| m["models"].as_array()) {
        if list.is_empty() {
            let empty =
                MenuItem::with_id(app, "no_models", "未发现可用模型包", false, None::<&str>)?;
            model_submenu.append(&empty)?;
        } else {
            for m in list {
                if let Some(id) = m["id"].as_str() {
                    let active = m["active"].as_bool().unwrap_or(false);
                    let valid = m["valid"].as_bool().unwrap_or(true);
                    let compatible = m["compatible"].as_bool().unwrap_or(true);
                    let item = CheckMenuItem::with_id(
                        app,
                        format!("{MODEL_PREFIX}{id}"),
                        id,
                        valid && compatible && !active,
                        active,
                        None::<&str>,
                    )?;
                    model_submenu.append(&item)?;
                }
            }
        }
    } else {
        let offline =
            MenuItem::with_id(app, "models_offline", "推理服务离线", false, None::<&str>)?;
        model_submenu.append(&offline)?;
    }

    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出 Otoha Studio", true, None::<&str>)?;

    let mut menu_items: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> =
        vec![&status_item, &open_item];
    if let Some(ref mismatch_item) = runtime_mismatch_item {
        menu_items.push(mismatch_item);
    }
    if let Some(ref upd_item) = update_banner_item {
        menu_items.push(upd_item);
    }
    menu_items.extend_from_slice(&[
        &sep1,
        &toggle_privacy,
        &toggle_enabled,
        &toggle_partial,
        &toggle_trad,
        &scheme_submenu,
        &model_submenu,
        &sep2,
        &quit_item,
    ]);
    let menu = Menu::with_items(app, &menu_items)?;

    let tooltip = if !online {
        "Otoha Studio · OtohaRuntime 离线".to_string()
    } else if !model_ready {
        "Otoha Studio · 待机中（未安装模型包）".to_string()
    } else if privacy_mode {
        format!(
            "Otoha Studio · 隐私无痕中（ZDR） · {}",
            scheme_display_name(active_scheme)
        )
    } else if enabled {
        format!(
            "Otoha Studio · {} · {}",
            scheme_display_name(active_scheme),
            active_model
        )
    } else {
        "Otoha Studio · 神经推理已暂停".to_string()
    };
    Ok((menu, tooltip))
}

pub(crate) fn sync_tray(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id(TRAY_ID)
        && let Ok((menu, tooltip)) = build_tray_menu(app)
    {
        let _ = tray.set_menu(Some(menu));
        let _ = tray.set_tooltip(Some(&tooltip));
    }
}

fn spawn_toggle_bool_config(app: &AppHandle, field: &'static str, default_val: bool) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let cur = if let Ok(st) = ctl::run_json(&["status"], None).await
            && let Some(val) = st[field].as_bool()
        {
            Some(val)
        } else if let Ok(cfg) = ctl::run_json(&["config", "get", field], None).await {
            Some(cfg["value"].as_bool().unwrap_or(default_val))
        } else {
            None
        };
        if let Some(cur_val) = cur {
            let patch = json!({ field: !cur_val }).to_string();
            let _ = ctl::run_json(&["config", "patch", "--stdin"], Some(&patch)).await;
        }
        let h2 = handle.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&h2)).await;
        let _ = handle.emit("otoha-state-changed", ());
    });
}

fn handle_tray_menu_event(app: &AppHandle, id: &str) {
    match id {
        "open" => show_main_window(app),
        "restart_worker_mismatch" => {
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let _ = ctl::run_json(&["service", "restart"], None).await;
                let h2 = handle.clone();
                let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&h2)).await;
                let _ = handle.emit("otoha-state-changed", ());
            });
        }
        "open_updates" => {
            show_main_window(app);
            let _ = app.emit("otoha-open-tab", "updates");
        }
        "quit" => app.exit(0),
        "toggle_privacy" => spawn_toggle_bool_config(app, "privacy_mode", false),
        "toggle_enabled" => spawn_toggle_bool_config(app, "enabled", true),
        "toggle_partial" => spawn_toggle_bool_config(app, "partial_completion_enabled", true),
        "toggle_trad" => spawn_toggle_bool_config(app, "traditional_chinese", false),
        other if other.starts_with(SCHEME_PREFIX) => {
            let sid = other[SCHEME_PREFIX.len()..].to_owned();
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let _ = ctl::run_json(&["scheme", "use", "--", &sid], None).await;
                let h2 = handle.clone();
                let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&h2)).await;
                let _ = handle.emit("otoha-state-changed", ());
            });
        }
        other if other.starts_with(MODEL_PREFIX) => {
            let mid = other[MODEL_PREFIX.len()..].to_owned();
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let _ = ctl::run_json(&["model", "switch", "--", &mid], None).await;
                let h2 = handle.clone();
                let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&h2)).await;
                let _ = handle.emit("otoha-state-changed", ());
                let _ = handle.emit("otoha-updater-changed", ());
            });
        }
        _ => {}
    }
}

/// 构建零阻塞的初始占位托盘菜单，待启动异步任务连接 `otohactl` 后刷新完整状态。
fn build_initial_tray_menu(app: &AppHandle) -> tauri::Result<(Menu<tauri::Wry>, String)> {
    let status_item = MenuItem::with_id(
        app,
        "status_line",
        "状态：正在连接 OtohaRuntime…",
        false,
        None::<&str>,
    )?;
    let open_item = MenuItem::with_id(app, "open", "打开 Otoha Studio", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出 Otoha Studio", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&status_item, &open_item, &sep, &quit_item])?;
    Ok((menu, "Otoha Studio · 正在连接…".to_string()))
}

/// 初始化系统托盘图标与交互事件处理。
pub(crate) fn setup_tray(app: &App) -> tauri::Result<()> {
    let icon = Image::from_bytes(include_bytes!("../icons/32x32.png"))?;
    let (menu, tooltip) = build_initial_tray_menu(app.handle())?;

    #[cfg_attr(target_os = "macos", allow(unused_mut))]
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip(&tooltip)
        .menu(&menu)
        .show_menu_on_left_click(cfg!(target_os = "macos"));
    #[cfg(not(target_os = "macos"))]
    {
        builder = builder.on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main_window(tray.app_handle());
            }
        });
    }
    builder
        .on_menu_event(|app, event| {
            handle_tray_menu_event(app, event.id().as_ref());
        })
        .build(app)?;

    Ok(())
}
