//! OtohaRuntime 核心库入口。
//!
//! 许可证：GPL-3.0-or-later

pub mod cli;
pub mod daemon;
pub mod engine;
pub mod ipc;
pub mod package;
pub mod storage;

// 统一复用共享协议 crate，同时保留对外兼容模块路径
pub use engine::{compose as composer, lexicon, neural as inference, pinyin, tools};
pub use otoha_protocol::{client as transport, messages as protocol};
pub use package::{archive as omp_archive, manifest as model_spec};
pub use storage::{config, learning, stats, trace, user_phrases as user_dict};
