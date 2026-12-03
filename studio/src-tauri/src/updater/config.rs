//! Otoha Studio 更新与遥测状态持久化（独立于 otoha-runtime 的 config.json）。
//!
//! 许可证：GPL-3.0-or-later

use crate::updater::types::{
    SignedCatalogEnvelope, StagedAppUpdate, UpdaterSettingsView,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

fn default_true() -> bool {
    true
}

fn default_model_scope() -> String {
    "preferred".to_owned()
}

fn default_channel() -> String {
    "stable".to_owned()
}

/// 持久化到 `studio_updater.json` 的完整本地状态。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdaterPersistedConfig {
    /// 用户是否已完成首次联网授权选择（为 false 前绝不发起任何网络请求）。
    #[serde(default)]
    pub consent_decided: bool,
    /// 是否允许 Otoha Studio 联网获取签名更新目录与官方公告。
    #[serde(default)]
    pub update_check_enabled: bool,
    /// 是否额外允许每日至多一次发送匿名可重置 UUID 心跳。
    #[serde(default)]
    pub telemetry_enabled: bool,
    /// 本地随机 UUIDv4（仅开启遥测时懒生成，用户可随时一键重置）。
    #[serde(default)]
    pub client_id: Option<String>,
    /// 最近一次成功发送遥测心跳的 UTC 日期（YYYY-MM-DD），确保同日不重复上报。
    #[serde(default)]
    pub last_telemetry_utc_day: Option<String>,
    /// 是否在检测到兼容首选模型更新时自动下载并热切换（Windows 与 Linux 均支持）。
    #[serde(default = "default_true")]
    pub auto_update_model: bool,
    /// 模型自动更新范围：`"preferred"`（跟随官方首选）或 `"current_track"`（跟随当前轨道推荐）。
    #[serde(default = "default_model_scope")]
    pub model_update_scope: String,
    /// Windows 端检测到首选程序更新时是否后台预下载安装包（Linux 端始终强制 false）。
    #[serde(default = "default_true")]
    pub auto_download_app_update: bool,
    /// 更新通道：`"stable"` 或 `"beta"`。
    #[serde(default = "default_channel")]
    pub channel: String,
    /// 用户手动切换回非首选模型时自动记录的钉选 ID，防止被后台自动切回。
    #[serde(default)]
    pub pinned_model_id: Option<String>,
    /// 最近一次自动模型热更新前的活跃模型 ID，用于界面一键回滚。
    #[serde(default)]
    pub previous_model_id: Option<String>,
    /// 最近一次自动热切换到的目标模型 ID（用于向用户展示回滚提示条）。
    #[serde(default)]
    pub last_auto_updated_model_id: Option<String>,
    /// 防回放降级：已通过 Ed25519 验签的最大目录序号。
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
    /// 可选自定义更新服务基址（HTTPS），留空则使用编译期内置地址。
    #[serde(default)]
    pub custom_endpoint: Option<String>,
    /// 最近一次通过验签的目录信封缓存，离线重开 Studio 时仍可查看公告与目录。
    #[serde(default)]
    pub cached_envelope: Option<SignedCatalogEnvelope>,
    /// Windows 已下载并校验完成的安装包信息。
    #[serde(default)]
    pub staged_app_update: Option<StagedAppUpdate>,
    /// 最近一次已同步到 otoha-runtime 的远程短词直出开关状态（用于避免 10 分钟轮询覆盖用户本地 1~4 字微调）。
    #[serde(default)]
    pub last_synced_short_lexicon_enabled: Option<bool>,
    /// 最近一次已同步到 otoha-runtime 的远程短词直出默认字数上限。
    #[serde(default)]
    pub last_synced_short_lexicon_max_chars: Option<u8>,
}

impl Default for UpdaterPersistedConfig {
    fn default() -> Self {
        Self {
            consent_decided: false,
            update_check_enabled: false,
            telemetry_enabled: false,
            client_id: None,
            last_telemetry_utc_day: None,
            auto_update_model: true,
            model_update_scope: default_model_scope(),
            auto_download_app_update: cfg!(windows),
            channel: default_channel(),
            pinned_model_id: None,
            previous_model_id: None,
            last_auto_updated_model_id: None,
            last_verified_seq: 0,
            last_verified_published_at: None,
            last_checked_at: None,
            last_etag: None,
            dismissed_announcement_ids: Vec::new(),
            failed_model_attempts: BTreeMap::new(),
            custom_endpoint: None,
            cached_envelope: None,
            staged_app_update: None,
            last_synced_short_lexicon_enabled: None,
            last_synced_short_lexicon_max_chars: None,
        }
    }
}

