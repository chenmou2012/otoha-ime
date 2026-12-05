//! 运行时主配置、模糊音、快捷工具与应用匹配规则。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    TRACE_CONSENT_MANIFEST_VERSION, TraceCaptureConfig, TraceCaptureConfigPatch, UpdaterConfig,
    UpdaterConfigPatch, default_true,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

fn default_beam_width() -> usize {
    0
}
fn default_beam_prune_gap() -> f32 {
    5.5
}
fn default_max_seg_paths() -> usize {
    3
}
fn default_second_margin() -> f32 {
    1.1
}
fn default_max_words() -> usize {
    4
}
fn default_sentence_cycle_key() -> String {
    "tab".to_owned()
}
fn default_sentence_cycle_hint_margin() -> f32 {
    1.0
}
fn default_sentence_cycle_hint_delay_ms() -> u32 {
    400
}
fn default_input_scheme() -> String {
    "full_pinyin".to_owned()
}
fn default_inference_backend() -> String {
    "native".to_owned()
}
fn default_candidate_nav_mode() -> String {
    "horizontal".to_owned()
}
fn default_candidate_page_size() -> usize {
    7
}
fn default_punct_auto_commit_keys() -> Vec<String> {
    vec![
        ",".into(),
        ".".into(),
        ";".into(),
        ":".into(),
        "!".into(),
        "?".into(),
        "\\".into(),
        "^".into(),
    ]
}

/// 11 组常用汉语模糊音独立开关配置。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct FuzzyPinyinConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub z_zh: bool,
    #[serde(default)]
    pub c_ch: bool,
    #[serde(default)]
    pub s_sh: bool,
    #[serde(default)]
    pub n_l: bool,
    #[serde(default)]
    pub r_l: bool,
    #[serde(default)]
    pub f_h: bool,
    #[serde(default)]
    pub an_ang: bool,
    #[serde(default)]
    pub en_eng: bool,
    #[serde(default)]
    pub in_ing: bool,
    #[serde(default)]
    pub ian_iang: bool,
    #[serde(default)]
    pub uan_uang: bool,
}

impl FuzzyPinyinConfig {
    /// 判断是否实际开启了至少一组模糊音规则。
    pub fn is_active(&self) -> bool {
        self.enabled
            && (self.z_zh
                || self.c_ch
                || self.s_sh
                || self.n_l
                || self.r_l
                || self.f_h
                || self.an_ang
                || self.en_eng
                || self.in_ing
                || self.ian_iang
                || self.uan_uang)
    }
}

/// 中文标点态下 `{` / `}`（`Shift+[` / `Shift+]`）的映射样式。
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-export", ts(rename_all = "snake_case"))]
pub enum BracePunctMode {
    /// 中文标点态输出单直角引号「」
    #[default]
    Corner,
    /// 中文标点态输出双直角引号『』
    DoubleCorner,
    /// 始终保持半角花括号 {}
    Halfwidth,
}

/// Rust 原生快捷输入工具开关。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct ToolsConfig {
    #[serde(default = "default_true")]
    pub datetime: bool,
    #[serde(default = "default_true")]
    pub uuid: bool,
    #[serde(default = "default_true")]
    pub calculator: bool,
    #[serde(default = "default_true")]
    pub unicode: bool,
    #[serde(default = "default_true")]
    pub emoji: bool,
    #[serde(default = "default_true")]
    pub lunar: bool,
    #[serde(default = "default_true")]
    pub converter: bool,
    #[serde(default = "default_true")]
    pub random: bool,
    #[serde(default = "default_true")]
    pub symbols: bool,
}

impl Default for ToolsConfig {
    fn default() -> Self {
        Self {
            datetime: true,
            uuid: true,
            calculator: true,
            unicode: true,
            emoji: true,
            lunar: true,
            converter: true,
            random: true,
            symbols: true,
        }
    }
}

impl ToolsConfig {
    /// 是否启用了任一依赖 `=` 前缀触发的原生工具（科学计算器、换算、符号面板、农历时间戳解码或随机生成）。
    pub fn any_eq_tool_enabled(&self) -> bool {
        self.calculator || self.converter || self.symbols || self.lunar || self.random || self.datetime
    }
}

