//! OtohaRuntime 统一守护进程核心库入口（组装 `otoha-rt` + `otoha-storage` + `otoha-updater`）。
//!
//! 许可证：GPL-3.0-or-later

pub mod cli;
pub mod daemon;
pub mod ipc;

// 统一导出拆分后的领域 crate，保持对外模块路径稳定
pub use otoha_protocol::{client as transport, messages as protocol};
pub use otoha_rt::{
    composer, engine, inference, lexicon, model_spec, omp_archive, package, pinyin, rules, tools,
};
pub use otoha_storage::{
    config, learning, paths, sae_patches, stats, trace, user_phrases as user_dict,
};
pub use otoha_updater as updater;
