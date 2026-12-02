//! Otoha Studio Tauri 2 主后端：系统托盘热切换、IPC 命令桥接与本地仪表板布局持久化。
//!
//! 许可证：GPL-3.0-or-later

pub mod ipc;

use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command};
use tauri::{
    AppHandle, Emitter, Manager,
    image::Image,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

const TRAY_ID: &str = "otoha-tray";
const MODEL_PREFIX: &str = "model:";
const SCHEME_PREFIX: &str = "scheme:";

fn endpoint() -> String {
    ipc::default_endpoint()
}

fn studio_ui_prefs_path() -> PathBuf {
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("otoha/studio_ui.json");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        PathBuf::from(home).join(".config/otoha/studio_ui.json")
    }
    #[cfg(windows)]
    {
        let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
        PathBuf::from(appdata).join("Otoha").join("studio_ui.json")
    }
}

fn scheme_display_name(id: &str) -> &str {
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

fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

fn toggle_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        if win.is_visible().unwrap_or(false) {
            let _ = win.hide();
        } else {
            show_main_window(app);
        }
    }
}

fn build_tray_menu(app: &AppHandle) -> tauri::Result<(Menu<tauri::Wry>, String)> {
    let ep = endpoint();
    let status = ipc::get_status(&ep).ok();
    let models_res = ipc::list_models(&ep).ok();

    let online = status.is_some();
    let model_ready = status
        .as_ref()
        .and_then(|s| s["model_ready"].as_bool())
        .unwrap_or(false);
    let enabled = status
        .as_ref()
        .and_then(|s| s["enabled"].as_bool())
        .unwrap_or(false);
    let partial_enabled = status
        .as_ref()
        .and_then(|s| s["partial_completion_enabled"].as_bool())
        .unwrap_or(true);
    let traditional = status
        .as_ref()
        .and_then(|s| s["traditional_chinese"].as_bool())
        .unwrap_or(false);
    let active_scheme = status
        .as_ref()
        .and_then(|s| s["input_scheme"].as_str())
        .unwrap_or("full_pinyin");
    let active_model = status
        .as_ref()
        .and_then(|s| s["model_id"].as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("未安装模型包");

    let status_label = if !online {
        "状态：OtohaRuntime 离线".to_string()
    } else if !model_ready {
        format!("待机中 · 未安装模型包 · {}", scheme_display_name(active_scheme))
    } else if enabled {
        format!(
            "运行中 · {} · {}",
            scheme_display_name(active_scheme),
            active_model
        )
    } else {
        format!("神经已暂停 · {}", scheme_display_name(active_scheme))
    };

    let status_item = MenuItem::with_id(app, "status_line", &status_label, false, None::<&str>)?;
    let open_item = MenuItem::with_id(app, "open", "打开 Otoha Studio", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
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

    // 托盘输入方案热切子菜单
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
    if let Some(list) = models_res.as_ref().and_then(|m| m["models"].as_array()) {
        if list.is_empty() {
            let empty = MenuItem::with_id(app, "no_models", "未发现可用模型包", false, None::<&str>)?;
            model_submenu.append(&empty)?;
        } else {
            for m in list {
                if let Some(id) = m["id"].as_str() {
                    let active = m["active"].as_bool().unwrap_or(false);
                    let valid = m["valid"].as_bool().unwrap_or(true);
                    let item = CheckMenuItem::with_id(
                        app,
                        format!("{MODEL_PREFIX}{id}"),
                        id,
                        valid && !active,
                        active,
                        None::<&str>,
                    )?;
                    model_submenu.append(&item)?;
                }
            }
        }
    } else {
        let offline = MenuItem::with_id(app, "models_offline", "推理服务离线", false, None::<&str>)?;
        model_submenu.append(&offline)?;
    }

    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出托盘", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &status_item,
            &open_item,
            &sep1,
            &toggle_enabled,
            &toggle_partial,
            &toggle_trad,
            &scheme_submenu,
            &model_submenu,
            &sep2,
            &quit_item,
        ],
    )?;

    let tooltip = if !online {
        "Otoha Studio · OtohaRuntime 离线".to_string()
    } else if !model_ready {
        "Otoha Studio · 待机中（未安装模型包）".to_string()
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

fn sync_tray(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id(TRAY_ID)
        && let Ok((menu, tooltip)) = build_tray_menu(app)
    {
        let _ = tray.set_menu(Some(menu));
        let _ = tray.set_tooltip(Some(&tooltip));
    }
}

#[tauri::command]
async fn get_status() -> Result<Value, String> {
    let ep = endpoint();
    tauri::async_runtime::spawn_blocking(move || ipc::get_status(&ep))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_config() -> Result<Value, String> {
    let ep = endpoint();
    tauri::async_runtime::spawn_blocking(move || ipc::get_config(&ep))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn update_config(app: AppHandle, patch: Value) -> Result<Value, String> {
    let ep = endpoint();
    #[cfg(windows)]
    let should_sync_weasel = patch.get("inline_preedit").is_some()
        || patch.get("candidate_nav_mode").is_some();
    let res = tauri::async_runtime::spawn_blocking(move || ipc::update_config(&ep, patch))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    #[cfg(windows)]
    if should_sync_weasel {
        let cfg_val = res.get("config").cloned();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            if let Some(cfg) = cfg_val {
                let inline_preedit = cfg["inline_preedit"].as_bool().unwrap_or(false);
                let horizontal = cfg["candidate_nav_mode"].as_str().unwrap_or("horizontal")
                    != "vertical";
                sync_windows_weasel_style(inline_preedit, horizontal);
            }
        });
    }
    let app_h = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_h)).await;
    Ok(res)
}

