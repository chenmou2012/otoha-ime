//! `otohactl` 跨进程文件锁辅助封装（复用 `otoha-protocol::lock`）。
//!
//! 锁分工：
//! - `config.lock`：离线修改 `config.json` 时与 `otoha-runtime` 互斥；
//! - `updater-state.lock`：读写 `updater_state.json` 的短排他锁；
//! - `update-task.lock`：更新目录拉取、模型下载热切换与安装包下载的非阻塞长锁；
//! - `runtime-ensure.lock`：串行化前端与 Studio 并发发起的 `otohactl service ensure`。
//!
//! 许可证：GPL-3.0-or-later

use crate::paths::locks_dir_for;
use anyhow::Result;
use otoha_protocol::lock::{FileLockGuard, config_lock_path_for, lock_exclusive, try_lock_exclusive};
use std::path::Path;

pub fn lock_config(config_path: &Path) -> Result<FileLockGuard> {
    lock_exclusive(&config_lock_path_for(config_path))
}

pub fn lock_updater_state(state_path: &Path) -> Result<FileLockGuard> {
    lock_exclusive(&locks_dir_for(state_path).join("updater-state.lock"))
}

pub fn try_lock_update_task(state_path: &Path) -> Result<Option<FileLockGuard>> {
    try_lock_exclusive(&locks_dir_for(state_path).join("update-task.lock"))
}

pub fn lock_runtime_ensure(state_path: &Path) -> Result<FileLockGuard> {
    lock_exclusive(&locks_dir_for(state_path).join("runtime-ensure.lock"))
}