/// 完整运行时配置（持久化至 `~/.config/otoha/config.json`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct RuntimeConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub active_model_id: String,
    /// 神经推理后端偏好：`native`（默认，纯 Rust SIMD 原生后端）或 `ort`（ONNX Runtime）。
    #[serde(default = "default_inference_backend")]
    pub inference_backend: String,
    /// 派生只读字段：当前实际运行中的推理后端名称（`"native"`、`"ort"` 或待机空串）。
    #[serde(default)]
    pub effective_inference_backend: String,
    /// 当前活跃输入方案：`full_pinyin` | `flypy` | `zrm` | `mspy` | `sogou` | `abc` | `ziguang` | `jiajia` | `custom`
    #[serde(default = "default_input_scheme")]
    pub input_scheme: String,
    #[serde(default)]
    pub fuzzy_pinyin: FuzzyPinyinConfig,
    /// 束搜索宽度：`0` 表示自动跟随当前模型清单推荐值（清单缺省时回落 `5`），`1..=16` 为用户手动覆写。
    #[serde(default = "default_beam_width")]
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub beam_width: usize,
    /// 自适应 Beam 剪枝阈值（nats；`0.0` 表示关闭，推荐 `5.5`）：非末步时裁剪落后最优路径超过该阈值的分支。
    #[serde(default = "default_beam_prune_gap")]
    pub beam_prune_gap: f32,
    /// 是否跟随模型清单推荐的 `beam_prune_gap`（用户显式修改 `beam_prune_gap` 时自动置为 `false`）。
    #[serde(default = "default_true")]
    pub beam_prune_gap_auto: bool,
    #[serde(default = "default_max_seg_paths")]
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub max_segmentation_paths: usize,
    #[serde(default = "default_second_margin")]
    pub second_sentence_margin: f32,
    /// 是否跟随模型清单推荐的 `second_sentence_margin`（用户显式修改 `second_sentence_margin` 时自动置为 `false`）。
    #[serde(default = "default_true")]
    pub second_sentence_margin_auto: bool,
    /// 内部一次性迁移标记：将未改动过的旧版固定默认值（`beam_width = 5` 等）平滑迁为跟随模型推荐。
    #[serde(default)]
    pub decoding_defaults_migrated: bool,
    /// 派生只读字段：当前实际生效的束宽（由运行时结合活跃模型清单与用户配置刷新）。
    #[serde(default)]
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub effective_beam_width: usize,
    /// 派生只读字段：当前活跃模型清单声明的推荐束宽（缺省回落 `5`）。
    #[serde(default)]
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub model_recommended_beam_width: usize,
    /// 派生只读字段：当前实际生效的剪枝阈值。
    #[serde(default = "default_beam_prune_gap")]
    pub effective_beam_prune_gap: f32,
    /// 派生只读字段：当前实际生效的第二整句展示分差上限。
    #[serde(default = "default_second_margin")]
    pub effective_second_sentence_margin: f32,
    #[serde(default = "default_max_words")]
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub max_word_candidates: usize,
    #[serde(default = "default_true")]
    pub partial_completion_enabled: bool,
    /// 是否启用全拼简码与简全混拼词图还音（仅影响全拼方案）
    #[serde(default = "default_true")]
    pub abbr_pinyin_enabled: bool,
    #[serde(default = "default_sentence_cycle_key")]
    #[cfg_attr(feature = "ts-export", ts(type = "\"tab\" | \"grave\" | \"off\""))]
    pub sentence_cycle_key: String,
    #[serde(default = "default_true")]
    pub sentence_cycle_diff_badge: bool,
    #[serde(default = "default_sentence_cycle_hint_margin")]
    pub sentence_cycle_hint_margin: f32,
    #[serde(default = "default_sentence_cycle_hint_delay_ms")]
    pub sentence_cycle_hint_delay_ms: u32,
    /// 是否启用繁体中文实时输出（基于内嵌 OpenCC s2t 映射表）
    #[serde(default)]
    pub traditional_chinese: bool,
    /// 高频标点一键顶屏总开关
    #[serde(default = "default_true")]
    pub punct_auto_commit: bool,
    /// 允许一键顶屏的 ASCII 标点集合
    #[serde(default = "default_punct_auto_commit_keys")]
    pub punct_auto_commit_keys: Vec<String>,
    /// 数字 0–9 后紧跟 `.` 或 `:` 时是否自动输出半角标点（如 `3.14`、`12:30`，默认开启）
    #[serde(default = "default_true")]
    pub smart_number_punct: bool,
    /// 是否保留 `,`/`.` 作为候选翻页键（关闭时由 `-`/`=` 翻页，释放 `,`/`.` 顶屏）
    #[serde(default)]
    pub comma_period_paging: bool,
    /// `[`/`]` 以词定字开关
    #[serde(default = "default_true")]
    pub select_char_brackets: bool,
    /// 中文标点态下 `{`/`}`（`Shift+[` / `Shift+]`）的映射样式：`corner`（「」）、`double_corner`（『』）或 `halfwidth`（{}）
    #[serde(default)]
    pub brace_punct_mode: BracePunctMode,
    /// 候选导航模式：`horizontal`（左右选词）| `vertical`（上下选词，左右移光标）
    #[serde(default = "default_candidate_nav_mode")]
    #[cfg_attr(feature = "ts-export", ts(type = "\"horizontal\" | \"vertical\""))]
    pub candidate_nav_mode: String,
    /// 候选栏每页显示的候选词个数（范围 `3..=9`，默认 `7`）
    #[serde(default = "default_candidate_page_size")]
    #[cfg_attr(feature = "ts-export", ts(type = "number"))]
    pub candidate_page_size: usize,
    /// 是否在宿主文本框内显示行内预编辑（关闭时固定在悬浮候选窗内展示，候选框不随打字移动）
    #[serde(default)]
    pub inline_preedit: bool,
    /// 是否为神经预测候选词绘制底线下划线标识（默认开启）
    #[serde(default = "default_true")]
    pub candidate_underline: bool,
    #[serde(default)]
    pub tools_enabled: ToolsConfig,
    #[serde(default = "default_true")]
    pub stats_enabled: bool,
    /// 是否启用本地用户输入习惯学习（仅保存于本机私有库，绝不联网；开启隐私模式时自动暂停读写）
    #[serde(default = "default_true")]
    pub learning_enabled: bool,
    /// 是否启用前文上下文消歧（纯内存、零落盘；关闭或开启隐私模式时立即擦除全部前文缓冲与热 KV 槽）
    #[serde(default = "default_true")]
    pub context_disambiguation_enabled: bool,
    /// 全局隐私模式（严格无痕 ZDR）：开启后照常提供中文输入，但不读不写学习库、不写统计、清空并绕过跨会话缓存
    #[serde(default)]
    pub privacy_mode: bool,
    /// 是否按应用自动学习初始中英文模式（仅记录零明文纯数值倾向，开启隐私模式时自动暂停读写）
    #[serde(default = "default_true")]
    pub auto_app_mode_enabled: bool,
    /// 按应用手动钉选初始中英文模式（`app_id -> "zh" | "en"`，优先级高于自动学习且不被清除学习记录删除）
    #[serde(default)]
    #[cfg_attr(feature = "ts-export", ts(type = "Record<string, \"zh\" | \"en\">"))]
    pub app_mode_overrides: BTreeMap<String, String>,
    /// 隐私直通应用列表（如密码管理器）：在这些应用内完全跳过输入法引擎、直接透传英文且零统计。
    #[serde(default)]
    pub excluded_apps: Vec<String>,
    /// 仅排除统计的应用列表：照常提供中文输入，仅在这些应用内暂停本地零明文打字计数。
    #[serde(default)]
    pub stats_excluded_apps: Vec<String>,
    /// 派生只读标志：当前输入方案是否将分号 `;` 用作编码字母（由运行时自动刷新，供前端参考）
    #[serde(default)]
    pub scheme_uses_semicolon: bool,
    /// 派生只读标志：加密输入诊断语料采集当前是否处于激活态（仅当开启、非隐私模式且公钥与知情确认有效时为 `true`）
    #[serde(default)]
    pub trace_capture_active: bool,
    /// 加密输入诊断语料采集配置（默认关闭，仅存公钥与拦截词，绝不存私钥）。
    #[serde(default)]
    pub trace_capture: TraceCaptureConfig,
    /// 已启用的官方扩展词库包（OLP）ID 列表（顺序即叠加优先级，越靠前优先级越高）。
    #[serde(default)]
    pub enabled_lexicon_packs: Vec<String>,
    /// 已启用的官方规则包（ORP）ID 列表（顺序即执行优先级，越靠前优先级越高）。
    #[serde(default)]
    pub enabled_rule_packs: Vec<String>,
    /// 官方规则包（ORP）按 `rule_id -> setting_key -> value` 持久化的自定义参数覆盖。
    #[serde(default)]
    #[cfg_attr(
        feature = "ts-export",
        ts(type = "Record<string, Record<string, unknown>>")
    )]
    pub rule_pack_settings: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
    /// 在线更新与遥测用户偏好（`otoha-runtime` 仅存储不联网，由 `otohactl` 消费）。
    #[serde(default)]
    pub updater: UpdaterConfig,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            active_model_id: String::new(),
            inference_backend: default_inference_backend(),
            effective_inference_backend: String::new(),
            input_scheme: default_input_scheme(),
            fuzzy_pinyin: FuzzyPinyinConfig::default(),
            beam_width: default_beam_width(),
            beam_prune_gap: default_beam_prune_gap(),
            beam_prune_gap_auto: true,
            max_segmentation_paths: default_max_seg_paths(),
            second_sentence_margin: default_second_margin(),
            second_sentence_margin_auto: true,
            decoding_defaults_migrated: true,
            effective_beam_width: 5,
            model_recommended_beam_width: 5,
            effective_beam_prune_gap: default_beam_prune_gap(),
            effective_second_sentence_margin: default_second_margin(),
            max_word_candidates: default_max_words(),
            partial_completion_enabled: true,
            abbr_pinyin_enabled: true,
            sentence_cycle_key: default_sentence_cycle_key(),
            sentence_cycle_diff_badge: true,
            sentence_cycle_hint_margin: default_sentence_cycle_hint_margin(),
            sentence_cycle_hint_delay_ms: default_sentence_cycle_hint_delay_ms(),
            traditional_chinese: false,
            punct_auto_commit: true,
            punct_auto_commit_keys: default_punct_auto_commit_keys(),
            smart_number_punct: true,
            comma_period_paging: false,
            select_char_brackets: true,
            brace_punct_mode: BracePunctMode::default(),
            candidate_nav_mode: default_candidate_nav_mode(),
            candidate_page_size: default_candidate_page_size(),
            inline_preedit: false,
            candidate_underline: true,
            tools_enabled: ToolsConfig::default(),
            stats_enabled: true,
            learning_enabled: true,
            context_disambiguation_enabled: true,
            privacy_mode: false,
            auto_app_mode_enabled: true,
            app_mode_overrides: BTreeMap::new(),
            excluded_apps: Vec::new(),
            stats_excluded_apps: Vec::new(),
            scheme_uses_semicolon: false,
            trace_capture_active: false,
            trace_capture: TraceCaptureConfig::default(),
            enabled_lexicon_packs: Vec::new(),
            enabled_rule_packs: Vec::new(),
            rule_pack_settings: BTreeMap::new(),
            updater: UpdaterConfig::default(),
        }
    }
}

