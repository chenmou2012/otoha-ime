//! Linux 系统桌面通知与冷却去重（仅在守护进程自动拉起连续失败超阈值时发送）。
//!
//! 许可证：GPL-3.0-or-later

#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const AUTOSTART_NOTIFY_COOLDOWN_SECS: u64 = 60;

fn env_flag_enabled(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "1")
}

fn autostart_stamp_path() -> PathBuf {
    let base = std::env::var("XDG_STATE_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .filter(|s| !s.is_empty())
                .map(|h| PathBuf::from(h).join(".local/state"))
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join("otoha").join("autostart-notify.stamp")
}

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
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (title, body, urgent);
    }
}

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
        let dir = std::env::temp_dir().join(format!("otoha-notify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stamp = dir.join("autostart-notify.stamp");
        let _ = std::fs::remove_file(&stamp);

        assert!(claim_notify_slot_at(&stamp, 1_000, 60));
        assert!(!claim_notify_slot_at(&stamp, 1_010, 60));
        assert!(!claim_notify_slot_at(&stamp, 1_059, 60));
        assert!(claim_notify_slot_at(&stamp, 1_060, 60));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
