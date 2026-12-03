//! Otoha Studio Tauri 2 主后端：系统托盘热切换、IPC 命令桥接与本地仪表板布局持久化。
//!
//! 许可证：GPL-3.0-or-later

pub mod ipc;
pub mod runtime_guard;
pub mod updater;

use crate::updater::{
    UpdaterService,
    platform::{launch_windows_uninstaller as platform_launch_uninstaller, open_https_url},
    types::{
        ConsentSubmission, HeartbeatPayload, UpdateProgressEvent, UpdaterSettingsPatch,
        UpdaterStateSnapshot,
    },
};
use serde_json::{Value, json};
#[cfg(any(windows, target_os = "linux"))]
use std::process::Command;
use std::{fs, path::PathBuf, sync::Arc, time::Duration};
use tauri::{
    AppHandle, Emitter, Manager, State,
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

    let runtime_version = status
        .as_ref()
        .and_then(|s| s["runtime_version"].as_str())
        .map(str::trim)
        .unwrap_or("");
    let app_version = env!("CARGO_PKG_VERSION");
    let runtime_mismatch_item = (online && !runtime_version.is_empty() && runtime_version != app_version)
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
    let update_banner_item = app
        .try_state::<Arc<UpdaterService>>()
        .and_then(|u| {
            let snap = u.snapshot();
            if snap.app_update_available {
                snap.preferred_app_release.map(|rel| {
                    let suffix = if snap.staged_app_update.as_ref().is_some_and(|s| s.version == rel.version) {
                        "（已就绪，点击升级）"
                    } else {
                        "（点击查看）"
                    };
                    format!("发现新版本 v{}{suffix}", rel.version)
                })
            } else {
                None
            }
        })
        .map(|label| MenuItem::with_id(app, "open_updates", &label, true, None::<&str>))
        .transpose()?;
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

    let mut menu_items: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = vec![&status_item, &open_item];
    if let Some(ref mismatch_item) = runtime_mismatch_item {
        menu_items.push(mismatch_item);
    }
    if let Some(ref upd_item) = update_banner_item {
        menu_items.push(upd_item);
    }
    menu_items.extend_from_slice(&[
        &sep1,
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
        drop(tauri::async_runtime::spawn_blocking(move || {
            if let Some(cfg) = cfg_val {
                let inline_preedit = cfg["inline_preedit"].as_bool().unwrap_or(false);
                let horizontal = cfg["candidate_nav_mode"].as_str().unwrap_or("horizontal")
                    != "vertical";
                sync_windows_weasel_style(inline_preedit, horizontal);
            }
        }));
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
async fn switch_model(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
    model_id: String,
) -> Result<Value, String> {
    let ep = endpoint();
    let mid_for_pin = model_id.clone();
    let res = tauri::async_runtime::spawn_blocking(move || ipc::switch_model(&ep, &model_id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    if res["ok"].as_bool().unwrap_or(false) {
        updater.note_manual_model_switch(&mid_for_pin);
        let _ = app.emit("otoha-updater-changed", ());
    }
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

/// 跨平台平滑重启本地 `otoha-runtime` 守护进程（供命令与托盘菜单复用）。
fn restart_worker_blocking() -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        let ep = endpoint();
        let status = Command::new("systemctl")
            .args(["--user", "restart", "otoha-worker.service"])
            .status();
        if let Ok(st) = status
            && st.success()
        {
            return Ok("已通过 systemd 重启 otoha-worker.service".to_owned());
        }
        if ipc::get_status(&ep).is_ok() {
            let _ = ipc::shutdown_worker(&ep);
            for _ in 0..25 {
                std::thread::sleep(std::time::Duration::from_millis(80));
                if ipc::get_status(&ep).is_err() {
                    break;
                }
            }
        }
        runtime_guard::spawn_linux_worker(&ep)?;
        Ok("已重新拉起本地 otoha-runtime 后台服务".to_owned())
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
        runtime_guard::spawn_windows_worker(&ep)?;
        Ok("已重新拉起本地 otoha-runtime.exe 后台服务".to_owned())
    }
    #[cfg(target_os = "macos")]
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
        runtime_guard::spawn_macos_worker(&ep)?;
        Ok("已重新拉起本地 otoha-runtime 后台服务".to_owned())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        Err("当前平台暂不支持一键重启守护进程".to_owned())
    }
}

#[tauri::command]
async fn restart_worker(app: AppHandle) -> Result<Value, String> {
    let message = tauri::async_runtime::spawn_blocking(restart_worker_blocking)
        .await
        .map_err(|e| e.to_string())??;
    let app_h = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_h)).await;
    Ok(json!({"ok": true, "message": message}))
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

/// 通过本地 IPC 探测当前活跃模型 ID 与运行时版本（离线时优雅降级为内置版本）。
fn query_runtime_identity() -> (bool, String, String) {
    let ep = endpoint();
    match ipc::get_status(&ep) {
        Ok(st) => {
            let mid = st["model_id"].as_str().unwrap_or("").to_owned();
            let rt_ver = st["runtime_version"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(env!("CARGO_PKG_VERSION"))
                .to_owned();
            (true, mid, rt_ver)
        }
        Err(_) => (false, String::new(), env!("CARGO_PKG_VERSION").to_owned()),
    }
}

/// 将已验签更新目录中的远程特性开关（如 `short_lexicon_only`）通过本地 IPC 同步至 `otoha-runtime`。
fn sync_remote_feature_flags_blocking(ep: &str, updater: &UpdaterService) -> bool {
    let Ok(cfg_resp) = ipc::get_config(ep) else {
        return false;
    };
    let current_enabled = cfg_resp["config"]["classic_short_lexicon_enabled"]
        .as_bool()
        .unwrap_or(false);
    let Some((patch, target_enabled, target_max_chars)) =
        updater.compute_runtime_feature_flag_patch(current_enabled)
    else {
        return false;
    };
    if let Ok(resp) = ipc::update_config(ep, patch)
        && resp["ok"].as_bool().unwrap_or(false)
    {
        updater.mark_runtime_feature_flags_synced(target_enabled, target_max_chars);
        return true;
    }
    false
}

/// 执行一轮完整的更新检测、远程特性开关同步、可选匿名心跳及自动模型热更新 / Windows 安装包预下载。
async fn perform_update_cycle(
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

    // 0. 若守护进程在线，立即同步已验签目录中的临时特性开关（如 <=x 字传统词库直出）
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
    let app_for_tray = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_for_tray)).await;

    // 1. 若命中可自动热更新的新模型且推理守护进程在线，执行后台静默下载、校验并原子切换
    if runtime_online
        && let Some(model) = outcome.auto_model_target
    {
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
                        let app_t = app.clone();
                        let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_t)).await;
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

    // 2. Windows 端若允许后台预下载程序安装包，静默下载并校验，待用户确认后提权安装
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
                let app_t = app.clone();
                let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_t)).await;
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
async fn get_updater_state(
    updater: State<'_, Arc<UpdaterService>>,
) -> Result<UpdaterStateSnapshot, String> {
    Ok(updater.snapshot())
}

