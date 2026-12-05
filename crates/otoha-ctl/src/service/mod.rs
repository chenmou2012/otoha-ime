//! 跨平台 `otoha-runtime` 生命周期管理与原生更新定时器统一入口。
//!
//! 许可证：GPL-3.0-or-later

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(any(target_os = "macos", test))]
pub mod macos;
#[cfg(any(windows, test))]
pub mod windows;

use crate::{ipc, lock, notify};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::{path::Path, time::Duration};

/// 触发系统通知的连续失败阈值（失败超过 3 次，即第 4 次仍失败时通知）。
pub const AUTOSTART_NOTIFY_FAILURE_THRESHOLD: u32 = 3;

/// 启动引导阶段最多尝试次数（首启 + 3 次重试 = 4 次）。
pub const AUTOSTART_MAX_ATTEMPTS: u32 = AUTOSTART_NOTIFY_FAILURE_THRESHOLD + 1;

/// 跨平台服务与定时更新任务状态摘要。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceStatus {
    pub platform: String,
    pub manager: String,
    pub runtime_online: bool,
    pub runtime_service_installed: bool,
    pub runtime_service_enabled: bool,
    pub update_timer_installed: bool,
    pub update_timer_enabled: bool,
    pub runtime_bin: String,
    pub ctl_bin: String,
}

/// `service ensure` 引导结果。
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

/// 定位当前可执行文件自身路径（供安装服务定义与状态展示使用）。
pub fn current_ctl_bin_string() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "otohactl".to_owned())
}

/// 按平台执行一次 `otoha-runtime` 启动尝试并等待本地 IPC 就绪。
pub fn spawn_platform_worker(endpoint: &str) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        linux::spawn_worker(endpoint)
    }
    #[cfg(target_os = "macos")]
    {
        macos::spawn_worker(endpoint)
    }
    #[cfg(windows)]
    {
        windows::spawn_worker(endpoint)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = endpoint;
        bail!("当前操作系统暂不支持自动拉起 otoha-runtime")
    }
}

/// 停止运行中的 `otoha-runtime`（优先通过 OS 服务管理器停止，否则通过 IPC `shutdown`）。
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

/// 跨平台平滑重启 `otoha-runtime`。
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

/// 可测试的启动自动拉起状态机：服务离线时按上限重试，失败超过 3 次触发系统通知。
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

/// 串行化确保 `otoha-runtime` 在线：先抢占 `runtime-ensure.lock` 防止前端与 Studio 并发重复拉起。
pub fn ensure_runtime(endpoint: &str, state_path: &Path, quiet_notify: bool) -> BootstrapOutcome {
    if env_flag_enabled("OTOHA_NO_AUTOSTART") {
        return BootstrapOutcome::AlreadyOnline;
    }
    if ipc::get_status(endpoint).is_ok() {
        return BootstrapOutcome::AlreadyOnline;
    }
    let _guard = lock::lock_runtime_ensure(state_path).ok();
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

/// 查询当前平台服务与更新定时器状态（通过 IPC 探测引擎在线态）。
pub fn query_service_status(endpoint: &str) -> ServiceStatus {
    query_service_status_with_online(ipc::get_status(endpoint).is_ok())
}

/// 在调用方已知引擎在线态时直接组装服务状态，避免重复触发本地 IPC。
pub fn query_service_status_with_online(runtime_online: bool) -> ServiceStatus {
    #[cfg(target_os = "linux")]
    {
        linux::query_status(runtime_online)
    }
    #[cfg(target_os = "macos")]
    {
        macos::query_status(runtime_online)
    }
    #[cfg(windows)]
    {
        windows::query_status(runtime_online)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        ServiceStatus {
            platform: std::env::consts::OS.to_owned(),
            manager: "none".to_owned(),
            runtime_online,
            runtime_service_installed: false,
            runtime_service_enabled: false,
            update_timer_installed: false,
            update_timer_enabled: false,
            runtime_bin: "otoha-runtime".to_owned(),
            ctl_bin: current_ctl_bin_string(),
        }
    }
}

/// 安装并启用当前平台的 `otoha-runtime` 原生保活服务（同时部署更新定时器定义，默认按 `enable_timer` 决定是否启用）。
pub fn install_services(enable_timer: bool) -> Result<String> {
    #[cfg(target_os = "linux")]
    {
        linux::install_services(enable_timer)
    }
    #[cfg(target_os = "macos")]
    {
        macos::install_services(enable_timer)
    }
    #[cfg(windows)]
    {
        windows::install_services(enable_timer)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = enable_timer;
        bail!("当前操作系统暂不支持原生服务注册")
    }
}

/// 卸载并清理当前平台的 `otoha-runtime` 服务与更新定时器定义。
pub fn uninstall_services() -> Result<String> {
    #[cfg(target_os = "linux")]
    {
        linux::uninstall_services()
    }
    #[cfg(target_os = "macos")]
    {
        macos::uninstall_services()
    }
    #[cfg(windows)]
    {
        windows::uninstall_services()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        bail!("当前操作系统暂不支持原生服务卸载")
    }
}

/// 安全重载或重启当前平台的输入法前端（Linux 区分 KDE Wayland / 其他桌面；其他平台返回说明）。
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

/// 联动启用或停用当前平台的后台定时更新任务（忽略无服务管理器环境下的非致命失败）。
pub fn sync_update_timer(enabled: bool) -> Result<String> {
    #[cfg(target_os = "linux")]
    {
        linux::sync_update_timer(enabled)
    }
    #[cfg(target_os = "macos")]
    {
        macos::sync_update_timer(enabled)
    }
    #[cfg(windows)]
    {
        windows::sync_update_timer(enabled)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = enabled;
        bail!("当前操作系统暂不支持定时更新任务")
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
