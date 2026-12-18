//! 控制面扩展 RPC 处理：Studio 聚合快照、Per-OMP SAE 特征补丁管理与更新子系统（含流式进度推送）。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    daemon::{
        RuntimeUpdaterHost,
        state::{RuntimeState, reply_writer},
    },
    inference::{SaePatchSet, list_models_multi},
    model_spec::{RUNTIME_VERSION, read_and_verify_manifest},
    package::{
        manifest::is_valid_model_id,
        pack_store::{
            install_olp_into, install_orp_into, list_installed_lexicon_packs,
            list_installed_rule_packs,
        },
        store::{find_model_dir_by_id, install_omp_into},
    },
    pinyin::{list_builtin_scheme_metas, load_custom_double_pinyin},
    protocol::Message,
    sae_patches::{
        SAE_PATCH_DISABLED, SAE_PATCH_EMBEDDED, import_sae_patch, list_sae_patches,
        load_sae_patch_by_id, remove_sae_patch,
    },
    updater::{error::UpdaterError, poller::run_check_and_auto_apply},
};
use anyhow::{Result, ensure};
use otoha_protocol::types::{ServiceStatus, UpdateProgressEvent};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};

fn updater_err_json(kind: &str, err: anyhow::Error) -> Value {
    let ue = UpdaterError::from_anyhow(&err);
    json!({
        "type": kind,
        "ok": false,
        "code": ue.code.as_str(),
        "error": ue.message,
    })
}

fn emit_stream_progress<W: Write>(writer: &Arc<Mutex<W>>, ev: &UpdateProgressEvent) {
    reply_writer(
        writer,
        &json!({
            "type": "progress",
            "event": "progress",
            "data": ev,
        }),
    );
}

