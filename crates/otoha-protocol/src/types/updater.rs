//! 在线更新与遥测用户偏好数据结构。
//!
//! 许可证：GPL-3.0-or-later

use super::{default_true, deserialize_double_option};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// 守护进程内置后台周期更新检查间隔（6 小时）。
pub const DEFAULT_UPDATE_POLL_INTERVAL_SECS: u64 = 6 * 3600;

fn default_sig_format() -> String {
    "ed25519".to_owned()
}

fn default_rhai_api_version() -> u32 {
    1
}

fn default_model_update_scope() -> String {
    "preferred".to_owned()
}
fn default_update_channel() -> String {
    "stable".to_owned()
}
fn default_auto_download_app_update() -> bool {
    true
}

/// 在线更新与遥测用户偏好（持久化于主配置 `config.json` 的 `updater` 字段）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct UpdaterConfig {
    /// 用户是否已完成首次联网授权选择（为 `false` 前绝不发起任何网络请求）。
    #[serde(default)]
    pub consent_decided: bool,
    /// 是否允许 `otohactl` 联网获取签名更新目录与官方公告。
    #[serde(default)]
    pub update_check_enabled: bool,
    /// 是否额外允许每日至多一次发送匿名可重置 UUID 心跳。
    #[serde(default)]
    pub telemetry_enabled: bool,
    /// 是否在检测到兼容首选模型更新时自动下载并热切换。
    #[serde(default = "default_true")]
    pub auto_update_model: bool,
    /// 是否在后台周期检查时自动更新已安装的官方词库包（OLP）与规则包（ORP）。
    #[serde(default = "default_true")]
    pub auto_update_packs: bool,
    /// 模型自动更新范围：`"preferred"` 或 `"current_track"`。
    #[serde(default = "default_model_update_scope")]
    pub model_update_scope: String,
    /// Windows 端检测到首选程序更新时是否后台预下载安装包。
    #[serde(default = "default_auto_download_app_update")]
    pub auto_download_app_update: bool,
    /// 更新通道：`"stable"` 或 `"beta"`。
    #[serde(default = "default_update_channel")]
    pub channel: String,
    /// 用户手动切换回非首选模型时记录的钉选 ID，防止被后台自动切回。
    #[serde(default)]
    pub pinned_model_id: Option<String>,
    /// 可选自定义更新服务基址（HTTPS），留空则使用编译期内置地址。
    #[serde(default)]
    pub custom_endpoint: Option<String>,
}

impl Default for UpdaterConfig {
    fn default() -> Self {
        Self {
            consent_decided: false,
            update_check_enabled: false,
            telemetry_enabled: false,
            auto_update_model: true,
            auto_update_packs: true,
            model_update_scope: default_model_update_scope(),
            auto_download_app_update: default_auto_download_app_update(),
            channel: default_update_channel(),
            pinned_model_id: None,
            custom_endpoint: None,
        }
    }
}

impl UpdaterConfig {
    /// 归一化更新偏好并强制执行跨平台安全约束。
    pub fn sanitize(&mut self) {
        if !self.update_check_enabled {
            self.telemetry_enabled = false;
        }
        if !matches!(self.model_update_scope.as_str(), "preferred" | "current_track") {
            self.model_update_scope = default_model_update_scope();
        }
        if !matches!(self.channel.as_str(), "stable" | "beta") {
            self.channel = default_update_channel();
        }
        if let Some(pin) = &mut self.pinned_model_id {
            let trimmed = pin.trim().to_owned();
            if trimmed.is_empty() {
                self.pinned_model_id = None;
            } else {
                *pin = trimmed;
            }
        }
        if let Some(ep) = &mut self.custom_endpoint {
            let trimmed = ep.trim().trim_end_matches('/').to_owned();
            if trimmed.is_empty() {
                self.custom_endpoint = None;
            } else {
                *ep = trimmed;
            }
        }
    }

    /// 应用增量更新偏好补丁。
    pub fn apply_patch(&mut self, patch: UpdaterConfigPatch) {
        if let Some(v) = patch.consent_decided {
            self.consent_decided = v;
        }
        if let Some(v) = patch.update_check_enabled {
            self.update_check_enabled = v;
            if !v {
                self.telemetry_enabled = false;
            }
        }
        if let Some(v) = patch.telemetry_enabled {
            self.telemetry_enabled = v && self.update_check_enabled;
        }
        if let Some(v) = patch.auto_update_model {
            self.auto_update_model = v;
        }
        if let Some(v) = patch.auto_update_packs {
            self.auto_update_packs = v;
        }
        if let Some(v) = patch.model_update_scope {
            self.model_update_scope = v;
        }
        if let Some(v) = patch.auto_download_app_update {
            self.auto_download_app_update = v;
        }
        if let Some(v) = patch.channel {
            self.channel = v;
        }
        if let Some(v) = patch.pinned_model_id {
            self.pinned_model_id = v;
        }
        if let Some(v) = patch.custom_endpoint {
            self.custom_endpoint = v;
        }
    }
}

