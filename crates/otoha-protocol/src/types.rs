//! 跨进程共享配置、输入方案与用户短语数据结构。
//!
//! 许可证：GPL-3.0-or-later
//! 作为 `otoha-runtime` 与 `otoha-studio` 的单一数据事实来源。

use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet};

fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

fn default_true() -> bool {
    true
}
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
fn default_candidate_nav_mode() -> String {
    "horizontal".to_owned()
}
fn default_candidate_page_size() -> usize {
    7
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

/// Rust 原生快捷输入工具开关。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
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
}

impl Default for ToolsConfig {
    fn default() -> Self {
        Self {
            datetime: true,
            uuid: true,
            calculator: true,
            unicode: true,
            emoji: true,
        }
    }
}

/// 在线更新与遥测用户偏好（持久化于主配置 `config.json` 的 `updater` 字段）。
///
/// 仅保存用户可编辑的声明式偏好（纯数据，零网络依赖）：`otoha-runtime` 仅负责原子存储与归一化，
/// 实际网络请求、目录验签与定时检查全部由 `otohactl` 负责。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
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
    /// 模型自动更新范围：`"preferred"`（跟随官方首选）或 `"current_track"`（跟随当前轨道推荐）。
    #[serde(default = "default_model_update_scope")]
    pub model_update_scope: String,
    /// Windows 端检测到首选程序更新时是否后台预下载安装包（非 Windows 强制 `false`）。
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
pub struct UpdaterConfigPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent_decided: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_check_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_update_model: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_update_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_download_app_update: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub pinned_model_id: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub custom_endpoint: Option<Option<String>>,
}

