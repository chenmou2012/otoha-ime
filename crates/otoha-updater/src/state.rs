//! 更新器独占运行态与验签目录缓存（`updater_state.json`）及旧版 `studio_updater.json` 自动拆分迁移。
//!
//! 职责边界：
//! - 用户可编辑的更新偏好持久化在主配置 `config.json::updater`（直接通过共享 `ConfigStore` 访问）；
//! - 本文件仅持久化与单台设备绑定或周期性变动的运行态（签名目录缓存、防回放序号、本机匿名 UUID、回滚记录、失败退避、待装包信息）；
//! - 因 `otoha-updater` 常驻于单一 `otoha-runtime` 守护进程内部，进程内互斥即可保证并发安全，不再依赖跨进程文件锁。
//!
//! 许可证：GPL-3.0-or-later

use crate::types::{SignedCatalogEnvelope, StagedAppUpdate, UpdaterSettingsView};
use anyhow::Result;
use otoha_protocol::types::{UpdaterConfig, UpdaterConfigPatch};
use otoha_storage::{
    config::ConfigStore,
    paths::{legacy_studio_updater_path_for, write_atomic_json_private},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path, sync::Mutex};

/// 持久化到 `updater_state.json` 的易变运行态与验签缓存。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdaterPersistedState {
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub last_telemetry_utc_day: Option<String>,
    #[serde(default)]
    pub previous_model_id: Option<String>,
    #[serde(default)]
    pub last_auto_updated_model_id: Option<String>,
    #[serde(default)]
    pub last_verified_seq: u64,
    #[serde(default)]
    pub last_verified_published_at: Option<String>,
    #[serde(default)]
    pub last_checked_at: Option<String>,
    #[serde(default)]
    pub last_etag: Option<String>,
    #[serde(default)]
    pub dismissed_announcement_ids: Vec<String>,
    #[serde(default)]
    pub failed_model_attempts: BTreeMap<String, u32>,
    #[serde(default)]
    pub cached_envelope: Option<SignedCatalogEnvelope>,
    #[serde(default)]
    pub staged_app_update: Option<StagedAppUpdate>,
    #[serde(default)]
    pub last_error: Option<String>,
}

impl UpdaterPersistedState {
    /// 归一化运行态字段并强制执行平台安全约束。
    pub fn sanitize(&mut self, telemetry_enabled: bool) {
        if !crate::platform::can_auto_update_app() {
            self.staged_app_update = None;
        }
        if telemetry_enabled && self.client_id.is_none() {
            self.client_id = Some(uuid::Uuid::new_v4().to_string());
        }
        if !telemetry_enabled {
            self.client_id = None;
            self.last_telemetry_utc_day = None;
        }
        if self.dismissed_announcement_ids.len() > 256 {
            let keep_from = self.dismissed_announcement_ids.len() - 256;
            self.dismissed_announcement_ids.drain(0..keep_from);
        }
    }