fn build_service_status_in_daemon(shared: &Arc<RuntimeState>) -> ServiceStatus {
    let runtime_bin = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "otoha-runtime".to_owned());
    let ctl_name = if cfg!(windows) {
        "otohactl.exe"
    } else {
        "otohactl"
    };
    let ctl_bin = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(ctl_name)))
        .filter(|p| p.is_file())
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "otohactl".to_owned());

    #[cfg(target_os = "linux")]
    let (platform, manager, unit_installed, unit_enabled) = {
        let has_bus = std::env::var("XDG_RUNTIME_DIR")
            .ok()
            .filter(|s| !s.is_empty())
            .is_some_and(|rt| PathBuf::from(rt).join("systemd/private").exists());
        let installed = {
            let user_unit = std::env::var("XDG_CONFIG_HOME")
                .ok()
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .or_else(|| std::env::var("HOME").ok().map(|h| PathBuf::from(h).join(".config")))
                .is_some_and(|d| d.join("systemd/user/otoha-worker.service").is_file());
            user_unit
                || Path::new("/usr/lib/systemd/user/otoha-worker.service").is_file()
                || Path::new("/etc/systemd/user/otoha-worker.service").is_file()
        };
        let enabled = has_bus
            && Command::new("systemctl")
                .args(["--user", "is-enabled", "otoha-worker.service"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
        (
            "linux".to_owned(),
            if has_bus {
                "systemd-user".to_owned()
            } else {
                "direct".to_owned()
            },
            installed,
            enabled,
        )
    };
    #[cfg(not(target_os = "linux"))]
    let (platform, manager, unit_installed, unit_enabled) = (
        std::env::consts::OS.to_owned(),
        "none".to_owned(),
        false,
        false,
    );

    ServiceStatus {
        platform,
        manager,
        runtime_online: true,
        runtime_service_installed: unit_installed,
        runtime_service_enabled: unit_enabled,
        background_updater_active: shared.updater.is_background_poller_active(),
        update_poll_interval_secs: shared.updater.poll_interval_secs(),
        runtime_bin,
        ctl_bin,
    }
}

pub(super) fn build_status_value(shared: &RuntimeState) -> Value {
    let (cfg_ver, cfg) = shared.config_store.snapshot();
    let meta = shared.snapshot_meta();
    let (lex_info, _) = shared.snapshot_lexicon_info();
    let learning_status = shared
        .learning_store
        .status(cfg.learning_enabled, cfg.privacy_mode);
    let active_sae_patch_id = if meta.ready && !meta.model_id.is_empty() {
        list_sae_patches(
            &shared.user_sae_patches_dir,
            &shared.model_search_dirs,
            &cfg.active_sae_patches,
            Some(&meta.model_id),
        )
        .into_iter()
        .find(|p| p.active)
        .map(|p| p.patch_id)
    } else {
        None
    };
    json!({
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
        "active_sae_patch_id": active_sae_patch_id,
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
    })
}

pub(super) fn handle_control_plane_message<W: Write + Send + 'static>(
    message: Message,
    shared: &Arc<RuntimeState>,
    writer: &Arc<Mutex<W>>,
) -> bool {
    match message {
        Message::GetStudioSnapshot { tray: _ } => {
            handle_get_studio_snapshot(shared, writer);
            true
        }
        Message::ListSaePatches { model_id } => {
            handle_list_sae_patches(model_id, shared, writer);
            true
        }
        Message::ImportSaePatch {
            model_id,
            source_path,
            auto_activate,
        } => {
            handle_import_sae_patch(model_id, source_path, auto_activate, shared, writer);
            true
        }
        Message::ActivateSaePatch { model_id, patch_id } => {
            handle_activate_sae_patch(model_id, patch_id, shared, writer);
            true
        }
        Message::RemoveSaePatch { model_id, patch_id } => {
            handle_remove_sae_patch(model_id, patch_id, shared, writer);
            true
        }
        Message::UpdaterStatus => {
            let snap = shared.updater.snapshot();
            reply_writer(
                writer,
                &json!({ "type": "updater_status", "ok": true, "snapshot": snap }),
            );
            true
        }
        Message::UpdaterSubmitConsent { consent } => {
            match shared.updater.submit_consent(consent) {
                Ok(snap) => reply_writer(
                    writer,
                    &json!({ "type": "updater_submit_consent", "ok": true, "snapshot": snap }),
                ),
                Err(e) => reply_writer(writer, &updater_err_json("updater_submit_consent", e)),
            }
            true
        }
        Message::UpdaterUpdateSettings { patch } => {
            match shared.updater.update_settings(patch) {
                Ok(snap) => reply_writer(
                    writer,
                    &json!({ "type": "updater_update_settings", "ok": true, "snapshot": snap }),
                ),
                Err(e) => reply_writer(writer, &updater_err_json("updater_update_settings", e)),
            }
            true
        }
        Message::UpdaterResetTelemetryId => match shared.updater.reset_telemetry_id() {
            Ok(snap) => {
                reply_writer(
                    writer,
                    &json!({ "type": "updater_reset_telemetry_id", "ok": true, "snapshot": snap }),
                );
                true
            }
            Err(e) => {
                reply_writer(writer, &updater_err_json("updater_reset_telemetry_id", e));
                true
            }
        },
        Message::UpdaterPreviewTelemetry => {
            let meta = shared.snapshot_meta();
            let payload = shared.updater.preview_telemetry_payload(&meta.model_id);
            reply_writer(
                writer,
                &json!({ "type": "updater_preview_telemetry", "ok": true, "payload": payload }),
            );
            true
        }
        Message::UpdaterDismissAnnouncement { id } => {
            match shared.updater.dismiss_announcement(&id) {
                Ok(snap) => reply_writer(
                    writer,
                    &json!({ "type": "updater_dismiss_announcement", "ok": true, "snapshot": snap }),
                ),
                Err(e) => {
                    reply_writer(writer, &updater_err_json("updater_dismiss_announcement", e))
                }
            }
            true
        }
        Message::UpdaterUnpinModel => match shared.updater.unpin_model() {
            Ok(snap) => {
                reply_writer(
                    writer,
                    &json!({ "type": "updater_unpin_model", "ok": true, "snapshot": snap }),
                );
                true
            }
            Err(e) => {
                reply_writer(writer, &updater_err_json("updater_unpin_model", e));
                true
            }
        },
        Message::UpdaterProgress => {
            let snap = shared.updater.snapshot();
            reply_writer(
                writer,
                &json!({
                    "type": "updater_progress",
                    "ok": true,
                    "checking": snap.checking,
                    "busy_task": snap.busy_task,
                    "progress": shared.updater.latest_progress(),
                }),
            );
            true
        }
        Message::UpdaterCheckNow {
            force,
            apply_auto,
            stream,
        } => {
            handle_updater_check_now(force, apply_auto, stream, shared, writer);
            true
        }
        Message::UpdaterDownloadModel {
            model_id,
            auto_switch,
            stream,
        } => {
            let resolved_id = model_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    shared
                        .updater
                        .snapshot()
                        .catalog
                        .map(|c| c.models.preferred_model_id)
                });
            match resolved_id {
                Some(mid) => {
                    handle_updater_download_model(mid, auto_switch, stream, shared, writer)
                }
                None => reply_writer(
                    writer,
                    &updater_err_json(
                        "updater_download_model",
                        anyhow::anyhow!("尚未获取签名更新目录且未指定 model_id"),
                    ),
                ),
            }
            true
        }
        Message::UpdaterRollbackModel => {
            handle_updater_rollback_model(shared, writer);
            true
        }
        Message::UpdaterDownloadLexicon {
            lexicon_id,
            auto_enable,
            stream,
        } => {
            handle_updater_download_lexicon(lexicon_id, auto_enable, stream, shared, writer);
            true
        }
        Message::UpdaterDownloadRule {
            rule_id,
            auto_enable,
            stream,
        } => {
            handle_updater_download_rule(rule_id, auto_enable, stream, shared, writer);
            true
        }
        Message::UpdaterDownloadApp { version, stream } => {
            handle_updater_download_app(version, stream, shared, writer);
            true
        }
        Message::UpdaterApplyApp {
            version,
            relaunch_studio,
        } => {
            match shared
                .updater
                .apply_staged_app_update(&version, relaunch_studio)
            {
                Ok(message) => {
                    let snap = shared.updater.snapshot();
                    reply_writer(
                        writer,
                        &json!({
                            "type": "updater_apply_app",
                            "ok": true,
                            "version": version,
                            "message": message,
                            "snapshot": snap,
                        }),
                    );
                }
                Err(e) => reply_writer(writer, &updater_err_json("updater_apply_app", e)),
            }
            true
        }
        _ => false,
    }
}

