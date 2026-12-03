//! OtohaRuntime 实时配置仓库与原子持久化。
//!
//! 许可证：GPL-3.0-or-later

pub use crate::storage::{default_config_path, default_data_dir};
pub use otoha_protocol::types::{
    ConfigPatch, FuzzyPinyinConfig, RuntimeConfig, ToolsConfig, normalize_input_scheme,
};

use anyhow::Result;
use std::{fs, path::PathBuf, sync::Mutex};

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
        let _ = crate::storage::write_atomic_json_private(&path, &cfg);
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
        if let Some(v) = patch.smart_number_punct {
            next.smart_number_punct = v;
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
        if let Some(v) = patch.inline_preedit {
            next.inline_preedit = v;
        }
        if let Some(v) = patch.candidate_underline {
            next.candidate_underline = v;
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
        if let Some(v) = patch.stats_excluded_apps {
            next.stats_excluded_apps = v;
        }
        if let Some(v) = patch.classic_short_lexicon_enabled {
            next.classic_short_lexicon_enabled = v;
        }
        if let Some(v) = patch.classic_short_lexicon_max_chars {
            next.classic_short_lexicon_max_chars = v;
        }
        next.sanitize();
        crate::storage::write_atomic_json_private(&self.path, &next)?;
        g.config = next.clone();
        g.version += 1;
        Ok((g.version, next))
    }

    pub fn set_active_model_id(&self, model_id: String) -> Result<(u64, RuntimeConfig)> {
        let mut g = self.inner.lock().unwrap();
        let mut next = g.config.clone();
        next.active_model_id = model_id;
        next.sanitize();
        crate::storage::write_atomic_json_private(&self.path, &next)?;
        g.config = next.clone();
        g.version += 1;
        Ok((g.version, next))
    }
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
                stats_excluded_apps: Some(vec![" wechat ".into(), "wechat".into()]),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(v2, 2);
        assert_eq!(c2.stats_excluded_apps, vec!["wechat"]);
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
