//! OtohaRuntime 本地 IPC 通信协议定义（Linux UDS / Windows Named Pipe）。
//!
//! 许可证：GPL-3.0-or-later

use crate::types::{ConfigPatch, DoublePinyinDef, RuntimeConfig, UserPhrase};
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// 底层纯音节推理请求（保留用于离线评测脚本与兼容客户端）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PredictRequest {
    pub version: u32,
    pub session: u64,
    pub request: u64,
    pub pinyin: Vec<String>,
    pub spans: Vec<Span>,
    #[serde(default)]
    pub prefix: Option<String>,
    #[serde(default)]
    pub alternatives: Vec<Vec<String>>,
    #[serde(default)]
    pub scheme: Option<String>,
    #[serde(default)]
    pub app: Option<String>,
    #[serde(default)]
    pub client_config_version: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hypothesis {
    pub text: String,
    pub score: f32,
    #[serde(default)]
    pub path_index: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PredictResult {
    pub version: u32,
    pub session: u64,
    pub request: u64,
    pub hypotheses: Vec<Hypothesis>,
    pub elapsed_ms: f64,
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_version: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<RuntimeConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vocabulary_version: Option<String>,
}

/// 统一端到端组句请求：薄前端只送原始编码与会话上下文，全部切分/排序/推理在 Rust 后端完成。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComposeRequest {
    pub version: u32,
    pub session: u64,
    pub request: u64,
    /// 当前未确认段的编码串
    pub raw: String,
    /// 当前未确认段在整个输入串中的起始字节位置
    #[serde(default)]
    pub seg_start: usize,
    /// 已锁定确认的前半段文本
    #[serde(default)]
    pub confirmed: String,
    /// 整个输入串全文（前缀续写时用于缓存切片）
    #[serde(default)]
    pub full_raw: String,
    /// Tab / 反引号整句轮换下标（0 为首选）
    #[serde(default)]
    pub cycle_index: usize,
    /// 是否允许展示低分差 `⇥` 轻提示（由前端停手防抖定时器放行）
    #[serde(default)]
    pub allow_hint: bool,
    #[serde(default)]
    pub scheme: Option<String>,
    #[serde(default)]
    pub app: Option<String>,
    #[serde(default)]
    pub client_config_version: u64,
}

/// 后端组装完成并可直接渲染的单条候选。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComposedCandidate {
    pub text: String,
    pub comment: String,
    pub preedit: String,
    pub start: usize,
    pub end: usize,
    pub source: String,
    pub underline_bytes: usize,
}

/// 统一端到端组句响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComposeResult {
    pub version: u32,
    pub session: u64,
    pub request: u64,
    pub candidates: Vec<ComposedCandidate>,
    /// 悬浮窗主预编辑展示串（全拼按音节以 `'` 切分原始输入不补全；双拼按音节以 `'` 切分展示展开全拼）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_preedit: Option<String>,
    /// 供前端 `Ctrl+BackSpace` 按音节退格使用：删除最后一个完整音节（或未完尾段）后当前段保留的字节数
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_syllable_cut: Option<usize>,
    pub sentence_count: usize,
    pub hint_eligible: bool,
    pub hint_delay_ms: u32,
    pub is_partial: bool,
    pub top1_margin: Option<f32>,
    pub elapsed_ms: f64,
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_version: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<RuntimeConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vocabulary_version: Option<String>,
}

/// 零明文本地上屏遥测事件：严格只含数值计数与来源分类，不含任何汉字、拼音或应用正文。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitStatsEvent {
    #[serde(default)]
    pub session: u64,
    pub chars: u64,
    pub syllables: u64,
    pub source: String,
    #[serde(default)]
    pub candidate_index: usize,
    #[serde(default)]
    pub input_scheme: String,
    #[serde(default)]
    pub app: Option<String>,
    #[serde(default)]
    pub keystrokes: u64,
    #[serde(default)]
    pub backspaces: u64,
    #[serde(default)]
    pub aborts: u64,
    #[serde(default)]
    pub punct_auto_commit: bool,
    #[serde(default)]
    pub tab_cycles: u64,
    #[serde(default)]
    pub tab_rescued: bool,
    #[serde(default)]
    pub hint_shown: bool,
}

