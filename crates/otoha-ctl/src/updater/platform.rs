//! 平台适配层：Windows（UAC 安装器）、Linux（`~/.otoha` 原子切换）与 macOS（`Otoha.app` 原子替换）程序更新与卸载桥接。
//!
//! 许可证：GPL-3.0-or-later

#[cfg(not(windows))]
use crate::error::CtlError;
use anyhow::Result;
#[cfg(windows)]
use anyhow::bail;
use std::path::{Path, PathBuf};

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

/// 当前平台是否允许自动下载并执行程序本体更新：
/// - Windows：始终支持（经 UAC 拉起已验签安装程序）；
/// - Linux：当通过 `install.sh` 安装到 `~/.otoha/`（存在 `install-manifest.json`）时支持原子升级；
/// - macOS：当 `~/Library/Input Methods/Otoha.app` 存在时支持原子替换升级。
pub fn can_auto_update_app() -> bool {
    #[cfg(windows)]
    {
        true
    }
    #[cfg(target_os = "linux")]
    {
        super::portable::is_self_managed_linux_install()
    }
    #[cfg(target_os = "macos")]
    {
        super::portable::is_self_managed_macos_install()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

/// 当前平台是否允许在 Otoha Studio 控制面板内直接拉起卸载程序。
pub fn can_uninstall_from_studio() -> bool {
    cfg!(windows)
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

/// 拉起已通过 SHA-256 核验的 Windows Inno Setup 安装包（UAC 提权，并按需拉回 Studio）。
pub fn launch_windows_installer(installer_path: &Path, relaunch_studio: bool) -> Result<()> {
    #[cfg(windows)]
    {
        if !installer_path.is_file() {
            bail!("待执行安装包不存在：{}", installer_path.display());
        }
        let path_str = strip_windows_verbatim_prefix(&installer_path.to_string_lossy());
        let params = if relaunch_studio {
            "/SILENT /SP- /SUPPRESSMSGBOXES /NORESTART /RELAUNCHSTUDIO=1"
        } else {
            "/SILENT /SP- /SUPPRESSMSGBOXES /NORESTART"
        };
        shell_execute("runas", &path_str, Some(params))
    }
    #[cfg(not(windows))]
    {
        let _ = (installer_path, relaunch_studio);
        Err(anyhow::Error::new(CtlError::unsupported(
            "当前平台不是 Windows，无法调用 Inno Setup 安装程序",
        )))
    }
}

/// 按当前平台应用已通过二次 SHA-256 核验的暂存程序包（Windows / Linux / macOS）。
pub fn apply_platform_app_update(
    staged_path: &Path,
    version: &str,
    endpoint: &str,
    relaunch_studio: bool,
) -> Result<String> {
    #[cfg(windows)]
    {
        let _ = endpoint;
        launch_windows_installer(staged_path, relaunch_studio)?;
        Ok(format!("已启动 Windows v{version} 安装升级程序"))
    }
    #[cfg(target_os = "linux")]
    {
        super::portable::apply_linux_portable_update(staged_path, version, endpoint, relaunch_studio)
    }
    #[cfg(target_os = "macos")]
    {
        super::portable::apply_macos_portable_update(staged_path, version, endpoint, relaunch_studio)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = (staged_path, version, endpoint, relaunch_studio);
        Err(anyhow::Error::new(CtlError::unsupported(
            "当前操作系统暂不支持自动应用程序更新",
        )))
    }
}

/// 返回 Linux / macOS 通用安装脚本升级提示命令。
pub fn linux_upgrade_command_hint() -> &'static str {
    "curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh"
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

/// 从 Otoha Studio 控制面板直接拉起 Windows 官方卸载向导（UAC 提权）。
pub fn launch_windows_uninstaller() -> Result<()> {
    #[cfg(windows)]
    {
        let unins = find_windows_uninstaller().ok_or_else(|| {
            anyhow::anyhow!(
                "未检测到安装版卸载程序（unins000.exe）。若您使用便携版或开发构建，请运行 packaging\\windows\\uninstall.ps1 或直接删除解压目录"
            )
        })?;
        let raw_path = unins.to_string_lossy();
        let path_str = strip_windows_verbatim_prefix(&raw_path);
        shell_execute("runas", &path_str, None)
    }
    #[cfg(target_os = "macos")]
    {
        Err(anyhow::Error::new(CtlError::unsupported(
            "macOS 端请运行 curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh -s -- --uninstall 卸载",
        )))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err(anyhow::Error::new(CtlError::unsupported(
            "Linux 端请运行 curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh -s -- --uninstall 卸载",
        )))
    }
}