fn handle_get_studio_snapshot<W: Write + Send + 'static>(
    shared: &Arc<RuntimeState>,
    writer: &Arc<Mutex<W>>,
) {
    let (cfg_ver, cfg) = shared.config_store.snapshot();
    let meta = shared.snapshot_meta();
    let models = list_models_multi(
        &shared.model_search_dirs,
        &meta.model_id,
        &meta.model_version,
    );
    let sae_patches = list_sae_patches(
        &shared.user_sae_patches_dir,
        &shared.model_search_dirs,
        &cfg.active_sae_patches,
        None,
    );
    let lexicon_packs =
        list_installed_lexicon_packs(&shared.user_lexicons_dir, &cfg.enabled_lexicon_packs);
    let rule_health = shared.snapshot_rule_health();
    let rule_packs = list_installed_rule_packs(
        &shared.user_rules_dir,
        &cfg.enabled_rule_packs,
        &cfg.rule_pack_settings,
        &rule_health,
    );
    let schemes = {
        let guard = shared.active_pack.read().unwrap();
        match guard.as_ref() {
            Some(p) => p.pinyin.list_schemes().to_vec(),
            None => {
                let custom = load_custom_double_pinyin(&shared.custom_keymap_path);
                list_builtin_scheme_metas(&custom)
            }
        }
    };
    let learning_status = shared
        .learning_store
        .status(cfg.learning_enabled, cfg.privacy_mode);
    let service = build_service_status_in_daemon(shared);
    let updater_snap = shared.updater.snapshot();
    let telemetry_preview = shared.updater.preview_telemetry_payload(&meta.model_id);
    let status_val = build_status_value(shared);

    reply_writer(
        writer,
        &json!({
            "type": "studio_snapshot",
            "ok": true,
            "runtime_online": true,
            "service": service,
            "status": status_val,
            "config": {
                "type": "config",
                "config_version": cfg_ver,
                "config": cfg,
                "model_id": meta.model_id,
                "model_version": meta.model_version,
                "vocabulary_version": meta.vocabulary_version,
            },
            "models": {
                "type": "models",
                "active_model_id": meta.model_id,
                "models": models,
            },
            "sae_patches": {
                "ok": true,
                "patches": sae_patches,
            },
            "lexicon_packs": {
                "ok": true,
                "packs": lexicon_packs,
            },
            "rule_packs": {
                "ok": true,
                "packs": rule_packs,
            },
            "schemes": {
                "type": "schemes",
                "ok": true,
                "active_scheme": cfg.input_scheme,
                "schemes": schemes,
            },
            "learning": learning_status,
            "updater": updater_snap,
            "telemetry_preview": telemetry_preview,
        }),
    );
}

