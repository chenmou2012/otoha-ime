//! Windows 平台用户级计划任务（Task Scheduler）与无窗口拉起单一实现。
//!
//! 通过 `otoha-launch.exe`（GUI 子系统，`CREATE_NO_WINDOW`）包装执行 `otoha-runtime.exe` 与
//! `otohactl.exe update tick`，避免计划任务唤醒控制台二进制时闪现黑色命令行窗口。
//!
//! 许可证：GPL-3.0-or-later

#[cfg(windows)]
use super::{ServiceStatus, current_ctl_bin_string};
#[cfg(windows)]
use crate::ipc;
#[cfg(windows)]
use anyhow::{Context, Result, bail};
#[cfg(windows)]
use std::{
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub const RUNTIME_TASK_NAME: &str = r"\OtohaRuntime";
pub const UPDATER_TASK_NAME: &str = r"\OtohaUpdater";
/// 历史旧命名任务路径（卸载或清理时一并移除，避免残留旧计划任务）。
#[cfg(windows)]
const LEGACY_TASK_NAMES: [&str; 2] = [r"\Otoha\OtohaUpdater", r"\Otoha\OtohaRuntime"];

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x0000_8000;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

fn xml_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// 当可执行路径包含空白字符时补齐外层双引号再执行 XML 转义，防止 `Program Files` 截断。
fn format_xml_command(bin_path: &str) -> String {
    if bin_path.contains(char::is_whitespace) && !(bin_path.starts_with('"') && bin_path.ends_with('"')) {
        xml_escape(&format!("\"{bin_path}\""))
    } else {
        xml_escape(bin_path)
    }
}

fn format_user_id_element(user_id: Option<&str>, indent: &str) -> String {
    match user_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(uid) => format!("\n{indent}<UserId>{}</UserId>", xml_escape(uid)),
        None => String::new(),
    }
}

