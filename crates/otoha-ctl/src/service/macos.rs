//! macOS 平台 `launchd` LaunchAgent 服务与更新定时器单一生成器及托管实现。
//!
//! 许可证：GPL-3.0-or-later

#[cfg(target_os = "macos")]
use super::{ServiceStatus, current_ctl_bin_string};
#[cfg(target_os = "macos")]
use crate::ipc;
#[cfg(target_os = "macos")]
use anyhow::{Context, Result, bail};
#[cfg(target_os = "macos")]
use std::{
    fs,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub const RUNTIME_AGENT_LABEL: &str = "space.xyber-nova.otoha.runtime";
pub const UPDATER_AGENT_LABEL: &str = "space.xyber-nova.otoha.updater";

fn xml_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// 生成保活 `otoha-runtime` 的 macOS LaunchAgent plist 文本（单一事实来源）。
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

/// 生成每 6 小时静默唤醒 `otohactl update tick` 的 macOS LaunchAgent plist 文本。
pub fn render_updater_plist(ctl_bin: &str) -> String {
    let bin = xml_escape(ctl_bin);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{UPDATER_AGENT_LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{bin}</string>
        <string>update</string>
        <string>tick</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>StartInterval</key>
    <integer>21600</integer>
    <key>ProcessType</key>
    <string>Background</string>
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

#[cfg(target_os = "macos")]
fn launch_agents_dir() -> Result<PathBuf> {
    let home = std::env::var("HOME").context("缺少 HOME 环境变量")?;
    Ok(PathBuf::from(home).join("Library/LaunchAgents"))
}

#[cfg(target_os = "macos")]
fn gui_domain() -> String {
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    let uid = unsafe { geteuid() };
    format!("gui/{uid}")
}

#[cfg(target_os = "macos")]
pub fn locate_runtime_bin() -> Result<PathBuf> {
    if let Ok(env_bin) = std::env::var("OTOHA_RUNTIME_BIN")
        && !env_bin.is_empty()
    {
        let p = PathBuf::from(&env_bin);
        if p.is_file() {
            return Ok(p);
        }
        bail!("OTOHA_RUNTIME_BIN 指向的可执行文件不存在：{env_bin}");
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
    for cand in [
        PathBuf::from(&home).join("Library/Input Methods/Otoha.app/Contents/MacOS/otoha-runtime"),
        PathBuf::from("/Library/Input Methods/Otoha.app/Contents/MacOS/otoha-runtime"),
        PathBuf::from(&home).join(".local/bin/otoha-runtime"),
        PathBuf::from("/opt/homebrew/bin/otoha-runtime"),
        PathBuf::from("/usr/local/bin/otoha-runtime"),
    ] {
        if cand.is_file() {
            return Ok(cand);
        }
    }
    Ok(PathBuf::from("otoha-runtime"))
}

#[cfg(target_os = "macos")]
fn runtime_plist_path() -> Result<PathBuf> {
    Ok(launch_agents_dir()?.join(format!("{RUNTIME_AGENT_LABEL}.plist")))
}

#[cfg(target_os = "macos")]
fn updater_plist_path() -> Result<PathBuf> {
    Ok(launch_agents_dir()?.join(format!("{UPDATER_AGENT_LABEL}.plist")))
}

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
fn using_custom_override(ep: &str) -> bool {
    ep != ipc::default_endpoint()
        || std::env::var("OTOHA_WORKER_SOCKET").is_ok_and(|v| !v.is_empty())
        || std::env::var("OTOHA_RUNTIME_BIN").is_ok_and(|v| !v.is_empty())
}

#[cfg(target_os = "macos")]
fn run_launchctl(args: &[&str]) -> Result<std::process::Output> {
    Command::new("launchctl")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("调用 launchctl {} 失败", args.join(" ")))
}

/// 执行 `launchctl bootstrap` 并在刚 `bootout` 后的异步卸载竞态下退避重试。
#[cfg(target_os = "macos")]
fn bootstrap_agent(domain: &str, plist_path: &str) -> Result<()> {
    let mut last_err = String::new();
    for attempt in 0..12 {
        let out = run_launchctl(&["bootstrap", domain, plist_path])?;
        if out.status.success() {
            return Ok(());
        }
        last_err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        if last_err.is_empty() {
            last_err = format!("退出码 {}", out.status);
        }
        if attempt < 11 {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    bail!("launchctl bootstrap {domain} {plist_path} 失败：{last_err}")
}

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
pub fn query_status(runtime_online: bool) -> ServiceStatus {
    let runtime_installed = runtime_plist_path().is_ok_and(|p| p.is_file());
    let updater_installed = updater_plist_path().is_ok_and(|p| p.is_file());
    let runtime_bin = locate_runtime_bin()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "otoha-runtime".to_owned());
    ServiceStatus {
        platform: "macos".to_owned(),
        manager: "launchd".to_owned(),
        runtime_online,
        runtime_service_installed: runtime_installed,
        runtime_service_enabled: is_agent_loaded(RUNTIME_AGENT_LABEL),
        update_timer_installed: updater_installed,
        update_timer_enabled: is_agent_loaded(UPDATER_AGENT_LABEL),
        runtime_bin,
        ctl_bin: current_ctl_bin_string(),
    }
}

#[cfg(target_os = "macos")]
fn is_executable_file(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
}

#[cfg(target_os = "macos")]
fn ensure_absolute_exec(path: &Path, label: &str) -> Result<String> {
    if !path.is_absolute() || !is_executable_file(path) {
        bail!("未找到可执行的 {label} 绝对路径（当前候选：{}）", path.display());
    }
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(target_os = "macos")]
pub fn install_services(enable_timer: bool) -> Result<String> {
    let dir = launch_agents_dir()?;
    fs::create_dir_all(&dir)?;

    let runtime_bin = locate_runtime_bin()?;
    let runtime_abs = ensure_absolute_exec(&runtime_bin, "otoha-runtime")?;
    let runtime_plist = runtime_plist_path()?;
    fs::write(&runtime_plist, render_runtime_plist(&runtime_abs))?;

    let domain = gui_domain();
    let _ = run_launchctl(&["bootout", &format!("{domain}/{RUNTIME_AGENT_LABEL}")]);
    bootstrap_agent(&domain, &runtime_plist.to_string_lossy())?;

    sync_update_timer(enable_timer)?;
    Ok("已注册 macOS launchd 后台推理服务与定时更新配置".to_owned())
}

#[cfg(target_os = "macos")]
pub fn uninstall_services() -> Result<String> {
    let domain = gui_domain();
    for (label, path_res) in [
        (UPDATER_AGENT_LABEL, updater_plist_path()),
        (RUNTIME_AGENT_LABEL, runtime_plist_path()),
    ] {
        let _ = run_launchctl(&["bootout", &format!("{domain}/{label}")]);
        if let Ok(p) = path_res
            && p.is_file()
        {
            let _ = fs::remove_file(p);
        }
    }
    Ok("已卸载 macOS launchd 服务与定时更新配置".to_owned())
}

#[cfg(target_os = "macos")]
pub fn sync_update_timer(enabled: bool) -> Result<String> {
    let domain = gui_domain();
    let plist = updater_plist_path()?;
    if enabled {
        let dir = launch_agents_dir()?;
        fs::create_dir_all(&dir)?;
        let ctl_path = PathBuf::from(current_ctl_bin_string());
        let ctl_abs = ensure_absolute_exec(&ctl_path, "otohactl")?;
        fs::write(&plist, render_updater_plist(&ctl_abs))?;
        let _ = run_launchctl(&["bootout", &format!("{domain}/{UPDATER_AGENT_LABEL}")]);
        bootstrap_agent(&domain, &plist.to_string_lossy())?;
        Ok(format!("已启用 launchd 定时更新 {UPDATER_AGENT_LABEL}"))
    } else {
        let _ = run_launchctl(&["bootout", &format!("{domain}/{UPDATER_AGENT_LABEL}")]);
        if plist.is_file() {
            let _ = fs::remove_file(&plist);
        }
        Ok(format!("已停用 launchd 定时更新 {UPDATER_AGENT_LABEL}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_macos_launchagent_plists() {
        let rt = render_runtime_plist("/Users/test/Library/Input Methods/Otoha.app/Contents/MacOS/otoha-runtime");
        assert!(rt.contains(RUNTIME_AGENT_LABEL));
        assert!(rt.contains("<key>KeepAlive</key>"));
        assert!(rt.contains("<string>--auto</string>"));
        assert!(rt.contains("<key>Umask</key>"));
        assert!(rt.contains("<integer>63</integer>"));
        assert!(rt.contains("<key>Core</key>"));

        let upd = render_updater_plist("/Users/test/.local/bin/otohactl");
        assert!(upd.contains(UPDATER_AGENT_LABEL));
        assert!(upd.contains("<integer>21600</integer>"));
        assert!(upd.contains("<string>tick</string>"));
        assert!(upd.contains("<key>Umask</key>"));

        let quoted = render_runtime_plist("/Users/O'Connor/Library/Input Methods/Otoha.app/otoha-runtime");
        assert!(quoted.contains("O&apos;Connor"));
    }
}