fn handle_list_sae_patches<W: Write + Send + 'static>(
    model_id: Option<String>,
    shared: &Arc<RuntimeState>,
    writer: &Arc<Mutex<W>>,
) {
    let (_, cfg) = shared.config_store.snapshot();
    let filter_id = model_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let patches = list_sae_patches(
        &shared.user_sae_patches_dir,
        &shared.model_search_dirs,
        &cfg.active_sae_patches,
        filter_id,
    );
    reply_writer(
        writer,
        &json!({
            "type": "sae_patches",
            "ok": true,
            "patches": patches,
        }),
    );
}

fn auto_resolve_model_for_patch(shared: &RuntimeState, patch_path: &Path) -> Result<String> {
    let (inspected, _) = SaePatchSet::inspect_file(patch_path)?;
    let meta = shared.snapshot_meta();
    let models = list_models_multi(
        &shared.model_search_dirs,
        &meta.model_id,
        &meta.model_version,
    );
    if meta.ready && !meta.model_id.is_empty() && meta.model_version == inspected.checkpoint_sha256
    {
        return Ok(meta.model_id);
    }
    for m in models {
        if m.compatible
            && let Ok(manifest) = read_and_verify_manifest(Path::new(&m.path))
            && manifest.checkpoint_sha256 == inspected.checkpoint_sha256
        {
            return Ok(m.id);
        }
    }
    anyhow::bail!(
        "本地未找到与补丁 checkpoint_sha256={} 匹配的 OMP v2.0 模型包，请先安装对应模型或显式指定 --model",
        inspected.checkpoint_sha256
    );
}

fn handle_import_sae_patch<W: Write + Send + 'static>(
    model_id: String,
    source_path: String,
    auto_activate: bool,
    shared: &Arc<RuntimeState>,
    writer: &Arc<Mutex<W>>,
) {
    let res = (|| -> Result<(
        otoha_protocol::types::InstalledSaePatch,
        Vec<otoha_protocol::types::InstalledSaePatch>,
    )> {
        let src = PathBuf::from(source_path.trim());
        ensure!(src.is_file(), "SAE 补丁文件不存在：{}", src.display());
        let resolved_model_id = if model_id.trim().is_empty() {
            auto_resolve_model_for_patch(shared, &src)?
        } else {
            model_id.trim().to_owned()
        };
        ensure!(
            is_valid_model_id(&resolved_model_id),
            "非法模型标识：{resolved_model_id}"
        );
        let (mut installed, loaded_patch) = import_sae_patch(
            &shared.user_sae_patches_dir,
            &shared.model_search_dirs,
            &resolved_model_id,
            &src,
        )?;
        if auto_activate {
            let meta = shared.snapshot_meta();
            if meta.ready && meta.model_id == resolved_model_id {
                shared.apply_sae_patch_blocking(Some(loaded_patch))?;
            }
            shared
                .config_store
                .set_active_sae_patch(&resolved_model_id, Some(installed.patch_id.clone()))?;
            installed.active = true;
        }
        let (_, cfg) = shared.config_store.snapshot();
        let patches = list_sae_patches(
            &shared.user_sae_patches_dir,
            &shared.model_search_dirs,
            &cfg.active_sae_patches,
            None,
        );
        Ok((installed, patches))
    })();

    match res {
        Ok((patch, patches)) => reply_writer(
            writer,
            &json!({
                "type": "import_sae_patch",
                "ok": true,
                "patch": patch,
                "patches": patches,
            }),
        ),
        Err(e) => reply_writer(
            writer,
            &json!({
                "type": "import_sae_patch",
                "ok": false,
                "error": e.to_string(),
            }),
        ),
    }
}