#[tauri::command]
async fn submit_network_consent(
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
async fn update_updater_settings(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
    patch: UpdaterSettingsPatch,
) -> Result<UpdaterStateSnapshot, String> {
    let snap = updater.update_settings(patch).map_err(|e| e.to_string())?;
    let _ = app.emit("otoha-updater-changed", ());
    let app_t = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_t)).await;
    Ok(snap)
}

#[tauri::command]
async fn reset_telemetry_id(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
) -> Result<UpdaterStateSnapshot, String> {
    let snap = updater.reset_telemetry_id().map_err(|e| e.to_string())?;
    let _ = app.emit("otoha-updater-changed", ());
    Ok(snap)
}

#[tauri::command]
async fn preview_telemetry_payload(
    updater: State<'_, Arc<UpdaterService>>,
) -> Result<HeartbeatPayload, String> {
    let (_online, active_model_id, _rt) =
        tauri::async_runtime::spawn_blocking(query_runtime_identity)
            .await
            .map_err(|e| e.to_string())?;
    Ok(updater.preview_telemetry_payload(&active_model_id))
}

#[tauri::command]
async fn check_updates_now(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
) -> Result<UpdaterStateSnapshot, String> {
    perform_update_cycle(app, Arc::clone(&updater), true).await
}

#[tauri::command]
async fn download_and_install_model(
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
    let app_t = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_t)).await;
    Ok(updater.snapshot())
}

