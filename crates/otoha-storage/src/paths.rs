//! 统一 XDG 配置、数据、运行态、下载缓存、SAE 补丁路径解析与私有原子落盘原语。
//!
//! 许可证：GPL-3.0-or-later

use anyhow::Result;
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

/// 返回配置目录（`$XDG_CONFIG_HOME/otoha` 或 `~/.config/otoha`）。
pub fn default_config_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("otoha");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config/otoha")
}

/// 返回默认主配置文件 `config.json` 路径（支持 `OTOHA_CONFIG_PATH`）。
pub fn default_config_path() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_CONFIG_PATH")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    default_config_dir().join("config.json")
}

/// 返回旧版 `studio_updater.json` 路径（与主配置同目录，仅用于首次升级迁移）。
pub fn legacy_studio_updater_path_for(config_path: &Path) -> PathBuf {
    match config_path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join("studio_updater.json"),
        _ => default_config_dir().join("studio_updater.json"),
    }
}

/// 返回用户私有数据目录（`$XDG_DATA_HOME/otoha` 或 `~/.local/share/otoha`）。
pub fn default_data_dir() -> PathBuf {
    otoha_rt::paths::default_data_dir()
}

/// 返回本机运行态目录（`$XDG_STATE_HOME/otoha` 或 `~/.local/state/otoha`，支持 `OTOHA_STATE_DIR`）。
pub fn default_state_dir() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_STATE_DIR")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    if let Ok(xdg) = std::env::var("XDG_STATE_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("otoha");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".local/state/otoha")
}

/// 返回更新控制面持久化运行态文件 `updater_state.json` 路径。
pub fn default_updater_state_path() -> PathBuf {
    default_state_dir().join("updater_state.json")
}

/// 返回下载暂存目录（`$XDG_CACHE_HOME/otoha/updates` 或 `~/.cache/otoha/updates`，支持 `OTOHA_CACHE_DIR`）。
pub fn default_updates_cache_dir() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_CACHE_DIR")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    if let Ok(xdg) = std::env::var("XDG_CACHE_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("otoha/updates");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".cache/otoha/updates")
}

/// 返回每 OMP 绑定的外部 SAE 特征补丁受管根目录（支持 `OTOHA_SAE_PATCHES_DIR`）。
pub fn default_sae_patches_dir() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_SAE_PATCHES_DIR")
        && !p.trim().is_empty()
    {
        return PathBuf::from(p.trim());
    }
    default_data_dir().join("sae_patches")
}

/// 返回加密输入诊断语料密文根目录。
pub fn default_trace_dir() -> PathBuf {
    default_data_dir().join("traces")
}

/// 返回默认 `user_learning.db` 路径（支持 `OTOHA_LEARNING_DB_PATH`）。
pub fn default_learning_db_path() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_LEARNING_DB_PATH")
        && !p.trim().is_empty()
    {
        return PathBuf::from(p.trim());
    }
    default_data_dir().join("user_learning.db")
}

/// 返回默认 `stats.sqlite3` 路径（支持 `OTOHA_STATS_PATH`）。
pub fn default_stats_db_path() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_STATS_PATH")
        && !p.trim().is_empty()
    {
        return PathBuf::from(p.trim());
    }
    default_data_dir().join("stats.sqlite3")
}

/// 返回按优先级排列的只读系统/内置模型目录。
pub fn system_models_dirs() -> Vec<PathBuf> {
    otoha_rt::paths::system_models_dirs()
}

/// 创建用户私有目录（Unix `0700`）。
pub fn ensure_private_dir(dir: &Path) -> Result<()> {
    otoha_rt::paths::ensure_private_dir(dir)
}

/// 将指定文件权限收紧为仅当前用户可读写（Unix `0600`）。
pub fn set_private_file_permissions(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

/// 以原子临时文件替换方式写入 JSON 并限制为仅当前用户可读写（Unix `0600`）。
pub fn write_atomic_json_private<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    otoha_rt::paths::write_atomic_json_private(path, value)
}

/// 原子更新历史 `~/.local/share/otoha/model` 软链指向目标模型目录。
pub fn update_model_symlink(link: &Path, target: &Path) {
    otoha_rt::paths::update_model_symlink(link, target);
}