/// 在线更新偏好增量补丁（`pinned_model_id` / `custom_endpoint` 区分省略与显式置 `null`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct UpdaterConfigPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub consent_decided: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub update_check_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub telemetry_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub auto_update_model: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub auto_update_packs: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub model_update_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub auto_download_app_update: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub channel: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    #[cfg_attr(feature = "ts-export", ts(optional, type = "string | null"))]
    pub pinned_model_id: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    #[cfg_attr(feature = "ts-export", ts(optional, type = "string | null"))]
    pub custom_endpoint: Option<Option<String>>,
}

/// 签名更新目录外层信封（对齐 `schema/otoha-update-catalog.schema.json`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SignedCatalogEnvelope {
    /// 签名体系：`"ed25519"` 或 `"openpgp"`（GPG ASCII Armored 分离签名）。
    #[serde(default = "default_sig_format")]
    pub sig_format: String,
    pub key_id: String,
    pub signature: String,
    pub payload: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MirrorUrl {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub priority: Option<u32>,
    #[serde(default)]
    pub region: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BinaryAsset {
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub mirrors: Vec<MirrorUrl>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppReleaseEntry {
    pub version: String,
    pub channel: String,
    pub preferred: bool,
    pub published_at: String,
    #[serde(default)]
    pub min_upgrade_from: Option<String>,
    #[serde(default)]
    pub yanked: bool,
    #[serde(default)]
    pub security_fix: bool,
    pub notes_md: String,
    #[serde(default)]
    pub release_page_url: Option<String>,
    #[serde(default)]
    pub linux_hint: Option<String>,
    #[serde(default)]
    pub assets: HashMap<String, BinaryAsset>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelMetrics {
    #[serde(default)]
    pub ob_challenge_p1: Option<f64>,
    #[serde(default)]
    pub ob_natural_p1: Option<f64>,
    #[serde(default)]
    pub pd_p1: Option<f64>,
    #[serde(default)]
    pub tp_p1: Option<f64>,
    #[serde(default)]
    pub p50_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelReleaseEntry {
    pub model_id: String,
    pub display_name: String,
    pub version: String,
    pub track: String,
    pub preferred: bool,
    #[serde(default)]
    pub recommended_for_track: bool,
    pub published_at: String,
    pub min_runtime_version: String,
    #[serde(default)]
    pub max_runtime_version: Option<String>,
    #[serde(default)]
    pub required_capabilities: Vec<String>,
    #[serde(default)]
    pub deprecated: bool,
    #[serde(default)]
    pub superseded_by: Option<String>,
    pub license: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub notes_md: String,
    #[serde(default)]
    pub metrics: Option<ModelMetrics>,
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub mirrors: Vec<MirrorUrl>,
}

/// 官方扩展词库包（OLP v1.0，`.olp`）目录条目。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LexiconReleaseEntry {
    pub lexicon_id: String,
    pub display_name: String,
    pub version: String,
    pub role: String,
    pub published_at: String,
    pub min_runtime_version: String,
    #[serde(default)]
    pub max_runtime_version: Option<String>,
    #[serde(default)]
    pub required_capabilities: Vec<String>,
    #[serde(default)]
    pub domain_tags: Vec<String>,
    #[serde(default)]
    pub entry_count: Option<u64>,
    #[serde(default)]
    pub recommended_load_mode: Option<String>,
    #[serde(default)]
    pub deprecated: bool,
    #[serde(default)]
    pub superseded_by: Option<String>,
    pub license: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub notes_md: String,
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub mirrors: Vec<MirrorUrl>,
}

/// 官方可编程规则包（ORP v1.0，`.orp`）目录条目。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuleReleaseEntry {
    pub rule_id: String,
    pub display_name: String,
    pub version: String,
    pub published_at: String,
    pub min_runtime_version: String,
    #[serde(default)]
    pub max_runtime_version: Option<String>,
    #[serde(default = "default_rhai_api_version")]
    pub rhai_api_version: u32,
    #[serde(default)]
    pub required_capabilities: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub hooks: Vec<String>,
    #[serde(default)]
    pub deprecated: bool,
    #[serde(default)]
    pub superseded_by: Option<String>,
    pub license: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub notes_md: String,
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub mirrors: Vec<MirrorUrl>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LexiconsCatalog {
    #[serde(default)]
    pub releases: Vec<LexiconReleaseEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RulesCatalog {
    #[serde(default)]
    pub releases: Vec<RuleReleaseEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnnouncementEntry {
    pub id: String,
    pub level: String,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub action_label: Option<String>,
    #[serde(default)]
    pub action_url: Option<String>,
    #[serde(default)]
    pub target_os: Option<Vec<String>>,
    #[serde(default)]
    pub min_app_version: Option<String>,
    #[serde(default)]
    pub max_app_version: Option<String>,
    pub starts_at: String,
    #[serde(default)]
    pub expires_at: Option<String>,
    pub dismissible: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppsCatalog {
    pub preferred_version: String,
    #[serde(default)]
    pub preferred_by_channel: BTreeMap<String, String>,
    pub releases: Vec<AppReleaseEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelsCatalog {
    pub preferred_model_id: String,
    #[serde(default)]
    pub preferred_by_track: BTreeMap<String, String>,
    pub releases: Vec<ModelReleaseEntry>,
}

/// 更新目录随附的可选扩展标志（向后兼容旧版签名目录反序列化）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatalogFeatureFlags {}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CatalogPayload {
    pub schema_version: u32,
    pub catalog_seq: u64,
    pub published_at: String,
    pub apps: AppsCatalog,
    pub models: ModelsCatalog,
    #[serde(default)]
    pub lexicons: LexiconsCatalog,
    #[serde(default)]
    pub rules: RulesCatalog,
    pub announcements: Vec<AnnouncementEntry>,
    #[serde(default)]
    pub feature_flags: CatalogFeatureFlags,
}

/// 严格 6 字段白名单的匿名活跃度上报载荷（仅在用户同意开启遥测后发送）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HeartbeatPayload {
    pub client_id: String,
    pub os: String,
    pub arch: String,
    pub app_version: String,
    pub model_id: String,
    pub channel: String,
}

/// 已在本地验证就绪的程序更新包暂存信息。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StagedAppUpdate {
    pub version: String,
    pub filename: String,
    pub path: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub staged_at: String,
}

/// 推送给前端与 CLI 的下载/导入进度事件。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateProgressEvent {
    pub kind: String,
    pub target_id: String,
    pub stage: String,
    pub mirror_name: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub message: String,
}

/// 面向前端页面的完整更新配置视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdaterSettingsView {
    pub consent_decided: bool,
    pub update_check_enabled: bool,
    pub telemetry_enabled: bool,
    pub client_id: Option<String>,
    pub last_telemetry_utc_day: Option<String>,
    pub auto_update_model: bool,
    pub auto_update_packs: bool,
    pub model_update_scope: String,
    pub auto_download_app_update: bool,
    pub channel: String,
    pub pinned_model_id: Option<String>,
    pub previous_model_id: Option<String>,
    pub last_auto_updated_model_id: Option<String>,
    pub custom_endpoint: Option<String>,
}

/// 面向前端的首次联网授权提交载荷。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsentSubmission {
    pub update_check_enabled: bool,
    pub telemetry_enabled: bool,
    #[serde(default)]
    pub auto_update_model: Option<bool>,
}

/// 更新设置局部补丁。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdaterSettingsPatch {
    #[serde(default)]
    pub update_check_enabled: Option<bool>,
    #[serde(default)]
    pub telemetry_enabled: Option<bool>,
    #[serde(default)]
    pub auto_update_model: Option<bool>,
    #[serde(default)]
    pub auto_update_packs: Option<bool>,
    #[serde(default)]
    pub model_update_scope: Option<String>,
    #[serde(default)]
    pub auto_download_app_update: Option<bool>,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub custom_endpoint: Option<String>,
}