/// 完整运行时配置（持久化至 `~/.config/otoha/config.json`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RuntimeConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub active_model_id: String,
    /// 当前活跃输入方案：`full_pinyin` | `flypy` | `zrm` | `mspy` | `sogou` | `abc` | `ziguang` | `jiajia` | `custom`
    #[serde(default = "default_input_scheme")]
    pub input_scheme: String,
    #[serde(default)]
    pub fuzzy_pinyin: FuzzyPinyinConfig,
    /// 束搜索宽度：`0` 表示自动跟随当前模型清单推荐值（清单缺省时回落 `5`），`1..=16` 为用户手动覆写。
    #[serde(default = "default_beam_width")]
    pub beam_width: usize,
    /// 自适应 Beam 剪枝阈值（nats；`0.0` 表示关闭，推荐 `5.5`）：非末步时裁剪落后最优路径超过该阈值的分支。
    #[serde(default = "default_beam_prune_gap")]
    pub beam_prune_gap: f32,
    /// 是否跟随模型清单推荐的 `beam_prune_gap`（用户显式修改 `beam_prune_gap` 时自动置为 `false`）。
    #[serde(default = "default_true")]
    pub beam_prune_gap_auto: bool,
    #[serde(default = "default_max_seg_paths")]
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
    pub effective_beam_width: usize,
    /// 派生只读字段：当前活跃模型清单声明的推荐束宽（缺省回落 `5`）。
    #[serde(default)]
    pub model_recommended_beam_width: usize,
    /// 派生只读字段：当前实际生效的剪枝阈值。
    #[serde(default = "default_beam_prune_gap")]
    pub effective_beam_prune_gap: f32,
    /// 派生只读字段：当前实际生效的第二整句展示分差上限。
    #[serde(default = "default_second_margin")]
    pub effective_second_sentence_margin: f32,
    #[serde(default = "default_max_words")]
    pub max_word_candidates: usize,
    #[serde(default = "default_true")]
    pub partial_completion_enabled: bool,
    /// 是否启用全拼简码与简全混拼词图还音（仅影响全拼方案）
    #[serde(default = "default_true")]
    pub abbr_pinyin_enabled: bool,
    #[serde(default = "default_sentence_cycle_key")]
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
    /// 候选导航模式：`horizontal`（左右选词）| `vertical`（上下选词，左右移光标）
    #[serde(default = "default_candidate_nav_mode")]
    pub candidate_nav_mode: String,
    /// 候选栏每页显示的候选词个数（范围 `3..=9`，默认 `7`）
    #[serde(default = "default_candidate_page_size")]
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
    /// 全局隐私模式（严格无痕 ZDR）：开启后照常提供中文输入，但不读不写学习库、不写统计、清空并绕过跨会话缓存
    #[serde(default)]
    pub privacy_mode: bool,
    /// 是否按应用自动学习初始中英文模式（仅记录零明文纯数值倾向，开启隐私模式时自动暂停读写）
    #[serde(default = "default_true")]
    pub auto_app_mode_enabled: bool,
    /// 按应用手动钉选初始中英文模式（`app_id -> "zh" | "en"`，优先级高于自动学习且不被清除学习记录删除）
    #[serde(default)]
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
    /// 在线更新与遥测用户偏好（`otoha-runtime` 仅存储不联网，由 `otohactl` 消费）。
    #[serde(default)]
    pub updater: UpdaterConfig,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            active_model_id: String::new(),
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
            candidate_nav_mode: default_candidate_nav_mode(),
            candidate_page_size: default_candidate_page_size(),
            inline_preedit: false,
            candidate_underline: true,
            tools_enabled: ToolsConfig::default(),
            stats_enabled: true,
            learning_enabled: true,
            privacy_mode: false,
            auto_app_mode_enabled: true,
            app_mode_overrides: BTreeMap::new(),
            excluded_apps: Vec::new(),
            stats_excluded_apps: Vec::new(),
            scheme_uses_semicolon: false,
            updater: UpdaterConfig::default(),
        }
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
        self.updater.sanitize();
    }

    /// 将 `ConfigPatch` 增量应用到当前配置并执行合法性归一化。
    pub fn apply_patch(&mut self, patch: ConfigPatch) {
        self.migrate_legacy_decoding_defaults();
        if let Some(v) = patch.enabled {
            self.enabled = v;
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
pub struct ConfigPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_scheme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuzzy_pinyin: Option<FuzzyPinyinConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beam_width: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beam_prune_gap: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beam_prune_gap_auto: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_segmentation_paths: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_sentence_margin: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_sentence_margin_auto: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_word_candidates: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial_completion_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abbr_pinyin_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentence_cycle_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentence_cycle_diff_badge: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentence_cycle_hint_margin: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentence_cycle_hint_delay_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traditional_chinese: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub punct_auto_commit: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub punct_auto_commit_keys: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smart_number_punct: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comma_period_paging: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub select_char_brackets: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_nav_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_page_size: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_preedit: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_underline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools_enabled: Option<ToolsConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learning_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub privacy_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_app_mode_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_mode_overrides: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excluded_apps: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats_excluded_apps: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updater: Option<UpdaterConfigPatch>,
}


fn default_required_count() -> u64 {
    2
}

/// 单条自动学习词条摘要（供 Studio 与 `otohactl learning list` 展示与管理）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LearnedEntry {
    pub pinyin_key: String,
    pub word: String,
    pub abbr_key: String,
    pub explicit_count: u64,
    pub default_count: u64,
    #[serde(default = "default_required_count")]
    pub required_count: u64,
    #[serde(default)]
    pub reject_count: u64,
    #[serde(default)]
    pub consecutive_rejects: u64,
    /// 当前生效阶段：`observing`（待二次/三次确认）或 `active`（已毕业参与整句融合）。
    #[serde(default)]
    pub stage: String,
    pub origin: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 单条按应用初始中英文模式学习与手动钉选摘要（供 Studio 与 `otohactl` 展示管理，零明文）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppModeEntry {
    pub app: String,
    pub zh_score: f64,
    pub en_score: f64,
    pub en_ratio: f64,
    /// 自动学习倾向：`"en"`、`"zh"` 或 `"neutral"`（样本不足）。
    pub learned_mode: String,
    /// 用户手动钉选覆盖：`"zh"`、`"en"` 或 `None`（跟随自动）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub override_mode: Option<String>,
    /// 综合生效初始模式：`"zh"` 或 `"en"`。
    pub effective_mode: String,
    pub updated_at: i64,
}

/// 用户习惯学习与全局隐私模式状态摘要。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LearningStatus {
    pub learning_enabled: bool,
    pub privacy_mode: bool,
    pub db_exists: bool,
    pub db_bytes: u64,
    pub phrase_count: u64,
    #[serde(default)]
    pub active_count: u64,
    #[serde(default)]
    pub observing_count: u64,
    pub bigram_count: u64,
    pub tombstone_count: u64,
    pub db_path: String,
}

