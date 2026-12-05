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

/// 运行中 Fcitx5 进程的关键状态快照（供安全重启与 `otohactl doctor` 共用）。
#[derive(Debug, Clone, Default)]
pub struct Fcitx5ProcInfo {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub parent_comm: Option<String>,
    pub has_wayland_socket: bool,
    pub xdg_current_desktop: String,
    pub xdg_session_type: String,
    pub mapped_otoha_so: Option<String>,
    pub mapped_otoha_deleted: bool,
}

fn current_uid() -> u32 {
    unsafe { libc::getuid() }
}

fn read_proc_uid(pid: u32) -> Option<u32> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            return rest.split_whitespace().next()?.parse::<u32>().ok();
        }
    }
    None
}

fn read_proc_ppid(pid: u32) -> Option<u32> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("PPid:") {
            return rest.trim().parse::<u32>().ok();
        }
    }
    None
}

/// 在 `/proc` 中定位当前用户正在运行的 `fcitx5` 进程 PID。
pub fn find_fcitx5_pid() -> Option<u32> {
    let uid = current_uid();
    let entries = fs::read_dir("/proc").ok()?;
    let mut matched = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(s) = name.to_str() else {
            continue;
        };
        let Ok(pid) = s.parse::<u32>() else {
            continue;
        };
        let Ok(comm) = fs::read_to_string(entry.path().join("comm")) else {
            continue;
        };
        if comm.trim() == "fcitx5" && read_proc_uid(pid) == Some(uid) {
            matched.push(pid);
        }
    }
    matched.sort_unstable();
    matched.into_iter().next()
}

/// 解析 `/proc/<pid>/maps` 文本，提取已加载的 `libotoha.so` 路径及是否处于 `(deleted)` 旧映像状态。
pub(crate) fn parse_proc_maps_otoha(maps: &str) -> (Option<String>, bool) {
    for line in maps.lines() {
        if !line.contains("libotoha.so") {
            continue;
        }
        // `/proc/<pid>/maps` 前 5 列为地址、权限、偏移、设备号、inode，第 6 列起为映射路径。
        let mut parts = line.split_whitespace();
        for _ in 0..5 {
            if parts.next().is_none() {
                break;
            }
        }
        let path_part: Vec<&str> = parts.collect();
        if path_part.is_empty() {
            continue;
        }
        let joined = path_part.join(" ");
        if let Some(clean) = joined.strip_suffix(" (deleted)") {
            return (Some(clean.to_owned()), true);
        }
        return (Some(joined), false);
    }
    (None, false)
}

/// 读取运行中 `fcitx5` 进程的父进程、Wayland 套接字与 `libotoha.so` 映射详情。
pub fn inspect_fcitx5_process(pid: u32) -> Fcitx5ProcInfo {
    let ppid = read_proc_ppid(pid);
    let parent_comm = ppid
        .and_then(|p| fs::read_to_string(format!("/proc/{p}/comm")).ok())
        .map(|s| s.trim().to_owned());

    let mut has_wayland_socket = false;
    let mut xdg_current_desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let mut xdg_session_type = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    if let Ok(env_bytes) = fs::read(format!("/proc/{pid}/environ")) {
        for kv in env_bytes.split(|&b| b == 0) {
            let s = String::from_utf8_lossy(kv);
            if let Some(v) = s.strip_prefix("WAYLAND_SOCKET=") {
                if !v.trim().is_empty() {
                    has_wayland_socket = true;
                }
            } else if let Some(v) = s.strip_prefix("XDG_CURRENT_DESKTOP=")
                && !v.trim().is_empty()
            {
                xdg_current_desktop = v.to_owned();
            } else if let Some(v) = s.strip_prefix("XDG_SESSION_TYPE=")
                && !v.trim().is_empty()
            {
                xdg_session_type = v.to_owned();
            }
        }
    }

    let (mapped_otoha_so, mapped_otoha_deleted) = fs::read_to_string(format!("/proc/{pid}/maps"))
        .map(|m| parse_proc_maps_otoha(&m))
        .unwrap_or((None, false));

    Fcitx5ProcInfo {
        pid,
        ppid,
        parent_comm,
        has_wayland_socket,
        xdg_current_desktop,
        xdg_session_type,
        mapped_otoha_so,
        mapped_otoha_deleted,
    }
}

