//! 守护进程管理面 IPC 消息处理：状态、配置、模型包热切换、方案/短语与统计诊断。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    daemon::{
        diagnostics::build_diagnostics,
        state::{ActiveModelMeta, RuntimeState, reply_writer},
    },
    inference::{LoadedPack, list_models_multi},
    model_spec::RUNTIME_VERSION,
    package::store::{find_model_dir_by_id, install_omp_into},
    pinyin::{list_builtin_scheme_metas, load_custom_double_pinyin, save_custom_double_pinyin},
    protocol::Message,
    user_dict::UserPhraseStore,
};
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
            Ok(saved) => reply_writer(
                writer,
                &json!({ "type": "user_phrases", "ok": true, "phrases": saved }),
            ),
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
        | Message::AppModeEvent { .. }
        | Message::Privacy { .. }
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
            "enabled": cfg.enabled,
            "input_scheme": cfg.input_scheme,
            "scheme_uses_semicolon": cfg.scheme_uses_semicolon,
            "traditional_chinese": cfg.traditional_chinese,
            "config_version": cfg_ver,
            "stats_enabled": cfg.stats_enabled,
            "learning_enabled": cfg.learning_enabled,
            "privacy_mode": cfg.privacy_mode,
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

fn handle_update_config<W: Write + Send + 'static>(
    patch: crate::config::ConfigPatch,
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    let prev = shared.config_store.snapshot().1;
    match shared.config_store.apply_patch(patch) {
        Ok((_ver, _cfg)) => {
            shared.sync_scheme_semicolon_flag();
            shared.sync_decoding_derived_flags();
            let (cfg_ver, cfg) = shared.config_store.snapshot();
            if cfg.privacy_mode != prev.privacy_mode {
                if cfg.privacy_mode {
                    shared.stats_store.flush_pending();
                }
                shared.learning_store.set_privacy_mode(cfg.privacy_mode);
            }
            if cfg.enabled != prev.enabled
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

fn handle_switch_model<W: Write + Send + 'static>(
    model_id: String,
    shared: &RuntimeState,
    writer: &Arc<Mutex<W>>,
) {
    let safe = !model_id.is_empty()
        && !model_id.contains('/')
        && !model_id.contains('\\')
        && !model_id.contains("..");
    if !safe {
        reply_writer(
            writer,
            &json!({ "type": "switch_model", "ok": false, "error": "非法模型标识" }),
        );
        return;
    }
    let result = (|| -> Result<ActiveModelMeta> {
        let target_dir = find_model_dir_by_id(&shared.model_search_dirs, &model_id)
            .ok_or_else(|| anyhow::anyhow!("未找到指定模型目录：{model_id}"))?;
        let pack = LoadedPack::load(&target_dir)?;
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
        let (pack, model_id, dst) = install_omp_into(&src, &shared.user_models_dir)?;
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
        Ok(saved) => reply_writer(
            writer,
            &json!({
                "type": "user_phrases",
                "ok": true,
                "imported_count": imported_count,
                "phrases": saved,
            }),
        ),
        Err(e) => reply_writer(
            writer,
            &json!({ "type": "user_phrases", "ok": false, "error": e.to_string() }),
        ),
    }
}
