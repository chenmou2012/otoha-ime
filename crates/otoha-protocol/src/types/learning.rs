//! 用户习惯学习词条、按应用模式与自定义短语数据结构。
//!
//! 许可证：GPL-3.0-or-later

use super::default_true;
use serde::{Deserialize, Serialize};

fn default_required_count() -> u64 {
    2
}

fn default_weight() -> i32 {
    100
}

/// 单条自动学习词条摘要（供 Studio 与 `otohactl learning list` 展示与管理）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct LearnedEntry {
    pub pinyin_key: String,
    pub word: String,
    pub abbr_key: String,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub explicit_count: u64,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub default_count: u64,
    #[serde(default = "default_required_count")]
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub required_count: u64,
    #[serde(default)]
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub reject_count: u64,
    #[serde(default)]
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub consecutive_rejects: u64,
    /// 当前生效阶段：`observing`（待二次/三次确认）或 `active`（已毕业参与整句融合）。
    #[serde(default)]
    pub stage: String,
    pub origin: String,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub created_at: i64,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub updated_at: i64,
}

/// 单条按应用初始中英文模式学习与手动钉选摘要（供 Studio 与 `otohactl` 展示管理，零明文）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct AppModeEntry {
    pub app: String,
    pub zh_score: f64,
    pub en_score: f64,
    pub en_ratio: f64,
    /// 自动学习倾向：`"en"`、`"zh"` 或 `"neutral"`（样本不足）。
    pub learned_mode: String,
    /// 用户手动钉选覆盖：`"zh"`、`"en"` 或 `None`（跟随自动）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional = nullable, type = "\"en\" | \"zh\""))]
    pub override_mode: Option<String>,
    /// 综合生效初始模式：`"zh"` 或 `"en"`。
    pub effective_mode: String,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub updated_at: i64,
}

/// 用户习惯学习与全局隐私模式状态摘要。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct LearningStatus {
    pub learning_enabled: bool,
    pub privacy_mode: bool,
    pub db_exists: bool,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub db_bytes: u64,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub phrase_count: u64,
    #[serde(default)]
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub active_count: u64,
    #[serde(default)]
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub observing_count: u64,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub bigram_count: u64,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub tombstone_count: u64,
    pub db_path: String,
}

/// 单条用户自定义短语配置。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct UserPhrase {
    #[serde(default)]
    pub id: String,
    /// 触发编码（小写 ASCII 字母/数字，最长 32 字符）。
    pub code: String,
    /// 上屏候选文本。
    pub text: String,
    /// 置顶排序权重（数值越大越靠前，默认 100）。
    #[serde(default = "default_weight")]
    pub weight: i32,
    /// 生效方案过滤：空字符串或 `"all"` 表示所有方案生效，否则仅匹配指定方案 ID。
    #[serde(default)]
    pub scheme_filter: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}
