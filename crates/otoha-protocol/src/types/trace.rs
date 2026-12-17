//! 加密输入诊断语料采集配置、公钥摘要与状态数据结构。
//!
//! 许可证：GPL-3.0-or-later

use super::deserialize_double_option;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

fn default_trace_max_disk_mib() -> u32 {
    200
}

/// 加密诊断语料采集知情清单版本号（清单扩项时递增以触发重新 10 秒确认）。
pub const TRACE_CONSENT_MANIFEST_VERSION: u32 = 1;

/// 加密输入诊断语料采集配置（默认关闭，仅在用户完成 10 秒高危知情确认并配置合法 OpenPGP 公钥后启用）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct TraceCaptureConfig {
    /// 是否启用本地 OpenPGP 加密输入诊断语料采集（默认 `false`）。
    #[serde(default)]
    pub enabled: bool,
    /// 用户的 ASCII Armored OpenPGP 公钥块（仅存公钥，绝不存私钥）。
    #[serde(default)]
    pub recipient_public_key: String,
    /// 派生只读字段：校验通过后的主密钥 40 位大写十六进制指纹。
    #[serde(default)]
    pub recipient_fingerprint: String,
    /// 派生只读字段：校验通过后的首个 User ID。
    #[serde(default)]
    pub recipient_uid: String,
    /// 派生只读字段：选中的加密子钥（或主键）算法描述。
    #[serde(default)]
    pub recipient_key_alg: String,
    /// 用户完成 10 秒知情确认时的 UTC 时间戳（RFC3339）。
    #[serde(default)]
    pub consented_at: Option<String>,
    /// 已确认的采集清单版本号（须与 `TRACE_CONSENT_MANIFEST_VERSION` 一致方可生效）。
    #[serde(default)]
    pub consent_manifest_version: u32,
    /// 密文目录最大磁盘配额（MiB，默认 `200`，钳制范围 `16..=4096`）。
    #[serde(default = "default_trace_max_disk_mib")]
    pub max_disk_mib: u32,
    /// 高级子开关：是否同时记录单句内每次中间击键的组句候选快照（默认 `false`）。
    #[serde(default)]
    pub record_intermediate_composes: bool,
    /// 隐私敏感词拦截列表：任一回合可读文本包含任一项（ASCII 忽略大小写）即整条丢弃禁止落盘。
    #[serde(default)]
    pub blocked_keywords: Vec<String>,
}

impl Default for TraceCaptureConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            recipient_public_key: String::new(),
            recipient_fingerprint: String::new(),
            recipient_uid: String::new(),
            recipient_key_alg: String::new(),
            consented_at: None,
            consent_manifest_version: 0,
            max_disk_mib: default_trace_max_disk_mib(),
            record_intermediate_composes: false,
            blocked_keywords: Vec::new(),
        }
    }
}

impl TraceCaptureConfig {
    /// 归一化配额、公钥空白与敏感词列表。
    pub fn sanitize(&mut self) {
        self.max_disk_mib = self.max_disk_mib.clamp(16, 4096);
        self.recipient_public_key = self.recipient_public_key.trim().to_owned();
        self.recipient_fingerprint = self
            .recipient_fingerprint
            .trim()
            .replace(' ', "")
            .to_ascii_uppercase();
        self.recipient_uid = self.recipient_uid.trim().to_owned();
        self.recipient_key_alg = self.recipient_key_alg.trim().to_owned();
        if let Some(ts) = &mut self.consented_at {
            let trimmed = ts.trim().to_owned();
            if trimmed.is_empty() {
                self.consented_at = None;
            } else {
                *ts = trimmed;
            }
        }
        let mut seen = BTreeSet::new();
        let mut cleaned = Vec::new();
        for kw in self.blocked_keywords.drain(..) {
            let t = kw.trim();
            if t.is_empty() || t.len() > 128 || t.chars().any(char::is_control) {
                continue;
            }
            let dedup_key = t.to_ascii_lowercase();
            if seen.insert(dedup_key) {
                cleaned.push(t.to_owned());
                if cleaned.len() >= 512 {
                    break;
                }
            }
        }
        self.blocked_keywords = cleaned;
    }

    /// 应用增量补丁。
    pub fn apply_patch(&mut self, patch: TraceCaptureConfigPatch) {
        if let Some(v) = patch.enabled {
            self.enabled = v;
        }
        if let Some(v) = patch.recipient_public_key {
            self.recipient_public_key = v;
        }
        if let Some(v) = patch.consented_at {
            self.consented_at = v;
        }
        if let Some(v) = patch.consent_manifest_version {
            self.consent_manifest_version = v;
        }
        if let Some(v) = patch.max_disk_mib {
            self.max_disk_mib = v;
        }
        if let Some(v) = patch.record_intermediate_composes {
            self.record_intermediate_composes = v;
        }
        if let Some(v) = patch.blocked_keywords {
            self.blocked_keywords = v;
        }
        self.sanitize();
    }
}

/// 加密诊断语料采集配置增量补丁。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct TraceCaptureConfigPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub recipient_public_key: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    #[cfg_attr(feature = "ts-export", ts(optional, type = "string | null"))]
    pub consented_at: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub consent_manifest_version: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub max_disk_mib: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub record_intermediate_composes: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub blocked_keywords: Option<Vec<String>>,
    /// 仅在关闭采集（`enabled = Some(false)`）时有效：`true` 表示直接丢弃并清零未落盘内存缓冲，`false` 或省略表示先加密落盘再停止。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub discard_buffer: Option<bool>,
}

/// OpenPGP 公钥校验摘要（供 Studio 与 `otohactl` 展示，不含任何私钥字段）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct TraceKeyInfo {
    pub fingerprint: String,
    pub primary_uid: String,
    pub encryption_subkey_alg: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional = nullable))]
    pub expires_at: Option<String>,
    pub armored_public_key: String,
}

/// 加密诊断语料采集运行态与磁盘占用摘要（绝不含任何明文与敏感词原文）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct TraceStatus {
    pub enabled: bool,
    pub active: bool,
    pub paused_by_privacy: bool,
    pub recipient_fingerprint: String,
    pub recipient_uid: String,
    pub recipient_key_alg: String,
    pub consented_at: Option<String>,
    pub consent_manifest_version: u32,
    pub max_disk_mib: u32,
    pub record_intermediate_composes: bool,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub blocked_keyword_count: usize,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub buffered_records: usize,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub buffered_bytes: usize,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub blocked_by_keyword_total: u64,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub dropped_queue_full_total: u64,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub written_records_total: u64,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub disk_files: u64,
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub disk_bytes: u64,
    pub storage_dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional = nullable))]
    pub last_flush_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional = nullable))]
    pub last_error: Option<String>,
}

/// 因果上下文编码器单次前向的诊断摘要（仅在开启采集时构造，关闭态零开销，Drop 时物理清零）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ContextEncoderTrace {
    pub model_has_context_v2: bool,
    pub context_before_cursor: String,
    pub token_ids: Vec<i64>,
    pub tokens_readable: Vec<String>,
    pub lcp_reused_len: usize,
    pub delta_encoded_len: usize,
    pub total_ctx_slots: usize,
    pub hysteresis_reset: bool,
    pub context_hash: u64,
}

impl Drop for ContextEncoderTrace {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.context_before_cursor.zeroize();
        self.token_ids.zeroize();
        for tok in &mut self.tokens_readable {
            tok.zeroize();
        }
        self.tokens_readable.clear();
    }
}
