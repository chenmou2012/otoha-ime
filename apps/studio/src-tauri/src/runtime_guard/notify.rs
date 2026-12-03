//! 跨平台后台服务拉起失败时的系统桌面通知与跨进程冷却去重。
//!
//! 许可证：GPL-3.0-or-later

use std::path::{Path, PathBuf};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

const CROSS_PROCESS_NOTIFY_COOLDOWN_SECS: u64 = 60;

fn env_flag_enabled(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "1")
}

/// 跨进程通知去重戳路径（与 `frontends/common/runtime_autostart.cpp` 保持一致）。
fn notify_stamp_path() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::temp_dir().join("otoha-autostart-notify.stamp")
    }
    #[cfg(not(windows))]
    {
        if let Ok(rt) = std::env::var("XDG_RUNTIME_DIR")
            && !rt.is_empty()
        {
            let dir = PathBuf::from(rt).join("otoha");
            let _ = std::fs::create_dir_all(&dir);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
            }
            return dir.join("autostart-notify.stamp");
        }
        PathBuf::from("/tmp/otoha-autostart-notify.stamp")
    }
}

/// 在指定时间戳文件上执行跨进程冷却判重；返回 `true` 表示本次可发送通知。
pub(crate) fn claim_notify_slot_at(stamp_path: &Path, now_secs: u64, cooldown_secs: u64) -> bool {
    if let Ok(raw) = std::fs::read_to_string(stamp_path)
        && let Ok(prev) = raw.trim().parse::<u64>()
        && now_secs >= prev
        && now_secs - prev < cooldown_secs
    {
        return false;
    }
    let _ = std::fs::write(stamp_path, format!("{now_secs}\n"));
    true
}

fn claim_cross_process_notify_slot() -> bool {
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if now_secs == 0 {
        return true;
    }
    let path = notify_stamp_path();
    claim_notify_slot_at(&path, now_secs, CROSS_PROCESS_NOTIFY_COOLDOWN_SECS)
}

#[cfg(windows)]
fn copy_utf16_trunc(dst: &mut [u16], src: &str) {
    if dst.is_empty() {
        return;
    }
    let mut idx = 0usize;
    let max_len = dst.len() - 1;
    for unit in src.encode_utf16() {
        if idx >= max_len {
            break;
        }
        dst[idx] = unit;
        idx += 1;
    }
    dst[idx] = 0;
}

/// 发送平台原生桌面系统通知，告知用户自动拉起 `otoha-runtime` 多次失败。
pub fn send_autostart_failure_notification(failures: u32, last_error: &str) {
    if env_flag_enabled("OTOHA_NO_NOTIFY") || !claim_cross_process_notify_slot() {
        return;
    }
    let title = "Otoha 后台推理服务启动失败";

    #[cfg(target_os = "linux")]
    {
        let detail = if last_error.is_empty() {
            String::new()
        } else {
            format!("（最后错误：{last_error}）")
        };
        let body = format!(
            "已连续 {failures} 次自动拉起 otoha-runtime 失败，中文候选暂时不可用{detail}。请打开 Otoha Studio 查看「环境体检」或在终端运行 otoha-runtime diagnostics 排查。"
        );
        let notify_ok = Command::new("notify-send")
            .args([
                "-a",
                "Otoha 音羽输入法",
                "-i",
                "otoha-studio",
                "-u",
                "critical",
                title,
                &body,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());

        if !notify_ok {
            let _ = Command::new("busctl")
                .args([
                    "--user",
                    "call",
                    "org.freedesktop.Notifications",
                    "/org/freedesktop/Notifications",
                    "org.freedesktop.Notifications",
                    "Notify",
                    "susssasa{sv}i",
                    "Otoha 音羽输入法",
                    "0",
                    "otoha-studio",
                    title,
                    &body,
                    "0",
                    "0",
                    "8000",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }

    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::{
            Shell::{
                NIF_ICON, NIF_INFO, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
                NOTIFYICONDATAW_0, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, HWND_MESSAGE, IDI_WARNING, LoadIconW,
            },
        };

        let detail = if last_error.is_empty() {
            String::new()
        } else {
            format!("（{last_error}）")
        };
        let body = format!(
            "已连续 {failures} 次自动拉起 otoha-runtime.exe 失败{detail}。请打开 Otoha Studio 查看环境体检，或重新运行安装程序修复。"
        );
        let title_owned = title.to_owned();
        let _ = std::thread::Builder::new()
            .name("otoha-win-notify".to_owned())
            .spawn(move || {
                let class_w: Vec<u16> = "STATIC\0".encode_utf16().collect();
                let name_w: Vec<u16> = "OtohaStudioNotifyHost\0".encode_utf16().collect();
                unsafe {
                    let hwnd = CreateWindowExW(
                        0,
                        class_w.as_ptr(),
                        name_w.as_ptr(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        HWND_MESSAGE,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null(),
                    );
                    if hwnd.is_null() {
                        return;
                    }
                    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                    nid.hWnd = hwnd;
                    nid.uID = 0x4F55;
                    nid.uFlags = NIF_ICON | NIF_TIP | NIF_INFO;
                    nid.hIcon = LoadIconW(std::ptr::null_mut(), IDI_WARNING);
                    nid.dwInfoFlags = NIIF_WARNING;
                    nid.Anonymous = NOTIFYICONDATAW_0 { uTimeout: 10_000 };
                    copy_utf16_trunc(&mut nid.szTip, "Otoha 音羽输入法");
                    copy_utf16_trunc(&mut nid.szInfoTitle, &title_owned);
                    copy_utf16_trunc(&mut nid.szInfo, &body);

                    if Shell_NotifyIconW(NIM_ADD, &nid) != 0 {
                        // 留出系统通知中心接管时间后再回收临时托盘图标。
                        std::thread::sleep(Duration::from_secs(10));
                        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                    }
                    let _ = DestroyWindow(hwnd);
                }
            });
    }

    #[cfg(target_os = "macos")]
    {
        let detail = if last_error.is_empty() {
            String::new()
        } else {
            format!("（{last_error}）")
        };
        let body = format!(
            "已连续 {failures} 次自动拉起 otoha-runtime 失败{detail}。请打开 Otoha Studio 查看「环境体检」排查。"
        );
        let safe_body = body.replace('\\', "\\\\").replace('"', "\\\"");
        let safe_title = title.replace('\\', "\\\\").replace('"', "\\\"");
        let script =
            format!("display notification \"{safe_body}\" with title \"{safe_title}\"");
        let _ = Command::new("osascript")
            .args(["-e", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = (failures, last_error, title);
    }
}

#[cfg(test)]
mod tests {
    use super::claim_notify_slot_at;

    #[test]
    fn cross_process_stamp_deduplicates_within_cooldown() {
        let dir = std::env::temp_dir().join(format!(
            "otoha-stamp-test-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let stamp = dir.join("autostart-notify.stamp");

        assert!(claim_notify_slot_at(&stamp, 1_000, 60));
        assert!(!claim_notify_slot_at(&stamp, 1_010, 60));
        assert!(!claim_notify_slot_at(&stamp, 1_059, 60));
        assert!(claim_notify_slot_at(&stamp, 1_060, 60));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
