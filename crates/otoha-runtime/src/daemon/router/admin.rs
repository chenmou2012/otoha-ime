//! 守护进程管理面 IPC 消息处理：状态、配置、模型包热切换、方案/短语与统计诊断。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    config::normalize_inference_backend,
    daemon::{
        diagnostics::build_diagnostics,
        state::{ActiveModelMeta, RuntimeState, reply_writer},
    },
    inference::{LoadedPack, list_models_multi, resolve_backend_mode},
    model_spec::RUNTIME_VERSION,
    package::{
        pack_store::{
            install_olp_into, install_orp_into, list_installed_lexicon_packs,
            list_installed_rule_packs, remove_lexicon_pack, remove_rule_pack,
        },
        store::{find_model_dir_by_id, install_omp_into_with_backend},
    },
    pinyin::{list_builtin_scheme_metas, load_custom_double_pinyin, save_custom_double_pinyin},
    protocol::Message,
    trace::validate_recipient_public_key,
    user_dict::UserPhraseStore,
};
use otoha_protocol::types::TRACE_CONSENT_MANIFEST_VERSION;
use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
};

pub(super) fn handle_admin_message<W: Write + Send + 'static>(
    message: Message,
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    match message {
        Message::Status => handle_status(shared, writer),
        Message::GetConfig => handle_get_config(shared, writer),
        Message::UpdateConfig { patch } => handle_update_config(*patch, shared, writer),
        Message::ListModels => handle_list_models(shared, writer),
        Message::SwitchModel { model_id } => handle_switch_model(model_id, shared, writer),
        Message::ImportModel { source_path } => handle_import_model(source_path, shared, writer),
        Message::ListLexiconPacks => handle_list_lexicon_packs(shared, writer),
        Message::ImportLexiconPack {
            source_path,
            auto_enable,
        } => handle_import_lexicon_pack(source_path, auto_enable, shared, writer),
        Message::RemoveLexiconPack { lexicon_id } => {
            handle_remove_lexicon_pack(lexicon_id, shared, writer)
        }
        Message::ListRulePacks => handle_list_rule_packs(shared, writer),
        Message::ImportRulePack {
            source_path,
            auto_enable,
        } => handle_import_rule_pack(source_path, auto_enable, shared, writer),
        Message::RemoveRulePack { rule_id } => handle_remove_rule_pack(rule_id, shared, writer),
        Message::ListSchemes => handle_list_schemes(shared, writer),
        Message::GetCustomKeymap => handle_get_custom_keymap(shared, writer),
        Message::SaveCustomKeymap { keymap } => handle_save_custom_keymap(keymap, shared, writer),
        Message::GetUserPhrases => {
            let list = shared.user_phrases.list();
            reply_writer(
                writer,
                &json!({ "type": "user_phrases", "ok": true, "phrases": list }),
            );
        }
        Message::SaveUserPhrases { phrases } => match shared.user_phrases.replace_all(phrases) {
            Ok(saved) => {
                shared.clear_all_caches();
                reply_writer(
                    writer,
                    &json!({ "type": "user_phrases", "ok": true, "phrases": saved }),
                );
            }
            Err(e) => reply_writer(
                writer,
                &json!({ "type": "user_phrases", "ok": false, "error": e.to_string() }),
            ),
        },
        Message::ImportUserPhrases { raw_text, merge } => {
            handle_import_user_phrases(&raw_text, merge, shared, writer);
        }
        Message::GetStats { range } => match shared.stats_store.query_report(&range) {
            Ok(report) => reply_writer(writer, &json!({ "type": "stats", "report": report })),
            Err(e) => reply_writer(
                writer,
                &json!({ "type": "stats", "ok": false, "error": e.to_string() }),
            ),
        },
        Message::ExportStats { range, format } => {
            match shared.stats_store.export_report(&range, &format) {
                Ok(content) => reply_writer(
                    writer,
                    &json!({
                        "type": "export_stats",
                        "ok": true,
                        "format": format,
                        "content": content,
                    }),
                ),
                Err(e) => reply_writer(
                    writer,
                    &json!({ "type": "export_stats", "ok": false, "error": e.to_string() }),
                ),
            }
        }
        Message::ResetStats => match shared.stats_store.reset_all() {
            Ok(()) => reply_writer(writer, &json!({ "type": "reset_stats", "ok": true })),
            Err(e) => reply_writer(
                writer,
                &json!({ "type": "reset_stats", "ok": false, "error": e.to_string() }),
            ),
        },
        Message::GetLearningStatus => {
            let (_, cfg) = shared.config_store.snapshot();
            let status = shared
                .learning_store
                .status(cfg.learning_enabled, cfg.privacy_mode);
            reply_writer(
                writer,
                &json!({ "type": "learning_status", "ok": true, "status": status }),
            );
        }
        Message::ListLearnedEntries {
            query,
            limit,
            offset,
        } => {
            let (_, cfg) = shared.config_store.snapshot();
            if cfg.privacy_mode {
                reply_writer(
                    writer,
                    &json!({
                        "type": "learned_entries",
                        "ok": true,
                        "privacy_mode": true,
                        "total": 0,
                        "entries": [],
                    }),
                );
            } else {
                let (priv_blocked, total, entries) = shared.learning_store.list_entries(
                    query.as_deref(),
                    limit.unwrap_or(100),
                    offset.unwrap_or(0),
                );
                reply_writer(
                    writer,
                    &json!({
                        "type": "learned_entries",
                        "ok": true,
                        "privacy_mode": priv_blocked,
                        "total": total,
                        "entries": entries,
                    }),
                );
            }
        }
        Message::ForgetLearnedEntry { pinyin_key, word } => {
            match shared.learning_store.forget_entry(&pinyin_key, &word) {
                Ok(removed) => {
                    shared.clear_all_caches();
                    reply_writer(
                        writer,
                        &json!({
                            "type": "forget_learned_entry",
                            "ok": true,
                            "removed": removed,
                        }),
                    );
                }
                Err(e) => reply_writer(
                    writer,
                    &json!({
                        "type": "forget_learned_entry",
                        "ok": false,
                        "error": e.to_string(),
                    }),
                ),
            }
        }
        Message::ClearLearning { include_stats } => {
            let res = (|| -> Result<()> {
                shared.learning_store.clear_all()?;
                shared.clear_all_caches();
                if include_stats {
                    shared.stats_store.reset_all()?;
                }
                Ok(())
            })();
            match res {
                Ok(()) => reply_writer(
                    writer,
                    &json!({
                        "type": "clear_learning",
                        "ok": true,
                        "include_stats": include_stats,
                    }),
                ),
                Err(e) => reply_writer(
                    writer,
                    &json!({
                        "type": "clear_learning",
                        "ok": false,
                        "error": e.to_string(),
                    }),
                ),
            }
        }
        Message::AppModeQuery { app } => {
            let (_, cfg) = shared.config_store.snapshot();
            let (mode, source) = shared.learning_store.query_app_mode(&app, &cfg);
            reply_writer(
                writer,
                &json!({
                    "type": "app_mode_query",
                    "ok": true,
                    "app": app,
                    "mode": mode,
                    "source": source,
                }),
            );
        }
        Message::ListAppModes => {
            let (_, cfg) = shared.config_store.snapshot();
            let entries = shared.learning_store.list_app_modes(&cfg);
            reply_writer(
                writer,
                &json!({
                    "type": "app_modes",
                    "ok": true,
                    "privacy_mode": cfg.privacy_mode,
                    "auto_app_mode_enabled": cfg.auto_app_mode_enabled,
                    "entries": entries,
                }),
            );
        }
        Message::ResetAppMode { app } => {
            match shared.learning_store.reset_app_mode(app.as_deref()) {
                Ok(removed) => reply_writer(
                    writer,
                    &json!({
                        "type": "reset_app_mode",
                        "ok": true,
                        "removed": removed,
                    }),
                ),
                Err(e) => reply_writer(
                    writer,
                    &json!({
                        "type": "reset_app_mode",
                        "ok": false,
                        "error": e.to_string(),
                    }),
                ),
            }
        }
        Message::GetTraceStatus => {
            let (_, cfg) = shared.config_store.snapshot();
            let status = shared.trace_recorder.status(&cfg);
            reply_writer(
                writer,
                &json!({ "type": "trace_status", "ok": true, "status": status }),
            );
        }
        Message::ValidateTracePublicKey { armored_key } => {
            match validate_recipient_public_key(armored_key.as_bytes()) {
                Ok(validated) => reply_writer(
                    writer,
                    &json!({
                        "type": "validate_trace_public_key",
                        "ok": true,
                        "key_info": validated.info,
                    }),
                ),
                Err(e) => reply_writer(
                    writer,
                    &json!({
                        "type": "validate_trace_public_key",
                        "ok": false,
                        "error": e.to_string(),
                    }),
                ),
            }
        }
        Message::FlushTraceNow => match shared.trace_recorder.flush_blocking() {
            Ok(()) => {
                let (_, cfg) = shared.config_store.snapshot();
                let status = shared.trace_recorder.status(&cfg);
                reply_writer(
                    writer,
                    &json!({ "type": "flush_trace_now", "ok": true, "status": status }),
                );
            }
            Err(e) => reply_writer(
                writer,
                &json!({ "type": "flush_trace_now", "ok": false, "error": e.to_string() }),
            ),
        },
        Message::ClearTraceData => match shared.trace_recorder.clear_all_blocking() {
            Ok(()) => {
                let (_, cfg) = shared.config_store.snapshot();
                let status = shared.trace_recorder.status(&cfg);
                reply_writer(
                    writer,
                    &json!({ "type": "clear_trace_data", "ok": true, "status": status }),
                );
            }
            Err(e) => reply_writer(
                writer,
                &json!({ "type": "clear_trace_data", "ok": false, "error": e.to_string() }),
            ),
        },
        Message::Diagnostics => {
            reply_writer(writer, &build_diagnostics(shared));
        }
        Message::Predict { .. }
        | Message::Compose { .. }
        | Message::SessionClear { .. }
        | Message::Cancel { .. }
        | Message::CommitStats { .. }
        | Message::CommitLearn { .. }
        | Message::KeyTelemetry { .. }
        | Message::TraceCommit { .. }
        | Message::AppModeEvent { .. }
        | Message::AppModeManual { .. }
        | Message::Privacy { .. }
        | Message::ContextWarmup { .. }
        | Message::Shutdown => {}
    }
}

