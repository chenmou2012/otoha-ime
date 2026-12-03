//! `otohactl` 独占运行态与验签目录缓存（`updater_state.json`）及旧版 `studio_updater.json` 自动拆分迁移。
//!
//! 职责边界：
//! - 用户可编辑的 9 项更新偏好持久化在主配置 `config.json` 的 `updater` 节（经 `config_bridge` 访问）；
//! - 本文件仅持久化与单台设备绑定或周期性变动的运行态（签名目录缓存、防回放序号、本机匿名 UUID、回滚记录、失败退避、待装包信息）。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    config_bridge::{load_updater_config, patch_updater_config, write_atomic_json_private},
    lock,
    paths::legacy_studio_updater_path_for,
    updater::types::{SignedCatalogEnvelope, StagedAppUpdate, UpdaterSettingsView},
};
use anyhow::Result;
use otoha_protocol::{UpdaterConfig, UpdaterConfigPatch};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
};

/// 持久化到 `updater_state.json` 的易变运行态与验签缓存（由 `otohactl` 独占读写）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdaterPersistedState {
    /// 本地随机 UUIDv4（仅开启遥测时懒生成，不随配置文件跨机同步）。
    #[serde(default)]
    pub client_id: Option<String>,
    /// 最近一次成功发送遥测心跳的 UTC 日期（YYYY-MM-DD），确保同日不重复上报。
    #[serde(default)]
    pub last_telemetry_utc_day: Option<String>,
    /// 最近一次自动模型热更新前的活跃模型 ID，用于回滚。
    #[serde(default)]
    pub previous_model_id: Option<String>,
    /// 最近一次自动热切换到的目标模型 ID（供界面展示回滚提示条）。
    #[serde(default)]
    pub last_auto_updated_model_id: Option<String>,
    /// 防回放降级：已通过数字签名校验的最大目录序号。
    #[serde(default)]
    pub last_verified_seq: u64,
    #[serde(default)]
    pub last_verified_published_at: Option<String>,
    #[serde(default)]
    pub last_checked_at: Option<String>,
    #[serde(default)]
    pub last_etag: Option<String>,
    /// 用户主动关闭不再弹出的公告 ID 列表。
    #[serde(default)]
    pub dismissed_announcement_ids: Vec<String>,
    /// 同模型自动更新连续失败次数，满 3 次自动退避避免后台重复刷流量。
    #[serde(default)]
    pub failed_model_attempts: BTreeMap<String, u32>,
    /// 最近一次通过验签的目录信封缓存，离线时仍可查看目录与公告。
    #[serde(default)]
    pub cached_envelope: Option<SignedCatalogEnvelope>,
    /// Windows 已下载并校验完成的安装包信息。
    #[serde(default)]
    pub staged_app_update: Option<StagedAppUpdate>,
    /// 最近一次已同步到 `otoha-runtime` 的远程短词直出开关状态。
    #[serde(default)]
    pub last_synced_short_lexicon_enabled: Option<bool>,
    /// 最近一次已同步到 `otoha-runtime` 的远程短词直出默认字数上限。
    #[serde(default)]
    pub last_synced_short_lexicon_max_chars: Option<u8>,
    /// 最近一次更新检测或下载失败的错误摘要（供短生命周期 `otohactl` 跨进程透出至 Studio 界面）。
    #[serde(default)]
    pub last_error: Option<String>,
}

impl UpdaterPersistedState {
    /// 归一化运行态字段并强制执行平台安全约束。
    pub fn sanitize(&mut self, telemetry_enabled: bool) {
        if !cfg!(windows) {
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

/// 旧版 `studio_updater.json` 结构（仅用于升级首次自动拆分迁移）。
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
    #[serde(default)]
    last_synced_short_lexicon_enabled: Option<bool>,
    #[serde(default)]
    last_synced_short_lexicon_max_chars: Option<u8>,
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
///
/// - 9 项用户偏好写入主配置 `config.json` 的 `updater` 节（前提是当前尚未完成首次授权）；
/// - 其余运行态与目录签名缓存写入 `updater_state.json`；
/// - 保留原 `studio_updater.json` 不删，防止用户临时回退旧版本时丢失状态。
pub fn migrate_legacy_studio_updater_if_needed(
    endpoint: &str,
    config_path: &Path,
    state_path: &Path,
) -> Result<(UpdaterConfig, UpdaterPersistedState)> {
    let (_, mut cfg) = load_updater_config(endpoint, config_path);
    if state_path.is_file() {
        let st = load_state_from_disk(state_path, cfg.telemetry_enabled);
        return Ok((cfg, st));
    }

    let legacy_path = legacy_studio_updater_path_for(config_path);
    if !legacy_path.is_file() {
        let st = load_state_from_disk(state_path, cfg.telemetry_enabled);
        return Ok((cfg, st));
    }

    let _guard = lock::lock_updater_state(state_path)?;
    if state_path.is_file() {
        let (_, fresh_cfg) = load_updater_config(endpoint, config_path);
        let st = load_state_from_disk(state_path, fresh_cfg.telemetry_enabled);
        return Ok((fresh_cfg, st));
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
        // 迁移旧版 custom_endpoint 时仅保留合法的 https:// 地址，丢弃明文 http:// 等非法配置。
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
            model_update_scope: Some(legacy.model_update_scope),
            auto_download_app_update: Some(legacy.auto_download_app_update),
            channel: Some(legacy.channel),
            pinned_model_id: Some(legacy.pinned_model_id),
            custom_endpoint: Some(sanitized_endpoint),
        };
        cfg = patch_updater_config(endpoint, config_path, patch)?;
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
        last_synced_short_lexicon_enabled: legacy.last_synced_short_lexicon_enabled,
        last_synced_short_lexicon_max_chars: legacy.last_synced_short_lexicon_max_chars,
        last_error: None,
    };
    state.sanitize(cfg.telemetry_enabled);
    write_atomic_json_private(state_path, &state)?;
    Ok((cfg, state))
}

/// 持 `updater-state.lock` 从磁盘重新加载、应用增量变更并原子落盘 `updater_state.json`。
pub fn mutate_persisted_state<F>(
    state_path: &Path,
    telemetry_enabled: bool,
    f: F,
) -> Result<UpdaterPersistedState>
where
    F: FnOnce(&mut UpdaterPersistedState),
{
    let _guard = lock::lock_updater_state(state_path)?;
    let mut state = load_state_from_disk(state_path, telemetry_enabled);
    f(&mut state);
    state.sanitize(telemetry_enabled);
    write_atomic_json_private(state_path, &state)?;
    Ok(state)
}
