//! OtohaRuntime 本地 IPC 通信协议定义（Linux UDS / Windows Named Pipe）。
//!
//! 许可证：GPL-3.0-or-later

use crate::types::{
    ConfigPatch, ConsentSubmission, DoublePinyinDef, RuntimeConfig, UpdaterSettingsPatch,
    UserPhrase,
};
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
    /// 光标前已上屏前文片段（供上下文消歧模型使用，隐私模式下禁止采集与传递）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_before_cursor: Option<String>,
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

/// 起拼采样时的宿主周边文本与前端双段环形缓冲（RingText）诊断快照。
///
/// 仅在用户显式开启加密诊断语料采集且非密码框、非隐私模式、非排除应用时由前端附带。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ComposeTraceContext {
    #[serde(default)]
    pub has_host_surrounding: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_surrounding_left: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_surrounding_right: Option<String>,
    #[serde(default)]
    pub ring_history_before: String,
    #[serde(default)]
    pub ring_draft_before: String,
    #[serde(default)]
    pub ring_history_after: String,
    #[serde(default)]
    pub ring_draft_after: String,
    #[serde(default)]
    pub draft_state_before: String,
    #[serde(default)]
    pub draft_state_after: String,
    #[serde(default)]
    pub arbitration_rule: String,
    #[serde(default)]
    pub host_ever_echoed: bool,
    #[serde(default)]
    pub bs_streak: u8,
    #[serde(default)]
    pub miss_streak: u8,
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
    /// 光标前已上屏前文片段（供上下文消歧模型使用，隐私模式下禁止采集与传递）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_before_cursor: Option<String>,
    /// 加密诊断语料采集激活时附带的 `SurroundingText` 与 `RingText` 双源仲裁快照。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_context: Option<Box<ComposeTraceContext>>,
}

/// 校验组句请求的协议版本与长度上界，防止非法偏移或超长输入引发溢出或长时间阻塞。
pub fn validate_compose(req: &ComposeRequest) -> Result<(), &'static str> {
    if req.version != VERSION {
        return Err("unsupported_version");
    }
    if req.raw.len() > 512 {
        return Err("raw_too_long");
    }
    if req.full_raw.len() > 1024 {
        return Err("full_raw_too_long");
    }
    if req.confirmed.chars().count() > 64 {
        return Err("confirmed_too_long");
    }
    if req.seg_start > 1024 || req.seg_start.checked_add(req.raw.len()).is_none() {
        return Err("invalid_seg_start");
    }
    if req
        .context_before_cursor
        .as_ref()
        .is_some_and(|c| c.len() > 1024)
    {
        return Err("context_too_long");
    }
    if let Some(tc) = &req.trace_context
        && (tc.host_surrounding_left.as_ref().is_some_and(|s| s.len() > 1024)
            || tc.host_surrounding_right.as_ref().is_some_and(|s| s.len() > 512)
            || tc.ring_history_before.len() > 512
            || tc.ring_draft_before.len() > 1024
            || tc.ring_history_after.len() > 512
            || tc.ring_draft_after.len() > 1024)
    {
        return Err("trace_context_too_long");
    }
    Ok(())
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
    /// 繁体输出开启且繁简不同时携带的简体规范文本，供本地习惯学习归一使用；简体模式默认省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_text: Option<String>,
    /// 若该候选来自或包含用户本地自学习词条，携带用于原地遗忘的规范拼音键；普通候选默认省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learned_pinyin_key: Option<String>,
    /// 若该候选来自或包含用户本地自学习词条，携带用于原地遗忘的词条原文；普通候选默认省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learned_word: Option<String>,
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

/// 单次上屏中包含的一个确认片段（用于本地用户输入习惯学习，与零明文统计通道彻底隔离）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitLearnPiece {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_text: Option<String>,
    pub preedit: String,
    pub source: String,
    #[serde(default)]
    pub candidate_index: usize,
}

/// 本地用户输入习惯学习事件（仅在非隐私模式且启用习惯学习时由前端发送并由运行时处理）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitLearnEvent {
    #[serde(default)]
    pub session: u64,
    pub pieces: Vec<CommitLearnPiece>,
    #[serde(default)]
    pub input_scheme: String,
    #[serde(default)]
    pub app: Option<String>,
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

