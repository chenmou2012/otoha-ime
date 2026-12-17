//! OtohaRuntime 实时配置仓库与原子持久化。
//!
//! 许可证：GPL-3.0-or-later

pub use crate::paths::{default_config_path, default_data_dir};
pub use otoha_protocol::types::{
    ConfigPatch, RuntimeConfig, ToolsConfig, UpdaterConfig, UpdaterConfigPatch,
    normalize_input_scheme,
};

use anyhow::Result;
use otoha_protocol::lock::{config_lock_path_for, lock_exclusive};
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
        let _guard = lock_exclusive(&config_lock_path_for(&path)).ok();
        let mut cfg = match fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<RuntimeConfig>(&bytes) {
                Ok(parsed) => parsed,
                Err(err) => {
                    let ts = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    let backup = path.with_file_name(format!("config.json.corrupt.{ts}"));
                    let _ = fs::rename(&path, &backup);
                    eprintln!(
                        "警告：配置文件解析失败（{err}），已备份损坏文件至 {} 并回退默认配置",
                        backup.display()
                    );
                    RuntimeConfig::default()
                }
            },
            Err(_) => RuntimeConfig::default(),
        };
        cfg.migrate_legacy_decoding_defaults();
        if !initial_model_id.is_empty() {
            cfg.active_model_id = initial_model_id;
        }
        if let Ok(bw) = std::env::var("OTOHA_BEAM_WIDTH")
            && let Ok(v) = bw.trim().parse::<usize>()
        {
            cfg.beam_width = v;
        }
        cfg.sanitize();
        let _ = crate::paths::write_atomic_json_private(&path, &cfg);
        Self {
            path,
            inner: Mutex::new(Inner {
                config: cfg,
                version: 1,
            }),
        }
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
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

    /// 刷新由当前活跃模型清单派生出的实际生效解码参数，供 Studio 与 `otohactl` 展示。
    pub fn sync_decoding_derived_fields(
        &self,
        effective_beam_width: usize,
        model_recommended_beam_width: usize,
        effective_beam_prune_gap: f32,
        effective_second_sentence_margin: f32,
    ) {
        let mut g = self.inner.lock().unwrap();
        let changed = g.config.effective_beam_width != effective_beam_width
            || g.config.model_recommended_beam_width != model_recommended_beam_width
            || (g.config.effective_beam_prune_gap - effective_beam_prune_gap).abs() > 1e-5
            || (g.config.effective_second_sentence_margin - effective_second_sentence_margin).abs()
                > 1e-5;
        if changed {
            g.config.effective_beam_width = effective_beam_width;
            g.config.model_recommended_beam_width = model_recommended_beam_width;
            g.config.effective_beam_prune_gap = effective_beam_prune_gap;
            g.config.effective_second_sentence_margin = effective_second_sentence_margin;
            g.version += 1;
        }
    }

    pub fn apply_patch(&self, patch: ConfigPatch) -> Result<(u64, RuntimeConfig)> {
        self.apply_patch_with(patch, |_| Ok(()))
    }

    /// 在持锁状态下应用配置补丁并执行业务校验，校验失败则原子回滚不写盘。
    pub fn apply_patch_with(
        &self,
        patch: ConfigPatch,
        validate_and_enrich: impl FnOnce(&mut RuntimeConfig) -> Result<()>,
    ) -> Result<(u64, RuntimeConfig)> {
        let mut g = self.inner.lock().unwrap();
        let mut next = g.config.clone();
        next.apply_patch(patch);
        validate_and_enrich(&mut next)?;
        next.sanitize();
        let _guard = lock_exclusive(&config_lock_path_for(&self.path))?;
        crate::paths::write_atomic_json_private(&self.path, &next)?;
        g.config = next.clone();
        g.version += 1;
        Ok((g.version, next))
    }

    pub fn apply_updater_patch(&self, patch: UpdaterConfigPatch) -> Result<UpdaterConfig> {
        let (_, next) = self.apply_patch(ConfigPatch {
            updater: Some(patch),
            ..Default::default()
        })?;
        Ok(next.updater)
    }

    pub fn set_active_model_id(&self, model_id: String) -> Result<(u64, RuntimeConfig)> {
        let mut g = self.inner.lock().unwrap();
        let mut next = g.config.clone();
        next.active_model_id = model_id;
        next.sanitize();
        let _guard = lock_exclusive(&config_lock_path_for(&self.path))?;
        crate::paths::write_atomic_json_private(&self.path, &next)?;
        g.config = next.clone();
        g.version += 1;
        Ok((g.version, next))
    }

    /// 持久化指定 OMP 模型的活跃 SAE 特征补丁选择（`Some(id)` 写入映射，`None` 移除条目恢复默认）。
    pub fn set_active_sae_patch(
        &self,
        model_id: &str,
        patch_id: Option<String>,
    ) -> Result<(u64, RuntimeConfig)> {
        let mut g = self.inner.lock().unwrap();
        let mut next = g.config.clone();
        match patch_id {
            Some(pid) => {
                next.active_sae_patches.insert(model_id.to_owned(), pid);
            }
            None => {
                next.active_sae_patches.remove(model_id);
            }
        }
        next.sanitize();
        let _guard = lock_exclusive(&config_lock_path_for(&self.path))?;
        crate::paths::write_atomic_json_private(&self.path, &next)?;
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
            r#"{"inference_backend":"ort","capture_enabled":true,"context_window_chars":4,"excluded_apps":["keepassxc","keepassxc"]}"#,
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

        let (_, c_sae) = store
            .set_active_sae_patch("otoha-v2-flash-1217-w4dec-i8", Some("my-fix".into()))
            .unwrap();
        assert_eq!(
            c_sae
                .active_sae_patches
                .get("otoha-v2-flash-1217-w4dec-i8")
                .map(String::as_str),
            Some("my-fix")
        );

        let reloaded = ConfigStore::load(path.clone(), "".into());
        let (_, c3) = reloaded.snapshot();
        assert_eq!(c3.input_scheme, "flypy");
        assert!(c3.traditional_chinese);
        assert_eq!(
            c3.active_sae_patches
                .get("otoha-v2-flash-1217-w4dec-i8")
                .map(String::as_str),
            Some("my-fix")
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
