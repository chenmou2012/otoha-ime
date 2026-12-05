//! `otoha-ctl` 控制面核心库入口。
//!
//! 统一承载本地管理 IPC、跨进程文件锁、主配置 `config.json` 桥接、跨平台服务与定时器托管、
//! 签名更新目录验签与模型热更新编排、以及 Windows 小狼毫样式同步。
//!
//! 许可证：GPL-3.0-or-later

pub mod cli;
pub mod config_bridge;
pub mod error;
pub mod ipc;
pub mod learning_bridge;
pub mod lock;
pub mod notify;
pub mod paths;
pub mod service;
pub mod trace_bridge;
pub mod updater;
pub mod weasel;
pub mod workflow;
