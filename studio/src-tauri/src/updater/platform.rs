//! 平台适配层：Linux 严格禁止程序本体覆盖更新；Windows 支持 UAC 静默升级与一键卸载，
//! macOS 支持调用已验签 `.pkg`/`.dmg` 安装器升级与控制面板交互卸载。
//!
//! 许可证：GPL-3.0-or-later

use crate::updater::verify::ensure_valid_https_url;
use anyhow::{Result, bail};
use std::path::{Path, PathBuf};

/// 为 macOS 后台子进程设置独立进程组，避免随父进程退出或信号广播被连带中断。
#[cfg(target_os = "macos")]
pub(crate) fn detach_process_group(cmd: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
}

/// 返回当前协议约定操作系统标识（`"windows"`、`"macos"` 或 `"linux"`）。
pub fn current_os() -> &'static str {
    #[cfg(windows)]
    {
        "windows"
    }
    #[cfg(target_os = "macos")]
    {
        "macos"
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        "linux"
    }
}

/// 返回当前协议约定 CPU 架构标识（`"x86_64"` 或 `"aarch64"`）。
pub fn current_arch() -> &'static str {
    #[cfg(target_arch = "x86_64")]
    {
        "x86_64"
    }
    #[cfg(target_arch = "aarch64")]
    {
        "aarch64"
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        std::env::consts::ARCH
    }
}

/// 当前平台是否允许自动下载并执行程序本体更新（Linux 明确禁用，Windows 与 macOS 支持）。
pub fn can_auto_update_app() -> bool {
    cfg!(any(windows, target_os = "macos"))
}

/// 当前平台是否允许在 Otoha Studio 控制面板内直接拉起卸载程序。
pub fn can_uninstall_from_studio() -> bool {
    cfg!(any(windows, target_os = "macos"))
}

/// 剥离 Windows `std::fs::canonicalize` 返回的 `\\?\` / `\\?\UNC\` 扩展前缀。
///
/// `ShellExecuteW` 不接受 `\\?\` 逐字路径（会返回找不到文件），因此在完成规范化越界检查与
/// SHA-256 校验后，拉起外部可执行文件前须还原为标准 Win32 路径。
#[cfg(any(windows, test))]
pub(crate) fn strip_windows_verbatim_prefix(raw: &str) -> String {
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.to_owned()
    }
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
fn shell_execute(verb: &str, file: &str, params: Option<&str>) -> Result<()> {
    use std::ptr;
    use windows_sys::Win32::UI::{
        Shell::ShellExecuteW,
        WindowsAndMessaging::SW_SHOWNORMAL,
    };

    let w_verb = to_wide_null(verb);
    let w_file = to_wide_null(file);
    let w_params = params.map(to_wide_null);
    let rc = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            w_verb.as_ptr(),
            w_file.as_ptr(),
            w_params.as_ref().map_or(ptr::null(), |v| v.as_ptr()),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (rc as isize) <= 32 {
        bail!("调用 Windows ShellExecuteW({verb}) 失败（错误码 {}），可能用户取消了 UAC 授权", rc as isize);
    }
    Ok(())
}

/// 安全打开外部 `https://` 链接（公告详情、GitHub Release 页面等）。
pub fn open_https_url(url: &str) -> Result<()> {
    ensure_valid_https_url(url)?;
    #[cfg(windows)]
    {
        shell_execute("open", url, None)
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map_err(|e| anyhow::anyhow!("无法调用 open 打开链接：{e}"))?;
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| anyhow::anyhow!("无法调用 xdg-open 打开链接：{e}"))?;
        Ok(())
    }
}

