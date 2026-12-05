//! 跨平台配置、运行态、缓存与锁文件路径解析。
//!
//! 路径约定：
//! - 主配置：`~/.config/otoha/config.json`（`%APPDATA%\Otoha\config.json`），支持 `OTOHA_CONFIG_PATH`
//! - 运行态：`~/.local/state/otoha/updater_state.json`（`%LOCALAPPDATA%\Otoha\updater_state.json`），支持 `OTOHA_STATE_DIR`
//! - 下载缓存：`~/.cache/otoha/updates`（`%LOCALAPPDATA%\Otoha\updates`），支持 `OTOHA_CACHE_DIR`
//! - 旧版兼容配置：`~/.config/otoha/studio_updater.json`（仅用于首次自动迁移）
//!
//! 许可证：GPL-3.0-or-later

use std::path::PathBuf;

/// 返回默认主配置文件 `config.json` 路径（与 `otoha-runtime` 完全一致）。
pub fn default_config_path() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_CONFIG_PATH")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    default_config_dir().join("config.json")
}

/// 返回加密输入诊断语料密文根目录（与 `otoha-runtime` 保持一致）。
pub fn default_trace_dir() -> PathBuf {
    default_data_dir().join("traces")
}

/// 返回配置目录（Linux / macOS `$XDG_CONFIG_HOME/otoha`，Windows `%APPDATA%\Otoha`）。
pub fn default_config_dir() -> PathBuf {
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("otoha");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        PathBuf::from(home).join(".config/otoha")
    }
    #[cfg(windows)]
    {
        let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
        PathBuf::from(appdata).join("Otoha")
    }
}

/// 返回旧版 `studio_updater.json` 路径（与主配置同目录，仅用于升级迁移读取）。
pub fn legacy_studio_updater_path_for(config_path: &std::path::Path) -> PathBuf {
    match config_path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join("studio_updater.json"),
        _ => default_config_dir().join("studio_updater.json"),
    }
}

/// 返回本机运行态目录（Linux / macOS `$XDG_STATE_HOME/otoha`，Windows `%LOCALAPPDATA%\Otoha`）。
pub fn default_state_dir() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_STATE_DIR")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_STATE_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("otoha");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        PathBuf::from(home).join(".local/state/otoha")
    }
    #[cfg(windows)]
    {
        let local = std::env::var("LOCALAPPDATA")
            .or_else(|_| std::env::var("APPDATA"))
            .unwrap_or_else(|_| ".".into());
        PathBuf::from(local).join("Otoha")
    }
}

/// 返回 `otohactl` 独占运行态文件 `updater_state.json` 路径。
pub fn default_updater_state_path() -> PathBuf {
    default_state_dir().join("updater_state.json")
}

/// 返回下载暂存目录（存放待验签 `.omp` 与 Windows 待安装程序）。
pub fn default_updates_cache_dir() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_CACHE_DIR")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_CACHE_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("otoha/updates");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        PathBuf::from(home).join(".cache/otoha/updates")
    }
    #[cfg(windows)]
    {
        let local = std::env::var("LOCALAPPDATA")
            .or_else(|_| std::env::var("APPDATA"))
            .unwrap_or_else(|_| ".".into());
        PathBuf::from(local).join("Otoha").join("updates")
    }
}

/// 返回给定状态目录对应的跨进程锁目录。
pub fn locks_dir_for(state_path: &std::path::Path) -> PathBuf {
    match state_path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join("locks"),
        _ => default_state_dir().join("locks"),
    }
}

/// 返回用户私有数据目录（Linux / macOS `$XDG_DATA_HOME/otoha`，Windows `%LOCALAPPDATA%\Otoha`）。
pub fn default_data_dir() -> PathBuf {
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("otoha");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        PathBuf::from(home).join(".local/share/otoha")
    }
    #[cfg(windows)]
    {
        let local = std::env::var("LOCALAPPDATA")
            .or_else(|_| std::env::var("APPDATA"))
            .unwrap_or_else(|_| ".".into());
        PathBuf::from(local).join("Otoha")
    }
}

/// 返回默认 `user_learning.db` 路径（与 `otoha-runtime` 保持一致）。
pub fn default_learning_db_path() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_LEARNING_DB_PATH")
        && !p.trim().is_empty()
    {
        return PathBuf::from(p.trim());
    }
    default_data_dir().join("user_learning.db")
}

/// 返回默认 `stats.sqlite3` 路径（与 `otoha-runtime` 保持一致）。
pub fn default_stats_db_path() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_STATS_PATH")
        && !p.trim().is_empty()
    {
        return PathBuf::from(p.trim());
    }
    default_data_dir().join("stats.sqlite3")
}