/// 归一化神经推理后端配置（仅保留 `"native"` 与 `"ort"`，默认 `"native"`）。
pub fn normalize_inference_backend(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ort" => "ort".into(),
        _ => default_inference_backend(),
    }
}

/// 归一化输入方案 ID。
pub fn normalize_input_scheme(raw: &str) -> String {
    let s = raw.trim().to_ascii_lowercase();
    match s.as_str() {
        "full_pinyin" | "rime_ice" | "otoha_rime_ice" | "pinyin" => "full_pinyin".into(),
        "flypy" | "double_pinyin_flypy" | "otoha_double_pinyin_flypy" => "flypy".into(),
        "zrm" | "double_pinyin" | "ziranma" => "zrm".into(),
        "mspy" | "double_pinyin_mspy" => "mspy".into(),
        "sogou" | "double_pinyin_sogou" => "sogou".into(),
        "abc" | "double_pinyin_abc" => "abc".into(),
        "ziguang" | "double_pinyin_ziguang" => "ziguang".into(),
        "jiajia" | "double_pinyin_jiajia" => "jiajia".into(),
        "custom" => "custom".into(),
        _ => default_input_scheme(),
    }
}

impl RuntimeConfig {
    /// 对所有参数进行合法范围钳制与归一化。
    pub fn sanitize(&mut self) {
        self.inference_backend = normalize_inference_backend(&self.inference_backend);
        self.input_scheme = normalize_input_scheme(&self.input_scheme);
        self.beam_width = self.beam_width.min(16);
        if !self.beam_prune_gap.is_finite() {
            self.beam_prune_gap = default_beam_prune_gap();
        }
        self.beam_prune_gap = self.beam_prune_gap.clamp(0.0, 12.0);
        self.max_segmentation_paths = self.max_segmentation_paths.clamp(1, 4);
        if !self.second_sentence_margin.is_finite() {
            self.second_sentence_margin = default_second_margin();
        }
        self.second_sentence_margin = self.second_sentence_margin.clamp(0.0, 3.0);
        self.max_word_candidates = self.max_word_candidates.clamp(0, 8);
        let cycle_key = self.sentence_cycle_key.trim().to_ascii_lowercase();
        self.sentence_cycle_key = match cycle_key.as_str() {
            "tab" | "grave" | "off" => cycle_key,
            _ => default_sentence_cycle_key(),
        };
        if !self.sentence_cycle_hint_margin.is_finite() {
            self.sentence_cycle_hint_margin = default_sentence_cycle_hint_margin();
        }
        self.sentence_cycle_hint_margin = self.sentence_cycle_hint_margin.clamp(0.0, 3.0);
        self.sentence_cycle_hint_delay_ms = self.sentence_cycle_hint_delay_ms.clamp(0, 2000);
        let nav = self.candidate_nav_mode.trim().to_ascii_lowercase();
        self.candidate_nav_mode = match nav.as_str() {
            "horizontal" | "vertical" => nav,
            _ => default_candidate_nav_mode(),
        };
        self.candidate_page_size = self.candidate_page_size.clamp(3, 9);
        let allowed_puncts = [",", ".", ";", ":", "!", "?", "\\", "^"];
        let mut kept_puncts = Vec::new();
        for k in &self.punct_auto_commit_keys {
            let t = k.trim();
            if allowed_puncts.contains(&t) && !kept_puncts.iter().any(|x: &String| x == t) {
                kept_puncts.push(t.to_owned());
            }
        }
        self.punct_auto_commit_keys = kept_puncts;
        let dedup: BTreeSet<String> = self
            .excluded_apps
            .drain(..)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
            .take(512)
            .collect();
        self.excluded_apps = dedup.into_iter().collect();
        let stats_dedup: BTreeSet<String> = self
            .stats_excluded_apps
            .drain(..)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
            .take(512)
            .collect();
        self.stats_excluded_apps = stats_dedup.into_iter().collect();
        let cleaned_overrides: BTreeMap<String, String> = self
            .app_mode_overrides
            .iter()
            .filter_map(|(k, v)| {
                let app = k.trim();
                let mode = v.trim().to_ascii_lowercase();
                if app.is_empty() || app.len() > 128 || app.chars().any(char::is_control) {
                    return None;
                }
                match mode.as_str() {
                    "zh" | "en" => Some((app.to_owned(), mode)),
                    _ => None,
                }
            })
            .take(512)
            .collect();
        self.app_mode_overrides = cleaned_overrides;
        self.trace_capture.sanitize();
        self.trace_capture_active = self.compute_trace_capture_active();
        let sanitize_pack_ids = |items: &mut Vec<String>| {
            let mut out: Vec<String> = Vec::new();
            for raw in items.drain(..) {
                let s = raw.trim().to_owned();
                let ok = (2..=64).contains(&s.len())
                    && s.as_bytes()[0].is_ascii_lowercase().then_some(()).or_else(|| {
                        s.as_bytes()[0].is_ascii_digit().then_some(())
                    }).is_some()
                    && s.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
                    && !s.ends_with('.')
                    && !s.contains("..");
                if ok && !out.iter().any(|x| x == &s) && out.len() < 64 {
                    out.push(s);
                }
            }
            *items = out;
        };
        sanitize_pack_ids(&mut self.enabled_lexicon_packs);
        sanitize_pack_ids(&mut self.enabled_rule_packs);
        self.rule_pack_settings.retain(|rid, kv| {
            let ok = (2..=64).contains(&rid.len())
                && !rid.contains("..")
                && rid.bytes().all(|b| {
                    b.is_ascii_lowercase()
                        || b.is_ascii_digit()
                        || matches!(b, b'.' | b'_' | b'-')
                });
            if !ok {
                return false;
            }
            kv.retain(|k, _| {
                !k.is_empty()
                    && k.len() <= 32
                    && k.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            });
            !kv.is_empty()
        });
        self.updater.sanitize();
    }

