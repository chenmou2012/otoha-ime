//! Otoha Studio 跨平台后台推理服务（`otoha-runtime`）自动拉起与系统通知告警。
//!
//! - Linux：优先通过 `systemctl --user start otoha-worker.service` 幂等拉起，
//!   无 systemd 用户会话或显式覆盖环境变量时回退直启 `otoha-runtime` 二进制；
//!   通知优先调用 `notify-send`，缺失时回退 `busctl` 调用 `org.freedesktop.Notifications`。
//! - Windows：无窗口静默拉起同级或指定路径的 `otoha-runtime.exe serve --auto`；
//!   通知通过独立消息窗口调用原生 `Shell_NotifyIconW`（`NIF_INFO`）触发系统通知中心弹窗。
//! - macOS：优先查找同级、InputMethodKit 应用包内或常见安装路径的 `otoha-runtime` 静默拉起；
//!   通知通过 `osascript` 调用原生通知中心弹窗。
//! - 连续失败超过 3 次（即第 4 次拉起仍未就绪）时触发一次系统通知，并通过共享时间戳文件与输入法前端跨进程去重。
//!
//! 许可证：GPL-3.0-or-later

use crate::ipc;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 触发系统通知的连续失败阈值（失败超过 3 次，即达到第 4 次失败时通知）。
pub const AUTOSTART_NOTIFY_FAILURE_THRESHOLD: u32 = 3;

/// 启动引导阶段最多尝试次数（首启 + 3 次重试 = 4 次，全部失败即超过 3 次）。
pub const AUTOSTART_MAX_ATTEMPTS: u32 = AUTOSTART_NOTIFY_FAILURE_THRESHOLD + 1;

const CROSS_PROCESS_NOTIFY_COOLDOWN_SECS: u64 = 60;

/// 启动自动拉起引导结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BootstrapOutcome {
    /// 启动时推理服务已在线，无需拉起。
    AlreadyOnline,
    /// 已在若干次尝试内成功拉起并就绪。
    Started { attempts: u32 },
    /// 连续失败次数超过阈值并已发送系统通知。
    FailedNotified { failures: u32, last_error: String },
}

fn env_flag_enabled(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "1")
}

/// 跨进程通知去重戳路径（与 `common/ipc_client.cpp` 保持一致）。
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
fn claim_notify_slot_at(stamp_path: &Path, now_secs: u64, cooldown_secs: u64) -> bool {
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

#[cfg(target_os = "linux")]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
}

