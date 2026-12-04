//! Otoha Studio Tauri 命令纯透传层：全部非 UI 命令经 `otohactl` 子进程执行。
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
        // 使用 create_new(true) 原子排他建文件，既不覆盖已有图片也不跟随末级符号链接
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

/// 将前端生成的脱敏打字统计卡片（PNG/SVG）安全原子保存至系统图片目录 `Pictures/Otoha/`。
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

/// 打开受控的分享卡片导出目录（不接受前端任意路径参数，防止滥用）。
#[tauri::command]
pub async fn open_share_card_dir(app: AppHandle) -> Result<Value, String> {
    let dir = resolve_share_card_dir(&app)?;
    fs::create_dir_all(&dir).map_err(|e| format!("创建分享卡片目录失败：{e}"))?;

    #[cfg(windows)]
    {
        let mut child = std::process::Command::new("explorer.exe")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("无法打开资源管理器：{e}"))?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    #[cfg(target_os = "macos")]
    {
        let mut child = std::process::Command::new("open")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("无法打开访达目录：{e}"))?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let mut child = std::process::Command::new("xdg-open")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("无法打开文件管理器：{e}"))?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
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
            // 遇到已存在的符号链接应跳过至 -4，绝不覆盖链接指向的目标文件
            assert_eq!(p3.file_name().unwrap(), "otoha-stats-4.png");
            assert_eq!(fs::read(&victim).unwrap(), b"keep");
        }

        let _ = fs::remove_dir_all(&tmp);
    }
}