#[tauri::command]
async fn list_models() -> Result<Value, String> {
    let ep = endpoint();
    tauri::async_runtime::spawn_blocking(move || ipc::list_models(&ep))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn switch_model(app: AppHandle, model_id: String) -> Result<Value, String> {
    let ep = endpoint();
    let res = tauri::async_runtime::spawn_blocking(move || ipc::switch_model(&ep, &model_id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let app_h = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_h)).await;
    Ok(res)
}

#[tauri::command]
async fn import_model(app: AppHandle, source_path: String) -> Result<Value, String> {
    let ep = endpoint();
    let res = tauri::async_runtime::spawn_blocking(move || ipc::import_model(&ep, &source_path))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let app_h = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_h)).await;
    Ok(res)
}

#[tauri::command]
async fn list_schemes() -> Result<Value, String> {
    let ep = endpoint();
    tauri::async_runtime::spawn_blocking(move || ipc::list_schemes(&ep))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_custom_keymap() -> Result<Value, String> {
    let ep = endpoint();
    tauri::async_runtime::spawn_blocking(move || ipc::get_custom_keymap(&ep))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_custom_keymap(app: AppHandle, keymap: Value) -> Result<Value, String> {
    let ep = endpoint();
    let res = tauri::async_runtime::spawn_blocking(move || ipc::save_custom_keymap(&ep, keymap))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let app_h = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_h)).await;
    Ok(res)
}