    /// 将 `ConfigPatch` 增量应用到当前配置并执行合法性归一化。
    pub fn apply_patch(&mut self, patch: ConfigPatch) {
        self.migrate_legacy_decoding_defaults();
        if let Some(v) = patch.enabled {
            self.enabled = v;
        }
        if let Some(v) = patch.inference_backend {
            self.inference_backend = v;
        }
        if let Some(v) = patch.input_scheme {
            self.input_scheme = v;
        }
        if let Some(v) = patch.fuzzy_pinyin {
            self.fuzzy_pinyin = v;
        }
        if let Some(v) = patch.beam_width {
            self.beam_width = v;
        }
        if let Some(v) = patch.beam_prune_gap {
            self.beam_prune_gap = v;
            self.beam_prune_gap_auto = false;
        }
        if let Some(v) = patch.beam_prune_gap_auto {
            self.beam_prune_gap_auto = v;
        }
        if let Some(v) = patch.max_segmentation_paths {
            self.max_segmentation_paths = v;
        }
        if let Some(v) = patch.second_sentence_margin {
            self.second_sentence_margin = v;
            self.second_sentence_margin_auto = false;
        }
        if let Some(v) = patch.second_sentence_margin_auto {
            self.second_sentence_margin_auto = v;
        }
        if let Some(v) = patch.max_word_candidates {
            self.max_word_candidates = v;
        }
        if let Some(v) = patch.partial_completion_enabled {
            self.partial_completion_enabled = v;
        }
        if let Some(v) = patch.abbr_pinyin_enabled {
            self.abbr_pinyin_enabled = v;
        }
        if let Some(v) = patch.sentence_cycle_key {
            self.sentence_cycle_key = v;
        }
        if let Some(v) = patch.sentence_cycle_diff_badge {
            self.sentence_cycle_diff_badge = v;
        }
        if let Some(v) = patch.sentence_cycle_hint_margin {
            self.sentence_cycle_hint_margin = v;
        }
        if let Some(v) = patch.sentence_cycle_hint_delay_ms {
            self.sentence_cycle_hint_delay_ms = v;
        }
        if let Some(v) = patch.traditional_chinese {
            self.traditional_chinese = v;
        }
        if let Some(v) = patch.punct_auto_commit {
            self.punct_auto_commit = v;
        }
        if let Some(v) = patch.punct_auto_commit_keys {
            self.punct_auto_commit_keys = v;
        }
        if let Some(v) = patch.smart_number_punct {
            self.smart_number_punct = v;
        }
        if let Some(v) = patch.comma_period_paging {
            self.comma_period_paging = v;
        }
        if let Some(v) = patch.select_char_brackets {
            self.select_char_brackets = v;
        }
        if let Some(v) = patch.brace_punct_mode {
            self.brace_punct_mode = v;
        }
        if let Some(v) = patch.candidate_nav_mode {
            self.candidate_nav_mode = v;
        }
        if let Some(v) = patch.candidate_page_size {
            self.candidate_page_size = v;
        }
        if let Some(v) = patch.inline_preedit {
            self.inline_preedit = v;
        }
        if let Some(v) = patch.candidate_underline {
            self.candidate_underline = v;
        }
        if let Some(v) = patch.tools_enabled {
            self.tools_enabled = v;
        }
        if let Some(v) = patch.stats_enabled {
            self.stats_enabled = v;
        }
        if let Some(v) = patch.learning_enabled {
            self.learning_enabled = v;
        }
        if let Some(v) = patch.context_disambiguation_enabled {
            self.context_disambiguation_enabled = v;
        }
        if let Some(v) = patch.privacy_mode {
            self.privacy_mode = v;
        }
        if let Some(v) = patch.auto_app_mode_enabled {
            self.auto_app_mode_enabled = v;
        }
        if let Some(v) = patch.app_mode_overrides {
            self.app_mode_overrides = v;
        }
        if let Some(v) = patch.excluded_apps {
            self.excluded_apps = v;
        }
        if let Some(v) = patch.stats_excluded_apps {
            self.stats_excluded_apps = v;
        }
        if let Some(tc) = patch.trace_capture {
            self.trace_capture.apply_patch(tc);
        }
        if let Some(v) = patch.enabled_lexicon_packs {
            self.enabled_lexicon_packs = v;
        }
        if let Some(v) = patch.enabled_rule_packs {
            self.enabled_rule_packs = v;
        }
        if let Some(v) = patch.rule_pack_settings {
            for (rid, kv) in v {
                if kv.is_empty() {
                    self.rule_pack_settings.remove(&rid);
                } else {
                    self.rule_pack_settings.insert(rid, kv);
                }
            }
        }
        if let Some(u) = patch.updater {
            self.updater.apply_patch(u);
        }
        self.sanitize();
    }

