//! `otoha-runtime` 生命周期管理与平台服务托管入口（Linux `systemd --user` / macOS `launchd`）。
//!
//! 许可证：GPL-3.0-or-later

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;

use crate::{ipc, notify};
use anyhow::{Result, bail};
pub use otoha_protocol::types::{DEFAULT_UPDATE_POLL_INTERVAL_SECS, ServiceStatus};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const AUTOSTART_NOTIFY_FAILURE_THRESHOLD: u32 = 3;
pub const AUTOSTART_MAX_ATTEMPTS: u32 = AUTOSTART_NOTIFY_FAILURE_THRESHOLD + 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum BootstrapOutcome {
    AlreadyOnline,
    Started { attempts: u32 },
    FailedNotified { failures: u32, last_error: String },
}

fn env_flag_enabled(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "1")
}

pub fn current_ctl_bin_string() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "otohactl".to_owned())
}

pub fn spawn_platform_worker(endpoint: &str) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        linux::spawn_worker(endpoint)
    }
    #[cfg(target_os = "macos")]
    {
        macos::spawn_worker(endpoint)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = endpoint;
        bail!("当前操作系统暂不支持自动拉起 otoha-runtime")
    }
}

pub fn stop_runtime(endpoint: &str) -> Result<String> {
    #[cfg(target_os = "linux")]
    if let Ok(Some(msg)) = linux::stop_via_systemd(endpoint) {
        return Ok(msg);
    }
    #[cfg(target_os = "macos")]
    if let Ok(Some(msg)) = macos::stop_via_launchd(endpoint) {
        return Ok(msg);
    }

    if ipc::get_status(endpoint).is_err() {
        return Ok("otoha-runtime 当前未运行".to_owned());
    }
    let _ = ipc::shutdown_worker(endpoint);
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(80));
        if ipc::get_status(endpoint).is_err() {
            return Ok("已平滑停止 otoha-runtime 后台服务".to_owned());
        }
    }
    bail!("已发送停止指令，但 otoha-runtime 未在超时前退出")
}

pub fn restart_runtime(endpoint: &str) -> Result<String> {
    #[cfg(target_os = "linux")]
    if let Ok(Some(msg)) = linux::restart_via_systemd(endpoint) {
        return Ok(msg);
    }
    #[cfg(target_os = "macos")]
    if let Ok(Some(msg)) = macos::restart_via_launchd(endpoint) {
        return Ok(msg);
    }

    if ipc::get_status(endpoint).is_ok() {
        let _ = ipc::shutdown_worker(endpoint);
        for _ in 0..25 {
            std::thread::sleep(Duration::from_millis(80));
            if ipc::get_status(endpoint).is_err() {
                break;
            }
        }
    }
    spawn_platform_worker(endpoint)?;
    Ok("已重新拉起本地 otoha-runtime 后台服务".to_owned())
}

pub fn ensure_runtime_with_retries<P, L, N, S>(
    max_attempts: u32,
    mut is_online: P,
    mut launch_once: L,
    mut on_notify_failed: N,
    mut sleep_fn: S,
) -> BootstrapOutcome
where
    P: FnMut() -> bool,
    L: FnMut() -> Result<()>,
    N: FnMut(u32, &str),
    S: FnMut(Duration),
{
    if is_online() {
        return BootstrapOutcome::AlreadyOnline;
    }

    let mut failures = 0u32;
    let mut last_error = String::new();
    for attempt in 1..=max_attempts {
        match launch_once() {
            Ok(()) => return BootstrapOutcome::Started { attempts: attempt },
            Err(err) => {
                failures += 1;
                last_error = err.to_string();
                if is_online() {
                    return BootstrapOutcome::Started { attempts: attempt };
                }
                if attempt < max_attempts {
                    sleep_fn(Duration::from_secs(1));
                }
            }
        }
    }

    if failures > AUTOSTART_NOTIFY_FAILURE_THRESHOLD {
        on_notify_failed(failures, &last_error);
    }
    BootstrapOutcome::FailedNotified {
        failures,
        last_error,
    }
}