/// 拉起已通过 SHA-256 核验的程序安装包（Windows 走 UAC 静默升级；macOS 自动清除隔离属性并打开 `.pkg`/`.dmg`）。
pub fn launch_windows_installer(installer_path: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        if !installer_path.is_file() {
            bail!("待执行安装包不存在：{}", installer_path.display());
        }
        let path_str = strip_windows_verbatim_prefix(&installer_path.to_string_lossy());
        let params = "/SILENT /SP- /SUPPRESSMSGBOXES /NORESTART /MERGETASKS=\"!downloadmodel\" /RELAUNCHSTUDIO=1";
        shell_execute("runas", &path_str, Some(params))
    }
    #[cfg(target_os = "macos")]
    {
        if !installer_path.is_file() {
            bail!("待执行安装包不存在：{}", installer_path.display());
        }
        // 清理可能存在的下载隔离属性，确保本地已通过 SHA-256 校验的安装包可直接由系统安装器打开。
        let _ = std::process::Command::new("xattr")
            .args(["-d", "com.apple.quarantine"])
            .arg(installer_path)
            .status();
        let status = std::process::Command::new("/usr/bin/open")
            .arg(installer_path)
            .status()
            .map_err(|e| anyhow::anyhow!("无法调用 macOS 安装程序打开安装包：{e}"))?;
        if !status.success() {
            bail!(
                "macOS 未能打开安装包（退出码：{status}），请手动前往缓存目录打开：{}",
                installer_path.display()
            );
        }
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = installer_path;
        bail!("Linux 端不支持程序本体自动更新，请使用系统包管理器（pacman / apt / dnf）升级 otoha")
    }
}

