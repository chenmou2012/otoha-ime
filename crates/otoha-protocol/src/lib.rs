//! Otoha 音羽输入法共享 IPC 协议、配置/方案数据结构、跨进程锁与跨平台客户端库。
//!
//! 许可证：GPL-3.0-or-later
//! 作为 `otoha-runtime` 与 `otoha-ctl` 的单一协议事实来源，避免多端重复维护结构体与传输实现。

pub mod client;
pub mod lock;
pub mod messages;
pub mod types;

pub use client::{client_roundtrip, client_roundtrip_stream, default_endpoint};
pub use messages::*;
pub use types::*;