/// 从 `~/.config/kwinrc` 解析 `[Wayland]` 下的 `InputMethod` 桌面入口路径。
pub(crate) fn parse_kwinrc_input_method(content: &str) -> Option<String> {
    let mut in_wayland = false;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_wayland = line == "[Wayland]";
            continue;
        }
        if in_wayland && let Some(val) = line.strip_prefix("InputMethod=") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

/// 判断当前 Fcitx5 会话是否应交由 KDE `kwin_wayland` 托管重启（避免直启缺失 `WAYLAND_SOCKET`）。
pub(crate) fn should_use_kwin_wayland_restart(info: &Fcitx5ProcInfo) -> bool {
    if info.parent_comm.as_deref() == Some("kwin_wayland") {
        return true;
    }
    let is_kde = info.xdg_current_desktop.to_ascii_uppercase().contains("KDE");
    let is_wayland = info.xdg_session_type.eq_ignore_ascii_case("wayland")
        || info.has_wayland_socket
        || std::env::var("WAYLAND_DISPLAY").is_ok_and(|v| !v.is_empty());
    is_kde && is_wayland
}

fn command_in_path(name: &str) -> bool {
    // 直接遍历 PATH 查找可执行文件，不依赖部分精简发行版未预装的外部 `which` 命令。
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| is_executable_file(&dir.join(name)))
}