fn handle_status<W: Write + Send + 'static>(shared: &RuntimeState, writer: &Arc<Mutex<W>>) {
    let (cfg_ver, cfg) = shared.config_store.snapshot();
    let meta = shared.snapshot_meta();
    let (lex_info, _) = shared.snapshot_lexicon_info();
    let learning_status = shared
        .learning_store
        .status(cfg.learning_enabled, cfg.privacy_mode);
    reply_writer(
        writer,
        &json!({
            "type": "status",
            "runtime_version": RUNTIME_VERSION,
            "model_ready": meta.ready,
            "lexicon_ready": lex_info.is_some(),
            "lexicon": lex_info,
            "model_id": meta.model_id,
            "display_name": meta.display_name,
            "spec_version": meta.spec_version,
            "min_runtime_version": meta.min_runtime_version,
            "model_version": meta.model_version,
            "vocabulary_version": meta.vocabulary_version,
            "format_version": meta.format_version,
            "step": meta.step,
            "inference_backend": meta.inference_backend,
            "enabled": cfg.enabled,
            "input_scheme": cfg.input_scheme,
            "scheme_uses_semicolon": cfg.scheme_uses_semicolon,
            "traditional_chinese": cfg.traditional_chinese,
            "config_version": cfg_ver,
            "stats_enabled": cfg.stats_enabled,
            "learning_enabled": cfg.learning_enabled,
            "privacy_mode": cfg.privacy_mode,
            "trace_capture_active": cfg.trace_capture_active(),
            "auto_app_mode_enabled": cfg.auto_app_mode_enabled,
            "learning": learning_status,
            "partial_completion_enabled": cfg.partial_completion_enabled,
            "abbr_pinyin_enabled": cfg.abbr_pinyin_enabled,
            "sentence_cycle_key": cfg.sentence_cycle_key,
            "sentence_cycle_diff_badge": cfg.sentence_cycle_diff_badge,
            "sentence_cycle_hint_margin": cfg.sentence_cycle_hint_margin,
            "sentence_cycle_hint_delay_ms": cfg.sentence_cycle_hint_delay_ms,
        }),
    );
}

