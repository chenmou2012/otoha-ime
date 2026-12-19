//! macOS 平台 `launchd` LaunchAgent 后台推理服务托管实现。
//!
//! v0.5.0 起 `otoha-runtime` 已内建 6 小时更新轮询，仅需托管单个保活 LaunchAgent，
//! 并在安装/卸载时顺带清理旧版遗留的独立更新定时器 plist。
//!
//! 许可证：GPL-3.0-or-later

use super::{DEFAULT_UPDATE_POLL_INTERVAL_SECS, ServiceStatus, current_ctl_bin_string};
use crate::ipc;
use anyhow::{Context, Result, bail};
use std::{
    fs,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub const RUNTIME_AGENT_LABEL: &str = "space.xyber-nova.otoha.runtime";
const LEGACY_UPDATER_AGENT_LABEL: &str = "space.xyber-nova.otoha.updater";

fn xml_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// 生成保活 `otoha-runtime` 的 macOS LaunchAgent plist 文本。
pub fn render_runtime_plist(runtime_bin: &str) -> String {
    let bin = xml_escape(runtime_bin);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{RUNTIME_AGENT_LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{bin}</string>
        <string>serve</string>
        <string>--auto</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>ProcessType</key>
    <string>Interactive</string>
    <key>ThrottleInterval</key>
    <integer>3</integer>
    <key>Umask</key>
    <integer>63</integer>
    <key>HardResourceLimits</key>
    <dict>
        <key>Core</key>
        <integer>0</integer>
    </dict>
</dict>
</plist>
"#
    )
}

fn launch_agents_dir() -> Result<PathBuf> {
    let home = std::env::var("HOME").context("缺少 HOME 环境变量")?;
    Ok(PathBuf::from(home).join("Library/LaunchAgents"))
}

fn gui_domain() -> String {
    let uid = Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "501".to_owned());
    format!("gui/{uid}")
}

fn is_executable_file(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
}