impl UpdaterPersistedConfig {
    /// 归一化配置字段并强制执行平台安全约束。
    pub fn sanitize(&mut self) {
        if !crate::updater::platform::can_auto_update_app() {
            self.auto_download_app_update = false;
            self.staged_app_update = None;
        }
        if !matches!(self.model_update_scope.as_str(), "preferred" | "current_track") {
            self.model_update_scope = default_model_scope();
        }
        if !matches!(self.channel.as_str(), "stable" | "beta") {
            self.channel = default_channel();
        }
        if let Some(ep) = &mut self.custom_endpoint {
            let trimmed = ep.trim().trim_end_matches('/').to_owned();
            if trimmed.is_empty() {
                self.custom_endpoint = None;
            } else {
                *ep = trimmed;
            }
        }
        if self.telemetry_enabled && self.client_id.is_none() {
            self.client_id = Some(uuid::Uuid::new_v4().to_string());
        }
        // 避免 dismissed 列表无限增长
        if self.dismissed_announcement_ids.len() > 256 {
            let keep_from = self.dismissed_announcement_ids.len() - 256;
            self.dismissed_announcement_ids.drain(0..keep_from);
        }
    }

    pub fn to_view(&self) -> UpdaterSettingsView {
        UpdaterSettingsView {
            consent_decided: self.consent_decided,
            update_check_enabled: self.update_check_enabled,
            telemetry_enabled: self.telemetry_enabled,
            client_id: self.client_id.clone(),
            last_telemetry_utc_day: self.last_telemetry_utc_day.clone(),
            auto_update_model: self.auto_update_model,
            model_update_scope: self.model_update_scope.clone(),
            auto_download_app_update: self.auto_download_app_update,
            channel: self.channel.clone(),
            pinned_model_id: self.pinned_model_id.clone(),
            previous_model_id: self.previous_model_id.clone(),
            last_auto_updated_model_id: self.last_auto_updated_model_id.clone(),
            custom_endpoint: self.custom_endpoint.clone(),
        }
    }
}

/// 返回默认的 `studio_updater.json` 路径。
pub fn default_updater_config_path() -> PathBuf {
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("otoha/studio_updater.json");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        PathBuf::from(home).join(".config/otoha/studio_updater.json")
    }
    #[cfg(windows)]
    {
        let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
        PathBuf::from(appdata).join("Otoha").join("studio_updater.json")
    }
}

/// 返回下载暂存目录（用于存放待验签的 `.omp` 与 Windows 安装包）。
pub fn default_updates_cache_dir() -> PathBuf {
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_CACHE_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("otoha/updates");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        PathBuf::from(home).join(".cache/otoha/updates")
    }
    #[cfg(windows)]
    {
        let local = std::env::var("LOCALAPPDATA")
            .or_else(|_| std::env::var("APPDATA"))
            .unwrap_or_else(|_| ".".into());
        PathBuf::from(local).join("Otoha").join("updates")
    }
}

pub fn load_persisted_config(path: &Path) -> UpdaterPersistedConfig {
    let Ok(bytes) = fs::read(path) else {
        let mut cfg = UpdaterPersistedConfig::default();
        cfg.sanitize();
        return cfg;
    };
    let mut cfg: UpdaterPersistedConfig = serde_json::from_slice(&bytes).unwrap_or_default();
    cfg.sanitize();
    cfg
}

pub fn save_persisted_config(path: &Path, cfg: &UpdaterPersistedConfig) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("创建更新配置目录失败：{}", parent.display()))?;
    }
    let tmp = path.with_extension("json.new");
    let mut data = serde_json::to_vec_pretty(cfg)?;
    data.push(b'\n');
    fs::write(&tmp, &data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path)?;
    Ok(())
}