#[cfg(target_os = "linux")]
fn has_systemd_user_unit() -> bool {
    let Ok(rt) = std::env::var("XDG_RUNTIME_DIR") else {
        return false;
    };
    if rt.is_empty() || !PathBuf::from(&rt).join("systemd/private").exists() {
        return false;
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
        && PathBuf::from(home)
            .join(".config/systemd/user/otoha-worker.service")
            .is_file()
    {
        return true;
    }
    Path::new("/usr/lib/systemd/user/otoha-worker.service").is_file()
        || Path::new("/etc/systemd/user/otoha-worker.service").is_file()
}

#[cfg(target_os = "linux")]
fn locate_linux_runtime_bin() -> Result<PathBuf, String> {
    if let Ok(env_bin) = std::env::var("OTOHA_RUNTIME_BIN")
        && !env_bin.is_empty()
    {
        let p = PathBuf::from(&env_bin);
        if is_executable_file(&p) {
            return Ok(p);
        }
        return Err(format!("OTOHA_RUNTIME_BIN 指向的可执行文件不存在：{env_bin}"));
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let adjacent = dir.join("otoha-runtime");
        if is_executable_file(&adjacent) {
            return Ok(adjacent);
        }
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        let local_bin = PathBuf::from(home).join(".local/bin/otoha-runtime");
        if is_executable_file(&local_bin) {
            return Ok(local_bin);
        }
    }
    for cand in [
        "/usr/lib/otoha/otoha-runtime",
        "/usr/lib64/otoha/otoha-runtime",
        "/usr/bin/otoha-runtime",
    ] {
        let p = PathBuf::from(cand);
        if is_executable_file(&p) {
            return Ok(p);
        }
    }
    Ok(PathBuf::from("otoha-runtime"))
}

/// 在 Linux 上拉起一次 `otoha-runtime` 并等待本地 Socket 就绪。
#[cfg(target_os = "linux")]
pub fn spawn_linux_worker(ep: &str) -> Result<(), String> {
    let custom_sock = std::env::var("OTOHA_WORKER_SOCKET").is_ok_and(|v| !v.is_empty());
    let custom_bin = std::env::var("OTOHA_RUNTIME_BIN").is_ok_and(|v| !v.is_empty());

    if !custom_sock && !custom_bin && has_systemd_user_unit() {
        let out = Command::new("systemctl")
            .args(["--user", "start", "otoha-worker.service"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("无法调用 systemctl 启动 otoha-worker.service：{e}"))?;
        if !out.status.success() {
            let err_text = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            return Err(if err_text.is_empty() {
                format!("systemctl 启动 otoha-worker.service 失败（{}）", out.status)
            } else {
                format!("systemctl 启动 otoha-worker.service 失败：{err_text}")
            });
        }
        let deadline = Instant::now() + Duration::from_millis(3500);
        while Instant::now() < deadline {
            if ipc::get_status(ep).is_ok() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        return Err("已触发 otoha-worker.service，但等待本地 Socket 就绪超时".to_owned());
    }

    let bin = locate_linux_runtime_bin()?;
    let mut child = Command::new(&bin)
        .args(["serve", "--auto", ep])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("无法拉起 {}：{e}", bin.display()))?;

    let deadline = Instant::now() + Duration::from_millis(3500);
    while Instant::now() < deadline {
        if ipc::get_status(ep).is_ok() {
            return Ok(());
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("otoha-runtime 启动后异常退出（{status}）"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("已启动 otoha-runtime，但等待本地 Socket 就绪超时".to_owned())
}

#[cfg(windows)]
fn locate_windows_runtime_exe() -> Result<PathBuf, String> {
    if let Ok(env_bin) = std::env::var("OTOHA_RUNTIME_BIN")
        && !env_bin.is_empty()
    {
        let p = PathBuf::from(&env_bin);
        if p.is_file() {
            return Ok(p);
        }
        return Err(format!("OTOHA_RUNTIME_BIN 指向的可执行文件不存在：{env_bin}"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let adjacent = dir.join("otoha-runtime.exe");
        if adjacent.is_file() {
            return Ok(adjacent);
        }
    }
    Ok(PathBuf::from("otoha-runtime.exe"))
}

/// 在 Windows 上以无窗口方式静默拉起 `otoha-runtime.exe` 并等待命名管道就绪。
#[cfg(windows)]
pub fn spawn_windows_worker(ep: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

    let bin = locate_windows_runtime_exe()?;
    let mut child = Command::new(&bin)
        .args(["serve", "--auto", ep])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW | ABOVE_NORMAL_PRIORITY_CLASS | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map_err(|e| format!("无法拉起 {}：{e}", bin.display()))?;

    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if ipc::get_status(ep).is_ok() {
            return Ok(());
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("otoha-runtime.exe 启动后异常退出（{status}）"));
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    Err("已启动 otoha-runtime.exe，但等待本地命名管道就绪超时".to_owned())
}

/// 在 macOS 上静默拉起 `otoha-runtime` 并等待本地 Unix 套接字就绪。
#[cfg(target_os = "macos")]
fn locate_macos_runtime_exe() -> Result<PathBuf, String> {
    if let Ok(env_bin) = std::env::var("OTOHA_RUNTIME_BIN")
        && !env_bin.is_empty()
    {
        let p = PathBuf::from(&env_bin);
        if p.is_file() {
            return Ok(p);
        }
        return Err(format!("OTOHA_RUNTIME_BIN 指向的可执行文件不存在：{env_bin}"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let adjacent = dir.join("otoha-runtime");
        if adjacent.is_file() {
            return Ok(adjacent);
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let candidates = [
        PathBuf::from(&home).join("Library/Input Methods/Otoha.app/Contents/MacOS/otoha-runtime"),
        PathBuf::from("/Library/Input Methods/Otoha.app/Contents/MacOS/otoha-runtime"),
        PathBuf::from(&home).join(".local/bin/otoha-runtime"),
        PathBuf::from("/opt/homebrew/bin/otoha-runtime"),
        PathBuf::from("/usr/local/bin/otoha-runtime"),
    ];
    for c in candidates {
        if c.is_file() {
            return Ok(c);
        }
    }
    Ok(PathBuf::from("otoha-runtime"))
}

/// 在 macOS 上拉起一次 `otoha-runtime` 并等待本地套接字就绪。
#[cfg(target_os = "macos")]
pub fn spawn_macos_worker(ep: &str) -> Result<(), String> {
    use std::os::unix::process::CommandExt;

    let bin = locate_macos_runtime_exe()?;
    let mut cmd = Command::new(&bin);
    cmd.args(["serve", "--auto", ep])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("无法拉起 {}：{e}", bin.display()))?;

    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if ipc::get_status(ep).is_ok() {
            return Ok(());
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("otoha-runtime 启动后异常退出（{status}）"));
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    Err("已启动 otoha-runtime，但等待本地 Unix 套接字就绪超时".to_owned())
}

/// 按当前操作系统执行一次 `otoha-runtime` 拉起尝试。
pub fn spawn_platform_worker(ep: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        spawn_linux_worker(ep)
    }
    #[cfg(target_os = "macos")]
    {
        spawn_macos_worker(ep)
    }
    #[cfg(windows)]
    {
        spawn_windows_worker(ep)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = ep;
        Err("当前操作系统暂不支持自动拉起 otoha-runtime".to_owned())
    }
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
        let script = format!(
            "display notification \"{safe_body}\" with title \"{safe_title}\""
        );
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
    L: FnMut() -> Result<(), String>,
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
                last_error = err;
                // 若并发启动的前端刚把守护进程拉起来，立即结束重试，避免误报失败。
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

/// 在 Studio 启动阶段于后台执行一次跨平台推理服务巡检与自动拉起（不阻塞界面渲染）。
pub fn ensure_runtime_on_startup_blocking(ep: &str) -> BootstrapOutcome {
    if env_flag_enabled("OTOHA_NO_AUTOSTART") {
        return BootstrapOutcome::AlreadyOnline;
    }
    ensure_runtime_with_retries(
        AUTOSTART_MAX_ATTEMPTS,
        || ipc::get_status(ep).is_ok(),
        || spawn_platform_worker(ep),
        send_autostart_failure_notification,
        std::thread::sleep,
    )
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
    fn bootstrap_recovers_on_fourth_attempt_without_notification() {
        let launches = Cell::new(0u32);
        let notifies = Cell::new(0u32);
        let outcome = ensure_runtime_with_retries(
            AUTOSTART_MAX_ATTEMPTS,
            || false,
            || {
                let n = launches.get() + 1;
                launches.set(n);
                if n < 4 {
                    Err(format!("第 {n} 次拉起失败"))
                } else {
                    Ok(())
                }
            },
            |_, _| notifies.set(notifies.get() + 1),
            |_| {},
        );
        assert_eq!(outcome, BootstrapOutcome::Started { attempts: 4 });
        assert_eq!(launches.get(), 4);
        assert_eq!(notifies.get(), 0);
    }

    #[test]
    fn bootstrap_notifies_once_when_failures_exceed_three() {
        let launches = Cell::new(0u32);
        let notified_count = Cell::new(0u32);
        let notified_failures = Cell::new(0u32);
        let outcome = ensure_runtime_with_retries(
            AUTOSTART_MAX_ATTEMPTS,
            || false,
            || {
                let n = launches.get() + 1;
                launches.set(n);
                Err(format!("spawn failed #{n}"))
            },
            |fails, _err| {
                notified_count.set(notified_count.get() + 1);
                notified_failures.set(fails);
            },
            |_| {},
        );
        assert_eq!(
            outcome,
            BootstrapOutcome::FailedNotified {
                failures: 4,
                last_error: "spawn failed #4".to_owned(),
            }
        );
        assert_eq!(launches.get(), 4);
        assert_eq!(notified_count.get(), 1);
        assert_eq!(notified_failures.get(), 4);
    }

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
