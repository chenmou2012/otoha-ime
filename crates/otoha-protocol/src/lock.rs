//! 基于操作系统文件锁的跨进程互斥原语（零外部依赖，进程异常退出由内核自动释放）。
//!
//! 许可证：GPL-3.0-or-later

use anyhow::{Context, Result};
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    path::{Path, PathBuf},
};

/// 跨进程排他文件锁守卫：离开作用域时自动释放文件锁并关闭句柄。
#[derive(Debug)]
pub struct FileLockGuard {
    file: File,
}

impl Drop for FileLockGuard {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

fn open_lock_file(path: &Path) -> Result<File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("创建锁目录失败：{}", parent.display()))?;
    }
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
        .with_context(|| format!("打开跨进程锁文件失败：{}", path.display()))
}

/// 阻塞获取排他文件锁（适用于短临界区，例如 `config.json` 与 `updater_state.json` 原子读写）。
pub fn lock_exclusive(path: &Path) -> Result<FileLockGuard> {
    let file = open_lock_file(path)?;
    file.lock()
        .with_context(|| format!("获取排他文件锁失败：{}", path.display()))?;
    Ok(FileLockGuard { file })
}

/// 非阻塞尝试获取排他文件锁；若锁已被其他进程或句柄持有则返回 `Ok(None)`。
pub fn try_lock_exclusive(path: &Path) -> Result<Option<FileLockGuard>> {
    let file = open_lock_file(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(FileLockGuard { file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => {
            Err(e).with_context(|| format!("尝试获取排他文件锁失败：{}", path.display()))
        }
    }
}

/// 返回指定 `config.json` 对应的跨进程锁文件路径（同目录 `config.lock`）。
pub fn config_lock_path_for(config_path: &Path) -> PathBuf {
    match config_path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join("config.lock"),
        _ => PathBuf::from("config.lock"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_tmp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("otoha-lock-{tag}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn try_lock_blocks_concurrent_holder_and_releases_on_drop() {
        let dir = unique_tmp_dir("try");
        let lock_path = dir.join("test.lock");

        let guard = try_lock_exclusive(&lock_path)
            .expect("首次获取锁应成功")
            .expect("锁不应被占用");
        assert!(
            try_lock_exclusive(&lock_path)
                .expect("并发探测不应报错")
                .is_none(),
            "持锁期间重复 try_lock 应返回 None"
        );
        drop(guard);

        let guard2 = try_lock_exclusive(&lock_path)
            .expect("释放后重新获取应成功")
            .expect("释放后应可重新持锁");
        drop(guard2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_lock_path_sits_next_to_config_file() {
        let p = Path::new("/tmp/otoha-demo/config.json");
        assert_eq!(config_lock_path_for(p), PathBuf::from("/tmp/otoha-demo/config.lock"));
    }
}