/// 在 Windows 上查找官方卸载程序（优先读取 HKLM Uninstall 注册表以兼容 `unins001.exe`，再回退至安装目录 `unins000.exe`）。
pub fn find_windows_uninstaller() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        // 优先查询 Inno Setup 写入的 HKLM Uninstall 注册表键（与 otoha-setup.iss AppId 一致，可准确命中最新 uninsNNN.exe）
        for subkey in [
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{8F6C2B41-3E94-4D5A-9A12-7D3B5E10C9F4}_is1",
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\{8F6C2B41-3E94-4D5A-9A12-7D3B5E10C9F4}_is1",
        ] {
            if let Some(raw) = read_hklm_string(subkey, "UninstallString") {
                let cleaned = raw.trim().trim_matches('"');
                let p = PathBuf::from(cleaned);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            for candidate_dir in [exe.parent(), exe.parent().and_then(|p| p.parent())]
                .into_iter()
                .flatten()
            {
                let local_unins = candidate_dir.join("unins000.exe");
                if local_unins.is_file() {
                    return Some(local_unins);
                }
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
fn read_hklm_string(subkey: &str, value_name: &str) -> Option<String> {
    use std::ptr;
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };

    let w_sub = to_wide_null(subkey);
    let w_val = to_wide_null(value_name);
    let mut hkey: HKEY = ptr::null_mut();
    let rc = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, w_sub.as_ptr(), 0, KEY_READ, &mut hkey) };
    if rc != 0 || hkey.is_null() {
        return None;
    }

    let mut reg_type: u32 = 0;
    let mut byte_len: u32 = 0;
    let rc_size = unsafe {
        RegQueryValueExW(
            hkey,
            w_val.as_ptr(),
            ptr::null_mut(),
            &mut reg_type,
            ptr::null_mut(),
            &mut byte_len,
        )
    };
    if rc_size != 0 || reg_type != REG_SZ || !(2..=4096).contains(&byte_len) {
        unsafe { RegCloseKey(hkey) };
        return None;
    }

    let mut buf = vec![0u16; (byte_len as usize).div_ceil(2)];
    byte_len = (buf.len() * 2) as u32;
    let rc_read = unsafe {
        RegQueryValueExW(
            hkey,
            w_val.as_ptr(),
            ptr::null_mut(),
            &mut reg_type,
            buf.as_mut_ptr() as *mut u8,
            &mut byte_len,
        )
    };
    unsafe { RegCloseKey(hkey) };
    if rc_read != 0 {
        return None;
    }

    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

/// 从 Otoha Studio 控制面板直接拉起官方卸载流程（Windows 走 UAC 卸载向导；macOS 弹出原生保留数据确认框并执行清理）。
pub fn launch_windows_uninstaller() -> Result<()> {
    #[cfg(windows)]
    {
        let unins = find_windows_uninstaller().ok_or_else(|| {
            anyhow::anyhow!(
                "未检测到安装版卸载程序（unins000.exe）。若您使用便携版或开发构建，请运行 packaging\\windows\\uninstall.ps1 或直接删除解压目录"
            )
        })?;
        let path_str = unins.to_string_lossy();
        shell_execute("runas", &path_str, None)
    }
    #[cfg(target_os = "macos")]
    {
        use std::process::{Command, Stdio};

        let ask_script = r#"set btn to button returned of (display dialog "确定要卸载 Otoha 音羽输入法吗？将自动停止后台服务、移除输入法与启动项。" buttons {"取消", "彻底清除数据", "卸载并保留模型"} default button "卸载并保留模型" with title "卸载 Otoha 音羽输入法" with icon caution)
return btn"#;
        let out = Command::new("osascript")
            .args(["-e", ask_script])
            .output()
            .map_err(|e| anyhow::anyhow!("无法弹出 macOS 卸载确认对话框：{e}"))?;
        if !out.status.success() {
            bail!("已取消卸载");
        }
        let choice = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        let purge_data = match choice.as_str() {
            "卸载并保留模型" => false,
            "彻底清除数据" => true,
            _ => bail!("已取消卸载"),
        };

        // 在独立进程组中延迟执行清理：优先处理需要管理员授权的系统级应用包，
        // 若用户取消授权或移除受保护目录失败，立即中止并告警，绝不继续执行数据清除。
        let purge_flag = if purge_data { "1" } else { "0" };
        let cleanup_script = r#"set -eu
sleep 0.8
pkill -x otoha-studio 2>/dev/null || true
pkill -x Otoha 2>/dev/null || true
pkill -x otoha-runtime 2>/dev/null || true
sleep 0.3

NEED_ADMIN=0
if [ -e "/Library/Input Methods/Otoha.app" ] || [ -e "/Library/Application Support/Otoha" ]; then
  NEED_ADMIN=1
fi
if [ -e "/Applications/Otoha Studio.app" ] && [ ! -w "/Applications" ]; then
  NEED_ADMIN=1
fi

if [ "$NEED_ADMIN" = "1" ]; then
  if ! osascript -e 'do shell script "rm -rf \"/Library/Input Methods/Otoha.app\" \"/Library/Application Support/Otoha\" \"/Applications/Otoha Studio.app\"" with administrator privileges' >/dev/null 2>&1; then
    osascript -e 'display alert "卸载已中止" message "未获得管理员授权或移除系统目录失败，已保留您的个人配置与模型数据。" as warning' 2>/dev/null || true
    exit 1
  fi
elif [ -e "/Applications/Otoha Studio.app" ]; then
  if ! rm -rf "/Applications/Otoha Studio.app" 2>/dev/null; then
    if ! osascript -e 'do shell script "rm -rf \"/Applications/Otoha Studio.app\"" with administrator privileges' >/dev/null 2>&1; then
      osascript -e 'display alert "卸载已中止" message "移除 /Applications/Otoha Studio.app 失败，已保留您的个人配置与模型数据。" as warning' 2>/dev/null || true
      exit 1
    fi
  fi
fi

UID_NUM="$(id -u)"
for plist in "$HOME/Library/LaunchAgents/dev.otoha.worker.plist" "$HOME/Library/LaunchAgents/dev.otoha.studio.plist"; do
  if [ -f "$plist" ]; then
    launchctl bootout "gui/$UID_NUM" "$plist" 2>/dev/null || launchctl unload "$plist" 2>/dev/null || true
    rm -f "$plist"
  fi
done
rm -rf "$HOME/Library/Input Methods/Otoha.app"
rm -rf "$HOME/Applications/Otoha Studio.app"
rm -f "$HOME/.local/bin/otoha-runtime"
rm -f "$HOME/Library/Caches/otoha/worker.sock" "/tmp/otoha/worker.sock"

if [ "${OTOHA_PURGE_DATA:-0}" = "1" ]; then
  rm -rf "$HOME/.config/otoha" "$HOME/.local/share/otoha" "$HOME/.cache/otoha" "$HOME/Library/Caches/otoha"
fi
killall TextInputMenuAgent TextInputSwitcher 2>/dev/null || true
osascript -e 'display notification "Otoha 音羽输入法已完成卸载。" with title "Otoha 音羽输入法"' 2>/dev/null || true"#;

        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", cleanup_script])
            .env("OTOHA_PURGE_DATA", purge_flag)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        detach_process_group(&mut cmd);
        cmd.spawn()
            .map_err(|e| anyhow::anyhow!("无法启动 macOS 后台卸载脚本：{e}"))?;
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        bail!("Linux 端请通过系统包管理器（pacman / apt / dnf）卸载 otoha，或运行仓库内 uninstall.sh")
    }
}
