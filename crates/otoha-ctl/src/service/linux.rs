//! Linux 平台 `systemd --user` 服务与更新定时器托管实现。
//!
//! 静态单元文件直接通过 `include_str!` 复用仓库 `packaging/systemd/` 单一事实来源；
//! 发行版打包安装至 `/usr/lib/systemd/user/` 时优先直接启用系统单元，仅在源码/便携手动安装场景写入 `~/.config/systemd/user/`。
//!
//! 许可证：GPL-3.0-or-later

use super::{ServiceStatus, current_ctl_bin_string};
use crate::ipc;
use anyhow::{Context, Result, bail};
use std::{
    fs,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const WORKER_SERVICE_TEMPLATE: &str =
    include_str!("../../../../packaging/systemd/otoha-worker.service");
const UPDATE_SERVICE_TEMPLATE: &str =
    include_str!("../../../../packaging/systemd/otoha-update.service");
const UPDATE_TIMER_TEMPLATE: &str =
    include_str!("../../../../packaging/systemd/otoha-update.timer");

pub const WORKER_UNIT: &str = "otoha-worker.service";
pub const UPDATE_SERVICE_UNIT: &str = "otoha-update.service";
pub const UPDATE_TIMER_UNIT: &str = "otoha-update.timer";

fn is_executable_file(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
}

fn has_systemd_user_bus() -> bool {
    let Ok(rt) = std::env::var("XDG_RUNTIME_DIR") else {
        return false;
    };
    !rt.is_empty() && PathBuf::from(&rt).join("systemd/private").exists()
}

fn user_systemd_dir() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Some(PathBuf::from(xdg).join("systemd/user"));
    }
    let home = std::env::var("HOME").ok()?;
    if home.is_empty() {
        return None;
    }
    Some(PathBuf::from(home).join(".config/systemd/user"))
}

fn system_unit_exists(unit: &str) -> bool {
    Path::new("/usr/lib/systemd/user").join(unit).is_file()
        || Path::new("/etc/systemd/user").join(unit).is_file()
}

fn unit_exists_anywhere(unit: &str) -> bool {
    if let Some(dir) = user_systemd_dir()
        && dir.join(unit).is_file()
    {
        return true;
    }
    system_unit_exists(unit)
}

/// 按 systemd `ExecStart` 规则转义可执行路径（双引号包裹含空白字符的路径并转义 `%` 与 `\`）。
fn escape_systemd_exec_path(path: &str) -> String {
    let escaped = path
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    if escaped.chars().any(char::is_whitespace) {
        format!("\"{escaped}\"")
    } else {
        escaped
    }
}