#[tauri::command]
async fn get_user_phrases() -> Result<Value, String> {
    let ep = endpoint();
    tauri::async_runtime::spawn_blocking(move || ipc::get_user_phrases(&ep))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_user_phrases(phrases: Value) -> Result<Value, String> {
    let ep = endpoint();
    tauri::async_runtime::spawn_blocking(move || ipc::save_user_phrases(&ep, phrases))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn import_user_phrases(raw_text: String, merge: bool) -> Result<Value, String> {
    let ep = endpoint();
    tauri::async_runtime::spawn_blocking(move || ipc::import_user_phrases(&ep, &raw_text, merge))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_stats(range: String) -> Result<Value, String> {
    let ep = endpoint();
    tauri::async_runtime::spawn_blocking(move || ipc::get_stats(&ep, &range))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn export_stats(range: String, format: String) -> Result<Value, String> {
    let ep = endpoint();
    tauri::async_runtime::spawn_blocking(move || ipc::export_stats(&ep, &range, &format))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn reset_stats() -> Result<Value, String> {
    let ep = endpoint();
    tauri::async_runtime::spawn_blocking(move || ipc::reset_stats(&ep))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn run_diagnostics() -> Result<Value, String> {
    let ep = endpoint();
    tauri::async_runtime::spawn_blocking(move || ipc::run_diagnostics(&ep))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[cfg(any(windows, test))]
fn upsert_weasel_custom_yaml(existing: &str, inline_preedit: bool, horizontal: bool) -> String {
    let inline_line = format!("  \"style/inline_preedit\": {inline_preedit}");
    let horiz_line = format!("  \"style/horizontal\": {horizontal}");

    let is_key = |line: &str, key: &str| -> bool {
        let t = line.trim_start();
        t.starts_with(&format!("\"{key}\":"))
            || t.starts_with(&format!("'{key}':"))
            || t.starts_with(&format!("{key}:"))
    };

    let mut out_lines: Vec<String> = Vec::new();
    let mut in_patch = false;
    let mut updated_inline = false;
    let mut updated_horiz = false;
    let mut patch_idx: Option<usize> = None;

    for raw_line in existing.trim_start_matches('\u{feff}').lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        let is_top_level = !line.is_empty() && !line.starts_with([' ', '\t', '#']);
        if patch_idx.is_none()
            && is_top_level
            && (trimmed == "patch:" || trimmed == "patch: {}")
        {
            in_patch = true;
            patch_idx = Some(out_lines.len());
            out_lines.push("patch:".to_owned());
            continue;
        }
        // 遇到下一个顶层键时退出 patch 块，避免误改文件其它顶层配置段。
        if in_patch && is_top_level {
            in_patch = false;
        }
        if in_patch && is_key(line, "style/inline_preedit") {
            if !updated_inline {
                out_lines.push(inline_line.clone());
                updated_inline = true;
            }
            continue;
        }
        if in_patch && is_key(line, "style/horizontal") {
            if !updated_horiz {
                out_lines.push(horiz_line.clone());
                updated_horiz = true;
            }
            continue;
        }
        out_lines.push(line.to_owned());
    }

    if let Some(idx) = patch_idx {
        let mut insert_pos = idx + 1;
        if !updated_inline {
            out_lines.insert(insert_pos, inline_line);
            insert_pos += 1;
        }
        if !updated_horiz {
            out_lines.insert(insert_pos, horiz_line);
        }
        let mut joined = out_lines.join("\n");
        joined.push('\n');
        joined
    } else if out_lines.iter().any(|l| !l.trim().is_empty()) {
        // 文件已有注释或其它顶层配置但尚无 patch 块时，保留原内容并在末尾追加 patch 块。
        if out_lines.last().is_some_and(|l| !l.trim().is_empty()) {
            out_lines.push(String::new());
        }
        out_lines.push("patch:".to_owned());
        out_lines.push(inline_line);
        out_lines.push(horiz_line);
        let mut joined = out_lines.join("\n");
        joined.push('\n');
        joined
    } else {
        format!(
            "# 由 Otoha Studio 自动同步（与偏好设置中的「行内预编辑」「候选栏方向」保持一致）\npatch:\n{inline_line}\n{horiz_line}\n"
        )
    }
}

#[cfg(windows)]
fn sync_windows_weasel_style(inline_preedit: bool, horizontal: bool) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let Ok(appdata) = std::env::var("APPDATA") else {
        return;
    };
    if appdata.is_empty() {
        return;
    }
    let rime_dir = PathBuf::from(appdata).join("OtohaRime");
    if fs::create_dir_all(&rime_dir).is_err() {
        return;
    }
    let custom_path = rime_dir.join("weasel.custom.yaml");
    let existing = fs::read_to_string(&custom_path).unwrap_or_default();
    let updated = upsert_weasel_custom_yaml(&existing, inline_preedit, horizontal);
    let tmp = rime_dir.join("weasel.custom.yaml.new");
    if fs::write(&tmp, updated.as_bytes()).is_ok() {
        let _ = fs::rename(&tmp, &custom_path);
    }

    // 静默触发独立版 OtohaWeaselDeployer.exe /deploy，使小狼毫立即热加载新样式
    if let Ok(exe) = std::env::current_exe()
        && let Some(app_root) = exe.parent().and_then(|p| p.parent())
    {
        let deployer = app_root.join("weasel").join("OtohaWeaselDeployer.exe");
        if deployer.is_file() {
            let _ = Command::new(&deployer)
                .arg("/deploy")
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
    }
}

#[cfg(windows)]
fn locate_windows_runtime_exe() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let adjacent = dir.join("otoha-runtime.exe");
        if adjacent.is_file() {
            return adjacent;
        }
    }
    PathBuf::from("otoha-runtime.exe")
}

#[cfg(windows)]
fn spawn_windows_worker(ep: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::time::{Duration, Instant};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

    let bin = locate_windows_runtime_exe();
    Command::new(&bin)
        .args(["serve", "--auto", ep])
        .creation_flags(CREATE_NO_WINDOW | ABOVE_NORMAL_PRIORITY_CLASS | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map_err(|e| format!("无法拉起 {}：{e}", bin.display()))?;

    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if ipc::get_status(ep).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    Err("已启动 otoha-runtime.exe，但等待本地命名管道就绪超时".to_owned())
}

#[tauri::command]
async fn restart_worker(app: AppHandle) -> Result<Value, String> {
    let res = tauri::async_runtime::spawn_blocking(|| -> Result<Value, String> {
        #[cfg(target_os = "linux")]
        {
            let status = Command::new("systemctl")
                .args(["--user", "restart", "otoha-worker.service"])
                .status()
                .map_err(|e| format!("无法调用 systemctl：{e}"))?;
            if status.success() {
                Ok(json!({"ok": true, "message": "已通过 systemd 重启 otoha-worker.service"}))
            } else {
                Err(format!("systemd 重启失败，退出码：{status}"))
            }
        }
        #[cfg(windows)]
        {
            let ep = endpoint();
            if ipc::get_status(&ep).is_ok() {
                let _ = ipc::shutdown_worker(&ep);
                for _ in 0..25 {
                    std::thread::sleep(std::time::Duration::from_millis(80));
                    if ipc::get_status(&ep).is_err() {
                        break;
                    }
                }
            }
            spawn_windows_worker(&ep)?;
            Ok(json!({"ok": true, "message": "已重新拉起本地 otoha-runtime.exe 后台服务"}))
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            Err("当前平台暂不支持一键重启守护进程".to_owned())
        }
    })
    .await
    .map_err(|e| e.to_string())??;
    let app_h = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_h)).await;
    Ok(res)
}

#[tauri::command]
async fn load_studio_ui_prefs() -> Result<Value, String> {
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
async fn save_studio_ui_prefs(prefs: Value) -> Result<Value, String> {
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
        Ok(json!({"ok": true}))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn refresh_tray(app: AppHandle) {
    let app_h = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_h)).await;
}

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

            let icon = Image::from_bytes(include_bytes!("../icons/32x32.png"))?;
            let (menu, tooltip) = build_tray_menu(app.handle())?;

            #[cfg(windows)]
            {
                // Windows 下由 Otoha Studio 自动托管同级 otoha-runtime.exe，若命名管道离线则无窗口静默拉起。
                let handle = app.handle().clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let ep = endpoint();
                    if ipc::get_status(&ep).is_err() && spawn_windows_worker(&ep).is_ok() {
                        sync_tray(&handle);
                        let _ = handle.emit("otoha-state-changed", ());
                    }
                });
            }

            TrayIconBuilder::with_id(TRAY_ID)
                .icon(icon)
                .tooltip(&tooltip)
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        toggle_main_window(tray.app_handle());
                    }
                })
                .on_menu_event(|app, event| {
                    let id = event.id().as_ref().to_owned();
                    match id.as_str() {
                        "open" => show_main_window(app),
                        "quit" => app.exit(0),
                        "toggle_enabled" => {
                            let handle = app.clone();
                            tauri::async_runtime::spawn_blocking(move || {
                                let ep = endpoint();
                                if let Ok(st) = ipc::get_status(&ep) {
                                    let cur = st["enabled"].as_bool().unwrap_or(true);
                                    let _ = ipc::update_config(&ep, json!({"enabled": !cur}));
                                }
                                sync_tray(&handle);
                                let _ = handle.emit("otoha-state-changed", ());
                            });
                        }
                        "toggle_partial" => {
                            let handle = app.clone();
                            tauri::async_runtime::spawn_blocking(move || {
                                let ep = endpoint();
                                if let Ok(st) = ipc::get_status(&ep) {
                                    let cur =
                                        st["partial_completion_enabled"].as_bool().unwrap_or(true);
                                    let _ = ipc::update_config(
                                        &ep,
                                        json!({"partial_completion_enabled": !cur}),
                                    );
                                }
                                sync_tray(&handle);
                                let _ = handle.emit("otoha-state-changed", ());
                            });
                        }
                        "toggle_trad" => {
                            let handle = app.clone();
                            tauri::async_runtime::spawn_blocking(move || {
                                let ep = endpoint();
                                if let Ok(st) = ipc::get_status(&ep) {
                                    let cur = st["traditional_chinese"].as_bool().unwrap_or(false);
                                    let _ = ipc::update_config(
                                        &ep,
                                        json!({"traditional_chinese": !cur}),
                                    );
                                }
                                sync_tray(&handle);
                                let _ = handle.emit("otoha-state-changed", ());
                            });
                        }
                        other if other.starts_with(SCHEME_PREFIX) => {
                            let sid = other[SCHEME_PREFIX.len()..].to_owned();
                            let handle = app.clone();
                            tauri::async_runtime::spawn_blocking(move || {
                                let ep = endpoint();
                                let _ = ipc::update_config(&ep, json!({"input_scheme": sid}));
                                sync_tray(&handle);
                                let _ = handle.emit("otoha-state-changed", ());
                            });
                        }
                        other if other.starts_with(MODEL_PREFIX) => {
                            let mid = other[MODEL_PREFIX.len()..].to_owned();
                            let handle = app.clone();
                            tauri::async_runtime::spawn_blocking(move || {
                                let ep = endpoint();
                                let _ = ipc::switch_model(&ep, &mid);
                                sync_tray(&handle);
                                let _ = handle.emit("otoha-state-changed", ());
                            });
                        }
                        _ => {}
                    }
                })
                .build(app)?;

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
            get_status,
            get_config,
            update_config,
            list_models,
            switch_model,
            import_model,
            list_schemes,
            get_custom_keymap,
            save_custom_keymap,
            get_user_phrases,
            save_user_phrases,
            import_user_phrases,
            get_stats,
            export_stats,
            reset_stats,
            run_diagnostics,
            restart_worker,
            load_studio_ui_prefs,
            save_studio_ui_prefs,
            refresh_tray,
        ])
        .run(tauri::generate_context!())
        .expect("启动 Otoha Studio 桌面应用失败");
}

