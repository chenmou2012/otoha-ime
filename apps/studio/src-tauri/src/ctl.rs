//! Otoha Studio 直连本地 `otoha-runtime` Unix Domain Socket 的零网络 IPC 客户端层。
//!
//! 仅在守护进程离线或显式重启时调用 Linux `systemctl --user`（或直接拉起 `otoha-runtime serve --auto`）；
//! 常规所有状态查询、配置、模型/包/SAE 补丁管理与流式更新进度均直连本地 Unix Socket。
//!
//! 许可证：GPL-3.0-or-later

use anyhow::{Result, anyhow, bail};
use otoha_protocol::{
    client::{client_roundtrip, client_roundtrip_stream, default_endpoint},
    types::{DEFAULT_UPDATE_POLL_INTERVAL_SECS, ServiceStatus},
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
const WORKER_UNIT: &str = "otoha-worker.service";

/// 返回当前生效的本地 Unix Socket 地址（支持 `OTOHA_WORKER_SOCKET` 覆盖）。
pub fn endpoint() -> String {
    default_endpoint()
}

fn check_ok(val: Value) -> Result<Value> {
    if val.get("ok").and_then(Value::as_bool) == Some(false) {
        let msg = val
            .get("error")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("otoha-runtime 执行失败");
        bail!("{msg}");
    }
    Ok(val)
}

/// 同步向指定端点发送单次 JSON RPC 并校验响应（供托盘与端到端测试使用）。
pub fn rpc_at_blocking(ep: &str, req: &Value, timeout: Duration) -> Result<Value> {
    let val = client_roundtrip(ep, req, timeout)
        .map_err(|e| anyhow!("无法连接本地 otoha-runtime 守护进程（{ep}）：{e}"))?;
    check_ok(val)
}

/// 同步向默认端点发送单次 JSON RPC。
pub fn rpc_blocking(req: &Value, timeout: Duration) -> Result<Value> {
    rpc_at_blocking(&endpoint(), req, timeout)
}

/// 异步向默认端点发送单次 JSON RPC（内部在阻塞线程池执行 Unix Socket 往返，不阻塞 Tauri 主循环）。
pub async fn rpc(req: Value, timeout: Duration) -> Result<Value> {
    let ep = endpoint();
    tokio::task::spawn_blocking(move || rpc_at_blocking(&ep, &req, timeout))
        .await
        .map_err(|e| anyhow!("IPC 任务执行异常：{e}"))?
}

/// 异步向默认端点发送支持流式进度回推的 JSON RPC（每条 `progress` 事件实时回调 `on_progress`）。
pub async fn rpc_stream<F>(req: Value, timeout: Duration, on_progress: F) -> Result<Value>
where
    F: FnMut(Value) + Send + 'static,
{
    let ep = endpoint();
    tokio::task::spawn_blocking(move || {
        let val = client_roundtrip_stream(&ep, &req, timeout, on_progress)
            .map_err(|e| anyhow!("无法连接本地 otoha-runtime 守护进程（{ep}）：{e}"))?;
        check_ok(val)
    })
    .await
    .map_err(|e| anyhow!("IPC 流式任务执行异常：{e}"))?
}

#[cfg(target_os = "linux")]
fn has_systemd_user_bus() -> bool {
    std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .is_some_and(|rt| PathBuf::from(rt).join("systemd/private").exists())
}

#[cfg(target_os = "linux")]
fn unit_exists_anywhere(unit: &str) -> bool {
    use std::path::Path;
    let user_dir = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|d| PathBuf::from(d).join("systemd/user"))
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .filter(|h| !h.is_empty())
                .map(|h| PathBuf::from(h).join(".config/systemd/user"))
        });
    if user_dir.is_some_and(|d| d.join(unit).is_file()) {
        return true;
    }
    Path::new("/usr/lib/systemd/user").join(unit).is_file()
        || Path::new("/etc/systemd/user").join(unit).is_file()
}