    /// 对未执行过解码默认值迁移的旧版 `config.json`，把未改动过的旧固定默认值平滑迁为自动跟随模型推荐。
    pub fn migrate_legacy_decoding_defaults(&mut self) {
        if self.decoding_defaults_migrated {
            return;
        }
        if self.beam_width == 5 {
            self.beam_width = 0;
        }
        self.beam_prune_gap_auto = (self.beam_prune_gap - default_beam_prune_gap()).abs() < 1e-4;
        self.second_sentence_margin_auto =
            (self.second_sentence_margin - default_second_margin()).abs() < 1e-4;
        self.decoding_defaults_migrated = true;
    }

    /// 判断当前是否允许读写本地用户输入习惯（开启全局隐私模式时强制停用）。
    pub fn learning_active(&self) -> bool {
        self.learning_enabled && !self.privacy_mode
    }

    /// 判断当前是否允许采集与使用前文上下文消歧（开启全局隐私模式时强制停用）。
    pub fn context_disambiguation_active(&self) -> bool {
        self.context_disambiguation_enabled && !self.privacy_mode
    }

    /// 判断当前是否允许读写按应用自动中英文模式学习统计（开启全局隐私模式时强制停用）。
    pub fn auto_app_mode_active(&self) -> bool {
        self.auto_app_mode_enabled && !self.privacy_mode
    }