fn handle_get_config<W: Write + Send + 'static>(shared: &RuntimeState, writer: &Arc<Mutex<W>>) {
    let (cfg_ver, cfg) = shared.config_store.snapshot();
    let meta = shared.snapshot_meta();
    reply_writer(
        writer,
        &json!({
            "type": "config",
            "config_version": cfg_ver,
            "config": cfg,
            "model_id": meta.model_id,
            "model_version": meta.model_version,
            "vocabulary_version": meta.vocabulary_version,
        }),
    );
}

fn validate_and_enrich_config_patch(
    next: &mut crate::config::RuntimeConfig,
    trace_pubkey_updated: bool,
) -> Result<()> {
    if trace_pubkey_updated || next.trace_capture.enabled {
        if next.trace_capture.recipient_public_key.trim().is_empty() {
            if next.trace_capture.enabled {
                anyhow::bail!("启用加密输入诊断语料采集前，必须导入合法的 OpenPGP 公钥");
            }
            next.trace_capture.recipient_fingerprint.clear();
            next.trace_capture.recipient_uid.clear();
            next.trace_capture.recipient_key_alg.clear();
        } else {
            let validated =
                validate_recipient_public_key(next.trace_capture.recipient_public_key.as_bytes())?;
            next.trace_capture.recipient_public_key = validated.info.armored_public_key;
            next.trace_capture.recipient_fingerprint = validated.info.fingerprint;
            next.trace_capture.recipient_uid = validated.info.primary_uid;
            next.trace_capture.recipient_key_alg = validated.info.encryption_subkey_alg;
        }
    }
    if next.trace_capture.enabled {
        ensure!(
            next.trace_capture.consent_manifest_version == TRACE_CONSENT_MANIFEST_VERSION
                && next.trace_capture.consented_at.is_some(),
            "启用加密输入诊断语料采集前，必须阅读完整采集清单并完成 10 秒知情确认"
        );
    }
    Ok(())
}