pub fn ensure_runtime(endpoint: &str, quiet_notify: bool) -> BootstrapOutcome {
    if env_flag_enabled("OTOHA_NO_AUTOSTART") {
        return BootstrapOutcome::AlreadyOnline;
    }
    if ipc::get_status(endpoint).is_ok() {
        return BootstrapOutcome::AlreadyOnline;
    }
    ensure_runtime_with_retries(
        AUTOSTART_MAX_ATTEMPTS,
        || ipc::get_status(endpoint).is_ok(),
        || spawn_platform_worker(endpoint),
        |failures, err| {
            if !quiet_notify {
                notify::send_autostart_failure_notification(failures, err);
            }
        },
        std::thread::sleep,
    )
}

pub fn query_service_status(endpoint: &str) -> ServiceStatus {
    let runtime_online = ipc::get_status(endpoint).is_ok();
    #[cfg(target_os = "linux")]
    {
        linux::query_status(runtime_online)
    }
    #[cfg(target_os = "macos")]
    {
        macos::query_status(runtime_online)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        ServiceStatus {
            platform: std::env::consts::OS.to_owned(),
            manager: "none".to_owned(),
            runtime_online,
            runtime_service_installed: false,
            runtime_service_enabled: false,
            background_updater_active: runtime_online,
            update_poll_interval_secs: DEFAULT_UPDATE_POLL_INTERVAL_SECS,
            runtime_bin: "otoha-runtime".to_owned(),
            ctl_bin: current_ctl_bin_string(),
        }
    }
}

pub fn install_services() -> Result<String> {
    #[cfg(target_os = "linux")]
    {
        linux::install_services()
    }
    #[cfg(target_os = "macos")]
    {
        macos::install_services()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        bail!("当前操作系统暂不支持原生服务注册")
    }
}

pub fn uninstall_services() -> Result<String> {
    #[cfg(target_os = "linux")]
    {
        linux::uninstall_services()
    }
    #[cfg(target_os = "macos")]
    {
        macos::uninstall_services()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        bail!("当前操作系统暂不支持原生服务卸载")
    }
}

pub fn reload_frontend(restart_for_so: bool) -> Result<String> {
    #[cfg(target_os = "linux")]
    {
        linux::reload_fcitx5_frontend(restart_for_so)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = restart_for_so;
        Ok("当前平台无需执行 Linux Fcitx5 前端重载".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn bootstrap_skips_when_already_online() {
        let launches = Cell::new(0u32);
        let notifies = Cell::new(0u32);
        let outcome = ensure_runtime_with_retries(
            AUTOSTART_MAX_ATTEMPTS,
            || true,
            || {
                launches.set(launches.get() + 1);
                Ok(())
            },
            |_, _| notifies.set(notifies.get() + 1),
            |_| {},
        );
        assert_eq!(outcome, BootstrapOutcome::AlreadyOnline);
        assert_eq!(launches.get(), 0);
        assert_eq!(notifies.get(), 0);
    }

    #[test]
    fn bootstrap_recovers_on_fourth_attempt_without_notify() {
        let launches = Cell::new(0u32);
        let notifies = Cell::new(0u32);
        let outcome = ensure_runtime_with_retries(
            AUTOSTART_MAX_ATTEMPTS,
            || false,
            || {
                let n = launches.get() + 1;
                launches.set(n);
                if n < 4 {
                    bail!("启动超时 #{n}")
                }
                Ok(())
            },
            |_, _| notifies.set(notifies.get() + 1),
            |_| {},
        );
        assert_eq!(outcome, BootstrapOutcome::Started { attempts: 4 });
        assert_eq!(notifies.get(), 0);
    }

    #[test]
    fn bootstrap_notifies_after_more_than_three_failures() {
        let notifies = Cell::new(0u32);
        let outcome = ensure_runtime_with_retries(
            AUTOSTART_MAX_ATTEMPTS,
            || false,
            || bail!("找不到二进制"),
            |f, _| {
                assert_eq!(f, 4);
                notifies.set(notifies.get() + 1);
            },
            |_| {},
        );
        assert_eq!(
            outcome,
            BootstrapOutcome::FailedNotified {
                failures: 4,
                last_error: "找不到二进制".to_owned()
            }
        );
        assert_eq!(notifies.get(), 1);
    }
}
