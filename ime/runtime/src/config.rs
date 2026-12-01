//! OtohaRuntime 与伴生应用的跨平台实时配置中心。
//!
//! 许可证：GPL-3.0-or-later
//! 所有配置项均提供安全默认值与边界钳制，向后兼容旧版 `config.json`。

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

fn default_true() -> bool {
    true
}
fn default_beam_width() -> usize {
    5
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
    #[serde(default = "default_beam_width")]
    pub beam_width: usize,
    /// E05-M9 自适应 Beam 剪枝阈值（nats；0.0 表示关闭，推荐 5.5）
    #[serde(default = "default_beam_prune_gap")]
    pub beam_prune_gap: f32,
    #[serde(default = "default_max_seg_paths")]
    pub max_segmentation_paths: usize,
    #[serde(default = "default_second_margin")]
    pub second_sentence_margin: f32,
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
    #[serde(default)]
    pub tools_enabled: ToolsConfig,
    #[serde(default = "default_true")]
    pub stats_enabled: bool,
    #[serde(default)]
    pub excluded_apps: Vec<String>,
    /// 派生只读标志：当前输入方案是否将分号 `;` 用作编码字母（由运行时自动刷新，供前端参考）
    #[serde(default)]
    pub scheme_uses_semicolon: bool,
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
            max_segmentation_paths: default_max_seg_paths(),
            second_sentence_margin: default_second_margin(),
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
            comma_period_paging: false,
            select_char_brackets: true,
            candidate_nav_mode: default_candidate_nav_mode(),
            candidate_page_size: default_candidate_page_size(),
            tools_enabled: ToolsConfig::default(),
            stats_enabled: true,
            excluded_apps: Vec::new(),
            scheme_uses_semicolon: false,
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
        self.beam_width = self.beam_width.clamp(1, 16);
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
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .collect();
        self.excluded_apps = dedup.into_iter().collect();
    }

    pub fn is_excluded(&self, app: &str) -> bool {
        !app.is_empty() && self.excluded_apps.iter().any(|a| a == app)
    }
}

/// 增量配置补丁（仅更新非 `None` 字段）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConfigPatch {
    pub enabled: Option<bool>,
    pub input_scheme: Option<String>,
    pub fuzzy_pinyin: Option<FuzzyPinyinConfig>,
    pub beam_width: Option<usize>,
    pub beam_prune_gap: Option<f32>,
    pub max_segmentation_paths: Option<usize>,
    pub second_sentence_margin: Option<f32>,
    pub max_word_candidates: Option<usize>,
    pub partial_completion_enabled: Option<bool>,
    pub abbr_pinyin_enabled: Option<bool>,
    pub sentence_cycle_key: Option<String>,
    pub sentence_cycle_diff_badge: Option<bool>,
    pub sentence_cycle_hint_margin: Option<f32>,
    pub sentence_cycle_hint_delay_ms: Option<u32>,
    pub traditional_chinese: Option<bool>,
    pub punct_auto_commit: Option<bool>,
    pub punct_auto_commit_keys: Option<Vec<String>>,
    pub comma_period_paging: Option<bool>,
    pub select_char_brackets: Option<bool>,
    pub candidate_nav_mode: Option<String>,
    pub candidate_page_size: Option<usize>,
    pub tools_enabled: Option<ToolsConfig>,
    pub stats_enabled: Option<bool>,
    pub excluded_apps: Option<Vec<String>>,
}

/// 默认配置文件路径（Linux: `~/.config/otoha/config.json`，Windows: `%APPDATA%\Otoha\config.json`）。
pub fn default_config_path() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_CONFIG_PATH")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("otoha/config.json");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        PathBuf::from(home).join(".config/otoha/config.json")
    }
    #[cfg(windows)]
    {
        let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
        PathBuf::from(appdata).join("Otoha").join("config.json")
    }
}

/// 默认数据目录路径（Linux: `~/.local/share/otoha`，Windows: `%LOCALAPPDATA%\Otoha`）。
pub fn default_data_dir() -> PathBuf {
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("otoha");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        PathBuf::from(home).join(".local/share/otoha")
    }
    #[cfg(windows)]
    {
        let local = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
        PathBuf::from(local).join("Otoha")
    }
}

struct Inner {
    config: RuntimeConfig,
    version: u64,
}

/// 带版本号与原子持久化能力的运行时配置仓库。
pub struct ConfigStore {
    path: PathBuf,
    inner: Mutex<Inner>,
}

