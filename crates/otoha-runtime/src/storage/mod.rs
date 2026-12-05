//! 本地持久化层：提供跨平台配置与数据目录解析、用户私有文件权限与原子写入原语。
//!
//! 许可证：GPL-3.0-or-later

pub mod config;
pub mod learning;
pub mod stats;
pub mod trace;
pub mod user_phrases;

use anyhow::Result;
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

/// 返回默认配置文件路径（Linux: `~/.config/otoha/config.json`，Windows: `%APPDATA%\Otoha\config.json`）。
pub fn default_config_path() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_CONFIG_PATH")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("otoha/config.json");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        PathBuf::from(home).join(".config/otoha/config.json")
    }
    #[cfg(windows)]
    {
        let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
        PathBuf::from(appdata).join("Otoha").join("config.json")
    }
}

/// 返回默认数据目录路径（Linux: `~/.local/share/otoha`，Windows: `%LOCALAPPDATA%\Otoha`）。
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
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("APPDATA").ok().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| ".".into());
        PathBuf::from(local).join("Otoha")
    }
}

/// 返回按优先级排列的只读系统/内置模型目录（自托管安装目录、Windows 安装目录、macOS App Bundle 与 Unix 共享目录）。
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
        #[cfg(target_os = "macos")]
        {
            dirs.push(exe_dir.join("../Resources/models"));
        }
    }
    #[cfg(unix)]
    {
        if let Ok(home_override) = std::env::var("OTOHA_HOME")
            && !home_override.trim().is_empty()
        {
            dirs.push(PathBuf::from(home_override.trim()).join("models"));
        } else if let Ok(home) = std::env::var("HOME")
            && !home.is_empty()
        {
            dirs.push(PathBuf::from(home).join(".otoha/models"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/Library/Application Support/Otoha/models"));
    }
    #[cfg(unix)]
    {
        dirs.push(PathBuf::from("/usr/share/otoha/models"));
        dirs.push(PathBuf::from("/usr/local/share/otoha/models"));
    }
    dirs
}

/// 在 Unix 平台原子更新模型软链；Windows 平台通过配置文件记录当前模型 ID，无需软链。
pub fn update_model_symlink(link: &Path, target: &Path) {
    #[cfg(unix)]
    {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SYM_SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SYM_SEQ.fetch_add(1, Ordering::Relaxed);
        let name = link
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("model");
        let tmp = link.with_file_name(format!(".{name}.new.{}.{seq}", std::process::id()));
        let _ = fs::remove_file(&tmp);
        if std::os::unix::fs::symlink(target, &tmp).is_ok()
            && fs::rename(&tmp, link).is_err()
        {
            let _ = fs::remove_file(&tmp);
        }
    }
    #[cfg(windows)]
    {
        let _ = (link, target);
    }
}

/// 生成跨平台 ONNX Runtime 动态库候选搜索列表。
///
/// 优先级：显式 `ORT_DYLIB_PATH` → 可执行文件同目录 → 系统标准库路径 → 动态链接器默认搜索名。
pub fn ort_dylib_candidates(
    env_override: Option<PathBuf>,
    exe_dir: Option<&Path>,
) -> Vec<PathBuf> {
    if let Some(p) = env_override
        && !p.as_os_str().is_empty()
    {
        return vec![p];
    }
    let mut out = Vec::new();
    if let Some(dir) = exe_dir {
        #[cfg(windows)]
        {
            out.push(dir.join("onnxruntime.dll"));
        }
        #[cfg(target_os = "macos")]
        {
            out.push(dir.join("libonnxruntime.1.24.4.dylib"));
            out.push(dir.join("libonnxruntime.dylib"));
            out.push(dir.join("../Frameworks/libonnxruntime.1.24.4.dylib"));
            out.push(dir.join("../Frameworks/libonnxruntime.dylib"));
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            out.push(dir.join("libonnxruntime.so.1.24.4"));
            out.push(dir.join("libonnxruntime.so.1"));
            out.push(dir.join("libonnxruntime.so"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        out.push(PathBuf::from("/opt/homebrew/lib/libonnxruntime.dylib"));
        out.push(PathBuf::from("/usr/local/lib/libonnxruntime.dylib"));
        out.push(PathBuf::from("libonnxruntime.dylib"));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        out.push(PathBuf::from("/usr/lib/libonnxruntime.so"));
        out.push(PathBuf::from("/usr/lib/libonnxruntime.so.1"));
        out.push(PathBuf::from("/usr/lib64/libonnxruntime.so"));
        out.push(PathBuf::from("/usr/lib64/libonnxruntime.so.1"));
        out.push(PathBuf::from("/usr/lib/x86_64-linux-gnu/libonnxruntime.so"));
        out.push(PathBuf::from("/usr/lib/aarch64-linux-gnu/libonnxruntime.so"));
        out.push(PathBuf::from("/usr/local/lib/libonnxruntime.so"));
        out.push(PathBuf::from("libonnxruntime.so"));
    }
    #[cfg(windows)]
    {
        out.push(PathBuf::from("onnxruntime.dll"));
    }
    out
}

/// 在 Unix 平台将文件权限收紧为 `0600`（仅当前用户可读写）；非 Unix 平台安全忽略。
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

/// 原子写入私有 JSON 文件：使用唯一临时文件 + `sync_all` 刷盘后原子替换目标路径。
pub fn write_atomic_json_private<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    use std::{
        io::Write,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("data.json");
    let tmp = path.with_file_name(format!(
        ".{file_name}.tmp.{}.{nanos}.{seq}",
        std::process::id()
    ));
    let mut data = serde_json::to_vec_pretty(value)?;
    data.push(b'\n');
    // 在 Unix 上创建文件时直接指定 0600，避免默认 umask 下出现短暂的可读权限窗口。
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_res = (|| -> Result<()> {
        let mut file = opts.open(&tmp)?;
        file.write_all(&data)?;
        file.sync_all()?;
        drop(file);
        set_private_file_permissions(&tmp)?;
        for attempt in 0..5 {
            match fs::rename(&tmp, path) {
                Ok(()) => return Ok(()),
                Err(e)
                    if cfg!(windows)
                        && (e.kind() == std::io::ErrorKind::PermissionDenied
                            || matches!(e.raw_os_error(), Some(5) | Some(32)))
                        && attempt < 4 =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res
}