/// 解析 `schtasks /Query /TN ... /XML` 输出中的 `<Settings><Enabled>` 状态（免疫 OEM 代码页与界面语言差异）。
pub fn parse_task_enabled_from_xml(raw_bytes: &[u8]) -> bool {
    let text = if raw_bytes.starts_with(&[0xFF, 0xFE]) && raw_bytes.len() >= 4 {
        let units: Vec<u16> = raw_bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else if raw_bytes.contains(&0) && raw_bytes.len() >= 4 {
        let units: Vec<u16> = raw_bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(raw_bytes).into_owned()
    };

    let lower = text.to_ascii_lowercase();
    let Some(settings_slice) = lower
        .find("<settings")
        .and_then(|start| lower[start..].find("</settings>").map(|end| &lower[start..start + end]))
    else {
        // 按 MS-TSCH 规范，<Settings> 省略时默认启用，不得回退扫描 <Triggers> 中的开关
        return true;
    };
    !settings_slice.contains("<enabled>false</enabled>")
}

/// 生成 Windows 用户登录自启并支持失败重试的 `otoha-runtime` 计划任务 XML。
///
/// 严格遵循 Task Scheduler `logonTriggerType` 的 XSD `<xs:sequence>` 顺序，并绑定当前用户 SID/标识。
pub fn render_runtime_task_xml(
    launcher_bin: &str,
    runtime_bin: &str,
    user_id: Option<&str>,
) -> String {
    let cmd = format_xml_command(launcher_bin);
    let args = xml_escape(&format!("\"{runtime_bin}\" serve --auto"));
    let trigger_uid = format_user_id_element(user_id, "      ");
    let principal_uid = format_user_id_element(user_id, "      ");
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Otoha 本地神经网络中文输入法后台推理引擎</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>{trigger_uid}
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">{principal_uid}
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>3</Count>
    </RestartOnFailure>
    <Enabled>true</Enabled>
    <Hidden>true</Hidden>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{cmd}</Command>
      <Arguments>{args}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

/// 生成每 6 小时静默唤醒 `otohactl.exe update tick` 的 Windows 计划任务 XML。
///
/// 按 `triggerBaseType -> logonTriggerType` 的 XSD 顺序：`<Enabled>`、`<Repetition>` 必须位于 `<UserId>` 与 `<Delay>` 之前。
pub fn render_updater_task_xml(
    launcher_bin: &str,
    ctl_bin: &str,
    enabled: bool,
    user_id: Option<&str>,
) -> String {
    let cmd = format_xml_command(launcher_bin);
    let args = xml_escape(&format!("\"{ctl_bin}\" update tick"));
    let enabled_str = if enabled { "true" } else { "false" };
    let trigger_uid = format_user_id_element(user_id, "      ");
    let principal_uid = format_user_id_element(user_id, "      ");
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Otoha 签名目录与模型周期性更新检查</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <Repetition>
        <Interval>PT6H</Interval>
        <StopAtDurationEnd>false</StopAtDurationEnd>
      </Repetition>{trigger_uid}
      <Delay>PT2M</Delay>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">{principal_uid}
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <ExecutionTimeLimit>PT30M</ExecutionTimeLimit>
    <Enabled>{enabled_str}</Enabled>
    <Hidden>true</Hidden>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{cmd}</Command>
      <Arguments>{args}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

/// 生成不依赖 `LogonTrigger` 权限的 `TimeTrigger` 回退计划任务 XML（供受限非管理员账户使用）。
///
/// 严格遵循 Task Scheduler `triggerBaseType` 的 XSD 顺序：`<Enabled>` -> `<StartBoundary>` -> `<Repetition>`。
pub fn render_updater_time_trigger_xml(
    launcher_bin: &str,
    ctl_bin: &str,
    enabled: bool,
    user_id: Option<&str>,
    start_boundary: &str,
) -> String {
    let cmd = format_xml_command(launcher_bin);
    let args = xml_escape(&format!("\"{ctl_bin}\" update tick"));
    let enabled_str = if enabled { "true" } else { "false" };
    let principal_uid = format_user_id_element(user_id, "      ");
    let boundary = xml_escape(start_boundary);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Otoha 签名目录与模型周期性更新检查</Description>
  </RegistrationInfo>
  <Triggers>
    <TimeTrigger>
      <Enabled>true</Enabled>
      <StartBoundary>{boundary}</StartBoundary>
      <Repetition>
        <Interval>PT6H</Interval>
        <StopAtDurationEnd>false</StopAtDurationEnd>
      </Repetition>
    </TimeTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">{principal_uid}
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <ExecutionTimeLimit>PT30M</ExecutionTimeLimit>
    <Enabled>{enabled_str}</Enabled>
    <Hidden>true</Hidden>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{cmd}</Command>
      <Arguments>{args}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

#[cfg(windows)]
fn current_task_user_id() -> Option<String> {
    if let Some(sid) = otoha_protocol::client::current_user_sid_string()
        && !sid.is_empty()
    {
        return Some(sid);
    }
    let user = std::env::var("USERNAME").ok().filter(|s| !s.is_empty())?;
    if let Ok(domain) = std::env::var("USERDOMAIN")
        && !domain.is_empty()
    {
        Some(format!("{domain}\\{user}"))
    } else {
        Some(user)
    }
}

#[cfg(windows)]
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
        let adjacent = dir.join("otoha-runtime.exe");
        if adjacent.is_file() {
            return Ok(adjacent);
        }
    }
    Ok(PathBuf::from("otoha-runtime.exe"))
}

#[cfg(windows)]
fn locate_launcher_bin() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let adjacent = dir.join("otoha-launch.exe");
        if adjacent.is_file() {
            return adjacent;
        }
    }
    PathBuf::from("otoha-launch.exe")
}

#[cfg(windows)]
fn write_utf16le_with_bom(path: &Path, text: &str) -> Result<()> {
    let mut bytes = Vec::with_capacity(text.len() * 2 + 2);
    bytes.extend_from_slice(&[0xFF, 0xFE]);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    fs::write(path, bytes).with_context(|| format!("写入计划任务 XML 失败：{}", path.display()))
}

#[cfg(windows)]
fn run_schtasks(args: &[&str]) -> Result<std::process::Output> {
    Command::new("schtasks.exe")
        .args(args)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .with_context(|| format!("调用 schtasks.exe {} 失败", args.join(" ")))
}

