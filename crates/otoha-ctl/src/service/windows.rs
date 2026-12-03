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

pub const RUNTIME_TASK_NAME: &str = r"\Otoha\OtohaRuntime";
pub const UPDATER_TASK_NAME: &str = r"\Otoha\OtohaUpdater";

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
}

/// 生成 Windows 用户登录自启并支持失败重试的 `otoha-runtime` 计划任务 XML。
pub fn render_runtime_task_xml(launcher_bin: &str, runtime_bin: &str) -> String {
    let cmd = xml_escape(launcher_bin);
    let args = xml_escape(&format!("\"{runtime_bin}\" serve --auto"));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Otoha 本地神经网络中文输入法后台推理引擎</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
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
pub fn render_updater_task_xml(launcher_bin: &str, ctl_bin: &str, enabled: bool) -> String {
    let cmd = xml_escape(launcher_bin);
    let args = xml_escape(&format!("\"{ctl_bin}\" update tick"));
    let enabled_str = if enabled { "true" } else { "false" };
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Otoha 签名目录与模型周期性更新检查</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <Delay>PT2M</Delay>
      <Repetition>
        <Interval>PT6H</Interval>
        <StopAtDurationEnd>false</StopAtDurationEnd>
      </Repetition>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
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
    let Ok(out) = run_schtasks(&["/Query", "/TN", task_name, "/FO", "LIST"]) else {
        return (false, false);
    };
    if !out.status.success() {
        return (false, false);
    }
    let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
    let disabled = text.contains("disabled") || text.contains("已禁用");
    (true, !disabled)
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
pub fn install_services(enable_timer: bool) -> Result<String> {
    let launcher = locate_launcher_bin();
    let runtime = locate_runtime_bin()?;
    let ctl = current_ctl_bin_string();

    let rt_xml = render_runtime_task_xml(
        &launcher.to_string_lossy(),
        &runtime.to_string_lossy(),
    );
    let upd_xml = render_updater_task_xml(&launcher.to_string_lossy(), &ctl, enable_timer);
    register_task_xml(RUNTIME_TASK_NAME, &rt_xml)?;
    register_task_xml(UPDATER_TASK_NAME, &upd_xml)?;
    Ok("已注册 Windows 计划任务 \\Otoha\\OtohaRuntime 与 \\Otoha\\OtohaUpdater".to_owned())
}

#[cfg(windows)]
pub fn uninstall_services() -> Result<String> {
    for task in [UPDATER_TASK_NAME, RUNTIME_TASK_NAME] {
        let _ = run_schtasks(&["/Delete", "/F", "/TN", task]);
    }
    Ok("已清理 Windows 计划任务 \\Otoha\\OtohaRuntime 与 \\Otoha\\OtohaUpdater".to_owned())
}

#[cfg(windows)]
pub fn sync_update_timer(enabled: bool) -> Result<String> {
    let (installed, _) = query_task_state(UPDATER_TASK_NAME);
    if !installed {
        let launcher = locate_launcher_bin();
        let ctl = current_ctl_bin_string();
        let xml = render_updater_task_xml(&launcher.to_string_lossy(), &ctl, enabled);
        register_task_xml(UPDATER_TASK_NAME, &xml)?;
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
        );
        assert!(rt.contains("<RestartOnFailure>"));
        assert!(rt.contains("otoha-launch.exe"));
        assert!(rt.contains("serve --auto"));

        let upd = render_updater_task_xml(
            r"C:\Program Files\Otoha\bin\otoha-launch.exe",
            r"C:\Program Files\Otoha\bin\otohactl.exe",
            false,
        );
        assert!(upd.contains("<Interval>PT6H</Interval>"));
        assert!(upd.contains("<Enabled>false</Enabled>"));
        assert!(upd.contains("update tick"));
    }
}