fn handle_update_config<W: Write + Send + 'static>(
    patch: crate::config::ConfigPatch,
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    let prev = shared.config_store.snapshot().1;
    let discard_trace_buffer = patch
        .trace_capture
        .as_ref()
        .and_then(|p| p.discard_buffer)
        .unwrap_or(false);
    let trace_pubkey_updated = patch
        .trace_capture
        .as_ref()
        .and_then(|p| p.recipient_public_key.as_ref())
        .is_some();

    // 在触发昂贵的模型推理后端重载与热切换之前，先对配置补丁做预校验，
    // 防止补丁校验失败时已切换的运行中后端与配置脱节。
    {
        let mut preview = prev.clone();
        preview.apply_patch(patch.clone());
        if let Err(e) = validate_and_enrich_config_patch(&mut preview, trace_pubkey_updated) {
            reply_writer(
                writer,
                &json!({ "type": "config", "ok": false, "error": e.to_string() }),
            );
            return;
        }
    }

    let requested_backend = patch
        .inference_backend
        .as_deref()
        .map(normalize_inference_backend);
    let mut swapped_backend = false;
    if let Some(ref target_backend) = requested_backend {
        let meta = shared.snapshot_meta();
        let needs_reload = meta.ready
            && !meta.model_id.is_empty()
            && (target_backend != &prev.inference_backend
                || target_backend != &meta.inference_backend);
        if needs_reload {
            let mode = resolve_backend_mode(Some(target_backend.as_str()));
            let reload_res = (|| -> Result<ActiveModelMeta> {
                let target_dir = find_model_dir_by_id(&shared.model_search_dirs, &meta.model_id)
                    .ok_or_else(|| anyhow::anyhow!("未找到当前模型目录：{}", meta.model_id))?;
                let pack = LoadedPack::load_with_backend(&target_dir, mode)?;
                shared.apply_swap_blocking(pack, meta.model_id.clone(), &target_dir)
            })();
            match reload_res {
                Ok(_) => swapped_backend = true,
                Err(e) => {
                    reply_writer(
                        writer,
                        &json!({
                            "type": "config",
                            "ok": false,
                            "error": format!("切换推理后端失败：{e:#}")
                        }),
                    );
                    return;
                }
            }
        }
    }
    match shared
        .config_store
        .apply_patch_with(patch, |next| validate_and_enrich_config_patch(next, trace_pubkey_updated))
    {
        Ok((_ver, _cfg)) => {
            shared.sync_scheme_semicolon_flag();
            shared.sync_decoding_derived_flags();
            let (cfg_ver, cfg) = shared.config_store.snapshot();
            if cfg.privacy_mode != prev.privacy_mode {
                if cfg.privacy_mode {
                    shared.stats_store.flush_pending();
                    shared.trace_recorder.on_privacy_pause();
                }
                shared.learning_store.set_privacy_mode(cfg.privacy_mode);
            }
            shared
                .trace_recorder
                .reconfigure(&cfg, discard_trace_buffer);
            if cfg.privacy_mode {
                shared.learning_store.clear_manual_app_modes();
            } else if cfg.app_mode_overrides != prev.app_mode_overrides {
                // 面板或 CLI 修改应用固定偏好后，立即清理对应应用的 10 分钟临时留存使其马上生效。
                for (app, mode) in &cfg.app_mode_overrides {
                    if prev.app_mode_overrides.get(app) != Some(mode) {
                        shared.learning_store.evict_manual_app_modes_matching(app);
                    }
                }
                for app in prev.app_mode_overrides.keys() {
                    if !cfg.app_mode_overrides.contains_key(app) {
                        shared.learning_store.evict_manual_app_modes_matching(app);
                    }
                }
            }
            if cfg.enabled_lexicon_packs != prev.enabled_lexicon_packs
                || cfg.enabled_rule_packs != prev.enabled_rule_packs
                || cfg.rule_pack_settings != prev.rule_pack_settings
            {
                shared.reload_extension_stacks();
            }
            if swapped_backend
                || cfg.inference_backend != prev.inference_backend
                || cfg.enabled != prev.enabled
                || cfg.beam_width != prev.beam_width
                || cfg.effective_beam_width != prev.effective_beam_width
                || cfg.beam_prune_gap_auto != prev.beam_prune_gap_auto
                || (cfg.beam_prune_gap - prev.beam_prune_gap).abs() > 1e-5
                || (cfg.effective_beam_prune_gap - prev.effective_beam_prune_gap).abs() > 1e-5
                || cfg.max_segmentation_paths != prev.max_segmentation_paths
                || cfg.abbr_pinyin_enabled != prev.abbr_pinyin_enabled
                || cfg.fuzzy_pinyin != prev.fuzzy_pinyin
                || cfg.input_scheme != prev.input_scheme
                || cfg.learning_enabled != prev.learning_enabled
                || cfg.context_disambiguation_enabled != prev.context_disambiguation_enabled
                || cfg.traditional_chinese != prev.traditional_chinese
                || cfg.privacy_mode != prev.privacy_mode
            {
                shared.clear_all_caches();
            }
            reply_writer(
                writer,
                &json!({ "type": "config", "ok": true, "config_version": cfg_ver, "config": cfg }),
            );
        }
        Err(e) => reply_writer(
            writer,
            &json!({ "type": "config", "ok": false, "error": e.to_string() }),
        ),
    }
}