/// 单条用户自定义短语配置。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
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

fn default_weight() -> i32 {
    100
}

/// 零声母编码规则分类。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ZeroInitialMode {
    /// 小鹤 / 自然码风格：单字母双写（aa/ee/oo），双字母原样兼首字母+韵母键，三字母首字母+韵母键
    FlypyZrm,
    /// 微软 / 搜狗 / 拼音加加风格：`o + 韵母键`（同时允许 a/e 开头音节双写或首字母+韵母键）
    OOrSelfPrefix,
    /// 智能 ABC / 紫光风格：统一固定以 `o + 韵母键` 引导
    FixedO,
}

/// 声明式双拼键位定义（内置方案与用户自定义方案共用同一结构）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DoublePinyinDef {
    pub id: String,
    pub name: String,
    pub description: String,
    pub zero_initial_mode: ZeroInitialMode,
    /// 特殊三声母映射键（小写 ASCII，如 sh->u, ch->i, zh->v）
    pub sh_key: char,
    pub ch_key: char,
    pub zh_key: char,
    /// 韵母 -> 按键列表（支持单个韵母对应主/副键，例如微软双拼 ve 同时支持 t 和 v）
    pub finals: BTreeMap<String, Vec<char>>,
}

/// 导出给 Otoha Studio 键位速查图的单键展示信息。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyCapMeta {
    pub key: String,
    pub initial: String,
    pub finals: Vec<String>,
}

/// 导出给 Studio 与托盘的方案元信息。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchemeMeta {
    pub id: String,
    pub name: String,
    pub kind: String, // "full_pinyin" | "double_pinyin"
    pub description: String,
    pub uses_semicolon: bool,
    pub zero_initial_hint: String,
    pub keymap: Vec<KeyCapMeta>,
}


impl DoublePinyinDef {
    /// 判断该双拼方案是否将分号 `;` 用作韵母编码键。
    pub fn uses_semicolon(&self) -> bool {
        self.finals.values().any(|ks| ks.contains(&';'))
    }

