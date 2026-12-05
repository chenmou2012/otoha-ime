//! `otohactl update`（含 `timer` 与 `telemetry`）子命令处理实现。
//!
//! 许可证：GPL-3.0-or-later

use super::{ExecIo, build_updater, sync_timer_best_effort};
use crate::{
    cli::{OutputMode, TelemetryCmd, TimerCmd, UpdateCmd},
    config_bridge,
    error::{CtlError, CtlResult},
    ipc, paths, service,
    updater::{
        platform::{can_auto_update_app, linux_upgrade_command_hint},
        types::{ConsentSubmission, UpdaterSettingsPatch},
    },
    workflow,
};
use serde_json::{Value, json};

pub(super) async fn handle_update(
    mode: OutputMode,
    ep: &str,
    action: UpdateCmd,
    io: &mut ExecIo,
) -> CtlResult<()> {
    match action {
        UpdateCmd::Status => {
            let updater = build_updater(ep)?;
            let snap = updater.snapshot();
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            let human = format!(
                "版本 v{} | 授权: {} | 更新检测: {} | 通道: {} | 目录序号: {} | 新版本: {}",
                snap.app_version,
                if snap.settings.consent_decided {
                    "已选择"
                } else {
                    "未选择"
                },
                if snap.settings.update_check_enabled {
                    "开启"
                } else {
                    "关闭"
                },
                snap.settings.channel,
                snap.verified_catalog_seq,
                snap.preferred_app_release
                    .as_ref()
                    .filter(|_| snap.app_update_available)
                    .map(|r| r.version.as_str())
                    .unwrap_or("无"),
            );
            io.emit_result(mode, &val, Some(&human));
            Ok(())
        }
        UpdateCmd::Consent {
            stdin,
            allow_check,
            allow_telemetry,
            auto_model,
            if_undecided,
        } => {
            let updater = build_updater(ep)?;
            if if_undecided && updater.is_consent_decided() {
                let snap = updater.snapshot();
                let val =
                    serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
                io.emit_result(mode, &val, Some("已保留用户既有的联网与更新授权设置"));
                return Ok(());
            }
            let req = if stdin {
                io.read_stdin_json::<ConsentSubmission>()?
            } else {
                ConsentSubmission {
                    update_check_enabled: allow_check,
                    telemetry_enabled: allow_check && allow_telemetry,
                    auto_update_model: auto_model,
                }
            };
            let snap = updater
                .submit_consent(req)
                .map_err(CtlError::from_anyhow)?;
            sync_timer_best_effort(snap.settings.update_check_enabled);
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            let msg = if snap.settings.update_check_enabled {
                "已开启签名更新检测并同步后台定时器"
            } else {
                "已设为完全离线模式并停用后台定时器"
            };
            io.emit_result(mode, &val, Some(msg));
            Ok(())
        }
        UpdateCmd::Deny { if_undecided } => {
            let updater = build_updater(ep)?;
            if if_undecided && updater.is_consent_decided() {
                let snap = updater.snapshot();
                let val =
                    serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
                io.emit_result(mode, &val, Some("已保留用户既有的联网与更新授权设置"));
                return Ok(());
            }
            let snap = updater
                .submit_consent(ConsentSubmission {
                    update_check_enabled: false,
                    telemetry_enabled: false,
                    auto_update_model: None,
                })
                .map_err(CtlError::from_anyhow)?;
            sync_timer_best_effort(false);
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            io.emit_result(mode, &val, Some("已设为完全离线模式并停用定时更新任务"));
            Ok(())
        }
        UpdateCmd::Settings { stdin } => {
            if !stdin {
                return Err(CtlError::invalid_argument(
                    "update settings 需要通过 --stdin 传入设置补丁 JSON",
                ));
            }
            let patch: UpdaterSettingsPatch = io.read_stdin_json()?;
            let toggle_timer = patch.update_check_enabled;
            let updater = build_updater(ep)?;
            let snap = updater
                .update_settings(patch)
                .map_err(CtlError::from_anyhow)?;
            if let Some(en) = toggle_timer {
                sync_timer_best_effort(en);
            }
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            io.emit_result(mode, &val, Some("已更新联网与更新偏好设置"));
            Ok(())
        }
        UpdateCmd::Check => {
            let updater = build_updater(ep)?;
            let report = workflow::run_update_cycle(ep, &updater, true, false, false, |ev| {
                io.emit_progress(mode, &ev);
            })
            .await?;
            let val = serde_json::to_value(&report.snapshot)
                .map_err(|e| CtlError::internal(e.to_string()))?;
            let msg = if report.snapshot.app_update_available
                && let Some(rel) = &report.snapshot.preferred_app_release
            {
                format!("更新目录检查完成：发现新版本 v{}", rel.version)
            } else {
                "更新目录检查完成：当前已是最新".to_owned()
            };
            io.emit_result(mode, &val, Some(&msg));
            Ok(())
        }
        UpdateCmd::Run { force } => {
            let updater = build_updater(ep)?;
            let report = workflow::run_update_cycle(ep, &updater, force, true, false, |ev| {
                io.emit_progress(mode, &ev);
            })
            .await?;
            let val = serde_json::to_value(&report.snapshot)
                .map_err(|e| CtlError::internal(e.to_string()))?;
            let msg = if report.skipped_no_consent {
                "未开启联网更新，已跳过".to_owned()
            } else if let Some(mid) = &report.auto_swapped_model_id {
                format!("更新完成：已自动热切换至模型 {mid}")
            } else if let Some(ver) = &report.staged_app_version {
                format!("更新完成：v{ver} 安装包已下载并校验就绪")
            } else {
                "更新检查与同步完成".to_owned()
            };
            io.emit_result(mode, &val, Some(&msg));
            Ok(())
        }
        UpdateCmd::Tick => {
            let cfg_path = paths::default_config_path();
            let state_path = paths::default_updater_state_path();
            let legacy_path = paths::legacy_studio_updater_path_for(&cfg_path);
            if state_path.is_file() || !legacy_path.is_file() {
                let cfg = config_bridge::load_config_from_disk_readonly(&cfg_path);
                if !cfg.updater.consent_decided || !cfg.updater.update_check_enabled {
                    let val = json!({
                        "ok": true,
                        "skipped": true,
                        "reason": "no_consent",
                        "skipped_no_consent": true,
                        "skipped_busy": false,
                        "auto_swapped_model_id": Value::Null,
                        "staged_app_version": Value::Null,
                        "feature_flags_synced": false,
                        "app_update_available": false,
                    });
                    io.emit_result(mode, &val, Some("未开启联网更新，已静默跳过"));
                    return Ok(());
                }
            }
            let updater = build_updater(ep)?;
            let report = workflow::run_update_tick(ep, &updater).await?;
            let skipped = report.skipped_no_consent || report.skipped_busy;
            let reason = if report.skipped_no_consent {
                Value::String("no_consent".to_owned())
            } else if report.skipped_busy {
                Value::String("busy".to_owned())
            } else {
                Value::Null
            };
            let val = json!({
                "ok": true,
                "skipped": skipped,
                "reason": reason,
                "skipped_no_consent": report.skipped_no_consent,
                "skipped_busy": report.skipped_busy,
                "auto_swapped_model_id": report.auto_swapped_model_id,
                "staged_app_version": report.staged_app_version,
                "feature_flags_synced": report.feature_flags_synced,
                "app_update_available": report.snapshot.app_update_available,
            });
            io.emit_result(mode, &val, Some("定时更新检查已完成"));
            Ok(())
        }
        UpdateCmd::Announcements => {
            let updater = build_updater(ep)?;
            let snap = updater.snapshot();
            let val = json!({
                "ok": true,
                "active": snap.active_announcements,
                "all": snap.all_matching_announcements,
            });
            io.emit_result(mode, &val, None);
            Ok(())
        }
        UpdateCmd::DismissAnnouncement { id } => {
            let updater = build_updater(ep)?;
            let snap = updater
                .dismiss_announcement(&id)
                .map_err(CtlError::from_anyhow)?;
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            io.emit_result(mode, &val, Some("已关闭该公告"));
            Ok(())
        }
        UpdateCmd::DownloadApp { version } => {
            let updater = build_updater(ep)?;
            let (_staged, snap) =
                workflow::download_app_update(&updater, &version, |ev| io.emit_progress(mode, &ev))
                    .await?;
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            io.emit_result(
                mode,
                &val,
                Some(&format!("v{version} 安装包已下载并校验完成")),
            );
            Ok(())
        }
        UpdateCmd::Apply {
            version,
            relaunch_studio,
        } => {
            if !can_auto_update_app() {
                let hint = linux_upgrade_command_hint();
                if mode.is_machine() {
                    return Err(CtlError::unsupported(format!(
                        "当前安装方式请使用官方安装脚本升级：{hint}"
                    )));
                }
                io.emit_result(
                    mode,
                    &json!({"ok": true, "manual_upgrade_hint": hint}),
                    Some(&format!("请使用官方安装脚本升级：{hint}")),
                );
                return Ok(());
            }
            let updater = build_updater(ep)?;
            let target_ver = match version {
                Some(v) => v,
                None => updater
                    .snapshot()
                    .staged_app_update
                    .map(|s| s.version)
                    .ok_or_else(|| {
                        CtlError::invalid_argument("当前没有已就绪的程序升级包，请先指定版本号下载")
                    })?,
            };
            let msg = updater
                .apply_staged_app_update(&target_ver, relaunch_studio)
                .map_err(CtlError::from_anyhow)?;
            io.emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
            Ok(())
        }
        UpdateCmd::Timer { action } => match action {
            TimerCmd::Status => {
                let st = service::query_service_status(ep);
                let val = json!({
                    "ok": true,
                    "manager": st.manager,
                    "installed": st.update_timer_installed,
                    "enabled": st.update_timer_enabled,
                });
                let human = format!(
                    "后台定时更新（{}）：{} / {}",
                    st.manager,
                    if st.update_timer_installed {
                        "已安装"
                    } else {
                        "未安装"
                    },
                    if st.update_timer_enabled {
                        "已启用"
                    } else {
                        "已停用"
                    },
                );
                io.emit_result(mode, &val, Some(&human));
                Ok(())
            }
            TimerCmd::Enable => {
                let msg = service::sync_update_timer(true).map_err(CtlError::from_anyhow)?;
                io.emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
                Ok(())
            }
            TimerCmd::Disable => {
                let msg = service::sync_update_timer(false).map_err(CtlError::from_anyhow)?;
                io.emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
                Ok(())
            }
        },
        UpdateCmd::Telemetry { action } => match action {
            TelemetryCmd::Status => {
                let updater = build_updater(ep)?;
                let snap = updater.snapshot();
                let val = json!({
                    "ok": true,
                    "telemetry_enabled": snap.settings.telemetry_enabled,
                    "client_id": snap.settings.client_id,
                    "last_telemetry_utc_day": snap.settings.last_telemetry_utc_day,
                });
                io.emit_result(mode, &val, None);
                Ok(())
            }
            TelemetryCmd::Enable => {
                let updater = build_updater(ep)?;
                let snap = updater
                    .update_settings(UpdaterSettingsPatch {
                        update_check_enabled: Some(true),
                        telemetry_enabled: Some(true),
                        ..Default::default()
                    })
                    .map_err(CtlError::from_anyhow)?;
                sync_timer_best_effort(true);
                let val =
                    serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
                io.emit_result(mode, &val, Some("已开启匿名活跃统计"));
                Ok(())
            }
            TelemetryCmd::Disable => {
                let updater = build_updater(ep)?;
                let snap = updater
                    .update_settings(UpdaterSettingsPatch {
                        telemetry_enabled: Some(false),
                        ..Default::default()
                    })
                    .map_err(CtlError::from_anyhow)?;
                let val =
                    serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
                io.emit_result(mode, &val, Some("已关闭匿名活跃统计并清除本地匿名 ID"));
                Ok(())
            }
            TelemetryCmd::ResetId => {
                let updater = build_updater(ep)?;
                let snap = updater
                    .reset_telemetry_id()
                    .map_err(CtlError::from_anyhow)?;
                let val =
                    serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
                io.emit_result(mode, &val, Some("已重置本地匿名 UUID"));
                Ok(())
            }
            TelemetryCmd::Preview => {
                let updater = build_updater(ep)?;
                let (_online, active_mid, _rt) = ipc::query_runtime_identity(ep);
                let payload = updater.preview_telemetry_payload(&active_mid);
                let val = serde_json::to_value(&payload)
                    .map_err(|e| CtlError::internal(e.to_string()))?;
                io.emit_result(mode, &val, None);
                Ok(())
            }
        },
    }
}