    /// 结合主配置 `UpdaterConfig` 生成面向 UI 与 CLI 的完整视图。
    pub fn to_settings_view(&self, cfg: &UpdaterConfig) -> UpdaterSettingsView {
        UpdaterSettingsView {
            consent_decided: cfg.consent_decided,
            update_check_enabled: cfg.update_check_enabled,
            telemetry_enabled: cfg.telemetry_enabled,
            client_id: self.client_id.clone(),
            last_telemetry_utc_day: self.last_telemetry_utc_day.clone(),
            auto_update_model: cfg.auto_update_model,
            auto_update_packs: cfg.auto_update_packs,
            model_update_scope: cfg.model_update_scope.clone(),
            auto_download_app_update: cfg.auto_download_app_update,
            channel: cfg.channel.clone(),
            pinned_model_id: cfg.pinned_model_id.clone(),
            previous_model_id: self.previous_model_id.clone(),
            last_auto_updated_model_id: self.last_auto_updated_model_id.clone(),
            custom_endpoint: cfg.custom_endpoint.clone(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct LegacyStudioUpdaterFile {
    #[serde(default)]
    consent_decided: bool,
    #[serde(default)]
    update_check_enabled: bool,
    #[serde(default)]
    telemetry_enabled: bool,
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    last_telemetry_utc_day: Option<String>,
    #[serde(default = "default_true")]
    auto_update_model: bool,
    #[serde(default = "default_scope")]
    model_update_scope: String,
    #[serde(default)]
    auto_download_app_update: bool,
    #[serde(default = "default_channel")]
    channel: String,
    #[serde(default)]
    pinned_model_id: Option<String>,
    #[serde(default)]
    previous_model_id: Option<String>,
    #[serde(default)]
    last_auto_updated_model_id: Option<String>,
    #[serde(default)]
    last_verified_seq: u64,
    #[serde(default)]
    last_verified_published_at: Option<String>,
    #[serde(default)]
    last_checked_at: Option<String>,
    #[serde(default)]
    last_etag: Option<String>,
    #[serde(default)]
    dismissed_announcement_ids: Vec<String>,
    #[serde(default)]
    failed_model_attempts: BTreeMap<String, u32>,
    #[serde(default)]
    custom_endpoint: Option<String>,
    #[serde(default)]
    cached_envelope: Option<SignedCatalogEnvelope>,
    #[serde(default)]
    staged_app_update: Option<StagedAppUpdate>,
}

fn default_true() -> bool {
    true
}
fn default_scope() -> String {
    "preferred".to_owned()
}
fn default_channel() -> String {
    "stable".to_owned()
}

/// 仅从磁盘加载 `updater_state.json`（不修改文件）。
pub fn load_state_from_disk(state_path: &Path, telemetry_enabled: bool) -> UpdaterPersistedState {
    let mut st = fs::read(state_path)
        .ok()
        .and_then(|b| serde_json::from_slice::<UpdaterPersistedState>(&b).ok())
        .unwrap_or_default();
    st.sanitize(telemetry_enabled);
    st
}

/// 若检测到旧版 `studio_updater.json` 且尚未生成 `updater_state.json`，自动执行一次性拆分迁移。
pub fn migrate_legacy_studio_updater_if_needed(
    config_store: &ConfigStore,
    state_path: &Path,
) -> Result<(UpdaterConfig, UpdaterPersistedState)> {
    let mut cfg = config_store.snapshot().1.updater;
    if state_path.is_file() {
        let st = load_state_from_disk(state_path, cfg.telemetry_enabled);
        return Ok((cfg, st));
    }

    let legacy_path = legacy_studio_updater_path_for(config_store.path());
    if !legacy_path.is_file() {
        let st = load_state_from_disk(state_path, cfg.telemetry_enabled);
        return Ok((cfg, st));
    }

    let Ok(raw) = fs::read(&legacy_path) else {
        let st = load_state_from_disk(state_path, cfg.telemetry_enabled);
        return Ok((cfg, st));
    };
    let Ok(legacy) = serde_json::from_slice::<LegacyStudioUpdaterFile>(&raw) else {
        let st = load_state_from_disk(state_path, cfg.telemetry_enabled);
        return Ok((cfg, st));
    };

    if !cfg.consent_decided {
        let sanitized_endpoint = legacy.custom_endpoint.and_then(|ep| {
            let trimmed = ep.trim().trim_end_matches('/').to_owned();
            if trimmed.starts_with("https://") {
                Some(trimmed)
            } else {
                None
            }
        });
        let patch = UpdaterConfigPatch {
            consent_decided: Some(legacy.consent_decided),
            update_check_enabled: Some(legacy.update_check_enabled),
            telemetry_enabled: Some(legacy.telemetry_enabled),
            auto_update_model: Some(legacy.auto_update_model),
            auto_update_packs: None,
            model_update_scope: Some(legacy.model_update_scope),
            auto_download_app_update: Some(legacy.auto_download_app_update),
            channel: Some(legacy.channel),
            pinned_model_id: Some(legacy.pinned_model_id),
            custom_endpoint: Some(sanitized_endpoint),
        };
        cfg = config_store.apply_updater_patch(patch)?;
    }

    let mut state = UpdaterPersistedState {
        client_id: legacy.client_id,
        last_telemetry_utc_day: legacy.last_telemetry_utc_day,
        previous_model_id: legacy.previous_model_id,
        last_auto_updated_model_id: legacy.last_auto_updated_model_id,
        last_verified_seq: legacy.last_verified_seq,
        last_verified_published_at: legacy.last_verified_published_at,
        last_checked_at: legacy.last_checked_at,
        last_etag: legacy.last_etag,
        dismissed_announcement_ids: legacy.dismissed_announcement_ids,
        failed_model_attempts: legacy.failed_model_attempts,
        cached_envelope: legacy.cached_envelope,
        staged_app_update: legacy.staged_app_update,
        last_error: None,
    };
    state.sanitize(cfg.telemetry_enabled);
    write_atomic_json_private(state_path, &state)?;
    Ok((cfg, state))
}

/// 进程内序列化持久化 `updater_state.json`。
pub fn mutate_persisted_state<F>(
    state_io_lock: &Mutex<()>,
    state_path: &Path,
    telemetry_enabled: bool,
    f: F,
) -> Result<UpdaterPersistedState>
where
    F: FnOnce(&mut UpdaterPersistedState),
{
    let _guard = state_io_lock.lock().unwrap();
    let mut state = load_state_from_disk(state_path, telemetry_enabled);
    f(&mut state);
    state.sanitize(telemetry_enabled);
    write_atomic_json_private(state_path, &state)?;
    Ok(state)
}