/// 零明文按键中止事件（如用户按 Esc 清空未上屏输入时上报纯数字计数）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyTelemetryEvent {
    #[serde(default)]
    pub session: u64,
    #[serde(default)]
    pub keystrokes: u64,
    #[serde(default)]
    pub backspaces: u64,
    #[serde(default)]
    pub aborts: u64,
    #[serde(default)]
    pub input_scheme: String,
    #[serde(default)]
    pub app: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    Predict {
        #[serde(flatten)]
        request: PredictRequest,
    },
    Compose {
        #[serde(flatten)]
        request: ComposeRequest,
    },
    SessionClear {
        session: u64,
    },
    CommitStats {
        event: CommitStatsEvent,
    },
    KeyTelemetry {
        event: KeyTelemetryEvent,
    },
    Privacy {
        session: u64,
        sensitive: bool,
        excluded: bool,
    },
    Cancel {
        session: u64,
    },
    Status,
    GetConfig,
    UpdateConfig {
        patch: Box<ConfigPatch>,
    },
    ListModels,
    SwitchModel {
        model_id: String,
    },
    ImportModel {
        source_path: String,
    },
    ListSchemes,
    GetCustomKeymap,
    SaveCustomKeymap {
        keymap: DoublePinyinDef,
    },
    GetUserPhrases,
    SaveUserPhrases {
        phrases: Vec<UserPhrase>,
    },
    ImportUserPhrases {
        raw_text: String,
        #[serde(default = "default_true")]
        merge: bool,
    },
    GetStats {
        #[serde(default)]
        range: String,
    },
    ExportStats {
        #[serde(default)]
        range: String,
        #[serde(default)]
        format: String,
    },
    ResetStats,
    Diagnostics,
    Shutdown,
}

fn default_true() -> bool {
    true
}

/// 校验底层 `PredictRequest` 的音节与跨度合法性。
pub fn validate(r: &PredictRequest, max: usize) -> anyhow::Result<()> {
    anyhow::ensure!(r.version == VERSION, "协议版本不匹配");
    anyhow::ensure!(
        !r.pinyin.is_empty() && r.pinyin.len() <= max,
        "不支持的音节序列长度"
    );
    anyhow::ensure!(r.pinyin.len() == r.spans.len(), "音节与跨度数量不一致");
    let mut end = 0;
    for (s, span) in r.pinyin.iter().zip(&r.spans) {
        anyhow::ensure!(
            !s.is_empty() && s.len() <= 8 && s.bytes().all(|c| c.is_ascii_lowercase()),
            "存在非法拼音音节"
        );
        anyhow::ensure!(
            span.start >= end && span.end > span.start && span.end <= 512,
            "存在非法跨度区间"
        );
        end = span.end;
    }
    if let Some(prefix) = &r.prefix {
        let prefix_len = prefix.chars().count();
        anyhow::ensure!(
            prefix_len > 0 && prefix_len < r.pinyin.len(),
            "前缀长度非法"
        );
    }
    anyhow::ensure!(r.alternatives.len() <= 3, "备选切分路径过多");
    let prefix_len = r.prefix.as_ref().map(|p| p.chars().count()).unwrap_or(0);
    for alt in &r.alternatives {
        anyhow::ensure!(
            !alt.is_empty() && alt.len() <= max,
            "备选路径音节长度非法"
        );
        if prefix_len > 0 {
            anyhow::ensure!(
                prefix_len < alt.len(),
                "备选路径与前缀长度不匹配"
            );
        }
        for s in alt {
            anyhow::ensure!(
                !s.is_empty() && s.len() <= 8 && s.bytes().all(|c| c.is_ascii_lowercase()),
                "备选路径存在非法音节"
            );
        }
    }
    Ok(())
}