    /// 读取指定应用的手动钉选初始模式（`"zh"` 或 `"en"`）；优先精确匹配，其次忽略大小写/Windows `.exe`/macOS Bundle 尾段匹配。
    pub fn app_mode_override(&self, app: &str) -> Option<&str> {
        let trimmed = app.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(exact) = self.app_mode_overrides.get(trimmed) {
            return Some(exact.as_str());
        }
        self.app_mode_overrides
            .iter()
            .find(|(rule, _)| app_id_matches(rule, trimmed))
            .map(|(_, mode)| mode.as_str())
    }

    /// 判断当前是否允许写入本地零明文打字统计（开启全局隐私模式时强制停用）。
    pub fn stats_active(&self) -> bool {
        self.stats_enabled && !self.privacy_mode
    }

    /// 计算加密输入诊断语料采集当前是否真正激活（开启总开关、非隐私模式、公钥指纹已校验且已签署当前清单版本）。
    pub fn compute_trace_capture_active(&self) -> bool {
        self.enabled
            && !self.privacy_mode
            && self.trace_capture.enabled
            && !self.trace_capture.recipient_fingerprint.is_empty()
            && !self.trace_capture.recipient_public_key.is_empty()
            && self.trace_capture.consent_manifest_version == TRACE_CONSENT_MANIFEST_VERSION
            && self.trace_capture.consented_at.is_some()
    }