fn read_kwinrc_input_method_or_default() -> String {
    let default_im = "/usr/share/applications/org.fcitx.Fcitx5.desktop".to_owned();
    let cfg_path = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .filter(|s| !s.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
        .map(|d| d.join("kwinrc"));
    let Some(path) = cfg_path else {
        return default_im;
    };
    fs::read_to_string(path)
        .ok()
        .and_then(|c| parse_kwinrc_input_method(&c))
        .unwrap_or(default_im)
}

fn run_kwriteconfig6_input_method(value: &str) -> Result<()> {
    let status = Command::new("kwriteconfig6")
        .args([
            "--file",
            "kwinrc",
            "--group",
            "Wayland",
            "--key",
            "InputMethod",
            "--notify",
            value,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("调用 kwriteconfig6 通知 KWin 失败")?;
    if !status.success() {
        bail!("kwriteconfig6 执行失败（{status}）");
    }
    Ok(())
}

/// 安全重载或重启 Linux Fcitx5 前端：
/// - `restart_for_so == false`：仅发送 `fcitx5-remote -r` 热重载配置与主题；
/// - `restart_for_so == true`：按桌面环境安全重启 `fcitx5` 进程以重新加载 `libotoha.so`：
///   - KDE Wayland 下通过 `kwriteconfig6 --notify` 让 `kwin_wayland` 重新拉起并颁发 `WAYLAND_SOCKET`；
///   - 其余桌面环境（X11 / GNOME / wlroots）通过 `fcitx5 -rd` 脱离终端重启。
pub fn reload_fcitx5_frontend(restart_for_so: bool) -> Result<String> {
    if !restart_for_so {
        let status = Command::new("fcitx5-remote")
            .arg("-r")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("调用 fcitx5-remote -r 失败")?;
        if !status.success() {
            bail!("fcitx5-remote -r 返回非零状态（{status}）");
        }
        return Ok("已通知 Fcitx5 热重载配置与主题".to_owned());
    }

    let Some(old_pid) = find_fcitx5_pid() else {
        return Ok("当前未检测到运行中的 fcitx5 进程，跳过前端重启".to_owned());
    };
    let info = inspect_fcitx5_process(old_pid);

    if should_use_kwin_wayland_restart(&info) && command_in_path("kwriteconfig6") {
        let desktop_entry = read_kwinrc_input_method_or_default();
        // 先结束旧进程（包括误由 DBus 拉起而缺少 WAYLAND_SOCKET 的孤立实例），再通过 KWin 重建。
        if old_pid > 1
            && let Ok(pid_t) = libc::pid_t::try_from(old_pid)
        {
            unsafe {
                libc::kill(pid_t, libc::SIGTERM);
            }
        }
        let stop_deadline = Instant::now() + Duration::from_millis(800);
        while Instant::now() < stop_deadline && Path::new(&format!("/proc/{old_pid}")).exists() {
            std::thread::sleep(Duration::from_millis(50));
        }

        run_kwriteconfig6_input_method("")?;
        std::thread::sleep(Duration::from_millis(400));
        run_kwriteconfig6_input_method(&desktop_entry)?;

        let start_deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < start_deadline {
            if let Some(new_pid) = find_fcitx5_pid()
                && new_pid != old_pid
            {
                let new_info = inspect_fcitx5_process(new_pid);
                if new_info.has_wayland_socket {
                    return Ok(format!(
                        "已通过 KWin Wayland 安全重启 fcitx5（PID {old_pid} -> {new_pid}，WAYLAND_SOCKET 已就绪）"
                    ));
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if let Some(new_pid) = find_fcitx5_pid() {
            return Ok(format!(
                "已通知 KWin 重新拉起 fcitx5（PID {new_pid}），如 Wayland 应用暂未响应请切换一次窗口焦点"
            ));
        }
        bail!("已通知 KWin 恢复 InputMethod，但等待 fcitx5 重新拉起超时");
    }

    // 非 KDE Wayland 环境（X11 / GNOME / wlroots）：脱离当前进程组拉起 `fcitx5 -rd`。
    Command::new("fcitx5")
        .arg("-rd")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .context("拉起 fcitx5 -rd 失败")?;
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if Command::new("fcitx5-remote")
            .arg("--check")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            return Ok("已通过 fcitx5 -rd 重启 Fcitx5 并重新加载 libotoha.so".to_owned());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok("已触发 fcitx5 -rd 重启（正在后台恢复连接）".to_owned())
}

fn binary_supports_native_comment(path: &Path) -> Option<bool> {
    let bytes = fs::read(path).ok()?;
    let needle = b"_ZN5fcitx13CandidateWord10setCommentENS_4TextE";
    Some(bytes.windows(needle.len()).any(|w| w == needle))
}

fn locate_installed_libotoha_so(mapped_path: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = mapped_path {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    let home = std::env::var("HOME").ok().filter(|s| !s.is_empty());
    let mut candidates = Vec::new();
    if let Some(h) = &home {
        candidates.push(PathBuf::from(h).join(".otoha/fcitx5/libotoha.so"));
        candidates.push(PathBuf::from(h).join(".local/lib/fcitx5/libotoha.so"));
    }
    for sys in [
        "/usr/lib/fcitx5/libotoha.so",
        "/usr/lib64/fcitx5/libotoha.so",
        "/usr/lib/x86_64-linux-gnu/fcitx5/libotoha.so",
        "/usr/lib/aarch64-linux-gnu/fcitx5/libotoha.so",
        "/usr/local/lib/fcitx5/libotoha.so",
    ] {
        candidates.push(PathBuf::from(sys));
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// 采集 Linux Fcitx5 / Wayland 专项体检项（供 `otohactl doctor` 展示）。
pub fn collect_linux_fcitx5_doctor_checks() -> Vec<serde_json::Value> {
    use serde_json::json;

    let mut checks = Vec::new();
    let proc_info = find_fcitx5_pid().map(inspect_fcitx5_process);

    // 1. Fcitx5 进程与 Wayland 原生输入协议状态
    match &proc_info {
        None => {
            checks.push(json!({
                "id": "linux_fcitx5_wayland",
                "title": "Fcitx5 进程与 Wayland 协议接入",
                "status": "warn",
                "detail": "未检测到当前用户的 fcitx5 运行进程",
                "hint": "请在桌面输入法设置中启用 Fcitx5 后再测试输入。",
            }));
        }
        Some(info) => {
            let kde_wayland = should_use_kwin_wayland_restart(info);
            if kde_wayland {
                if info.parent_comm.as_deref() == Some("kwin_wayland") && info.has_wayland_socket {
                    checks.push(json!({
                        "id": "linux_fcitx5_wayland",
                        "title": "Fcitx5 进程与 Wayland 协议接入",
                        "status": "ok",
                        "detail": format!(
                            "fcitx5 (PID {}) 由 kwin_wayland 托管，已持有原生 WAYLAND_SOCKET",
                            info.pid
                        ),
                        "hint": "",
                    }));
                } else {
                    checks.push(json!({
                        "id": "linux_fcitx5_wayland",
                        "title": "Fcitx5 进程与 Wayland 协议接入",
                        "status": "error",
                        "detail": format!(
                            "fcitx5 (PID {}, 父进程 {}) 未持有 KWin 颁发的 WAYLAND_SOCKET，KDE Wayland 应用可能无法输入",
                            info.pid,
                            info.parent_comm.as_deref().unwrap_or("未知")
                        ),
                        "hint": "请运行 otohactl service reload-frontend --restart 通过 KWin 安全重建连接。",
                    }));
                }
            } else {
                checks.push(json!({
                    "id": "linux_fcitx5_wayland",
                    "title": "Fcitx5 进程与 Wayland 协议接入",
                    "status": "ok",
                    "detail": format!(
                        "fcitx5 (PID {}) 运行中（会话：{}，桌面：{}）",
                        info.pid,
                        if info.xdg_session_type.is_empty() { "未知" } else { &info.xdg_session_type },
                        if info.xdg_current_desktop.is_empty() { "未知" } else { &info.xdg_current_desktop },
                    ),
                    "hint": "",
                }));
            }
        }
    }

    // 2. libotoha.so 加载一致性与原生 comment 注解支持
    let mapped_path = proc_info.as_ref().and_then(|i| i.mapped_otoha_so.as_deref());
    let mapped_deleted = proc_info.as_ref().is_some_and(|i| i.mapped_otoha_deleted);
    let disk_so = locate_installed_libotoha_so(mapped_path);
    if mapped_deleted {
        checks.push(json!({
            "id": "linux_fcitx5_addon",
            "title": "Fcitx5 插件加载状态（libotoha.so）",
            "status": "warn",
            "detail": format!(
                "磁盘 libotoha.so 已被替换，但运行中的 fcitx5 仍在加载已删除的旧映像（{} (deleted)）",
                mapped_path.unwrap_or("libotoha.so")
            ),
            "hint": "请运行 otohactl service reload-frontend --restart 使新版插件立即生效。",
        }));
    } else if let Some(so_path) = disk_so {
        let supports_comment = binary_supports_native_comment(&so_path).unwrap_or(false);
        let loaded_note = if mapped_path.is_some() {
            "已加载至运行中 fcitx5"
        } else {
            "磁盘就绪（尚未触发加载或 fcitx5 未切入 Otoha）"
        };
        if supports_comment {
            checks.push(json!({
                "id": "linux_fcitx5_addon",
                "title": "Fcitx5 插件加载状态（libotoha.so）",
                "status": "ok",
                "detail": format!(
                    "{} · {} · 支持原生 comment 注解渲染",
                    so_path.display(),
                    loaded_note
                ),
                "hint": "",
            }));
        } else {
            checks.push(json!({
                "id": "linux_fcitx5_addon",
                "title": "Fcitx5 插件加载状态（libotoha.so）",
                "status": "warn",
                "detail": format!(
                    "{} · {} · 缺少原生 CandidateWord::setComment 支持，Tab 替换注解字号与透明度将不生效",
                    so_path.display(),
                    loaded_note
                ),
                "hint": "请升级或重新编译新版 libotoha.so 并运行 otohactl service reload-frontend --restart。",
            }));
        }
    } else {
        checks.push(json!({
            "id": "linux_fcitx5_addon",
            "title": "Fcitx5 插件加载状态（libotoha.so）",
            "status": "error",
            "detail": "未在标准 Fcitx5 插件目录中检测到 libotoha.so",
            "hint": "请重新运行官方安装脚本 tools/install.sh 或系统包管理器安装 fcitx5-otoha。",
        }));
    }

    // 3. Fcitx5 官方主题（otoha-light / otoha-dark）部署与注解字号配置状态
    let user_theme_root = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .filter(|s| !s.is_empty())
                .map(|h| PathBuf::from(h).join(".local/share"))
        })
        .map(|d| d.join("fcitx5/themes"));
    let sys_theme_root = PathBuf::from("/usr/share/fcitx5/themes");

    let mut installed_sources = Vec::new();
    let mut missing_factor = Vec::new();
    for theme in ["otoha-light", "otoha-dark"] {
        let user_conf = user_theme_root
            .as_ref()
            .map(|r| r.join(theme).join("theme.conf"))
            .filter(|p| p.is_file());
        let sys_conf = Some(sys_theme_root.join(theme).join("theme.conf")).filter(|p| p.is_file());
        if let Some(active) = user_conf.as_ref().or(sys_conf.as_ref()) {
            let scope = if user_conf.is_some() { "用户目录" } else { "系统目录" };
            installed_sources.push(format!("{theme}（{scope}）"));
            let has_factor = fs::read_to_string(active)
                .map(|c| c.contains("CommentTextSizeFactor="))
                .unwrap_or(false);
            if !has_factor {
                missing_factor.push(theme);
            }
        }
    }

    if installed_sources.is_empty() {
        checks.push(json!({
            "id": "linux_fcitx5_themes",
            "title": "Fcitx5 官方候选主题（otoha-light / otoha-dark）",
            "status": "warn",
            "detail": "未检测到 otoha-light 或 otoha-dark 主题目录",
            "hint": "可重新运行 install.sh 或执行 otohactl 更新以自动部署至 ~/.local/share/fcitx5/themes/。",
        }));
    } else if !missing_factor.is_empty() {
        checks.push(json!({
            "id": "linux_fcitx5_themes",
            "title": "Fcitx5 官方候选主题（otoha-light / otoha-dark）",
            "status": "warn",
            "detail": format!(
                "已安装 {}，但 {} 缺少 CommentTextSizeFactor 配置（Tab 注解字号可能偏大）",
                installed_sources.join("、"),
                missing_factor.join("、")
            ),
            "hint": "请更新主题文件至 ~/.local/share/fcitx5/themes/ 并运行 otohactl service reload-frontend。",
        }));
    } else {
        checks.push(json!({
            "id": "linux_fcitx5_themes",
            "title": "Fcitx5 官方候选主题（otoha-light / otoha-dark）",
            "status": "ok",
            "detail": format!(
                "已就绪：{}（已启用 CommentTextSizeFactor 注解字号缩放）",
                installed_sources.join("、")
            ),
            "hint": "",
        }));
    }

    checks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_proc_maps_detects_live_and_deleted_libotoha() {
        let live = "7f1bfc05e000-7f1bfc067000 r--p 00000000 00:1d 89407361 /usr/lib/fcitx5/libotoha.so\n";
        assert_eq!(
            parse_proc_maps_otoha(live),
            (Some("/usr/lib/fcitx5/libotoha.so".to_owned()), false)
        );

        let deleted = "7f1bfc05e000-7f1bfc067000 r-xp 00009000 00:1d 88834377 /usr/lib/fcitx5/libotoha.so (deleted)\n";
        assert_eq!(
            parse_proc_maps_otoha(deleted),
            (Some("/usr/lib/fcitx5/libotoha.so".to_owned()), true)
        );

        let absent = "7f1bfc05e000-7f1bfc067000 r-xp 00009000 00:1d 12345 /usr/lib/fcitx5/libclassicui.so\n";
        assert_eq!(parse_proc_maps_otoha(absent), (None, false));
    }

    #[test]
    fn parse_kwinrc_reads_wayland_input_method() {
        let sample = "[General]\nFoo=Bar\n\n[Wayland]\nInputMethod=/usr/share/applications/org.fcitx.Fcitx5.desktop\nVirtualKeyboardMode=1\n\n[Xwayland]\nScale=1.5\n";
        assert_eq!(
            parse_kwinrc_input_method(sample).as_deref(),
            Some("/usr/share/applications/org.fcitx.Fcitx5.desktop")
        );
        assert_eq!(parse_kwinrc_input_method("[Wayland]\nInputMethod=\n"), None);
    }

    #[test]
    fn kwin_wayland_restart_detection_handles_normal_and_detached_kde() {
        let mut info = Fcitx5ProcInfo {
            pid: 100,
            ppid: Some(10),
            parent_comm: Some("kwin_wayland".to_owned()),
            has_wayland_socket: true,
            xdg_current_desktop: "KDE".to_owned(),
            xdg_session_type: "wayland".to_owned(),
            ..Default::default()
        };
        assert!(should_use_kwin_wayland_restart(&info));

        // 即使被 DBus 拉起丢失了 kwin_wayland 父进程与 WAYLAND_SOCKET，KDE Wayland 会话仍走 KWin 重建恢复
        info.parent_comm = Some("systemd".to_owned());
        info.has_wayland_socket = false;
        assert!(should_use_kwin_wayland_restart(&info));

        // X11 或 GNOME 不走 KWin Wayland 重建
        info.xdg_current_desktop = "GNOME".to_owned();
        assert!(!should_use_kwin_wayland_restart(&info));
        info.xdg_current_desktop = "KDE".to_owned();
        info.xdg_session_type = "x11".to_owned();
        // 注意：若宿主环境无 WAYLAND_DISPLAY 则为 false；这里仅校验非 wayland 语义分支
        if std::env::var("WAYLAND_DISPLAY").is_err() {
            assert!(!should_use_kwin_wayland_restart(&info));
        }
    }

    #[test]
    fn command_in_path_finds_sh_without_external_which() {
        assert!(command_in_path("sh"));
        assert!(!command_in_path("otoha-nonexistent-binary-9f8e7d6c"));
    }
}