fn handle_activate_sae_patch<W: Write + Send + 'static>(
    model_id: String,
    patch_id: Option<String>,
    shared: &Arc<RuntimeState>,
    writer: &Arc<Mutex<W>>,
) {
    let res = (|| -> Result<(
        Option<String>,
        Vec<otoha_protocol::types::InstalledSaePatch>,
    )> {
        let mid = model_id.trim();
        ensure!(is_valid_model_id(mid), "非法模型标识：{mid}");
        let _model_dir = find_model_dir_by_id(&shared.model_search_dirs, mid)
            .ok_or_else(|| anyhow::anyhow!("未找到指定 OMP 模型目录：{mid}"))?;
        let req_pid = patch_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let (stored_value, loaded_patch, effective_active_id) = match req_pid {
            None | Some(SAE_PATCH_DISABLED) => (Some(SAE_PATCH_DISABLED.to_owned()), None, None),
            Some(pid) => {
                let loaded = load_sae_patch_by_id(
                    &shared.user_sae_patches_dir,
                    &shared.model_search_dirs,
                    mid,
                    pid,
                )?;
                (Some(pid.to_owned()), Some(loaded), Some(pid.to_owned()))
            }
        };

        let meta = shared.snapshot_meta();
        if meta.ready && meta.model_id == mid {
            shared.apply_sae_patch_blocking(loaded_patch)?;
        }

        shared.config_store.set_active_sae_patch(mid, stored_value)?;

        let (_, cfg) = shared.config_store.snapshot();
        let patches = list_sae_patches(
            &shared.user_sae_patches_dir,
            &shared.model_search_dirs,
            &cfg.active_sae_patches,
            None,
        );
        Ok((effective_active_id, patches))
    })();

    match res {
        Ok((active_patch_id, patches)) => reply_writer(
            writer,
            &json!({
                "type": "activate_sae_patch",
                "ok": true,
                "model_id": model_id,
                "patch_id": patch_id,
                "active_patch_id": active_patch_id,
                "patches": patches,
            }),
        ),
        Err(e) => reply_writer(
            writer,
            &json!({
                "type": "activate_sae_patch",
                "ok": false,
                "error": e.to_string(),
            }),
        ),
    }
}