    /// 导出给前端键位图使用的 26/27 键展示数组。
    pub fn to_scheme_meta(&self) -> SchemeMeta {
        let mut keys: Vec<char> = ('a'..='z').collect();
        if self.uses_semicolon() {
            keys.push(';');
        }
        let mut keymap = Vec::with_capacity(keys.len());
        for k in keys {
            let initial = if k == self.zh_key {
                "zh".to_owned()
            } else if k == self.ch_key {
                "ch".to_owned()
            } else if k == self.sh_key {
                "sh".to_owned()
            } else if !matches!(k, 'a' | 'e' | 'i' | 'o' | 'u' | 'v' | ';') {
                k.to_string()
            } else {
                String::new()
            };
            let mut finals = Vec::new();
            for (fin, mapped) in &self.finals {
                if mapped.contains(&k) && fin != "ue" {
                    // 界面展示用 üe 替代 ve，更直观
                    let disp = match fin.as_str() {
                        "v" => "ü",
                        "ve" => "üe",
                        other => other,
                    };
                    if !finals.iter().any(|x| x == disp) {
                        finals.push(disp.to_owned());
                    }
                }
            }
            finals.sort();
            keymap.push(KeyCapMeta {
                key: k.to_string(),
                initial,
                finals,
            });
        }
        let zero_hint = match self.zero_initial_mode {
            ZeroInitialMode::FlypyZrm => "零声母：单字母双写（aa/oo/ee），双字母原样，三字母首字母+韵母键",
            ZeroInitialMode::OOrSelfPrefix => "零声母：o 引导 + 韵母键（a/e 开头亦兼容首字母引导）",
            ZeroInitialMode::FixedO => "零声母：统一固定 o 引导 + 韵母键",
        };
        SchemeMeta {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: "double_pinyin".into(),
            description: self.description.clone(),
            uses_semicolon: self.uses_semicolon(),
            zero_initial_hint: zero_hint.into(),
            keymap,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_config_ignores_removed_short_lexicon_fields() {
        // 兼容旧版遗留字段（如已移除的 classic_short_lexicon_*）反序列化不报错
        let mut legacy: RuntimeConfig = serde_json::from_str(
            r#"{"classic_short_lexicon_enabled":true,"classic_short_lexicon_max_chars":4,"beam_width":5,"second_sentence_margin":1.1}"#,
        )
        .unwrap();
        legacy.migrate_legacy_decoding_defaults();
        assert!(legacy.enabled);
        assert_eq!(legacy.beam_width, 0, "未改过的旧默认值 beam_width=5 应自动迁为 0（跟随模型推荐）");
        assert!(legacy.beam_prune_gap_auto);
        assert!(legacy.second_sentence_margin_auto);
        assert!(legacy.stats_excluded_apps.is_empty());

        // 用户手动改过的旧配置值（如 beam_width=4 / second_sentence_margin=0.8）必须保留
        let mut custom: RuntimeConfig = serde_json::from_str(
            r#"{"beam_width":4,"beam_prune_gap":4.0,"second_sentence_margin":0.8}"#,
        )
        .unwrap();
        custom.migrate_legacy_decoding_defaults();
        assert_eq!(custom.beam_width, 4);
        assert!(!custom.beam_prune_gap_auto);
        assert!(!custom.second_sentence_margin_auto);

        // 在旧配置上显式打补丁设置 beam_width=5 后，再次迁移不得把用户的显式选择覆盖回 0
        let mut explicit_five: RuntimeConfig = serde_json::from_str(r#"{"beam_width":5}"#).unwrap();
        explicit_five.apply_patch(ConfigPatch {
            beam_width: Some(5),
            ..Default::default()
        });
        explicit_five.migrate_legacy_decoding_defaults();
        assert_eq!(explicit_five.beam_width, 5);

        // 区分隐私直通应用（禁用输入法与统计）与仅排除统计应用（照常输入中文、仅暂停统计）
        let mut cfg = RuntimeConfig {
            excluded_apps: vec![" keepassxc ".into(), "keepassxc".into()],
            stats_excluded_apps: vec![" wechat ".into(), "wechat".into()],
            ..Default::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.excluded_apps, vec!["keepassxc"]);
        assert_eq!(cfg.stats_excluded_apps, vec!["wechat"]);
        assert!(cfg.is_excluded("keepassxc"));
        assert!(cfg.is_stats_excluded("keepassxc"));
        assert!(!cfg.is_excluded("wechat"));
        assert!(cfg.is_stats_excluded("wechat"));
    }

    #[test]
    fn updater_config_patch_distinguishes_absent_null_and_value() {
        let mut cfg = RuntimeConfig::default();
        assert!(!cfg.updater.consent_decided);
        assert!(!cfg.updater.update_check_enabled);
        assert!(!cfg.updater.telemetry_enabled);
        assert!(cfg.updater.auto_update_model);
        assert!(cfg.updater.auto_download_app_update);
        assert_eq!(cfg.updater.channel, "stable");

        // 设置更新偏好与钉选模型
        let p1: ConfigPatch = serde_json::from_str(
            r#"{
                "updater": {
                    "consent_decided": true,
                    "update_check_enabled": true,
                    "telemetry_enabled": true,
                    "pinned_model_id": "otoha-20261202y",
                    "custom_endpoint": "https://mirror.example.com/"
                }
            }"#,
        )
        .unwrap();
        cfg.apply_patch(p1);
        assert!(cfg.updater.consent_decided);
        assert!(cfg.updater.update_check_enabled);
        assert!(cfg.updater.telemetry_enabled);
        assert_eq!(cfg.updater.pinned_model_id.as_deref(), Some("otoha-20261202y"));
        assert_eq!(
            cfg.updater.custom_endpoint.as_deref(),
            Some("https://mirror.example.com")
        );

        // 省略 pinned_model_id 不应清空已钉选值
        let p2: ConfigPatch =
            serde_json::from_str(r#"{"updater":{"channel":"beta"}}"#).unwrap();
        cfg.apply_patch(p2);
        assert_eq!(cfg.updater.channel, "beta");
        assert_eq!(cfg.updater.pinned_model_id.as_deref(), Some("otoha-20261202y"));

        // 显式传 null 应清空 pinned_model_id；关闭 update_check_enabled 应联动关闭遥测
        let p3: ConfigPatch = serde_json::from_str(
            r#"{"updater":{"pinned_model_id":null,"update_check_enabled":false}}"#,
        )
        .unwrap();
        cfg.apply_patch(p3);
        assert_eq!(cfg.updater.pinned_model_id, None);
        assert!(!cfg.updater.update_check_enabled);
        assert!(!cfg.updater.telemetry_enabled);

        // 回归验证：Rust 侧构造 UpdaterConfigPatch 序列化后再反序列化，未设置的 Option<Option<String>> 不得输出 null 误清旧值
        cfg.updater.pinned_model_id = Some("otoha-pin-keep".into());
        cfg.updater.custom_endpoint = Some("https://mirror.keep.example".into());
        let rust_patch = UpdaterConfigPatch {
            channel: Some("stable".into()),
            ..Default::default()
        };
        let serialized = serde_json::to_value(&rust_patch).unwrap();
        assert!(serialized.get("pinned_model_id").is_none(), "{serialized}");
        assert!(serialized.get("custom_endpoint").is_none(), "{serialized}");
        let roundtrip: UpdaterConfigPatch = serde_json::from_value(serialized).unwrap();
        cfg.updater.apply_patch(roundtrip);
        assert_eq!(cfg.updater.pinned_model_id.as_deref(), Some("otoha-pin-keep"));
        assert_eq!(
            cfg.updater.custom_endpoint.as_deref(),
            Some("https://mirror.keep.example")
        );
    }

    #[test]
    fn learning_and_privacy_mode_defaults_and_gates() {
        let mut cfg = RuntimeConfig::default();
        assert!(cfg.learning_enabled);
        assert!(!cfg.privacy_mode);
        assert!(cfg.learning_active());
        assert!(cfg.stats_active());

        // 兼容旧版未含学习与隐私字段的配置文件
        let legacy: RuntimeConfig = serde_json::from_str("{}").unwrap();
        assert!(legacy.learning_enabled);
        assert!(!legacy.privacy_mode);
        assert!(legacy.learning_active());

        // 开启隐私模式同时压制习惯学习与本地统计，但不篡改原开关值
        let p_on: ConfigPatch = serde_json::from_str(r#"{"privacy_mode":true}"#).unwrap();
        cfg.apply_patch(p_on);
        assert!(cfg.privacy_mode);
        assert!(cfg.learning_enabled);
        assert!(cfg.stats_enabled);
        assert!(!cfg.learning_active());
        assert!(!cfg.stats_active());

        // 关闭隐私模式后自动恢复原有学习与统计状态
        let p_off: ConfigPatch = serde_json::from_str(r#"{"privacy_mode":false}"#).unwrap();
        cfg.apply_patch(p_off);
        assert!(!cfg.privacy_mode);
        assert!(cfg.learning_active());
        assert!(cfg.stats_active());

        // 仅关闭学习时不影响本地零明文统计
        let p_learn_off: ConfigPatch =
            serde_json::from_str(r#"{"learning_enabled":false}"#).unwrap();
        cfg.apply_patch(p_learn_off);
        assert!(!cfg.learning_active());
        assert!(cfg.stats_active());
    }

    #[test]
    fn app_id_matches_cross_platform_rules_and_validate_compose_rejects_overflow() {
        assert!(app_id_matches("alacritty", "Alacritty.exe"));
        assert!(app_id_matches("WindowsTerminal.exe", "windowsterminal"));
        assert!(app_id_matches("Terminal", "com.apple.Terminal"));
        assert!(app_id_matches("com.apple.Terminal", "com.apple.terminal"));
        assert!(!app_id_matches("", "konsole"));
        assert!(!app_id_matches("code", "xcode"));

        let mut cfg = RuntimeConfig {
            excluded_apps: vec!["KeePassXC".into()],
            ..Default::default()
        };
        cfg.app_mode_overrides.insert("Terminal".into(), "en".into());
        assert!(cfg.is_excluded("keepassxc.exe"));
        assert!(cfg.is_excluded("org.keepassxc.KeePassXC"));
        assert_eq!(cfg.app_mode_override("com.apple.Terminal"), Some("en"));

        let bad_req = crate::messages::ComposeRequest {
            version: crate::VERSION,
            session: 1,
            request: 1,
            raw: "nihao".into(),
            seg_start: usize::MAX,
            confirmed: String::new(),
            full_raw: "nihao".into(),
            scheme: None,
            app: None,
            cycle_index: 0,
            allow_hint: false,
            client_config_version: 0,
        };
        assert!(crate::messages::validate_compose(&bad_req).is_err());
    }
}