fn handle_list_models<W: Write + Send + 'static>(shared: &RuntimeState, writer: &Arc<Mutex<W>>) {
    let meta = shared.snapshot_meta();
    let models = list_models_multi(
        &shared.model_search_dirs,
        &meta.model_id,
        &meta.model_version,
    );
    reply_writer(
        writer,
        &json!({ "type": "models", "active_model_id": meta.model_id, "models": models }),
    );
}

fn handle_list_lexicon_packs<W: Write + Send + 'static>(
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    let (_, cfg) = shared.config_store.snapshot();
    let packs = list_installed_lexicon_packs(&shared.user_lexicons_dir, &cfg.enabled_lexicon_packs);
    reply_writer(
        writer,
        &json!({ "type": "lexicon_packs", "ok": true, "packs": packs }),
    );
}

fn handle_import_lexicon_pack<W: Write + Send + 'static>(
    source_path: String,
    auto_enable: bool,
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    let src = PathBuf::from(&source_path);
    match install_olp_into(&src, &shared.user_lexicons_dir) {
        Ok((manifest, dst)) => {
            let mut enabled_now = false;
            let (_, cur_cfg) = shared.config_store.snapshot();
            let already_enabled = cur_cfg
                .enabled_lexicon_packs
                .iter()
                .any(|id| id == &manifest.lexicon_id);
            if auto_enable && !already_enabled {
                let mut next_ids = cur_cfg.enabled_lexicon_packs.clone();
                next_ids.push(manifest.lexicon_id.clone());
                let patch = crate::config::ConfigPatch {
                    enabled_lexicon_packs: Some(next_ids),
                    ..Default::default()
                };
                if shared.config_store.apply_patch(patch).is_ok() {
                    enabled_now = true;
                }
            } else {
                enabled_now = already_enabled;
            }
            shared.reload_extension_stacks();
            let (_, updated_cfg) = shared.config_store.snapshot();
            let packs = list_installed_lexicon_packs(
                &shared.user_lexicons_dir,
                &updated_cfg.enabled_lexicon_packs,
            );
            reply_writer(
                writer,
                &json!({
                    "type": "import_lexicon_pack",
                    "ok": true,
                    "lexicon_id": manifest.lexicon_id,
                    "version": manifest.version,
                    "enabled": enabled_now,
                    "path": dst.to_string_lossy(),
                    "packs": packs,
                }),
            );
        }
        Err(e) => reply_writer(
            writer,
            &json!({ "type": "import_lexicon_pack", "ok": false, "error": e.to_string() }),
        ),
    }
}