    /// 返回当前是否处于激活态的加密输入诊断语料采集。
    pub fn trace_capture_active(&self) -> bool {
        self.compute_trace_capture_active()
    }

    /// 生成面向输入法前端热路径的脱敏配置副本：剥离公钥正文与用户隐私敏感词列表，仅保留布尔标志。
    pub fn redacted_for_frontend(&self) -> Self {
        let mut out = self.clone();
        out.trace_capture_active = self.compute_trace_capture_active();
        out.trace_capture.recipient_public_key.clear();
        out.trace_capture.blocked_keywords.clear();
        out
    }

    /// 判断应用是否属于「隐私直通应用」（完全禁用输入法与统计）。
    pub fn is_excluded(&self, app: &str) -> bool {
        let trimmed = app.trim();
        !trimmed.is_empty()
            && self
                .excluded_apps
                .iter()
                .any(|rule| app_id_matches(rule, trimmed))
    }

    /// 判断应用是否需要跳过本地打字统计（包含隐私直通应用与仅排除统计应用）。
    pub fn is_stats_excluded(&self, app: &str) -> bool {
        let trimmed = app.trim();
        !trimmed.is_empty()
            && (self.is_excluded(trimmed)
                || self
                    .stats_excluded_apps
                    .iter()
                    .any(|rule| app_id_matches(rule, trimmed)))
    }
}

