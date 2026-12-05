//! 更新目录、多版本模型/程序条目、公告与匿名遥测数据结构。
//!
//! 许可证：GPL-3.0-or-later
//! 严格对齐 `schema/otoha-update-catalog.schema.json`。

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

fn default_sig_format() -> String {
    "ed25519".to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SignedCatalogEnvelope {
    /// 签名体系：`"ed25519"`（默认）或 `"openpgp"`（GPG ASCII Armored 分离签名）。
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

fn default_rhai_api_version() -> u32 {
    1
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

fn default_short_lexicon_max_chars() -> u8 {
    2
}

/// 临时短词传统词库直出特性开关（由签名更新目录远程切换，用于规避现行模型短词缺陷）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShortLexiconOnlyFlag {
    pub enabled: bool,
    /// 远程下发的默认字数上限（合法范围 1..=4，默认 2）。
    #[serde(default = "default_short_lexicon_max_chars")]
    pub max_chars: u8,
}

/// 更新目录随附的可选远程特性开关集合。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatalogFeatureFlags {
    #[serde(default)]
    pub short_lexicon_only: Option<ShortLexiconOnlyFlag>,
}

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

/// 已在本地验证就绪的 Windows 程序安装包暂存信息。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StagedAppUpdate {
    pub version: String,
    pub filename: String,
    pub path: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub staged_at: String,
}

/// 推送给前端的下载进度事件。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateProgressEvent {
    pub kind: String, // "app" | "model"
    pub target_id: String,
    pub stage: String, // "downloading" | "verifying" | "importing" | "done" | "error"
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
    pub update_check_enabled: Option<bool>,
    pub telemetry_enabled: Option<bool>,
    pub auto_update_model: Option<bool>,
    pub auto_update_packs: Option<bool>,
    pub model_update_scope: Option<String>,
    pub auto_download_app_update: Option<bool>,
    pub channel: Option<String>,
    pub custom_endpoint: Option<String>,
}

/// 提供给前端的综合更新、多版本目录与公告状态快照。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdaterStateSnapshot {
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub can_auto_update_app: bool,
    pub can_uninstall_from_studio: bool,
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