fn handle_remove_sae_patch<W: Write + Send + 'static>(
    model_id: String,
    patch_id: String,
    shared: &Arc<RuntimeState>,
    writer: &Arc<Mutex<W>>,
) {
    let res = (|| -> Result<(bool, Vec<otoha_protocol::types::InstalledSaePatch>)> {
        let mid = model_id.trim();
        let pid = patch_id.trim();
        ensure!(is_valid_model_id(mid), "非法模型标识：{mid}");
        ensure!(
            pid != SAE_PATCH_EMBEDDED,
            "模型包内嵌的 SAE 补丁（{SAE_PATCH_EMBEDDED}）为只读资产，不可删除（可停用）"
        );
        let removed = remove_sae_patch(&shared.user_sae_patches_dir, mid, pid)?;
        let (_, cfg_before) = shared.config_store.snapshot();
        let was_active = cfg_before.active_sae_patches.get(mid).map(String::as_str) == Some(pid);
        if was_active {
            shared
                .config_store
                .set_active_sae_patch(mid, Some(SAE_PATCH_DISABLED.to_owned()))?;
            let meta = shared.snapshot_meta();
            if meta.ready && meta.model_id == mid {
                shared.apply_sae_patch_blocking(None)?;
            }
        }
        let (_, cfg_after) = shared.config_store.snapshot();
        let patches = list_sae_patches(
            &shared.user_sae_patches_dir,
            &shared.model_search_dirs,
            &cfg_after.active_sae_patches,
            None,
        );
        Ok((removed, patches))
    })();

    match res {
        Ok((removed, patches)) => reply_writer(
            writer,
            &json!({
                "type": "remove_sae_patch",
                "ok": true,
                "model_id": model_id,
                "patch_id": patch_id,
                "removed": removed,
                "patches": patches,
            }),
        ),
        Err(e) => reply_writer(
            writer,
            &json!({
                "type": "remove_sae_patch",
                "ok": false,
                "error": e.to_string(),
            }),
        ),
    }
}

fn handle_updater_check_now<W: Write + Send + 'static>(
    force_manual: bool,
    apply_auto_actions: bool,
    stream: bool,
    shared: &Arc<RuntimeState>,
    writer: &Arc<Mutex<W>>,
) {
    let host = RuntimeUpdaterHost(shared.clone());
    let w_ref = writer.clone();
    let res = shared.async_rt.block_on(run_check_and_auto_apply(
        &shared.updater,
        &host,
        force_manual,
        apply_auto_actions,
        |ev| {
            if stream {
                emit_stream_progress(&w_ref, &ev);
            }
        },
    ));
    match res {
        Ok(outcome) => {
            let snap = shared.updater.snapshot();
            reply_writer(
                writer,
                &json!({
                    "type": "updater_check_now",
                    "ok": true,
                    "skipped_no_consent": outcome.skipped_no_consent,
                    "skipped_no_endpoint": outcome.skipped_no_endpoint,
                    "telemetry_sent": outcome.telemetry_sent,
                    "snapshot": snap,
                }),
            );
        }
        Err(e) => reply_writer(writer, &updater_err_json("updater_check_now", e)),
    }
}

fn handle_updater_download_model<W: Write + Send + 'static>(
    model_id: String,
    activate: bool,
    stream: bool,
    shared: &Arc<RuntimeState>,
    writer: &Arc<Mutex<W>>,
) {
    let w_ref = writer.clone();
    let svc = shared.updater.clone();
    let dl_res = shared.async_rt.block_on(async {
        svc.download_model_to_cache(&model_id, RUNTIME_VERSION, |ev| {
            svc.publish_progress(ev.clone());
            if stream {
                emit_stream_progress(&w_ref, &ev);
            }
        })
        .await
    });
    let (entry, omp_path, _guard) = match dl_res {
        Ok(tuple) => tuple,
        Err(e) => {
            shared.updater.clear_progress();
            reply_writer(writer, &updater_err_json("updater_download_model", e));
            return;
        }
    };

    let import_ev = UpdateProgressEvent {
        kind: "model".to_owned(),
        target_id: entry.model_id.clone(),
        stage: "importing".to_owned(),
        mirror_name: String::new(),
        downloaded_bytes: entry.size_bytes,
        total_bytes: entry.size_bytes,
        percent: 100.0,
        message: format!("正在解压并校验模型 {}...", entry.display_name),
    };
    shared.updater.publish_progress(import_ev.clone());
    if stream {
        emit_stream_progress(writer, &import_ev);
    }

    let install_res = (|| -> Result<(String, bool)> {
        let (pack, installed_id, dst) = install_omp_into(&omp_path, &shared.user_models_dir)?;
        let was_standby = !shared.is_model_ready();
        let activated = activate || was_standby;
        if activated {
            shared.apply_swap_blocking(pack, installed_id.clone(), &dst)?;
            shared.updater.note_manual_model_switch(&installed_id);
        }
        shared.updater.clear_last_error();
        Ok((installed_id, activated))
    })();
    let _ = std::fs::remove_file(&omp_path);
    shared.updater.clear_progress();

    match install_res {
        Ok((installed_id, activated)) => {
            let snap = shared.updater.snapshot();
            reply_writer(
                writer,
                &json!({
                    "type": "updater_download_model",
                    "ok": true,
                    "model_id": installed_id,
                    "activated": activated,
                    "snapshot": snap,
                }),
            );
        }
        Err(e) => reply_writer(writer, &updater_err_json("updater_download_model", e)),
    }
}