#[cfg(target_os = "linux")]
fn is_unit_enabled(unit: &str) -> bool {
    has_systemd_user_bus()
        && Command::new("systemctl")
            .args(["--user", "is-enabled", unit])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

fn locate_runtime_bin() -> PathBuf {
    let bin_name = if cfg!(windows) {
        "otoha-runtime.exe"
    } else {
        "otoha-runtime"
    };
    if let Ok(env_bin) = std::env::var("OTOHA_RUNTIME_BIN")
        && !env_bin.trim().is_empty()
    {
        return PathBuf::from(env_bin.trim());
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let adj = dir.join(bin_name);
        if adj.is_file() {
            return adj;
        }
    }
    #[cfg(unix)]
    {
        if let Ok(home) = std::env::var("HOME")
            && !home.is_empty()
        {
            #[cfg(target_os = "macos")]
            {
                let user_im = PathBuf::from(&home)
                    .join("Library/Input Methods/Otoha.app/Contents/MacOS/otoha-runtime");
                if user_im.is_file() {
                    return user_im;
                }
            }
            for rel in [".otoha/current/bin/otoha-runtime", ".local/bin/otoha-runtime"] {
                let p = PathBuf::from(&home).join(rel);
                if p.is_file() {
                    return p;
                }
            }
        }
        #[cfg(target_os = "macos")]
        for mac_sys in [
            "/Library/Input Methods/Otoha.app/Contents/MacOS/otoha-runtime",
            "/opt/homebrew/bin/otoha-runtime",
        ] {
            let p = PathBuf::from(mac_sys);
            if p.is_file() {
                return p;
            }
        }
        for sys in [
            "/usr/lib/otoha/otoha-runtime",
            "/usr/lib64/otoha/otoha-runtime",
            "/usr/local/bin/otoha-runtime",
            "/usr/bin/otoha-runtime",
        ] {
            let p = PathBuf::from(sys);
            if p.is_file() {
                return p;
            }
        }
    }
    #[cfg(windows)]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA")
            && !local_app_data.is_empty()
        {
            let p = PathBuf::from(&local_app_data)
                .join("Otoha")
                .join(bin_name);
            if p.is_file() {
                return p;
            }
        }
        if let Ok(profile) = std::env::var("USERPROFILE")
            && !profile.is_empty()
        {
            let p = PathBuf::from(&profile)
                .join(".otoha")
                .join("current")
                .join("bin")
                .join(bin_name);
            if p.is_file() {
                return p;
            }
        }
    }
    PathBuf::from(bin_name)
}

fn spawn_runtime_detached(bin: &std::path::Path, ep: &str) -> std::io::Result<std::process::Child> {
    let mut cmd = Command::new(bin);
    cmd.args(["serve", "--auto", ep])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()
}

#[cfg(target_os = "macos")]
const MACOS_RUNTIME_LABEL: &str = "space.xyber-nova.otoha.runtime";

#[cfg(target_os = "macos")]
fn macos_gui_domain() -> String {
    let uid = Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "501".to_owned());
    format!("gui/{uid}")
}

#[cfg(target_os = "macos")]
fn macos_runtime_plist() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    if home.is_empty() {
        return None;
    }
    Some(PathBuf::from(home).join(format!("Library/LaunchAgents/{MACOS_RUNTIME_LABEL}.plist")))
}