/// 提供给前端的综合更新、多版本目录与公告状态快照。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdaterStateSnapshot {
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub can_auto_update_app: bool,
    pub background_poller_active: bool,
    pub poll_interval_secs: u64,
    pub endpoint_configured: bool,
    pub effective_endpoint: String,
    pub checking: bool,
    pub busy_task: Option<String>,
    pub last_checked_at: Option<String>,
    pub last_error: Option<String>,
    pub verified_sig_format: Option<String>,
    pub verified_key_id: Option<String>,
    pub verified_catalog_seq: u64,
    pub settings: UpdaterSettingsView,
    pub app_update_available: bool,
    pub preferred_app_release: Option<AppReleaseEntry>,
    pub staged_app_update: Option<StagedAppUpdate>,
    pub catalog: Option<CatalogPayload>,
    pub active_announcements: Vec<AnnouncementEntry>,
    pub all_matching_announcements: Vec<AnnouncementEntry>,
}

/// 平台服务托管与守护进程内置后台轮询状态摘要。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceStatus {
    pub platform: String,
    pub manager: String,
    pub runtime_online: bool,
    pub runtime_service_installed: bool,
    pub runtime_service_enabled: bool,
    pub background_updater_active: bool,
    pub update_poll_interval_secs: u64,
    pub runtime_bin: String,
    pub ctl_bin: String,
}

/// 单个绑定到指定 OMP 模型的已安装稀疏 JumpReLU SAE 特征补丁摘要。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct InstalledSaePatch {
    pub patch_id: String,
    pub model_id: String,
    pub patch_name: String,
    pub checkpoint_sha256: String,
    /// 补丁来源：`"external"`（用户外挂管理目录）或 `"embedded"`（模型包内嵌 `sae_patch.safetensors`）。
    #[cfg_attr(feature = "ts-export", ts(type = "\"external\" | \"embedded\""))]
    pub source: String,
    pub active: bool,
    pub sites: Vec<String>,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub total_features: usize,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub size_bytes: u64,
    #[serde(default)]
    pub edits_json: Option<String>,
    #[serde(default)]
    pub imported_at: Option<String>,
}