#[cfg(test)]
mod tests {
    use super::upsert_weasel_custom_yaml;

    #[test]
    fn upserts_weasel_custom_yaml_from_empty_and_preserves_other_keys() {
        let created = upsert_weasel_custom_yaml("", false, true);
        assert!(created.contains("patch:\n"));
        assert!(created.contains("  \"style/inline_preedit\": false\n"));
        assert!(created.contains("  \"style/horizontal\": true\n"));

        let custom = "patch:\n  style/font_point: 15\n  style/inline_preedit: false\n";
        let merged = upsert_weasel_custom_yaml(custom, true, false);
        assert!(merged.contains("  style/font_point: 15\n"));
        assert!(merged.contains("  \"style/inline_preedit\": true\n"));
        assert!(merged.contains("  \"style/horizontal\": false\n"));
        assert_eq!(merged.matches("style/inline_preedit").count(), 1);

        // 支持 patch: {} 写法并展开为块映射。
        let empty_patch = "patch: {}\n";
        let expanded = upsert_weasel_custom_yaml(empty_patch, false, true);
        assert!(expanded.starts_with("patch:\n"));
        assert!(expanded.contains("  \"style/inline_preedit\": false\n"));
        assert!(expanded.contains("  \"style/horizontal\": true\n"));

        // 保留既有注释或顶层配置并在末尾追加 patch 块。
        let commented = "# 用户自定义注释\ncustomization:\n  distribution_code_name: OtohaWeasel\n";
        let appended = upsert_weasel_custom_yaml(commented, true, true);
        assert!(appended.contains("# 用户自定义注释\n"));
        assert!(appended.contains("customization:\n"));
        assert!(appended.contains("patch:\n  \"style/inline_preedit\": true\n"));

        // patch 块之后的顶层配置段不受影响。
        let with_tail = "patch:\n  style/font_point: 14\nother_section:\n  style/inline_preedit: false\n";
        let kept_tail = upsert_weasel_custom_yaml(with_tail, true, false);
        assert!(kept_tail.contains("other_section:\n  style/inline_preedit: false\n"));
        assert!(kept_tail.contains("patch:\n  \"style/inline_preedit\": true\n  \"style/horizontal\": false\n  style/font_point: 14\n"));
    }
}
