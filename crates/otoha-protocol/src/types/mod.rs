//! 跨进程共享配置、输入方案与用户短语数据结构（按业务域拆分子模块，根模块全量 `pub use` 保持兼容）。
//!
//! 许可证：GPL-3.0-or-later
//! 作为 `otoha-runtime`、`otoha-ctl` 与 `otoha-studio` 的单一数据事实来源。

use serde::{Deserialize, Deserializer};

pub mod config;
pub mod learning;
pub mod scheme;
pub mod trace;
pub mod updater;

pub use config::*;
pub use learning::*;
pub use scheme::*;
pub use trace::*;
pub use updater::*;

pub(super) fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

pub(super) fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_config_ignores_removed_short_lexicon_fields() {
        let mut legacy: RuntimeConfig = serde_json::from_str(
            r#"{"classic_short_lexicon_enabled":true,"classic_short_lexicon_max_chars":4,"fuzzy_pinyin":{"enabled":true,"en_eng":true},"beam_width":5,"second_sentence_margin":1.1}"#,
        )
        .unwrap();
        legacy.migrate_legacy_decoding_defaults();
        assert!(legacy.enabled);
        assert_eq!(
            legacy.beam_width, 0,
            "未改过的旧默认值 beam_width=5 应自动迁为 0（跟随模型推荐）"
        );
        assert!(legacy.beam_prune_gap_auto);
        assert!(legacy.second_sentence_margin_auto);
        assert!(legacy.stats_excluded_apps.is_empty());

        let mut custom: RuntimeConfig = serde_json::from_str(
            r#"{"beam_width":4,"beam_prune_gap":4.0,"second_sentence_margin":0.8}"#,
        )
        .unwrap();
        custom.migrate_legacy_decoding_defaults();
        assert_eq!(custom.beam_width, 4);
        assert!(!custom.beam_prune_gap_auto);
        assert!(!custom.second_sentence_margin_auto);

        let mut explicit_five: RuntimeConfig = serde_json::from_str(r#"{"beam_width":5}"#).unwrap();
        explicit_five.apply_patch(ConfigPatch {
            beam_width: Some(5),
            ..Default::default()
        });
        explicit_five.migrate_legacy_decoding_defaults();
        assert_eq!(explicit_five.beam_width, 5);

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

        let p2: ConfigPatch =
            serde_json::from_str(r#"{"updater":{"channel":"beta"}}"#).unwrap();
        cfg.apply_patch(p2);
        assert_eq!(cfg.updater.channel, "beta");
        assert_eq!(cfg.updater.pinned_model_id.as_deref(), Some("otoha-20261202y"));

        let p3: ConfigPatch = serde_json::from_str(
            r#"{"updater":{"pinned_model_id":null,"update_check_enabled":false}}"#,
        )
        .unwrap();
        cfg.apply_patch(p3);
        assert_eq!(cfg.updater.pinned_model_id, None);
        assert!(!cfg.updater.update_check_enabled);
        assert!(!cfg.updater.telemetry_enabled);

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

        let legacy: RuntimeConfig = serde_json::from_str("{}").unwrap();
        assert!(legacy.learning_enabled);
        assert!(!legacy.privacy_mode);
        assert!(legacy.learning_active());

        let p_on: ConfigPatch = serde_json::from_str(r#"{"privacy_mode":true}"#).unwrap();
        cfg.apply_patch(p_on);
        assert!(cfg.privacy_mode);
        assert!(cfg.learning_enabled);
        assert!(cfg.stats_enabled);
        assert!(!cfg.learning_active());
        assert!(!cfg.stats_active());

        let p_off: ConfigPatch = serde_json::from_str(r#"{"privacy_mode":false}"#).unwrap();
        cfg.apply_patch(p_off);
        assert!(!cfg.privacy_mode);
        assert!(cfg.learning_active());
        assert!(cfg.stats_active());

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
            context_before_cursor: None,
            trace_context: None,
        };
        assert!(crate::messages::validate_compose(&bad_req).is_err());
    }

    #[test]
    fn legacy_config_ignores_removed_inference_backend_and_short_lexicon() {
        let cfg: RuntimeConfig = serde_json::from_str(
            r#"{"inference_backend":"ort","effective_inference_backend":"native","short_lexicon_only":{"enabled":true},"beam_width":3}"#,
        )
        .unwrap();
        assert_eq!(cfg.beam_width, 3);
        let patch: ConfigPatch = serde_json::from_str(
            r#"{"inference_backend":"ort","beam_width":4}"#,
        )
        .unwrap();
        assert_eq!(patch.beam_width, Some(4));
    }

    #[test]
    fn trace_capture_config_defaults_sanitizes_keywords_and_redacts_for_frontend() {
        let mut cfg = RuntimeConfig::default();
        assert!(!cfg.trace_capture.enabled);
        assert!(!cfg.trace_capture_active());
        assert_eq!(cfg.trace_capture.max_disk_mib, 200);

        cfg.trace_capture.enabled = true;
        cfg.trace_capture.recipient_public_key =
            "-----BEGIN PGP PUBLIC KEY BLOCK-----\nabc\n-----END PGP PUBLIC KEY BLOCK-----".into();
        cfg.trace_capture.recipient_fingerprint =
            "0123456789abcdef0123456789abcdef01234567".into();
        cfg.trace_capture.consented_at = Some("2026-12-10T12:00:00Z".into());
        cfg.trace_capture.consent_manifest_version = TRACE_CONSENT_MANIFEST_VERSION;
        cfg.trace_capture.max_disk_mib = 99999;
        cfg.trace_capture.blocked_keywords = vec![
            " SecretKey ".into(),
            "secretkey".into(),
            "银行卡号".into(),
            "".into(),
            "bad\nline".into(),
        ];
        cfg.sanitize();
        assert!(cfg.trace_capture_active());
        assert!(cfg.trace_capture_active);
        assert_eq!(cfg.trace_capture.max_disk_mib, 4096);
        assert_eq!(
            cfg.trace_capture.blocked_keywords,
            vec!["SecretKey".to_owned(), "银行卡号".to_owned()]
        );

        let fe = cfg.redacted_for_frontend();
        assert!(fe.trace_capture_active);
        assert!(fe.trace_capture.recipient_public_key.is_empty());
        assert!(fe.trace_capture.blocked_keywords.is_empty());

        cfg.privacy_mode = true;
        cfg.sanitize();
        assert!(!cfg.trace_capture_active());
        assert!(!cfg.trace_capture_active);
    }

    #[test]
    fn active_sae_patches_sanitize_trims_and_rejects_traversal() {
        let mut cfg = RuntimeConfig::default();
        cfg.active_sae_patches
            .insert("  otoha-v2-flash  ".into(), "  yibu-tech ".into());
        cfg.active_sae_patches
            .insert("../evil".into(), "patch".into());
        cfg.active_sae_patches
            .insert("good-model".into(), "bad/patch".into());
        cfg.sanitize();
        assert_eq!(cfg.active_sae_patches.len(), 1);
        assert_eq!(
            cfg.active_sae_patches
                .get("otoha-v2-flash")
                .map(String::as_str),
            Some("yibu-tech")
        );
    }

    /// 将 `otoha-protocol` 的跨端共享类型确定性导出至 `apps/studio/src/types/generated.ts`。
    ///
    /// 运行方式：`cargo test -p otoha-protocol --features ts-export export_studio_ts_types`
    #[cfg(feature = "ts-export")]
    #[test]
    fn export_studio_ts_types() {
        use std::path::PathBuf;
        use ts_rs::TS;

        let decls = [
            BracePunctMode::decl(),
            ToolsConfig::decl(),
            UpdaterConfig::decl(),
            UpdaterConfigPatch::decl(),
            TraceCaptureConfig::decl(),
            TraceCaptureConfigPatch::decl(),
            TraceKeyInfo::decl(),
            TraceStatus::decl(),
            RuntimeConfig::decl(),
            ConfigPatch::decl(),
            LearnedEntry::decl(),
            AppModeEntry::decl(),
            LearningStatus::decl(),
            UserPhrase::decl(),
            ZeroInitialMode::decl(),
            DoublePinyinDef::decl(),
            KeyCapMeta::decl(),
            SchemeMeta::decl(),
            InstalledSaePatch::decl(),
        ];

        let mut out = String::new();
        out.push_str(
            "// @generated by `cargo test -p otoha-protocol --features ts-export export_studio_ts_types`\n",
        );
        out.push_str("// 请勿手工编辑本文件：修改 crates/otoha-protocol/src/types/*.rs 后重新运行导出测试即可。\n\n");
        out.push_str(&format!(
            "export const TRACE_CONSENT_MANIFEST_VERSION = {};\n\n",
            TRACE_CONSENT_MANIFEST_VERSION
        ));
        for decl in decls {
            out.push_str("export ");
            out.push_str(decl.trim());
            out.push_str("\n\n");
        }

        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let target = manifest_dir.join("../../apps/studio/src/types/generated.ts");
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&target, out).unwrap();
    }
}