fn handle_remove_lexicon_pack<W: Write + Send + 'static>(
    lexicon_id: String,
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    let (_, cur_cfg) = shared.config_store.snapshot();
    if cur_cfg
        .enabled_lexicon_packs
        .iter()
        .any(|id| id == &lexicon_id)
    {
        let next_ids: Vec<String> = cur_cfg
            .enabled_lexicon_packs
            .into_iter()
            .filter(|id| id != &lexicon_id)
            .collect();
        let _ = shared.config_store.apply_patch(crate::config::ConfigPatch {
            enabled_lexicon_packs: Some(next_ids),
            ..Default::default()
        });
        shared.reload_extension_stacks();
    }
    match remove_lexicon_pack(&shared.user_lexicons_dir, &lexicon_id) {
        Ok(removed) => {
            let (_, updated_cfg) = shared.config_store.snapshot();
            let packs = list_installed_lexicon_packs(
                &shared.user_lexicons_dir,
                &updated_cfg.enabled_lexicon_packs,
            );
            reply_writer(
                writer,
                &json!({
                    "type": "remove_lexicon_pack",
                    "ok": true,
                    "lexicon_id": lexicon_id,
                    "removed": removed,
                    "packs": packs,
                }),
            );
        }
        Err(e) => reply_writer(
            writer,
            &json!({ "type": "remove_lexicon_pack", "ok": false, "error": e.to_string() }),
        ),
    }
}

fn handle_list_rule_packs<W: Write + Send + 'static>(
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    let (_, cfg) = shared.config_store.snapshot();
    let health = shared.snapshot_rule_health();
    let packs = list_installed_rule_packs(
        &shared.user_rules_dir,
        &cfg.enabled_rule_packs,
        &cfg.rule_pack_settings,
        &health,
    );
    reply_writer(
        writer,
        &json!({ "type": "rule_packs", "ok": true, "packs": packs }),
    );
}

fn handle_import_rule_pack<W: Write + Send + 'static>(
    source_path: String,
    auto_enable: bool,
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    let src = PathBuf::from(&source_path);
    match install_orp_into(&src, &shared.user_rules_dir) {
        Ok((manifest, dst)) => {
            let mut enabled_now = false;
            let (_, cur_cfg) = shared.config_store.snapshot();
            let already_enabled = cur_cfg
                .enabled_rule_packs
                .iter()
                .any(|id| id == &manifest.rule_id);
            if auto_enable && !already_enabled {
                let mut next_ids = cur_cfg.enabled_rule_packs.clone();
                next_ids.push(manifest.rule_id.clone());
                let patch = crate::config::ConfigPatch {
                    enabled_rule_packs: Some(next_ids),
                    ..Default::default()
                };
                if shared.config_store.apply_patch(patch).is_ok() {
                    enabled_now = true;
                }
            } else {
                enabled_now = already_enabled;
            }
            shared.reload_extension_stacks();
            let (_, updated_cfg) = shared.config_store.snapshot();
            let health = shared.snapshot_rule_health();
            let packs = list_installed_rule_packs(
                &shared.user_rules_dir,
                &updated_cfg.enabled_rule_packs,
                &updated_cfg.rule_pack_settings,
                &health,
            );
            reply_writer(
                writer,
                &json!({
                    "type": "import_rule_pack",
                    "ok": true,
                    "rule_id": manifest.rule_id,
                    "version": manifest.version,
                    "enabled": enabled_now,
                    "path": dst.to_string_lossy(),
                    "packs": packs,
                }),
            );
        }
        Err(e) => reply_writer(
            writer,
            &json!({ "type": "import_rule_pack", "ok": false, "error": e.to_string() }),
        ),
    }
}