#[cfg(target_os = "macos")]
fn macos_agent_loaded() -> bool {
    let target = format!("{}/{MACOS_RUNTIME_LABEL}", macos_gui_domain());
    Command::new("launchctl")
        .args(["print", &target])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// 构造离线状态下的本地服务状态快照。
pub fn offline_service_status() -> ServiceStatus {
    #[cfg(target_os = "linux")]
    let (manager, installed, enabled) = {
        let has_bus = has_systemd_user_bus();
        (
            if has_bus { "systemd-user" } else { "direct" },
            unit_exists_anywhere(WORKER_UNIT),
            is_unit_enabled(WORKER_UNIT),
        )
    };
    #[cfg(target_os = "macos")]
    let (manager, installed, enabled) = (
        "launchd",
        macos_runtime_plist().is_some_and(|p| p.is_file()),
        macos_agent_loaded(),
    );
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let (manager, installed, enabled) = ("direct", false, false);

    ServiceStatus {
        platform: std::env::consts::OS.to_owned(),
        manager: manager.to_owned(),
        runtime_online: false,
        runtime_service_installed: installed,
        runtime_service_enabled: enabled,
        background_updater_active: false,
        update_poll_interval_secs: DEFAULT_UPDATE_POLL_INTERVAL_SECS,
        runtime_bin: locate_runtime_bin().to_string_lossy().to_string(),
        ctl_bin: if cfg!(windows) {
            "otohactl.exe".to_owned()
        } else {
            "otohactl".to_owned()
        },
    }
}

fn wait_for_online(ep: &str, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if client_roundtrip(ep, &json!({"type": "status"}), Duration::from_millis(300)).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// 确保本地 `otoha-runtime` 在线：若已在线直接返回，否则优先 `systemctl --user start otoha-worker.service`（Linux），回退直接拉起。
pub async fn ensure_runtime_online() -> Result<()> {
    let ep = endpoint();
    tokio::task::spawn_blocking(move || {
        if client_roundtrip(&ep, &json!({"type": "status"}), Duration::from_millis(400)).is_ok() {
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if has_systemd_user_bus() && unit_exists_anywhere(WORKER_UNIT) {
            let ok = Command::new("systemctl")
                .args(["--user", "start", WORKER_UNIT])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if ok && wait_for_online(&ep, Duration::from_secs(4)) {
                return Ok(());
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(plist) = macos_runtime_plist()
            && plist.is_file()
        {
            let domain = macos_gui_domain();
            let target = format!("{domain}/{MACOS_RUNTIME_LABEL}");
            if !macos_agent_loaded() {
                let _ = Command::new("launchctl")
                    .args(["bootstrap", &domain, &plist.to_string_lossy()])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            let _ = Command::new("launchctl")
                .args(["kickstart", "-k", &target])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if wait_for_online(&ep, Duration::from_secs(4)) {
                return Ok(());
            }
        }
        let bin = locate_runtime_bin();
        let _ = spawn_runtime_detached(&bin, &ep);
        if wait_for_online(&ep, Duration::from_secs(4)) {
            Ok(())
        } else {
            bail!("无法拉起本地 otoha-runtime 守护进程")
        }
    })
    .await
    .map_err(|e| anyhow!("拉起守护进程任务异常：{e}"))?
}

/// 平滑重启本地 `otoha-runtime` 守护进程（Linux 优先 `systemctl --user restart otoha-worker.service`，回退 IPC shutdown + 拉起）。
pub async fn restart_runtime_service() -> Result<String> {
    let ep = endpoint();
    tokio::task::spawn_blocking(move || {
        #[cfg(target_os = "linux")]
        if has_systemd_user_bus() && unit_exists_anywhere(WORKER_UNIT) {
            let status = Command::new("systemctl")
                .args(["--user", "restart", WORKER_UNIT])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if status.is_ok_and(|s| s.success()) && wait_for_online(&ep, Duration::from_secs(5)) {
                return Ok(format!("已通过 systemd --user 重启 {WORKER_UNIT}"));
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(plist) = macos_runtime_plist()
            && plist.is_file()
        {
            let domain = macos_gui_domain();
            let target = format!("{domain}/{MACOS_RUNTIME_LABEL}");
            if !macos_agent_loaded() {
                let _ = Command::new("launchctl")
                    .args(["bootstrap", &domain, &plist.to_string_lossy()])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            let status = Command::new("launchctl")
                .args(["kickstart", "-k", &target])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if status.is_ok_and(|s| s.success()) && wait_for_online(&ep, Duration::from_secs(5)) {
                return Ok(format!("已通过 launchd 重启 {MACOS_RUNTIME_LABEL}"));
            }
        }
        let _ = client_roundtrip(&ep, &json!({"type": "shutdown"}), Duration::from_secs(2));
        for _ in 0..25 {
            if client_roundtrip(&ep, &json!({"type": "status"}), Duration::from_millis(150)).is_err()
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        let bin = locate_runtime_bin();
        spawn_runtime_detached(&bin, &ep)
            .map_err(|e| anyhow!("无法启动 {}：{e}", bin.display()))?;
        if wait_for_online(&ep, Duration::from_secs(5)) {
            Ok("已重新启动本地 otoha-runtime 守护进程".to_owned())
        } else {
            bail!("已重启 otoha-runtime，但等待本地 IPC 端点就绪超时")
        }
    })
    .await
    .map_err(|e| anyhow!("重启守护进程任务异常：{e}"))?
}
