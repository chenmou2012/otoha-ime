//! Linux 平台更新能力探测与程序升级派发（仅支持官方维护的 Linux 平台）。
//!
//! 许可证：GPL-3.0-or-later

#[cfg(not(target_os = "linux"))]
use crate::error::UpdaterError;
use anyhow::Result;
use std::path::Path;

/// 返回当前协议约定操作系统标识（Linux 官方维护版返回 `"linux"`）。
pub fn current_os() -> &'static str {
    #[cfg(target_os = "linux")]
    {
        "linux"
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::env::consts::OS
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
/// 仅当 Linux 环境通过 `install.sh` 安装到 `~/.otoha/`（存在 `install-manifest.json`）时支持原子槽位升级。
pub fn can_auto_update_app() -> bool {
    #[cfg(target_os = "linux")]
    {
        super::portable::is_self_managed_linux_install()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// 应用已通过二次 SHA-256 核验的 Linux 便携升级压缩包（原子切换 `~/.otoha/current` + 5s 健康检查回滚）。
pub fn apply_platform_app_update(
    staged_path: &Path,
    version: &str,
    endpoint: &str,
    relaunch_studio: bool,
) -> Result<String> {
    #[cfg(target_os = "linux")]
    {
        super::portable::apply_linux_portable_update(staged_path, version, endpoint, relaunch_studio)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (staged_path, version, endpoint, relaunch_studio);
        Err(anyhow::Error::new(UpdaterError::unsupported(
            "当前操作系统暂不支持内建自动程序更新（仅官方维护的 Linux 平台支持）",
        )))
    }
}

/// 返回 Linux 通用安装脚本升级提示命令。
pub fn linux_upgrade_command_hint() -> &'static str {
    "curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh"
}
