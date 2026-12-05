//! 跨平台系统桌面通知与内部冷却去重（仅由 `otohactl` 统一发送）。
//!
//! 许可证：GPL-3.0-or-later

use crate::paths::default_state_dir;
use std::path::{Path, PathBuf};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

const AUTOSTART_NOTIFY_COOLDOWN_SECS: u64 = 60;

fn env_flag_enabled(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "1")
}

fn autostart_stamp_path() -> PathBuf {
    default_state_dir().join("autostart-notify.stamp")
}

/// 在指定时间戳文件上执行冷却判重；返回 `true` 表示本次允许发送通知。
pub(crate) fn claim_notify_slot_at(stamp_path: &Path, now_secs: u64, cooldown_secs: u64) -> bool {
    if let Ok(raw) = std::fs::read_to_string(stamp_path)
        && let Ok(prev) = raw.trim().parse::<u64>()
        && now_secs >= prev
        && now_secs - prev < cooldown_secs
    {
        return false;
    }
    if let Some(parent) = stamp_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(stamp_path, format!("{now_secs}\n"));
    true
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
    // 防止截断落在 UTF-16 高代理项（0xD800..=0xDBFF）产生孤立代理码元。
    if idx > 0 && (0xD800..=0xDBFF).contains(&dst[idx - 1]) {
        idx -= 1;
    }
    dst[idx] = 0;
}

/// 发送平台原生桌面系统通知（`urgent = true` 对应警告/错误级别）。
pub fn send_desktop_notification(title: &str, body: &str, urgent: bool) {
    if env_flag_enabled("OTOHA_NO_NOTIFY") {
        return;
    }

    #[cfg(target_os = "linux")]
    {
        let urgency = if urgent { "critical" } else { "normal" };
        let notify_ok = Command::new("notify-send")
            .args([
                "-a",
                "Otoha 音羽输入法",
                "-i",
                "otoha-studio",
                "-u",
                urgency,
                title,
                body,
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
                    body,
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
                NIF_ICON, NIF_INFO, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE,
                NOTIFYICONDATAW, NOTIFYICONDATAW_0, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, HWND_MESSAGE, IDI_INFORMATION, IDI_WARNING,
                LoadIconW,
            },
        };

        let class_w: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let name_w: Vec<u16> = "OtohaCtlNotifyHost\0".encode_utf16().collect();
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
            nid.uID = 0x4F56;
            nid.uFlags = NIF_ICON | NIF_TIP | NIF_INFO;
            nid.hIcon = LoadIconW(
                std::ptr::null_mut(),
                if urgent { IDI_WARNING } else { IDI_INFORMATION },
            );
            nid.dwInfoFlags = if urgent { NIIF_WARNING } else { NIIF_INFO };
            nid.Anonymous = NOTIFYICONDATAW_0 { uTimeout: 8_000 };
            copy_utf16_trunc(&mut nid.szTip, "Otoha 音羽输入法");
            copy_utf16_trunc(&mut nid.szInfoTitle, title);
            copy_utf16_trunc(&mut nid.szInfo, body);

            if Shell_NotifyIconW(NIM_ADD, &nid) != 0 {
                std::thread::sleep(Duration::from_millis(1500));
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            let _ = DestroyWindow(hwnd);
        }
    }

    #[cfg(target_os = "macos")]
    {
        let _ = urgent;
        let escape_as = |s: &str| {
            s.replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace(['\r', '\n'], " ")
        };
        let safe_body = escape_as(body);
        let safe_title = escape_as(title);
        let script = format!("display notification \"{safe_body}\" with title \"{safe_title}\"");
        let _ = Command::new("osascript")
            .args(["-e", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = (title, body, urgent);
    }
}

/// 自动拉起 `otoha-runtime` 连续失败超过阈值时发送告警通知（带冷却防刷屏）。
pub fn send_autostart_failure_notification(failures: u32, last_error: &str) {
    if env_flag_enabled("OTOHA_NO_NOTIFY") {
        return;
    }
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if now_secs > 0
        && !claim_notify_slot_at(
            &autostart_stamp_path(),
            now_secs,
            AUTOSTART_NOTIFY_COOLDOWN_SECS,
        )
    {
        return;
    }
    let detail = if last_error.is_empty() {
        String::new()
    } else {
        format!("（最后错误：{last_error}）")
    };
    let body = format!(
        "已连续 {failures} 次自动拉起 otoha-runtime 失败，中文候选暂时不可用{detail}。请运行 otohactl doctor 或打开 Otoha Studio 查看「环境体检」排查。"
    );
    send_desktop_notification("Otoha 后台推理服务启动失败", &body, true);
}

#[cfg(test)]
mod tests {
    use super::claim_notify_slot_at;

    #[test]
    fn notify_stamp_deduplicates_within_cooldown() {
        let dir = std::env::temp_dir().join(format!("otoha-notify-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let stamp = dir.join("autostart-notify.stamp");

        assert!(claim_notify_slot_at(&stamp, 1_000, 60));
        assert!(!claim_notify_slot_at(&stamp, 1_010, 60));
        assert!(!claim_notify_slot_at(&stamp, 1_059, 60));
        assert!(claim_notify_slot_at(&stamp, 1_060, 60));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