/// 跨平台应用标识归一化匹配（忽略 ASCII 大小写，兼容 Windows `.exe` 后缀与 macOS Bundle ID 末尾段）。
pub fn app_id_matches(rule: &str, app: &str) -> bool {
    let r = rule.trim();
    let a = app.trim();
    if r.is_empty() || a.is_empty() {
        return false;
    }
    if r.eq_ignore_ascii_case(a) {
        return true;
    }
    fn strip_exe(s: &str) -> &str {
        if s.len() > 4
            && s.is_char_boundary(s.len() - 4)
            && s[s.len() - 4..].eq_ignore_ascii_case(".exe")
        {
            &s[..s.len() - 4]
        } else {
            s
        }
    }
    let r_base = strip_exe(r);
    let a_base = strip_exe(a);
    if !r_base.is_empty() && r_base.eq_ignore_ascii_case(a_base) {
        return true;
    }
    if !r.contains('.')
        && let Some((_, tail)) = a.rsplit_once('.')
        && !tail.is_empty()
        && r_base.eq_ignore_ascii_case(strip_exe(tail))
    {
        return true;
    }
    false
}

/// 增量配置补丁（仅更新非 `None` 字段）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-export", derive(ts_rs::TS))]
pub struct ConfigPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub inference_backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub input_scheme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub fuzzy_pinyin: Option<FuzzyPinyinConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional, type = "number"))]
    pub beam_width: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub beam_prune_gap: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub beam_prune_gap_auto: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional, type = "number"))]
    pub max_segmentation_paths: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub second_sentence_margin: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub second_sentence_margin_auto: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional, type = "number"))]
    pub max_word_candidates: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub partial_completion_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub abbr_pinyin_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional, type = "\"tab\" | \"grave\" | \"off\""))]
    pub sentence_cycle_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub sentence_cycle_diff_badge: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub sentence_cycle_hint_margin: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub sentence_cycle_hint_delay_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub traditional_chinese: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub punct_auto_commit: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub punct_auto_commit_keys: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub smart_number_punct: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub comma_period_paging: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub select_char_brackets: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub brace_punct_mode: Option<BracePunctMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional, type = "\"horizontal\" | \"vertical\""))]
    pub candidate_nav_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional, type = "number"))]
    pub candidate_page_size: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub inline_preedit: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub candidate_underline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub tools_enabled: Option<ToolsConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub stats_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub learning_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub context_disambiguation_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub privacy_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub auto_app_mode_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional, type = "Record<string, \"zh\" | \"en\">"))]
    pub app_mode_overrides: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub excluded_apps: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub stats_excluded_apps: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub trace_capture: Option<TraceCaptureConfigPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub enabled_lexicon_packs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub enabled_rule_packs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "ts-export",
        ts(optional, type = "Record<string, Record<string, unknown>>")
    )]
    pub rule_pack_settings: Option<BTreeMap<String, BTreeMap<String, serde_json::Value>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-export", ts(optional))]
    pub updater: Option<UpdaterConfigPatch>,
}
