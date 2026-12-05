//! 在线更新与遥测用户偏好数据结构。
//!
//! 许可证：GPL-3.0-or-later

use super::{default_true, deserialize_double_option};
use serde::{Deserialize, Serialize};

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