impl ConfigStore {
    pub fn load(path: PathBuf, initial_model_id: String) -> Self {
        let mut cfg = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<RuntimeConfig>(&b).ok())
            .unwrap_or_default();
        if !initial_model_id.is_empty() {
            cfg.active_model_id = initial_model_id;
        }
        if let Ok(bw) = std::env::var("OTOHA_BEAM_WIDTH")
            && let Ok(v) = bw.trim().parse::<usize>()
        {
            cfg.beam_width = v;
        }
        cfg.sanitize();
        let _ = write_atomic(&path, &cfg);
        Self {
            path,
            inner: Mutex::new(Inner {
                config: cfg,
                version: 1,
            }),
        }
    }

    pub fn snapshot(&self) -> (u64, RuntimeConfig) {
        let g = self.inner.lock().unwrap();
        (g.version, g.config.clone())
    }

    pub fn version(&self) -> u64 {
        self.inner.lock().unwrap().version
    }

    pub fn set_scheme_uses_semicolon(&self, uses: bool) {
        let mut g = self.inner.lock().unwrap();
        if g.config.scheme_uses_semicolon != uses {
            g.config.scheme_uses_semicolon = uses;
            g.version += 1;
        }
    }

    pub fn apply_patch(&self, patch: ConfigPatch) -> Result<(u64, RuntimeConfig)> {
        let mut g = self.inner.lock().unwrap();
        let mut next = g.config.clone();
        if let Some(v) = patch.enabled {
            next.enabled = v;
        }
        if let Some(v) = patch.input_scheme {
            next.input_scheme = v;
        }
        if let Some(v) = patch.fuzzy_pinyin {
            next.fuzzy_pinyin = v;
        }
        if let Some(v) = patch.beam_width {
            next.beam_width = v;
        }
        if let Some(v) = patch.beam_prune_gap {
            next.beam_prune_gap = v;
        }
        if let Some(v) = patch.max_segmentation_paths {
            next.max_segmentation_paths = v;
        }
        if let Some(v) = patch.second_sentence_margin {
            next.second_sentence_margin = v;
        }
        if let Some(v) = patch.max_word_candidates {
            next.max_word_candidates = v;
        }
        if let Some(v) = patch.partial_completion_enabled {
            next.partial_completion_enabled = v;
        }
        if let Some(v) = patch.abbr_pinyin_enabled {
            next.abbr_pinyin_enabled = v;
        }
        if let Some(v) = patch.sentence_cycle_key {
            next.sentence_cycle_key = v;
        }
        if let Some(v) = patch.sentence_cycle_diff_badge {
            next.sentence_cycle_diff_badge = v;
        }
        if let Some(v) = patch.sentence_cycle_hint_margin {
            next.sentence_cycle_hint_margin = v;
        }
        if let Some(v) = patch.sentence_cycle_hint_delay_ms {
            next.sentence_cycle_hint_delay_ms = v;
        }
        if let Some(v) = patch.traditional_chinese {
            next.traditional_chinese = v;
        }
        if let Some(v) = patch.punct_auto_commit {
            next.punct_auto_commit = v;
        }
        if let Some(v) = patch.punct_auto_commit_keys {
            next.punct_auto_commit_keys = v;
        }
        if let Some(v) = patch.comma_period_paging {
            next.comma_period_paging = v;
        }
        if let Some(v) = patch.select_char_brackets {
            next.select_char_brackets = v;
        }
        if let Some(v) = patch.candidate_nav_mode {
            next.candidate_nav_mode = v;
        }
        if let Some(v) = patch.candidate_page_size {
            next.candidate_page_size = v;
        }
        if let Some(v) = patch.tools_enabled {
            next.tools_enabled = v;
        }
        if let Some(v) = patch.stats_enabled {
            next.stats_enabled = v;
        }
        if let Some(v) = patch.excluded_apps {
            next.excluded_apps = v;
        }
        next.sanitize();
        write_atomic(&self.path, &next)?;
        g.config = next.clone();
        g.version += 1;
        Ok((g.version, next))
    }

    pub fn set_active_model_id(&self, model_id: String) -> Result<(u64, RuntimeConfig)> {
        let mut g = self.inner.lock().unwrap();
        let mut next = g.config.clone();
        next.active_model_id = model_id;
        next.sanitize();
        write_atomic(&self.path, &next)?;
        g.config = next.clone();
        g.version += 1;
        Ok((g.version, next))
    }
}

fn write_atomic(path: &Path, cfg: &RuntimeConfig) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.new");
    let mut data = serde_json::to_vec_pretty(cfg)?;
    data.push(b'\n');
    fs::write(&tmp, &data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_legacy_config_and_persists_patches() {
        let dir = std::env::temp_dir().join(format!("otoha-cfg-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        fs::write(
            &path,
            r#"{"capture_enabled":true,"context_window_chars":4,"excluded_apps":["keepassxc","keepassxc"]}"#,
        )
        .unwrap();
        let store = ConfigStore::load(path.clone(), "m-1110".into());
        let (v1, c1) = store.snapshot();
        assert_eq!(v1, 1);
        assert!(c1.enabled);
        assert!(c1.abbr_pinyin_enabled);
        assert_eq!(c1.input_scheme, "full_pinyin");
        assert!((c1.beam_prune_gap - 5.5).abs() < 1e-6);
        assert_eq!(c1.excluded_apps, vec!["keepassxc"]);
        assert_eq!(c1.active_model_id, "m-1110");

        let (v2, c2) = store
            .apply_patch(ConfigPatch {
                input_scheme: Some("FLYPY".into()),
                beam_width: Some(99),
                beam_prune_gap: Some(6.0),
                traditional_chinese: Some(true),
                sentence_cycle_key: Some(" GRAVE ".into()),
                sentence_cycle_hint_delay_ms: Some(5000),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(v2, 2);
        assert_eq!(c2.input_scheme, "flypy");
        assert_eq!(c2.beam_width, 16);
        assert!((c2.beam_prune_gap - 6.0).abs() < 1e-6);
        assert!(c2.traditional_chinese);
        assert_eq!(c2.sentence_cycle_key, "grave");
        assert_eq!(c2.sentence_cycle_hint_delay_ms, 2000);

        let reloaded = ConfigStore::load(path.clone(), "".into());
        let (_, c3) = reloaded.snapshot();
        assert_eq!(c3.input_scheme, "flypy");
        assert!(c3.traditional_chinese);
        let _ = fs::remove_dir_all(&dir);
    }
}
