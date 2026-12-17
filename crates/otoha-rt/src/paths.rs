//! 纯本地目录路径与私有原子写盘辅助（零网络、零 SQLite）。
//!
//! 许可证：GPL-3.0-or-later

use anyhow::Result;
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

/// 返回默认配置文件路径（`~/.config/otoha/config.json`，支持 `OTOHA_CONFIG_PATH`）。
pub fn default_config_path() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_CONFIG_PATH")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("otoha/config.json");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config/otoha/config.json")
}

/// 返回默认数据目录路径（`~/.local/share/otoha`）。
pub fn default_data_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("otoha");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".local/share/otoha")
}

/// 返回按优先级排列的只读系统/内置模型目录。
pub fn system_models_dirs() -> Vec<PathBuf> {
    if std::env::var("OTOHA_NO_SYSTEM_MODELS").as_deref() == Ok("1") {
        return Vec::new();
    }
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        dirs.push(exe_dir.join("../models"));
        dirs.push(exe_dir.join("../../../models"));
        dirs.push(exe_dir.join("../share/otoha/models"));
    }
    if let Ok(home_override) = std::env::var("OTOHA_HOME")
        && !home_override.trim().is_empty()
    {
        dirs.push(PathBuf::from(home_override.trim()).join("models"));
    } else if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        dirs.push(PathBuf::from(home).join(".otoha/models"));
    }
    dirs.push(PathBuf::from("/usr/share/otoha/models"));
    dirs.push(PathBuf::from("/usr/local/share/otoha/models"));
    dirs
}

/// 创建用户私有目录（Unix `0700`）。
pub fn ensure_private_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// 以原子临时文件替换方式写入 JSON 并限制为仅当前用户可读写（Unix `0600`）。
pub fn write_atomic_json_private<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        ensure_private_dir(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(value)?;
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    #[cfg(unix)]
    {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        fs::write(&tmp, &bytes)?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// 原子更新历史 `~/.local/share/otoha/model` 软链指向目标模型目录。
pub fn update_model_symlink(link: &Path, target: &Path) {
    #[cfg(unix)]
    {
        let tmp = link.with_extension(format!("tmp.{}", std::process::id()));
        let _ = fs::remove_file(&tmp);
        if std::os::unix::fs::symlink(target, &tmp).is_ok() {
            let _ = fs::rename(&tmp, link);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (link, target);
    }
}
