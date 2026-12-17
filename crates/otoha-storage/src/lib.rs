//! Otoha 零网络本地持久化层（`otoha-storage`）。
//!
//! 统一承载配置仓库、SQLite 习惯学习与零明文统计、用户短语、OpenPGP 加密诊断语料采集、
//! 每 OMP 绑定的稀疏 JumpReLU SAE 特征补丁仓库以及跨模块 XDG 路径解析。
//!
//! 许可证：GPL-3.0-or-later

pub mod config;
pub mod learning;
pub mod paths;
pub mod sae_patches;
pub mod stats;
pub mod trace;
pub mod user_phrases;

pub use paths::{
    default_config_dir, default_config_path, default_data_dir, default_learning_db_path,
    default_sae_patches_dir, default_state_dir, default_stats_db_path, default_trace_dir,
    default_updater_state_path, default_updates_cache_dir, ensure_private_dir,
    legacy_studio_updater_path_for, set_private_file_permissions, system_models_dirs,
    update_model_symlink, write_atomic_json_private,
};
