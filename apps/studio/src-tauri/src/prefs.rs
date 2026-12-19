//! Otoha Studio 界面私有偏好持久化（`studio_ui.json`）与可选开机托盘驻留管理。
//!
//! 许可证：GPL-3.0-or-later

use serde_json::Value;
use std::{fs, path::PathBuf};

/// 返回 Studio 私有界面偏好文件路径（Unix `~/.config/otoha/studio_ui.json`，Windows `%APPDATA%\Otoha\studio_ui.json`）。
pub fn studio_ui_prefs_path() -> PathBuf {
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

/// 读取 `studio_ui.json` 原始 JSON（不存在或损坏时返回 `None`）。
pub fn load_prefs_value() -> Option<Value> {
    let path = studio_ui_prefs_path();
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

/// 判断用户是否开启了「关闭窗口时最小化到系统托盘」（默认 `false`，关闭即退出释放 WebView 内存）。
pub fn should_minimize_to_tray() -> bool {
    load_prefs_value()
        .and_then(|v| v["minimize_to_tray"].as_bool())
        .unwrap_or(false)
}

/// 原子保存 `studio_ui.json` 并仅在自启开关变化时同步当前用户级的开机托盘驻留入口。
pub fn save_prefs_value(prefs: &Value) -> Result<(), String> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    let prev_autostart = load_prefs_value().and_then(|v| v["autostart_tray"].as_bool());
    let path = studio_ui_prefs_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_file_name(format!("studio_ui.{}.{nanos}.{seq}.tmp", std::process::id()));
    let mut bytes = serde_json::to_vec_pretty(prefs).map_err(|e| e.to_string())?;
    bytes.push(b'\n');

    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_res = (|| -> Result<(), String> {
        let mut f = opts.open(&tmp).map_err(|e| e.to_string())?;
        f.write_all(&bytes).map_err(|e| e.to_string())?;
        f.flush().map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    let mut rename_res = Ok(());
    for attempt in 0..5 {
        match fs::rename(&tmp, &path) {
            Ok(()) => {
                rename_res = Ok(());
                break;
            }
            Err(e)
                if cfg!(windows)
                    && (e.kind() == std::io::ErrorKind::PermissionDenied
                        || matches!(e.raw_os_error(), Some(5) | Some(32)))
                    && attempt < 4 =>
            {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(e) => {
                rename_res = Err(e);
                break;
            }
        }
    }
    if let Err(err) = rename_res {
        let _ = fs::remove_file(&tmp);
        return Err(err.to_string());
    }

    if let Some(autostart) = prefs["autostart_tray"].as_bool()
        && prev_autostart != Some(autostart)
    {
        sync_studio_autostart(autostart)?;
    }
    Ok(())
}

/// 同步当前用户级「开机自动最小化驻留 Studio 系统托盘」入口。
pub fn sync_studio_autostart(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let dir = if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            PathBuf::from(xdg).join("autostart")
        } else {
            let home = std::env::var("HOME").map_err(|e| e.to_string())?;
            PathBuf::from(home).join(".config/autostart")
        };
        let entry = dir.join("otoha-studio.desktop");
        if enabled {
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let exe = std::env::var("APPIMAGE")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    // 若当前正从便携目录的 `releases/<ver>/bin/otoha-studio` 启动，
                    // 优先写入稳定的 `current/bin/otoha-studio` 符号链接，避免版本升级后自启失效。
                    let current_exe = std::env::current_exe().ok()?;
                    let stable_link = std::env::var("OTOHA_HOME")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                        .map(PathBuf::from)
                        .or_else(|| {
                            std::env::var("HOME")
                                .ok()
                                .filter(|s| !s.is_empty())
                                .map(|h| PathBuf::from(h).join(".otoha"))
                        })
                        .map(|h| h.join("current/bin/otoha-studio"));
                    if let Some(link) = stable_link
                        && link.is_file()
                        && fs::canonicalize(&link).ok() == fs::canonicalize(&current_exe).ok()
                    {
                        return Some(link.to_string_lossy().to_string());
                    }
                    Some(current_exe.to_string_lossy().to_string())
                })
                .unwrap_or_else(|| "/usr/bin/otoha-studio".to_owned());
            let escaped_exe = exe
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('%', "%%");
            let content = format!(
                "[Desktop Entry]\nType=Application\nName=Otoha Studio\nExec=\"{escaped_exe}\" --minimized\nIcon=otoha-studio\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
            );
            fs::write(&entry, content).map_err(|e| e.to_string())?;
        } else if entry.is_file() {
            let _ = fs::remove_file(&entry);
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        const STUDIO_AGENT_LABEL: &str = "space.xyber-nova.otoha.studio";

        let home = std::env::var("HOME").map_err(|e| e.to_string())?;
        let dir = PathBuf::from(&home).join("Library/LaunchAgents");
        let plist = dir.join(format!("{STUDIO_AGENT_LABEL}.plist"));
        let uid = unsafe { geteuid() };
        let target = format!("gui/{uid}/{STUDIO_AGENT_LABEL}");

        if enabled {
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let current_exe = std::env::current_exe().ok();
            let current_canon = current_exe.as_ref().and_then(|p| fs::canonicalize(p).ok());
            // 优先使用标准安装路径中的 .app 可执行文件，否则回退到规范化后的当前可执行文件路径
            let candidates = [
                PathBuf::from("/Applications/Otoha Studio.app/Contents/MacOS/otoha-studio"),
                PathBuf::from(&home)
                    .join("Applications/Otoha Studio.app/Contents/MacOS/otoha-studio"),
            ];
            let exe = candidates
                .iter()
                .find(|cand| {
                    cand.is_file()
                        && (current_canon.is_none()
                            || fs::canonicalize(cand).ok() == current_canon)
                })
                .or_else(|| candidates.iter().find(|cand| cand.is_file()))
                .map(|p| p.to_string_lossy().to_string())
                .or_else(|| current_canon.map(|p| p.to_string_lossy().to_string()))
                .or_else(|| current_exe.map(|p| p.to_string_lossy().to_string()))
                .unwrap_or_else(|| "otoha-studio".to_owned());
            let escaped_exe = exe
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
                .replace('\'', "&apos;");
            let content = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{STUDIO_AGENT_LABEL}</string>\n  <key>ProgramArguments</key><array><string>{escaped_exe}</string><string>--minimized</string></array>\n  <key>RunAtLoad</key><true/>\n</dict>\n</plist>\n"
            );
            // 通过临时文件写入并 sync_all 后原子替换 plist，避免覆写中途留下残缺配置
            let tmp = dir.join(format!("{STUDIO_AGENT_LABEL}.{}.tmp", std::process::id()));
            let write_res = (|| -> Result<(), String> {
                let mut f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
                f.write_all(content.as_bytes()).map_err(|e| e.to_string())?;
                f.sync_all().map_err(|e| e.to_string())?;
                Ok(())
            })();
            if let Err(err) = write_res {
                let _ = fs::remove_file(&tmp);
                return Err(err);
            }
            if let Err(err) = fs::rename(&tmp, &plist) {
                let _ = fs::remove_file(&tmp);
                return Err(err.to_string());
            }
        } else {
            // 关闭时始终尝试通知 launchd 卸载服务项，再清理可能残留的 plist 文件
            let _ = std::process::Command::new("/bin/launchctl")
                .args(["bootout", &target])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            if plist.is_file() || plist.is_symlink() {
                let _ = fs::remove_file(&plist);
            }
        }
        Ok(())
    }

    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use std::ptr;

        type Hkey = *mut c_void;
        const HKEY_CURRENT_USER: Hkey = (-2147483647i32 as isize) as Hkey;
        const REG_SZ: u32 = 1;

        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn RegCreateKeyW(hkey: Hkey, lp_sub_key: *const u16, phk_result: *mut Hkey) -> u32;
            fn RegSetValueExW(
                hkey: Hkey,
                lp_value_name: *const u16,
                reserved: u32,
                dw_type: u32,
                lp_data: *const u8,
                cb_data: u32,
            ) -> u32;
            fn RegDeleteValueW(hkey: Hkey, lp_value_name: *const u16) -> u32;
            fn RegCloseKey(hkey: Hkey) -> u32;
        }

        fn to_wide(s: &str) -> Vec<u16> {
            use std::os::windows::ffi::OsStrExt;
            std::ffi::OsStr::new(s)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        }

        let subkey = to_wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
        let val_name = to_wide("OtohaStudio");
        let mut hkey: Hkey = ptr::null_mut();
        let rc = unsafe { RegCreateKeyW(HKEY_CURRENT_USER, subkey.as_ptr(), &mut hkey) };
        if rc != 0 || hkey.is_null() {
            return Err(format!("打开当前用户自启注册表项失败（错误码 {rc}）"));
        }

        let res = if enabled {
            let exe = std::env::current_exe()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| "otoha-studio.exe".to_owned());
            let cmd = format!("\"{exe}\" --minimized");
            let w_cmd = to_wide(&cmd);
            let set_rc = unsafe {
                RegSetValueExW(
                    hkey,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    w_cmd.as_ptr() as *const u8,
                    (w_cmd.len() * 2) as u32,
                )
            };
            if set_rc != 0 {
                Err(format!("写入 OtohaStudio 开机自启项失败（错误码 {set_rc}）"))
            } else {
                Ok(())
            }
        } else {
            unsafe {
                let _ = RegDeleteValueW(hkey, val_name.as_ptr());
            }
            Ok(())
        };

        unsafe {
            RegCloseKey(hkey);
        }
        res
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = enabled;
        Ok(())
    }
}