#[cfg(windows)]
fn register_task_xml(task_name: &str, xml: &str) -> Result<()> {
    let xml_path = std::env::temp_dir().join(format!(
        "otoha-task-{}-{}.xml",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    write_utf16le_with_bom(&xml_path, xml)?;
    let xml_str = xml_path.to_string_lossy().to_string();
    let out = run_schtasks(&["/Create", "/F", "/TN", task_name, "/XML", &xml_str]);
    let _ = fs::remove_file(&xml_path);
    let out = out?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        bail!("注册 Windows 计划任务 {task_name} 失败：{stderr}");
    }
    Ok(())
}

#[cfg(windows)]
fn query_task_state(task_name: &str) -> (bool, bool) {
    let Ok(out) = run_schtasks(&["/Query", "/TN", task_name, "/XML"]) else {
        return (false, false);
    };
    if !out.status.success() {
        return (false, false);
    }
    (true, parse_task_enabled_from_xml(&out.stdout))
}

#[cfg(windows)]
pub fn spawn_worker(ep: &str) -> Result<()> {
    let bin = locate_runtime_bin()?;
    let mut child = Command::new(&bin)
        .args(["serve", "--auto", ep])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW | ABOVE_NORMAL_PRIORITY_CLASS | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .with_context(|| format!("无法拉起 {}", bin.display()))?;

    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if ipc::get_status(ep).is_ok() {
            return Ok(());
        }
        if let Ok(Some(status)) = child.try_wait() {
            bail!("otoha-runtime.exe 启动后异常退出（{status}）");
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    bail!("已启动 otoha-runtime.exe，但等待本地命名管道就绪超时")
}

#[cfg(windows)]
pub fn query_status(runtime_online: bool) -> ServiceStatus {
    let (rt_installed, rt_enabled) = query_task_state(RUNTIME_TASK_NAME);
    let (upd_installed, upd_enabled) = query_task_state(UPDATER_TASK_NAME);
    let runtime_bin = locate_runtime_bin()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "otoha-runtime.exe".to_owned());
    ServiceStatus {
        platform: "windows".to_owned(),
        manager: "task-scheduler".to_owned(),
        runtime_online,
        runtime_service_installed: rt_installed,
        runtime_service_enabled: rt_enabled,
        update_timer_installed: upd_installed,
        update_timer_enabled: upd_enabled,
        runtime_bin,
        ctl_bin: current_ctl_bin_string(),
    }
}

#[cfg(windows)]
fn register_updater_task(launcher: &Path, ctl: &str, enabled: bool, user_id: Option<&str>) -> Result<()> {
    let launcher_str = launcher.to_string_lossy();
    let upd_xml = render_updater_task_xml(&launcher_str, ctl, enabled, user_id);
    if let Err(err) = register_task_xml(UPDATER_TASK_NAME, &upd_xml) {
        // 标准账户若被本地安全策略限制注册 LogonTrigger，自动回退为 TimeTrigger + 6 小时循环。
        let boundary = (chrono::Local::now() + chrono::Duration::minutes(2))
            .format("%Y-%m-%dT%H:%M:%S")
            .to_string();
        let fallback_xml =
            render_updater_time_trigger_xml(&launcher_str, ctl, enabled, user_id, &boundary);
        register_task_xml(UPDATER_TASK_NAME, &fallback_xml)
            .with_context(|| format!("LogonTrigger 注册失败（{err}），TimeTrigger 回退同样失败"))?;
    }
    Ok(())
}

#[cfg(windows)]
fn ensure_absolute_bin(path: &Path, label: &str) -> Result<String> {
    if !path.is_absolute() || !path.is_file() {
        bail!("未找到可执行的 {label} 绝对路径（当前候选：{}）", path.display());
    }
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(windows)]
pub fn install_services(enable_timer: bool) -> Result<String> {
    let launcher = locate_launcher_bin();
    let runtime = locate_runtime_bin()?;
    let launcher_abs = ensure_absolute_bin(&launcher, "otoha-launch.exe")?;
    let runtime_abs = ensure_absolute_bin(&runtime, "otoha-runtime.exe")?;
    let ctl = current_ctl_bin_string();
    let user_id = current_task_user_id();

    let rt_xml = render_runtime_task_xml(&launcher_abs, &runtime_abs, user_id.as_deref());
    register_task_xml(RUNTIME_TASK_NAME, &rt_xml)?;
    register_updater_task(Path::new(&launcher_abs), &ctl, enable_timer, user_id.as_deref())?;
    for legacy in LEGACY_TASK_NAMES {
        let _ = run_schtasks(&["/Delete", "/F", "/TN", legacy]);
    }
    let default_ep = ipc::default_endpoint();
    if ipc::get_status(&default_ep).is_err() {
        let _ = spawn_worker(&default_ep);
    }
    Ok(format!(
        "已注册 Windows 计划任务 {RUNTIME_TASK_NAME} 与 {UPDATER_TASK_NAME}"
    ))
}

#[cfg(windows)]
pub fn uninstall_services() -> Result<String> {
    for task in [UPDATER_TASK_NAME, RUNTIME_TASK_NAME]
        .into_iter()
        .chain(LEGACY_TASK_NAMES)
    {
        let _ = run_schtasks(&["/End", "/TN", task]);
        let _ = run_schtasks(&["/Delete", "/F", "/TN", task]);
    }
    Ok(format!(
        "已清理 Windows 计划任务 {RUNTIME_TASK_NAME} 与 {UPDATER_TASK_NAME}"
    ))
}

#[cfg(windows)]
pub fn sync_update_timer(enabled: bool) -> Result<String> {
    let (installed, _) = query_task_state(UPDATER_TASK_NAME);
    if !installed {
        if !enabled {
            return Ok(format!(
                "Windows 计划任务 {UPDATER_TASK_NAME} 尚未安装，保持停用状态"
            ));
        }
        let launcher = locate_launcher_bin();
        ensure_absolute_bin(&launcher, "otoha-launch.exe")?;
        let ctl = current_ctl_bin_string();
        let user_id = current_task_user_id();
        register_updater_task(&launcher, &ctl, true, user_id.as_deref())?;
    } else {
        let flag = if enabled { "/ENABLE" } else { "/DISABLE" };
        let out = run_schtasks(&["/Change", "/TN", UPDATER_TASK_NAME, flag])?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            bail!("切换 Windows 计划任务 {UPDATER_TASK_NAME} 状态失败：{stderr}");
        }
    }
    Ok(if enabled {
        format!("已启用 Windows 计划任务 {UPDATER_TASK_NAME}")
    } else {
        format!("已停用 Windows 计划任务 {UPDATER_TASK_NAME}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_windows_task_xml() {
        let rt = render_runtime_task_xml(
            r"C:\Program Files\Otoha\bin\otoha-launch.exe",
            r"C:\Program Files\Otoha\bin\otoha-runtime.exe",
            Some("S-1-5-21-100-200-300-1001"),
        );
        assert!(rt.contains("<RestartOnFailure>"));
        assert!(rt.contains("<UserId>S-1-5-21-100-200-300-1001</UserId>"));
        assert!(rt.contains("<Command>&quot;C:\\Program Files\\Otoha\\bin\\otoha-launch.exe&quot;</Command>"));
        assert!(rt.contains("serve --auto"));

        let upd = render_updater_task_xml(
            r"C:\Program Files\Otoha\bin\otoha-launch.exe",
            r"C:\Program Files\Otoha\bin\otohactl.exe",
            false,
            Some("S-1-5-21-100-200-300-1001"),
        );
        assert!(upd.contains("<Interval>PT6H</Interval>"));
        assert!(upd.contains("<Enabled>false</Enabled>"));
        assert!(upd.contains("update tick"));
        // 严格校验 Task Scheduler XSD <xs:sequence> 顺序：Repetition 必须在 UserId 与 Delay 之前
        let rep_pos = upd.find("<Repetition>").unwrap();
        let uid_pos = upd.find("<UserId>").unwrap();
        let delay_pos = upd.find("<Delay>PT2M</Delay>").unwrap();
        assert!(rep_pos < uid_pos && uid_pos < delay_pos, "{upd}");

        let fallback = render_updater_time_trigger_xml(
            r"C:\Program Files\Otoha\bin\otoha-launch.exe",
            r"C:\Program Files\Otoha\bin\otohactl.exe",
            true,
            Some("S-1-5-21-100-200-300-1001"),
            "2026-12-03T12:00:00",
        );
        assert!(fallback.contains("<TimeTrigger>"));
        assert!(fallback.contains("<StartBoundary>2026-12-03T12:00:00</StartBoundary>"));
        let fb_enabled_pos = fallback.find("<Enabled>true</Enabled>").unwrap();
        let fb_boundary_pos = fallback.find("<StartBoundary>2026-12-03T12:00:00</StartBoundary>").unwrap();
        let fb_rep_pos = fallback.find("<Repetition>").unwrap();
        assert!(
            fb_enabled_pos < fb_boundary_pos && fb_boundary_pos < fb_rep_pos,
            "{fallback}"
        );

        // 校验与代码页无关的 XML 启用状态解析（含 UTF-16LE、UTF-8 与缺失 <Settings> 节点默认启用）
        assert!(!parse_task_enabled_from_xml(upd.as_bytes()));
        assert!(parse_task_enabled_from_xml(rt.as_bytes()));
        assert!(parse_task_enabled_from_xml(
            b"<Task><Triggers><TimeTrigger><Enabled>false</Enabled></TimeTrigger></Triggers></Task>"
        ));
        let mut utf16 = vec![0xFF, 0xFE];
        for u in upd.encode_utf16() {
            utf16.extend_from_slice(&u.to_le_bytes());
        }
        assert!(!parse_task_enabled_from_xml(&utf16));

        // 校验含单引号的用户目录路径会被正确转义为 &apos;
        let quoted_rt = render_runtime_task_xml(
            r"C:\Users\O'Connor\Otoha\otoha-launch.exe",
            r"C:\Users\O'Connor\Otoha\otoha-runtime.exe",
            None,
        );
        assert!(quoted_rt.contains("O&apos;Connor"));
    }
}