fn handle_updater_rollback_model<W: Write + Send + 'static>(
    shared: &Arc<RuntimeState>,
    writer: &Arc<Mutex<W>>,
) {
    let Some(prev_id) = shared.updater.previous_model_id() else {
        reply_writer(
            writer,
            &updater_err_json(
                "updater_rollback_model",
                anyhow::anyhow!("当前没有可回滚的上一模型记录"),
            ),
        );
        return;
    };
    let res = (|| -> Result<String> {
        let target_dir = find_model_dir_by_id(&shared.model_search_dirs, &prev_id)
            .ok_or_else(|| anyhow::anyhow!("未找到待回滚的本地模型目录：{prev_id}"))?;
        let pack = crate::inference::LoadedPack::load(&target_dir)?;
        shared.apply_swap_blocking(pack, prev_id.clone(), &target_dir)?;
        shared.updater.note_manual_model_switch(&prev_id);
        Ok(prev_id)
    })();
    match res {
        Ok(rolled_id) => {
            let snap = shared.updater.snapshot();
            reply_writer(
                writer,
                &json!({
                    "type": "updater_rollback_model",
                    "ok": true,
                    "model_id": rolled_id,
                    "snapshot": snap,
                }),
            );
        }
        Err(e) => reply_writer(writer, &updater_err_json("updater_rollback_model", e)),
    }
}

fn handle_updater_download_lexicon<W: Write + Send + 'static>(
    lexicon_id: String,
    auto_enable: bool,
    stream: bool,
    shared: &Arc<RuntimeState>,
    writer: &Arc<Mutex<W>>,
) {
    let w_ref = writer.clone();
    let svc = shared.updater.clone();
    let dl_res = shared.async_rt.block_on(async {
        svc.download_lexicon_to_cache(&lexicon_id, RUNTIME_VERSION, |ev| {
            svc.publish_progress(ev.clone());
            if stream {
                emit_stream_progress(&w_ref, &ev);
            }
        })
        .await
    });
    let (entry, olp_path, _guard) = match dl_res {
        Ok(tuple) => tuple,
        Err(e) => {
            shared.updater.clear_progress();
            reply_writer(writer, &updater_err_json("updater_download_lexicon", e));
            return;
        }
    };

    let install_res = (|| -> Result<(String, String, bool)> {
        let (manifest, _dst) = install_olp_into(&olp_path, &shared.user_lexicons_dir)?;
        let (_, cur_cfg) = shared.config_store.snapshot();
        let already = cur_cfg
            .enabled_lexicon_packs
            .iter()
            .any(|id| id == &manifest.lexicon_id);
        let mut enabled_now = already;
        if auto_enable && !already {
            let mut next = cur_cfg.enabled_lexicon_packs.clone();
            next.push(manifest.lexicon_id.clone());
            if shared
                .config_store
                .apply_patch(crate::config::ConfigPatch {
                    enabled_lexicon_packs: Some(next),
                    ..Default::default()
                })
                .is_ok()
            {
                enabled_now = true;
            }
        }
        shared.reload_extension_stacks();
        shared.updater.clear_last_error();
        Ok((manifest.lexicon_id, manifest.version, enabled_now))
    })();
    let _ = std::fs::remove_file(&olp_path);
    shared.updater.clear_progress();
    let _ = entry;

    match install_res {
        Ok((id, version, enabled)) => {
            let (_, cfg) = shared.config_store.snapshot();
            let packs =
                list_installed_lexicon_packs(&shared.user_lexicons_dir, &cfg.enabled_lexicon_packs);
            let snap = shared.updater.snapshot();
            reply_writer(
                writer,
                &json!({
                    "type": "updater_download_lexicon",
                    "ok": true,
                    "lexicon_id": id,
                    "version": version,
                    "enabled": enabled,
                    "packs": packs,
                    "snapshot": snap,
                }),
            );
        }
        Err(e) => reply_writer(writer, &updater_err_json("updater_download_lexicon", e)),
    }
}

