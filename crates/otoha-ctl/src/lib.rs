//! `otoha-ctl` 薄型 CLI 控制面库（零网络依赖，直连 `otoha-runtime` 本地 Unix Socket + Linux `systemd --user` 托管）。
//!
//! 许可证：GPL-3.0-or-later

pub mod cli;
pub mod error;
pub mod ipc;
pub mod notify;
pub mod service;