#[tauri::command]
async fn rollback_previous_model(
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
    let app_t = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_t)).await;
    Ok(updater.snapshot())
}

#[tauri::command]
async fn unpin_model(
    app: AppHandle,
    updater: State<'_, Arc<UpdaterService>>,
) -> Result<UpdaterStateSnapshot, String> {
    let snap = updater.unpin_model().map_err(|e| e.to_string())?;
    let _ = app.emit("otoha-updater-changed", ());
    Ok(snap)
}

#[tauri::command]
async fn download_app_update(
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
    let app_t = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || sync_tray(&app_t)).await;
    Ok(updater.snapshot())
}

#[tauri::command]
async fn apply_windows_app_update(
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
    #[cfg(target_os = "macos")]
    let msg = "已打开 macOS 安装升级程序";
    #[cfg(not(target_os = "macos"))]
    let msg = "已启动 Windows 安装升级程序";
    Ok(json!({"ok": true, "message": msg}))
}

#[tauri::command]
async fn launch_windows_uninstaller(app: AppHandle) -> Result<Value, String> {
    platform_launch_uninstaller().map_err(|e| e.to_string())?;
    let app_exit = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        app_exit.exit(0);
    });
    #[cfg(target_os = "macos")]
    let msg = "已启动 Otoha macOS 卸载流程";
    #[cfg(not(target_os = "macos"))]
    let msg = "已拉起 Otoha Windows 卸载程序";
    Ok(json!({"ok": true, "message": msg}))
}

#[tauri::command]
async fn dismiss_announcement(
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
async fn open_external_url(url: String) -> Result<Value, String> {
    open_https_url(&url).map_err(|e| e.to_string())?;
    Ok(json!({"ok": true}))
}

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

            // 后台周期性更新与特性开关检测循环：启动 30 秒后首检，其后每 10 分钟轮询一次（带 ETag 304 协商）；未获用户同意前零网络请求。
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

            let icon = Image::from_bytes(include_bytes!("../icons/32x32.png"))?;
            let (menu, tooltip) = build_tray_menu(app.handle())?;

            // 启动阶段跨平台巡检 otoha-runtime（覆盖 Linux / Windows / macOS）：
            // 离线时自动尝试拉起，连续失败超过 3 次触发系统通知；就绪后立即同步已验签缓存的特性开关。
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
                        "restart_worker_mismatch" => {
                            let handle = app.clone();
                            tauri::async_runtime::spawn_blocking(move || {
                                let _ = restart_worker_blocking();
                                sync_tray(&handle);
                                let _ = handle.emit("otoha-state-changed", ());
                            });
                        }
                        "open_updates" => {
                            show_main_window(app);
                            let _ = app.emit("otoha-open-tab", "updates");
                        }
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
                            let upd_opt = app.try_state::<Arc<UpdaterService>>().map(|s| Arc::clone(&s));
                            tauri::async_runtime::spawn_blocking(move || {
                                let ep = endpoint();
                                if let Ok(res) = ipc::switch_model(&ep, &mid)
                                    && res["ok"].as_bool().unwrap_or(false)
                                    && let Some(upd) = upd_opt
                                {
                                    upd.note_manual_model_switch(&mid);
                                    let _ = handle.emit("otoha-updater-changed", ());
                                }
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
            get_updater_state,
            submit_network_consent,
            update_updater_settings,
            reset_telemetry_id,
            preview_telemetry_payload,
            check_updates_now,
            download_and_install_model,
            rollback_previous_model,
            unpin_model,
            download_app_update,
            apply_windows_app_update,
            launch_windows_uninstaller,
            dismiss_announcement,
            open_external_url,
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
                show_main_window(app_handle);
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app_handle, event);
        });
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