fn handle_updater_download_rule<W: Write + Send + 'static>(
    rule_id: String,
    auto_enable: bool,
    stream: bool,
    shared: &Arc<RuntimeState>,
    writer: &Arc<Mutex<W>>,
) {
    let w_ref = writer.clone();
    let svc = shared.updater.clone();
    let dl_res = shared.async_rt.block_on(async {
        svc.download_rule_to_cache(&rule_id, RUNTIME_VERSION, |ev| {
            svc.publish_progress(ev.clone());
            if stream {
                emit_stream_progress(&w_ref, &ev);
            }
        })
        .await
    });
    let (entry, orp_path, _guard) = match dl_res {
        Ok(tuple) => tuple,
        Err(e) => {
            shared.updater.clear_progress();
            reply_writer(writer, &updater_err_json("updater_download_rule", e));
            return;
        }
    };

    let install_res = (|| -> Result<(String, String, bool)> {
        let (manifest, _dst) = install_orp_into(&orp_path, &shared.user_rules_dir)?;
        let (_, cur_cfg) = shared.config_store.snapshot();
        let already = cur_cfg
            .enabled_rule_packs
            .iter()
            .any(|id| id == &manifest.rule_id);
        let mut enabled_now = already;
        if auto_enable && !already {
            let mut next = cur_cfg.enabled_rule_packs.clone();
            next.push(manifest.rule_id.clone());
            if shared
                .config_store
                .apply_patch(crate::config::ConfigPatch {
                    enabled_rule_packs: Some(next),
                    ..Default::default()
                })
                .is_ok()
            {
                enabled_now = true;
            }
        }
        shared.reload_extension_stacks();
        shared.updater.clear_last_error();
        Ok((manifest.rule_id, manifest.version, enabled_now))
    })();
    let _ = std::fs::remove_file(&orp_path);
    shared.updater.clear_progress();
    let _ = entry;

    match install_res {
        Ok((id, version, enabled)) => {
            let (_, cfg) = shared.config_store.snapshot();
            let health = shared.snapshot_rule_health();
            let packs = list_installed_rule_packs(
                &shared.user_rules_dir,
                &cfg.enabled_rule_packs,
                &cfg.rule_pack_settings,
                &health,
            );
            let snap = shared.updater.snapshot();
            reply_writer(
                writer,
                &json!({
                    "type": "updater_download_rule",
                    "ok": true,
                    "rule_id": id,
                    "version": version,
                    "enabled": enabled,
                    "packs": packs,
                    "snapshot": snap,
                }),
            );
        }
        Err(e) => reply_writer(writer, &updater_err_json("updater_download_rule", e)),
    }
}

fn handle_updater_download_app<W: Write + Send + 'static>(
    version: String,
    stream: bool,
    shared: &Arc<RuntimeState>,
    writer: &Arc<Mutex<W>>,
) {
    let w_ref = writer.clone();
    let svc = shared.updater.clone();
    let res = shared.async_rt.block_on(async {
        svc.download_app_installer(&version, |ev| {
            svc.publish_progress(ev.clone());
            if stream {
                emit_stream_progress(&w_ref, &ev);
            }
        })
        .await
    });
    shared.updater.clear_progress();
    match res {
        Ok(staged) => {
            let snap = shared.updater.snapshot();
            reply_writer(
                writer,
                &json!({
                    "type": "updater_download_app",
                    "ok": true,
                    "staged": staged,
                    "snapshot": snap,
                }),
            );
        }
        Err(e) => reply_writer(writer, &updater_err_json("updater_download_app", e)),
    }
}