/// 加密诊断语料采集专用的最终上屏/中止事件（与零明文 `CommitStats` 物理隔离，仅在采集激活且非敏感/非排除场景发送）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraceCommitEvent {
    #[serde(default)]
    pub session: u64,
    #[serde(default)]
    pub app: Option<String>,
    #[serde(default)]
    pub input_scheme: String,
    /// 回合终结类型：`"candidate" | "punct_auto_commit" | "raw_ascii" | "abort" | "focus_out"`
    #[serde(default)]
    pub commit_kind: String,
    #[serde(default)]
    pub committed_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_text: Option<String>,
    #[serde(default)]
    pub pieces: Vec<CommitLearnPiece>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_index: Option<usize>,
    #[serde(default)]
    pub was_top1: bool,
    #[serde(default)]
    pub keystrokes: u64,
    #[serde(default)]
    pub backspaces: u64,
    #[serde(default)]
    pub tab_cycles: u64,
    #[serde(default)]
    pub tab_rescued: bool,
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
    /// 焦点切入时的低优先级异步前文预热请求（可被任意实时组句/预测请求抢占丢弃，绝不阻塞击键）。
    ContextWarmup {
        session: u64,
        #[serde(default)]
        app: Option<String>,
        context_before_cursor: String,
    },
    SessionClear {
        session: u64,
    },
    CommitStats {
        event: CommitStatsEvent,
    },
    CommitLearn {
        event: CommitLearnEvent,
    },
    KeyTelemetry {
        event: KeyTelemetryEvent,
    },
    /// 加密诊断语料采集回合终结事件（仅当采集激活且非隐私/敏感/排除场景发送）。
    TraceCommit {
        event: TraceCommitEvent,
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
    /// 列出已安装的官方/本地扩展词库包（OLP v1.0）及启停状态。
    ListLexiconPacks,
    /// 从 `.olp` 归档或本地目录安全解包安装扩展词库包（默认自动启用并热挂载）。
    ImportLexiconPack {
        source_path: String,
        #[serde(default = "default_true")]
        auto_enable: bool,
    },
    /// 卸载指定扩展词库包并从启用列表移除。
    RemoveLexiconPack {
        lexicon_id: String,
    },
    /// 列出已安装的官方/本地规则包（ORP v1.0）、参数定义与脚本熔断状态。
    ListRulePacks,
    /// 从 `.orp` 归档或本地目录安全解包安装规则包（默认自动启用并热挂载）。
    ImportRulePack {
        source_path: String,
        #[serde(default = "default_true")]
        auto_enable: bool,
    },
    /// 卸载指定规则包并清理其启用与自定义参数记录。
    RemoveRulePack {
        rule_id: String,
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
    GetLearningStatus,
    ListLearnedEntries {
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
        #[serde(default)]
        offset: Option<usize>,
    },
    ForgetLearnedEntry {
        pinyin_key: String,
        word: String,
    },
    ClearLearning {
        #[serde(default)]
        include_stats: bool,
    },
    /// 查询指定应用的初始中英文模式建议（按手动钉选 > 自动学习 > 默认中文决策，零磁盘 I/O）。
    AppModeQuery {
        app: String,
    },
    /// 上报一次按应用的中英文输入回合或刚切入应用时的强纠偏信号（单向零明文异步事件）。
    AppModeEvent {
        app: String,
        mode: String,
        #[serde(default)]
        strong: bool,
    },
    /// 记录用户在指定应用内手动切换后的临时中英文态（纯内存 10 分钟留存，绝不落盘，隐私模式下静默忽略）。
    AppModeManual {
        app: String,
        mode: String,
    },
    /// 列出全部已观测或已手动钉选的应用初始中英文模式摘要。
    ListAppModes,
    /// 重置单个或全部应用的自动中英文模式学习统计（不删除手动钉选规则）。
    ResetAppMode {
        #[serde(default)]
        app: Option<String>,
    },
    /// 查询加密输入诊断语料采集运行态、公钥指纹与密文磁盘占用（绝不含明文与敏感词）。
    GetTraceStatus,
    /// 离线校验用户提供的 OpenPGP 公钥块（拒绝私钥块，返回主指纹、UID 与加密子钥信息）。
    ValidateTracePublicKey {
        armored_key: String,
    },
    /// 立即将内存中待落盘的非隐私采集缓冲经敏感词拦截与 OpenPGP 公钥加密落盘。
    FlushTraceNow,
    /// 一键物理删除全部加密诊断密文文件并清零内存缓冲。
    ClearTraceData,
    /// 单次聚合获取引擎状态、配置、模型、词库/规则包、SAE 补丁、方案、服务状态与更新状态快照。
    GetStudioSnapshot {
        #[serde(default)]
        tray: bool,
    },
    /// 列出已安装的可选稀疏 JumpReLU SAE 特征补丁（`model_id` 省略时返回全部已安装模型的补丁）。
    ListSaePatches {
        #[serde(default)]
        model_id: Option<String>,
    },
    /// 为指定 OMP v2.0 模型校验并导入外部稀疏 JumpReLU SAE 特征补丁（严格校验 `checkpoint_sha256` 与架构维度）。
    ImportSaePatch {
        model_id: String,
        source_path: String,
        #[serde(default = "default_true")]
        auto_activate: bool,
    },
    /// 激活或停用指定 OMP v2.0 模型的稀疏 JumpReLU SAE 特征补丁（`patch_id = None` 表示停用）。
    ActivateSaePatch {
        model_id: String,
        #[serde(default)]
        patch_id: Option<String>,
    },
    /// 删除指定 OMP v2.0 模型的外部稀疏 JumpReLU SAE 特征补丁（拒绝删除 `"__embedded__"`）。
    RemoveSaePatch {
        model_id: String,
        patch_id: String,
    },
    /// 查询更新控制面完整状态快照。
    UpdaterStatus,
    /// 提交首次联网授权选择。
    UpdaterSubmitConsent {
        consent: ConsentSubmission,
    },
    /// 修改在线更新与匿名心跳设置。
    UpdaterUpdateSettings {
        patch: UpdaterSettingsPatch,
    },
    /// 重置本地匿名随机 UUIDv4。
    UpdaterResetTelemetryId,
    /// 预览严格 6 字段匿名心跳载荷。
    UpdaterPreviewTelemetry,
    /// 折叠指定官方公告。
    UpdaterDismissAnnouncement {
        id: String,
    },
    /// 触发一次在线更新目录拉取与可选自动更新动作（支持 `stream: true` 逐行回推进度）。
    UpdaterCheckNow {
        #[serde(default)]
        force: bool,
        #[serde(default)]
        apply_auto: bool,
        #[serde(default)]
        stream: bool,
    },
    /// 从签名目录下载、验签并导入指定模型（省略 `model_id` 时安装官方首选）。
    UpdaterDownloadModel {
        #[serde(default)]
        model_id: Option<String>,
        #[serde(default = "default_true")]
        auto_switch: bool,
        #[serde(default)]
        stream: bool,
    },
    /// 回滚至上次自动更新前的上一版本模型。
    UpdaterRollbackModel,
    /// 解除手动模型钉选，恢复自动跟随官方首选。
    UpdaterUnpinModel,
    /// 从签名目录下载、验签并安装指定官方扩展词库包（OLP）。
    UpdaterDownloadLexicon {
        lexicon_id: String,
        #[serde(default = "default_true")]
        auto_enable: bool,
        #[serde(default)]
        stream: bool,
    },
    /// 从签名目录下载、验签并安装指定官方规则包（ORP）。
    UpdaterDownloadRule {
        rule_id: String,
        #[serde(default = "default_true")]
        auto_enable: bool,
        #[serde(default)]
        stream: bool,
    },
    /// 从签名目录下载并校验指定版本 Linux 便携程序包至本地暂存区。
    UpdaterDownloadApp {
        version: String,
        #[serde(default)]
        stream: bool,
    },
    /// 应用已暂存验签的 Linux 便携程序包（原子槽位切换 + 5 秒健康回滚）。
    UpdaterApplyApp {
        version: String,
        #[serde(default)]
        relaunch_studio: bool,
    },
    /// 查询当前内存中的更新下载/导入进度快照。
    UpdaterProgress,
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
    anyhow::ensure!(
        r.context_before_cursor
            .as_ref()
            .is_none_or(|c| c.len() <= 1024),
        "前文上下文超出长度上限"
    );
    Ok(())
}