fn handle_remove_rule_pack<W: Write + Send + 'static>(
    rule_id: String,
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    let (_, cur_cfg) = shared.config_store.snapshot();
    let had_enabled = cur_cfg.enabled_rule_packs.iter().any(|id| id == &rule_id);
    let had_settings = cur_cfg.rule_pack_settings.contains_key(&rule_id);
    if had_enabled || had_settings {
        let mut settings_patch = std::collections::BTreeMap::new();
        if had_settings {
            settings_patch.insert(rule_id.clone(), std::collections::BTreeMap::new());
        }
        let next_ids: Vec<String> = cur_cfg
            .enabled_rule_packs
            .into_iter()
            .filter(|id| id != &rule_id)
            .collect();
        let _ = shared.config_store.apply_patch(crate::config::ConfigPatch {
            enabled_rule_packs: had_enabled.then_some(next_ids),
            rule_pack_settings: had_settings.then_some(settings_patch),
            ..Default::default()
        });
        shared.reload_extension_stacks();
    }
    match remove_rule_pack(&shared.user_rules_dir, &rule_id) {
        Ok(removed) => {
            let (_, updated_cfg) = shared.config_store.snapshot();
            let health = shared.snapshot_rule_health();
            let packs = list_installed_rule_packs(
                &shared.user_rules_dir,
                &updated_cfg.enabled_rule_packs,
                &updated_cfg.rule_pack_settings,
                &health,
            );
            reply_writer(
                writer,
                &json!({
                    "type": "remove_rule_pack",
                    "ok": true,
                    "rule_id": rule_id,
                    "removed": removed,
                    "packs": packs,
                }),
            );
        }
        Err(e) => reply_writer(
            writer,
            &json!({ "type": "remove_rule_pack", "ok": false, "error": e.to_string() }),
        ),
    }
}

fn handle_switch_model<W: Write + Send + 'static>(
    model_id: String,
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    if !crate::package::manifest::is_valid_model_id(&model_id) {
        reply_writer(
            writer,
            &json!({ "type": "switch_model", "ok": false, "error": "非法模型标识" }),
        );
        return;
    }
    let (_, cfg) = shared.config_store.snapshot();
    let backend_mode = resolve_backend_mode(Some(cfg.inference_backend.as_str()));
    let result = (|| -> Result<ActiveModelMeta> {
        let target_dir = find_model_dir_by_id(&shared.model_search_dirs, &model_id)
            .ok_or_else(|| anyhow::anyhow!("未找到指定模型目录：{model_id}"))?;
        let pack = LoadedPack::load_with_backend(&target_dir, backend_mode)?;
        shared.apply_swap_blocking(pack, model_id.clone(), &target_dir)
    })();
    match result {
        Ok(meta) => reply_writer(
            writer,
            &json!({
                "type": "switch_model",
                "ok": true,
                "model_id": meta.model_id,
                "display_name": meta.display_name,
                "spec_version": meta.spec_version,
                "min_runtime_version": meta.min_runtime_version,
                "model_version": meta.model_version,
                "vocabulary_version": meta.vocabulary_version,
                "format_version": meta.format_version,
                "step": meta.step,
                "inference_backend": meta.inference_backend,
            }),
        ),
        Err(e) => reply_writer(
            writer,
            &json!({ "type": "switch_model", "ok": false, "error": e.to_string() }),
        ),
    }
}