/// 按优先级定位 macOS `otoha-runtime` 可执行文件路径。
pub fn locate_runtime_bin() -> Result<PathBuf> {
    if let Ok(env_bin) = std::env::var("OTOHA_RUNTIME_BIN")
        && !env_bin.is_empty()
    {
        let p = PathBuf::from(&env_bin);
        if is_executable_file(&p) {
            return Ok(p);
        }
        bail!("OTOHA_RUNTIME_BIN 指向的可执行文件不存在：{env_bin}");
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let adjacent = dir.join("otoha-runtime");
        if is_executable_file(&adjacent) {
            return Ok(adjacent);
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    for cand in [
        PathBuf::from(&home).join("Library/Input Methods/Otoha.app/Contents/MacOS/otoha-runtime"),
        PathBuf::from("/Library/Input Methods/Otoha.app/Contents/MacOS/otoha-runtime"),
        PathBuf::from(&home).join(".local/bin/otoha-runtime"),
        PathBuf::from("/opt/homebrew/bin/otoha-runtime"),
        PathBuf::from("/usr/local/bin/otoha-runtime"),
    ] {
        if is_executable_file(&cand) {
            return Ok(cand);
        }
    }
    Ok(PathBuf::from("otoha-runtime"))
}

fn runtime_plist_path() -> Result<PathBuf> {
    Ok(launch_agents_dir()?.join(format!("{RUNTIME_AGENT_LABEL}.plist")))
}

fn legacy_updater_plist_path() -> Result<PathBuf> {
    Ok(launch_agents_dir()?.join(format!("{LEGACY_UPDATER_AGENT_LABEL}.plist")))
}

fn is_agent_loaded(label: &str) -> bool {
    let target = format!("{}/{label}", gui_domain());
    Command::new("launchctl")
        .args(["print", &target])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn using_custom_override(ep: &str) -> bool {
    ep != ipc::default_endpoint()
        || std::env::var("OTOHA_WORKER_SOCKET").is_ok_and(|v| !v.is_empty())
        || std::env::var("OTOHA_RUNTIME_BIN").is_ok_and(|v| !v.is_empty())
}

fn run_launchctl(args: &[&str]) -> Result<std::process::Output> {
    Command::new("launchctl")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("调用 launchctl {} 失败", args.join(" ")))
}

/// 执行 `launchctl bootstrap` 并在刚 `bootout` 后的短暂竞态下重试。
fn bootstrap_agent(domain: &str, plist_path: &str) -> Result<()> {
    let mut last_err = String::new();
    for attempt in 0..3 {
        let out = run_launchctl(&["bootstrap", domain, plist_path])?;
        if out.status.success() {
            return Ok(());
        }
        last_err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        if last_err.is_empty() {
            last_err = format!("退出码 {}", out.status);
        }
        if attempt < 2 {
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    bail!("launchctl bootstrap {domain} {plist_path} 失败：{last_err}")
}

/// 清理 v0.4.x 遗留的独立 6 小时更新定时器 LaunchAgent。
fn cleanup_legacy_updater_agent(domain: &str) {
    let _ = run_launchctl(&["bootout", &format!("{domain}/{LEGACY_UPDATER_AGENT_LABEL}")]);
    if let Ok(p) = legacy_updater_plist_path()
        && p.is_file()
    {
        let _ = fs::remove_file(p);
    }
}

/// 拉起本地 `otoha-runtime`：已注册 LaunchAgent 时经 `launchd` 拉起，避免与 `KeepAlive` 竞态产生双实例。
pub fn spawn_worker(ep: &str) -> Result<()> {
    if !using_custom_override(ep)
        && let Ok(plist) = runtime_plist_path()
        && plist.is_file()
    {
        let domain = gui_domain();
        let target = format!("{domain}/{RUNTIME_AGENT_LABEL}");
        if !is_agent_loaded(RUNTIME_AGENT_LABEL) {
            let _ = bootstrap_agent(&domain, &plist.to_string_lossy());
        }
        let _ = run_launchctl(&["kickstart", "-k", &target]);
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            if ipc::get_status(ep).is_ok() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        bail!("已通过 launchd 拉起 {RUNTIME_AGENT_LABEL}，但等待套接字就绪超时（避免重复拉起双进程）");
    }

    let bin = locate_runtime_bin()?;
    let mut child = Command::new(&bin)
        .args(["serve", "--auto", ep])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .with_context(|| format!("无法拉起 {}", bin.display()))?;

    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if ipc::get_status(ep).is_ok() {
            return Ok(());
        }
        if let Ok(Some(status)) = child.try_wait() {
            bail!("otoha-runtime 启动后异常退出（{status}）");
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    bail!("已启动 otoha-runtime，但等待本地 Unix 套接字就绪超时")
}

/// 若守护进程由 `launchd` 托管，则先执行 `bootout` 防止 `KeepAlive` 立即拉回。
pub fn stop_via_launchd(ep: &str) -> Result<Option<String>> {
    if using_custom_override(ep) || !is_agent_loaded(RUNTIME_AGENT_LABEL) {
        return Ok(None);
    }
    let domain = gui_domain();
    let target = format!("{domain}/{RUNTIME_AGENT_LABEL}");
    let _ = run_launchctl(&["bootout", &target]);
    for _ in 0..25 {
        if ipc::get_status(ep).is_err() {
            return Ok(Some(format!("已通过 launchd 停止 {RUNTIME_AGENT_LABEL}")));
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    Ok(None)
}

/// 若已安装 LaunchAgent，则通过 `launchctl kickstart -k` 原子重启守护进程。
pub fn restart_via_launchd(ep: &str) -> Result<Option<String>> {
    if using_custom_override(ep) {
        return Ok(None);
    }
    let Ok(plist) = runtime_plist_path() else {
        return Ok(None);
    };
    if !plist.is_file() {
        return Ok(None);
    }
    let domain = gui_domain();
    let target = format!("{domain}/{RUNTIME_AGENT_LABEL}");
    if !is_agent_loaded(RUNTIME_AGENT_LABEL) {
        let _ = bootstrap_agent(&domain, &plist.to_string_lossy());
    }
    let out = run_launchctl(&["kickstart", "-k", &target])?;
    if !out.status.success() {
        return Ok(None);
    }
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if ipc::get_status(ep).is_ok() {
            return Ok(Some(format!("已通过 launchd 重启 {RUNTIME_AGENT_LABEL}")));
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    bail!("已通过 launchd 重启 {RUNTIME_AGENT_LABEL}，但等待套接字就绪超时")
}

/// 查询 macOS `launchd` 服务状态。
pub fn query_status(runtime_online: bool) -> ServiceStatus {
    let runtime_installed = runtime_plist_path().is_ok_and(|p| p.is_file());
    let runtime_bin = locate_runtime_bin()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "otoha-runtime".to_owned());
    ServiceStatus {
        platform: "macos".to_owned(),
        manager: "launchd".to_owned(),
        runtime_online,
        runtime_service_installed: runtime_installed,
        runtime_service_enabled: is_agent_loaded(RUNTIME_AGENT_LABEL),
        background_updater_active: runtime_online,
        update_poll_interval_secs: DEFAULT_UPDATE_POLL_INTERVAL_SECS,
        runtime_bin,
        ctl_bin: current_ctl_bin_string(),
    }
}

fn ensure_absolute_exec(path: &Path, label: &str) -> Result<String> {
    if !path.is_absolute() || !is_executable_file(path) {
        bail!("未找到可执行的 {label} 绝对路径（当前候选：{}）", path.display());
    }
    Ok(path.to_string_lossy().into_owned())
}

/// 安装并注册 `otoha-runtime` 的 macOS LaunchAgent，同时清理旧版独立更新器 plist。
pub fn install_services() -> Result<String> {
    let dir = launch_agents_dir()?;
    fs::create_dir_all(&dir)?;

    let runtime_bin = locate_runtime_bin()?;
    let runtime_abs = ensure_absolute_exec(&runtime_bin, "otoha-runtime")?;
    let runtime_plist = runtime_plist_path()?;
    fs::write(&runtime_plist, render_runtime_plist(&runtime_abs))?;

    let domain = gui_domain();
    cleanup_legacy_updater_agent(&domain);
    let _ = run_launchctl(&["bootout", &format!("{domain}/{RUNTIME_AGENT_LABEL}")]);
    bootstrap_agent(&domain, &runtime_plist.to_string_lossy())?;

    Ok("已注册 macOS launchd 后台推理服务".to_owned())
}

/// 卸载并清理 macOS LaunchAgent（含旧版遗留更新器 plist）。
pub fn uninstall_services() -> Result<String> {
    let domain = gui_domain();
    cleanup_legacy_updater_agent(&domain);
    let _ = run_launchctl(&["bootout", &format!("{domain}/{RUNTIME_AGENT_LABEL}")]);
    if let Ok(p) = runtime_plist_path()
        && p.is_file()
    {
        let _ = fs::remove_file(p);
    }
    Ok("已卸载 macOS launchd 后台推理服务".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_macos_launchagent_plist() {
        let rt = render_runtime_plist(
            "/Users/test/Library/Input Methods/Otoha.app/Contents/MacOS/otoha-runtime",
        );
        assert!(rt.contains(RUNTIME_AGENT_LABEL));
        assert!(rt.contains("<key>KeepAlive</key>"));
        assert!(rt.contains("<string>--auto</string>"));
        assert!(rt.contains("<key>Umask</key>"));
        assert!(rt.contains("<integer>63</integer>"));
        assert!(rt.contains("<key>Core</key>"));
    }
}