fn is_unit_enabled(unit: &str) -> bool {
    if !has_systemd_user_bus() {
        return false;
    }
    Command::new("systemctl")
        .args(["--user", "is-enabled", unit])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn run_systemctl(args: &[&str]) -> Result<()> {
    let out = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("调用 systemctl --user {} 失败", args.join(" ")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        if stderr.is_empty() {
            bail!("systemctl --user {} 执行失败（{}）", args.join(" "), out.status);
        }
        bail!("systemctl --user {} 执行失败：{stderr}", args.join(" "));
    }
    Ok(())
}

/// 返回 `~/.otoha/current/bin/<name>` 稳定软链路径（若存在且可执行），避免 systemd 单元锁死在单个版本号目录。
fn stable_otoha_current_bin(name: &str) -> Option<PathBuf> {
    let base = if let Ok(custom) = std::env::var("OTOHA_HOME")
        && !custom.trim().is_empty()
    {
        PathBuf::from(custom.trim())
    } else {
        let home = std::env::var("HOME").ok()?;
        if home.is_empty() {
            return None;
        }
        PathBuf::from(home).join(".otoha")
    };
    let cand = base.join("current/bin").join(name);
    if is_executable_file(&cand) {
        Some(cand)
    } else {
        None
    }
}

/// 按优先级查找 Linux `otoha-runtime` 可执行文件。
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
    if let Some(stable) = stable_otoha_current_bin("otoha-runtime") {
        return Ok(stable);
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

fn using_custom_runtime_override(ep: &str) -> bool {
    ep != ipc::default_endpoint()
        || std::env::var("OTOHA_WORKER_SOCKET").is_ok_and(|v| !v.is_empty())
        || std::env::var("OTOHA_RUNTIME_BIN").is_ok_and(|v| !v.is_empty())
}

pub fn spawn_worker(ep: &str) -> Result<()> {
    if !using_custom_runtime_override(ep)
        && has_systemd_user_bus()
        && unit_exists_anywhere(WORKER_UNIT)
    {
        run_systemctl(&["start", WORKER_UNIT])?;
        let deadline = Instant::now() + Duration::from_millis(3500);
        while Instant::now() < deadline {
            if ipc::get_status(ep).is_ok() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        bail!("已触发 {WORKER_UNIT}，但等待本地 Socket 就绪超时");
    }

    let bin = locate_runtime_bin()?;
    // 脱离调用方进程组，避免关闭交互终端或 Ctrl+C 向后台守护进程传播 SIGHUP/SIGINT。
    let mut child = Command::new(&bin)
        .args(["serve", "--auto", ep])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .with_context(|| format!("无法拉起 {}", bin.display()))?;

    let deadline = Instant::now() + Duration::from_millis(3500);
    while Instant::now() < deadline {
        if ipc::get_status(ep).is_ok() {
            return Ok(());
        }
        if let Ok(Some(status)) = child.try_wait() {
            bail!("otoha-runtime 启动后异常退出（{status}）");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("已启动 otoha-runtime，但等待本地 Socket 就绪超时")
}

pub fn stop_via_systemd(ep: &str) -> Result<Option<String>> {
    if using_custom_runtime_override(ep)
        || !has_systemd_user_bus()
        || !unit_exists_anywhere(WORKER_UNIT)
    {
        return Ok(None);
    }
    run_systemctl(&["stop", WORKER_UNIT])?;
    for _ in 0..25 {
        if ipc::get_status(ep).is_err() {
            return Ok(Some(format!("已通过 systemd 停止 {WORKER_UNIT}")));
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    // 若守护进程是以非 systemd 方式直接拉起的，返回 None 以便上层回退到 IPC shutdown。
    Ok(None)
}

pub fn restart_via_systemd(ep: &str) -> Result<Option<String>> {
    if using_custom_runtime_override(ep)
        || !has_systemd_user_bus()
        || !unit_exists_anywhere(WORKER_UNIT)
    {
        return Ok(None);
    }
    run_systemctl(&["restart", WORKER_UNIT])?;
    let deadline = Instant::now() + Duration::from_millis(3500);
    while Instant::now() < deadline {
        if ipc::get_status(ep).is_ok() {
            return Ok(Some(format!("已通过 systemd 重启 {WORKER_UNIT}")));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("已通过 systemd 重启 {WORKER_UNIT}，但等待本地 Socket 就绪超时")
}

pub fn query_status(runtime_online: bool) -> ServiceStatus {
    let has_bus = has_systemd_user_bus();
    let runtime_bin = locate_runtime_bin()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "otoha-runtime".to_owned());
    ServiceStatus {
        platform: "linux".to_owned(),
        manager: if has_bus {
            "systemd-user".to_owned()
        } else {
            "direct".to_owned()
        },
        runtime_online,
        runtime_service_installed: unit_exists_anywhere(WORKER_UNIT),
        runtime_service_enabled: is_unit_enabled(WORKER_UNIT),
        update_timer_installed: unit_exists_anywhere(UPDATE_TIMER_UNIT),
        update_timer_enabled: is_unit_enabled(UPDATE_TIMER_UNIT),
        runtime_bin,
        ctl_bin: current_ctl_bin_string(),
    }
}

/// 同步单个用户级 systemd 单元：
/// - 若已通过系统包安装（`/usr/lib/systemd/user/<unit>` 存在且二进制位于发行版路径），清理可能残留的旧 `~/.config/systemd/user/<unit>` 覆盖文件与旧启用软链；
/// - 否则写入或刷新 `~/.config/systemd/user/<unit>`。
fn sync_user_unit(unit: &str, rendered: &str, use_system_unit: bool) -> Result<()> {
    if use_system_unit && system_unit_exists(unit) {
        if let Some(dir) = user_systemd_dir() {
            let stale = dir.join(unit);
            if stale.is_file() {
                if has_systemd_user_bus() {
                    let _ = run_systemctl(&["disable", unit]);
                }
                let _ = fs::remove_file(stale);
            }
        }
        return Ok(());
    }
    let dir = user_systemd_dir().context("无法确定 ~/.config/systemd/user 目录")?;
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(unit), rendered)?;
    Ok(())
}

fn is_packaged_worker_bin(abs: &str) -> bool {
    matches!(
        abs,
        "/usr/bin/otoha-runtime"
            | "/usr/lib/otoha/otoha-runtime"
            | "/usr/lib64/otoha/otoha-runtime"
    )
}

fn is_packaged_ctl_bin(abs: &str) -> bool {
    abs == "/usr/bin/otohactl"
}

fn ensure_absolute_exec(path: &Path, label: &str) -> Result<String> {
    if !path.is_absolute() || !is_executable_file(path) {
        bail!("未找到可执行的 {label} 绝对路径（当前候选：{}）", path.display());
    }
    Ok(path.to_string_lossy().into_owned())
}

pub fn install_services(enable_timer: bool) -> Result<String> {
    let runtime_bin = locate_runtime_bin()?;
    let runtime_abs = ensure_absolute_exec(&runtime_bin, "otoha-runtime")?;
    let ctl_path = stable_otoha_current_bin("otohactl")
        .unwrap_or_else(|| PathBuf::from(current_ctl_bin_string()));
    let ctl_abs = ensure_absolute_exec(&ctl_path, "otohactl")?;

    let use_sys_worker = is_packaged_worker_bin(&runtime_abs);
    let use_sys_ctl = is_packaged_ctl_bin(&ctl_abs);
    let worker_content = WORKER_SERVICE_TEMPLATE.replace(
        "/usr/bin/otoha-runtime",
        &escape_systemd_exec_path(&runtime_abs),
    );
    let update_svc_content =
        UPDATE_SERVICE_TEMPLATE.replace("/usr/bin/otohactl", &escape_systemd_exec_path(&ctl_abs));

    sync_user_unit(WORKER_UNIT, &worker_content, use_sys_worker)?;
    sync_user_unit(UPDATE_SERVICE_UNIT, &update_svc_content, use_sys_ctl)?;
    sync_user_unit(UPDATE_TIMER_UNIT, UPDATE_TIMER_TEMPLATE, use_sys_ctl)?;

    if !has_systemd_user_bus() {
        return Ok("已写入用户级 systemd 单元文件（当前会话未检测到 systemd --user，跳过立即启用）".to_owned());
    }

    run_systemctl(&["daemon-reload"])?;
    run_systemctl(&["enable", "--force", "--now", WORKER_UNIT])?;
    if enable_timer {
        run_systemctl(&["enable", "--force", "--now", UPDATE_TIMER_UNIT])?;
    } else {
        let _ = run_systemctl(&["disable", "--now", UPDATE_TIMER_UNIT]);
    }
    Ok(if enable_timer {
        "已通过 systemd --user 启用 otoha-worker.service 与 otoha-update.timer".to_owned()
    } else {
        "已通过 systemd --user 启用 otoha-worker.service（更新定时器保持未启用直至完成授权）".to_owned()
    })
}

pub fn uninstall_services() -> Result<String> {
    if has_systemd_user_bus() {
        let _ = run_systemctl(&["disable", "--now", UPDATE_TIMER_UNIT]);
        let _ = run_systemctl(&["disable", "--now", WORKER_UNIT]);
    }
    if let Some(dir) = user_systemd_dir() {
        for unit in [UPDATE_TIMER_UNIT, UPDATE_SERVICE_UNIT, WORKER_UNIT] {
            let p = dir.join(unit);
            if p.is_file() {
                let _ = fs::remove_file(p);
            }
        }
    }
    if has_systemd_user_bus() {
        let _ = run_systemctl(&["daemon-reload"]);
    }
    Ok("已停用并清理用户级 systemd 服务与定时器".to_owned())
}

pub fn sync_update_timer(enabled: bool) -> Result<String> {
    if !has_systemd_user_bus() {
        return Ok("当前会话未检测到 systemd --user，已跳过定时器同步".to_owned());
    }
    if enabled {
        let ctl_path = stable_otoha_current_bin("otohactl")
            .unwrap_or_else(|| PathBuf::from(current_ctl_bin_string()));
        let ctl_abs = ensure_absolute_exec(&ctl_path, "otohactl")?;
        let use_sys_ctl = is_packaged_ctl_bin(&ctl_abs);
        let update_svc_content = UPDATE_SERVICE_TEMPLATE
            .replace("/usr/bin/otohactl", &escape_systemd_exec_path(&ctl_abs));
        sync_user_unit(UPDATE_SERVICE_UNIT, &update_svc_content, use_sys_ctl)?;
        sync_user_unit(UPDATE_TIMER_UNIT, UPDATE_TIMER_TEMPLATE, use_sys_ctl)?;
        run_systemctl(&["daemon-reload"])?;
        run_systemctl(&["enable", "--force", "--now", UPDATE_TIMER_UNIT])?;
        Ok(format!("已启用 {UPDATE_TIMER_UNIT}"))
    } else {
        if unit_exists_anywhere(UPDATE_TIMER_UNIT) {
            let _ = run_systemctl(&["disable", "--now", UPDATE_TIMER_UNIT]);
        }
        Ok(format!("已停用 {UPDATE_TIMER_UNIT}"))
    }
}