fn handle_import_model<W: Write + Send + 'static>(
    source_path: String,
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    let res = (|| -> Result<(String, bool)> {
        let src = PathBuf::from(source_path.trim());
        ensure!(
            src.exists(),
            "所选路径不存在，请提供有效的 .omp 模型包文件或解压后的 OMP 模型目录"
        );
        let (_, cfg) = shared.config_store.snapshot();
        let backend_mode = resolve_backend_mode(Some(cfg.inference_backend.as_str()));
        let (pack, model_id, dst) = install_omp_into_with_backend(
            &src,
            &shared.user_models_dir,
            backend_mode,
        )?;
        let was_standby = !shared.is_model_ready();
        if was_standby {
            shared.apply_swap_blocking(pack, model_id.clone(), &dst)?;
        }
        Ok((model_id, was_standby))
    })();
    match res {
        Ok((id, auto_activated)) => reply_writer(
            writer,
            &json!({
                "type": "import_model",
                "ok": true,
                "model_id": id,
                "auto_activated": auto_activated,
            }),
        ),
        Err(e) => reply_writer(
            writer,
            &json!({ "type": "import_model", "ok": false, "error": e.to_string() }),
        ),
    }
}

fn handle_list_schemes<W: Write + Send + 'static>(shared: &RuntimeState, writer: &Arc<Mutex<W>>) {
    let (_, cfg) = shared.config_store.snapshot();
    let guard = shared.active_pack.read().unwrap();
    let schemes = match guard.as_ref() {
        Some(p) => p.pinyin.list_schemes().to_vec(),
        None => {
            let custom = load_custom_double_pinyin(&shared.custom_keymap_path);
            list_builtin_scheme_metas(&custom)
        }
    };
    drop(guard);
    reply_writer(
        writer,
        &json!({
            "type": "schemes",
            "ok": true,
            "active_scheme": cfg.input_scheme,
            "schemes": schemes,
        }),
    );
}

fn handle_get_custom_keymap<W: Write + Send + 'static>(
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    let guard = shared.active_pack.read().unwrap();
    let def = match guard.as_ref() {
        Some(p) => p.pinyin.custom_def().clone(),
        None => load_custom_double_pinyin(&shared.custom_keymap_path),
    };
    drop(guard);
    reply_writer(
        writer,
        &json!({ "type": "custom_keymap", "ok": true, "keymap": def }),
    );
}

fn handle_save_custom_keymap<W: Write + Send + 'static>(
    keymap: crate::pinyin::DoublePinyinDef,
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    match save_custom_double_pinyin(&shared.custom_keymap_path, keymap) {
        Ok(saved) => {
            if let Some(p) = shared.active_pack.write().unwrap().as_mut() {
                p.pinyin.reload_custom(&p.lexicon, saved.clone());
            }
            shared.sync_scheme_semicolon_flag();
            shared.clear_all_caches();
            reply_writer(
                writer,
                &json!({ "type": "custom_keymap", "ok": true, "keymap": saved }),
            );
        }
        Err(e) => reply_writer(
            writer,
            &json!({ "type": "custom_keymap", "ok": false, "error": e.to_string() }),
        ),
    }
}

fn handle_import_user_phrases<W: Write + Send + 'static>(
    raw_text: &str,
    merge: bool,
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    let imported = UserPhraseStore::parse_import_text(raw_text);
    let imported_count = imported.len();
    let mut next = if merge {
        shared.user_phrases.list()
    } else {
        Vec::new()
    };
    next.extend(imported);
    match shared.user_phrases.replace_all(next) {
        Ok(saved) => {
            shared.clear_all_caches();
            reply_writer(
                writer,
                &json!({
                    "type": "user_phrases",
                    "ok": true,
                    "imported_count": imported_count,
                    "phrases": saved,
                }),
            );
        }
        Err(e) => reply_writer(
            writer,
            &json!({ "type": "user_phrases", "ok": false, "error": e.to_string() }),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_and_enrich_config_patch_rejects_missing_key_or_consent() {
        let mut cfg = crate::config::RuntimeConfig::default();
        cfg.trace_capture.enabled = true;
        // 缺少公钥时必须在预校验阶段直接拒绝
        assert!(validate_and_enrich_config_patch(&mut cfg, false).is_err());

        // 传入非法公钥文本时同样应在预校验阶段拒绝
        cfg.trace_capture.enabled = false;
        cfg.trace_capture.recipient_public_key = "not-a-valid-pgp-key".into();
        assert!(validate_and_enrich_config_patch(&mut cfg, true).is_err());
    }
}
