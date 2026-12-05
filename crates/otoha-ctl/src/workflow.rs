//! 统一控制面业务编排：更新周期、定时静默检查、模型在线安装热切换、回滚、聚合快照与体检。
//!
//! 所有涉及下载与模型热切的动作统一持 `update-task.lock` 互斥，进度通过通用回调输出，
//! 便于命令行终端打印、NDJSON 流式推送给 Otoha Studio 以及定时任务静默执行复用同一套实现。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    error::{CtlError, CtlResult},
    ipc, lock, notify, service,
    updater::{
        UpdaterService,
        types::{StagedAppUpdate, UpdateProgressEvent, UpdaterStateSnapshot},
    },
};
use serde_json::{Value, json};
use std::fs;

/// 历史远程短词开关已在 1205h 世代正式退场，新版本始终走神经网络预测，不再下发该特性补丁。
pub fn sync_remote_feature_flags(_endpoint: &str, _updater: &UpdaterService) -> bool {
    false
}

/// 更新周期执行摘要（同时服务于 `update check`、`update run` 与 `update tick`）。
pub struct UpdateCycleReport {
    pub snapshot: UpdaterStateSnapshot,
    pub skipped_no_consent: bool,
    pub skipped_busy: bool,
    pub auto_swapped_model_id: Option<String>,
    pub auto_updated_lexicons: Vec<String>,
    pub auto_updated_rules: Vec<String>,
    pub staged_app_version: Option<String>,
    pub feature_flags_synced: bool,
}

/// 执行一轮更新检查；当 `apply_auto_actions == true` 时同时执行模型自动热更新与 Windows 安装包预下载。
pub async fn run_update_cycle<F>(
    endpoint: &str,
    updater: &UpdaterService,
    force_manual: bool,
    apply_auto_actions: bool,
    busy_is_silent_skip: bool,
    mut on_progress: F,
) -> CtlResult<UpdateCycleReport>
where
    F: FnMut(UpdateProgressEvent),
{
    if !updater.is_update_check_allowed() && !force_manual {
        return Ok(UpdateCycleReport {
            snapshot: updater.snapshot(),
            skipped_no_consent: true,
            skipped_busy: false,
            auto_swapped_model_id: None,
            auto_updated_lexicons: Vec::new(),
            auto_updated_rules: Vec::new(),
            staged_app_version: None,
            feature_flags_synced: false,
        });
    }

    let task_lock = lock::try_lock_update_task(updater.state_path())
        .map_err(CtlError::from_anyhow)?;
    let Some(_task_guard) = task_lock else {
        if busy_is_silent_skip {
            return Ok(UpdateCycleReport {
                snapshot: updater.snapshot(),
                skipped_no_consent: false,
                skipped_busy: true,
                auto_swapped_model_id: None,
                auto_updated_lexicons: Vec::new(),
                auto_updated_rules: Vec::new(),
                staged_app_version: None,
                feature_flags_synced: false,
            });
        }
        return Err(CtlError::task_busy("另一项更新任务正在运行中，请稍候"));
    };

    let (runtime_online, active_model_id, runtime_ver) = ipc::query_runtime_identity(endpoint);

    let outcome = updater
        .check_now(&active_model_id, &runtime_ver, force_manual)
        .await
        .map_err(CtlError::from_anyhow)?;

    let feature_flags_synced = if runtime_online {
        sync_remote_feature_flags(endpoint, updater)
    } else {
        false
    };

    let mut auto_swapped_model_id = None;
    let mut auto_updated_lexicons = Vec::new();
    let mut auto_updated_rules = Vec::new();
    let mut staged_app_version = None;

    if apply_auto_actions && runtime_online && let Some(model) = outcome.auto_model_target {
        let model_id = model.model_id.clone();
        match updater
            .download_model_to_cache(&model_id, &runtime_ver, &mut on_progress)
            .await
        {
            Ok((_entry, omp_path, busy_guard)) => {
                on_progress(UpdateProgressEvent {
                    kind: "model".to_owned(),
                    target_id: model_id.clone(),
                    stage: "importing".to_owned(),
                    mirror_name: String::new(),
                    downloaded_bytes: model.size_bytes,
                    total_bytes: model.size_bytes,
                    percent: 100.0,
                    message: format!("正在解包并热切换模型 {model_id}..."),
                });
                let omp_str = omp_path.to_string_lossy().to_string();
                let swap_res: Result<(), String> = (|| {
                    let imp = ipc::import_model(endpoint, &omp_str).map_err(|e| e.to_string())?;
                    if !imp["ok"].as_bool().unwrap_or(false) {
                        return Err(imp["error"]
                            .as_str()
                            .unwrap_or("导入模型失败")
                            .to_owned());
                    }
                    let already_active = imp["auto_activated"].as_bool().unwrap_or(false)
                        && imp["model_id"].as_str() == Some(model_id.as_str());
                    if !already_active {
                        let sw =
                            ipc::switch_model(endpoint, &model_id).map_err(|e| e.to_string())?;
                        if !sw["ok"].as_bool().unwrap_or(false) {
                            return Err(sw["error"]
                                .as_str()
                                .unwrap_or("热切换模型失败")
                                .to_owned());
                        }
                    }
                    Ok(())
                })();
                let _ = fs::remove_file(&omp_path);
                drop(busy_guard);
                match swap_res {
                    Ok(()) => {
                        updater.record_auto_model_swap(
                            (!active_model_id.is_empty()).then_some(active_model_id.clone()),
                            &model_id,
                        );
                        auto_swapped_model_id = Some(model_id.clone());
                        on_progress(UpdateProgressEvent {
                            kind: "model".to_owned(),
                            target_id: model_id.clone(),
                            stage: "done".to_owned(),
                            mirror_name: String::new(),
                            downloaded_bytes: model.size_bytes,
                            total_bytes: model.size_bytes,
                            percent: 100.0,
                            message: format!("已自动热更新至模型 {model_id}"),
                        });
                    }
                    Err(e) => {
                        updater.record_auto_model_failure(&model_id, &e);
                        on_progress(UpdateProgressEvent {
                            kind: "model".to_owned(),
                            target_id: model_id.clone(),
                            stage: "error".to_owned(),
                            mirror_name: String::new(),
                            downloaded_bytes: 0,
                            total_bytes: model.size_bytes,
                            percent: 0.0,
                            message: format!("自动更新模型 {model_id} 失败：{e}"),
                        });
                    }
                }
            }
            Err(e) => {
                updater.record_auto_model_failure(&model_id, &e.to_string());
                on_progress(UpdateProgressEvent {
                    kind: "model".to_owned(),
                    target_id: model_id.clone(),
                    stage: "error".to_owned(),
                    mirror_name: String::new(),
                    downloaded_bytes: 0,
                    total_bytes: model.size_bytes,
                    percent: 0.0,
                    message: format!("自动下载模型 {model_id} 失败：{e}"),
                });
            }
        }
    }

    if apply_auto_actions && let Some((rel, asset)) = outcome.auto_app_target {
        match updater
            .download_app_installer(&rel.version, &mut on_progress)
            .await
        {
            Ok(staged) => {
                staged_app_version = Some(staged.version.clone());
                on_progress(UpdateProgressEvent {
                    kind: "app".to_owned(),
                    target_id: rel.version.clone(),
                    stage: "done".to_owned(),
                    mirror_name: String::new(),
                    downloaded_bytes: asset.size_bytes,
                    total_bytes: asset.size_bytes,
                    percent: 100.0,
                    message: format!("v{} 安装包已下载并校验就绪", rel.version),
                });
            }
            Err(e) => {
                on_progress(UpdateProgressEvent {
                    kind: "app".to_owned(),
                    target_id: rel.version.clone(),
                    stage: "error".to_owned(),
                    mirror_name: String::new(),
                    downloaded_bytes: 0,
                    total_bytes: asset.size_bytes,
                    percent: 0.0,
                    message: format!("预下载 v{} 安装包失败：{e}", rel.version),
                });
            }
        }
    }

    // 自动热升级本地已安装的官方 OLP 词库包与 ORP 规则包（保持原有启停状态不变）
    if apply_auto_actions && runtime_online {
        let installed_lexicons: Vec<(String, String)> = ipc::list_lexicon_packs(endpoint)
            .ok()
            .and_then(|v| v["packs"].as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p["valid"].as_bool().unwrap_or(false))
            .filter_map(|p| {
                Some((
                    p["lexicon_id"].as_str()?.to_owned(),
                    p["version"].as_str()?.to_owned(),
                ))
            })
            .collect();
        let installed_rules: Vec<(String, String)> = ipc::list_rule_packs(endpoint)
            .ok()
            .and_then(|v| v["packs"].as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p["valid"].as_bool().unwrap_or(false))
            .filter_map(|p| {
                Some((
                    p["rule_id"].as_str()?.to_owned(),
                    p["version"].as_str()?.to_owned(),
                ))
            })
            .collect();
        let (lex_targets, rule_targets) =
            updater.decide_auto_pack_targets(&installed_lexicons, &installed_rules, &runtime_ver);

        for lex_entry in lex_targets {
            let lid = lex_entry.lexicon_id.clone();
            if let Ok((_e, olp_path, busy_guard)) = updater
                .download_lexicon_to_cache(&lid, &runtime_ver, &mut on_progress)
                .await
            {
                let p_str = olp_path.to_string_lossy().to_string();
                let ok = ipc::import_lexicon_pack(endpoint, &p_str, false)
                    .ok()
                    .and_then(|v| v["ok"].as_bool())
                    .unwrap_or(false);
                let _ = fs::remove_file(&olp_path);
                drop(busy_guard);
                if ok {
                    auto_updated_lexicons.push(lid.clone());
                    on_progress(UpdateProgressEvent {
                        kind: "lexicon".to_owned(),
                        target_id: lid.clone(),
                        stage: "done".to_owned(),
                        mirror_name: String::new(),
                        downloaded_bytes: lex_entry.size_bytes,
                        total_bytes: lex_entry.size_bytes,
                        percent: 100.0,
                        message: format!("已自动更新词库包 {lid} 至 v{}", lex_entry.version),
                    });
                }
            }
        }
        for rule_entry in rule_targets {
            let rid = rule_entry.rule_id.clone();
            if let Ok((_e, orp_path, busy_guard)) = updater
                .download_rule_to_cache(&rid, &runtime_ver, &mut on_progress)
                .await
            {
                let p_str = orp_path.to_string_lossy().to_string();
                let ok = ipc::import_rule_pack(endpoint, &p_str, false)
                    .ok()
                    .and_then(|v| v["ok"].as_bool())
                    .unwrap_or(false);
                let _ = fs::remove_file(&orp_path);
                drop(busy_guard);
                if ok {
                    auto_updated_rules.push(rid.clone());
                    on_progress(UpdateProgressEvent {
                        kind: "rule".to_owned(),
                        target_id: rid.clone(),
                        stage: "done".to_owned(),
                        mirror_name: String::new(),
                        downloaded_bytes: rule_entry.size_bytes,
                        total_bytes: rule_entry.size_bytes,
                        percent: 100.0,
                        message: format!("已自动更新规则包 {rid} 至 v{}", rule_entry.version),
                    });
                }
            }
        }
    }

    // 在构造最终快照前显式释放任务锁，避免 snapshot() 误将本进程尚持有的锁识别为跨进程忙碌态
    drop(_task_guard);

    Ok(UpdateCycleReport {
        snapshot: updater.snapshot(),
        skipped_no_consent: outcome.skipped_no_consent,
        skipped_busy: false,
        auto_swapped_model_id,
        auto_updated_lexicons,
        auto_updated_rules,
        staged_app_version,
        feature_flags_synced,
    })
}

/// OS 定时器静默入口：未授权或锁冲突直接退出 0；仅在发生自动模型切换或发现新版应用时发桌面通知。
pub async fn run_update_tick(
    endpoint: &str,
    updater: &UpdaterService,
) -> CtlResult<UpdateCycleReport> {
    let report = run_update_cycle(endpoint, updater, false, true, true, |_| {}).await?;
    if report.skipped_no_consent || report.skipped_busy {
        return Ok(report);
    }
    if let Some(mid) = &report.auto_swapped_model_id {
        notify::send_desktop_notification(
            "Otoha 模型已自动热更新",
            &format!("已平滑切换至新模型 {mid}，如需回退可运行 otohactl model rollback。"),
            false,
        );
    } else if report.snapshot.app_update_available
        && let Some(rel) = &report.snapshot.preferred_app_release
    {
        let hint = if report.snapshot.can_auto_update_app {
            "可在 Otoha Studio 或运行 otohactl update apply 完成升级。"
        } else {
            "请运行官方安装脚本升级：curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh"
        };
        notify::send_desktop_notification(
            &format!("发现 Otoha 新版本 v{}", rel.version),
            hint,
            false,
        );
    }
    Ok(report)
}

/// 从已验签在线目录下载指定模型（省略 `model_id` 时取官方首选），校验并导入/可选热激活。
pub async fn download_and_install_model<F>(
    endpoint: &str,
    updater: &UpdaterService,
    requested_model_id: Option<&str>,
    auto_switch: bool,
    mut on_progress: F,
) -> CtlResult<UpdaterStateSnapshot>
where
    F: FnMut(UpdateProgressEvent),
{
    let (online, _active_mid, runtime_ver) = ipc::query_runtime_identity(endpoint);
    if !online {
        return Err(CtlError::runtime_offline(
            "otoha-runtime 后台离线，请先运行 otohactl service start 后再安装模型",
        ));
    }

    let Some(_task_guard) = lock::try_lock_update_task(updater.state_path())
        .map_err(CtlError::from_anyhow)?
    else {
        return Err(CtlError::task_busy("另一项更新任务正在运行中，请稍候"));
    };

    let model_id = match requested_model_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => id.to_owned(),
        None => {
            let snap = updater.snapshot();
            snap.catalog
                .as_ref()
                .map(|c| c.models.preferred_model_id.clone())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    CtlError::invalid_argument(
                        "尚未获取签名目录或未指定模型 ID，请先运行 otohactl update check",
                    )
                })?
        }
    };

    let (entry, omp_path, busy_guard) = updater
        .download_model_to_cache(&model_id, &runtime_ver, &mut on_progress)
        .await
        .map_err(CtlError::from_anyhow)?;

    on_progress(UpdateProgressEvent {
        kind: "model".to_owned(),
        target_id: model_id.clone(),
        stage: "importing".to_owned(),
        mirror_name: String::new(),
        downloaded_bytes: entry.size_bytes,
        total_bytes: entry.size_bytes,
        percent: 100.0,
        message: format!("正在解包并校验 {}...", entry.display_name),
    });

    let omp_str = omp_path.to_string_lossy().to_string();
    let import_res: CtlResult<bool> = (|| {
        let imp = ipc::import_model(endpoint, &omp_str)
            .map_err(|e| CtlError::runtime_offline(e.to_string()))?;
        if !imp["ok"].as_bool().unwrap_or(false) {
            return Err(CtlError::internal(
                imp["error"].as_str().unwrap_or("导入模型失败"),
            ));
        }
        let auto_activated = imp["auto_activated"].as_bool().unwrap_or(false)
            && imp["model_id"].as_str() == Some(model_id.as_str());
        if auto_switch && !auto_activated {
            let sw = ipc::switch_model(endpoint, &model_id)
                .map_err(|e| CtlError::runtime_offline(e.to_string()))?;
            if !sw["ok"].as_bool().unwrap_or(false) {
                return Err(CtlError::internal(
                    sw["error"].as_str().unwrap_or("启用模型失败"),
                ));
            }
        }
        Ok(auto_activated)
    })();

    let _ = fs::remove_file(&omp_path);
    drop(busy_guard);
    let auto_activated = import_res?;

    if auto_switch || auto_activated {
        updater.note_manual_model_switch(&model_id);
    }
    updater.clear_last_error();
    on_progress(UpdateProgressEvent {
        kind: "model".to_owned(),
        target_id: model_id.clone(),
        stage: "done".to_owned(),
        mirror_name: String::new(),
        downloaded_bytes: entry.size_bytes,
        total_bytes: entry.size_bytes,
        percent: 100.0,
        message: if auto_switch {
            format!("模型 {} 已安装并热激活", entry.display_name)
        } else {
            format!("模型 {} 已安装至本地仓库", entry.display_name)
        },
    });
    // 显式释放任务锁后再生成最终快照，防止返回虚假的忙碌态
    drop(_task_guard);
    Ok(updater.snapshot())
}

/// 从已验签官方目录下载指定 `.olp` 词库包，校验 SHA-256 并导入受管仓库（默认自动启用）。
pub async fn download_and_install_lexicon_pack<F>(
    endpoint: &str,
    updater: &UpdaterService,
    lexicon_id: &str,
    auto_enable: bool,
    mut on_progress: F,
) -> CtlResult<Value>
where
    F: FnMut(UpdateProgressEvent),
{
    let (online, _active_mid, runtime_ver) = ipc::query_runtime_identity(endpoint);
    if !online {
        return Err(CtlError::runtime_offline(
            "otoha-runtime 后台离线，请先运行 otohactl service start 后再安装词库包",
        ));
    }

    let Some(_task_guard) = lock::try_lock_update_task(updater.state_path())
        .map_err(CtlError::from_anyhow)?
    else {
        return Err(CtlError::task_busy("另一项更新任务正在运行中，请稍候"));
    };

    let (entry, olp_path, busy_guard) = updater
        .download_lexicon_to_cache(lexicon_id, &runtime_ver, &mut on_progress)
        .await
        .map_err(CtlError::from_anyhow)?;

    on_progress(UpdateProgressEvent {
        kind: "lexicon".to_owned(),
        target_id: lexicon_id.to_owned(),
        stage: "importing".to_owned(),
        mirror_name: String::new(),
        downloaded_bytes: entry.size_bytes,
        total_bytes: entry.size_bytes,
        percent: 100.0,
        message: format!("正在解包并校验词库包 {}...", entry.display_name),
    });

    let p_str = olp_path.to_string_lossy().to_string();
    let imp_res = ipc::import_lexicon_pack(endpoint, &p_str, auto_enable)
        .map_err(|e| CtlError::runtime_offline(e.to_string()));
    let _ = fs::remove_file(&olp_path);
    drop(busy_guard);
    let imp = imp_res?;
    if !imp["ok"].as_bool().unwrap_or(false) {
        return Err(CtlError::internal(
            imp["error"].as_str().unwrap_or("导入扩展词库包失败"),
        ));
    }
    updater.clear_last_error();
    on_progress(UpdateProgressEvent {
        kind: "lexicon".to_owned(),
        target_id: lexicon_id.to_owned(),
        stage: "done".to_owned(),
        mirror_name: String::new(),
        downloaded_bytes: entry.size_bytes,
        total_bytes: entry.size_bytes,
        percent: 100.0,
        message: format!("词库包 {} v{} 已安装并生效", entry.display_name, entry.version),
    });
    drop(_task_guard);
    Ok(imp)
}

/// 从已验签官方目录下载指定 `.orp` 规则包，校验 SHA-256 并导入受管仓库（默认自动启用）。
pub async fn download_and_install_rule_pack<F>(
    endpoint: &str,
    updater: &UpdaterService,
    rule_id: &str,
    auto_enable: bool,
    mut on_progress: F,
) -> CtlResult<Value>
where
    F: FnMut(UpdateProgressEvent),
{
    let (online, _active_mid, runtime_ver) = ipc::query_runtime_identity(endpoint);
    if !online {
        return Err(CtlError::runtime_offline(
            "otoha-runtime 后台离线，请先运行 otohactl service start 后再安装规则包",
        ));
    }

    let Some(_task_guard) = lock::try_lock_update_task(updater.state_path())
        .map_err(CtlError::from_anyhow)?
    else {
        return Err(CtlError::task_busy("另一项更新任务正在运行中，请稍候"));
    };

    let (entry, orp_path, busy_guard) = updater
        .download_rule_to_cache(rule_id, &runtime_ver, &mut on_progress)
        .await
        .map_err(CtlError::from_anyhow)?;

    on_progress(UpdateProgressEvent {
        kind: "rule".to_owned(),
        target_id: rule_id.to_owned(),
        stage: "importing".to_owned(),
        mirror_name: String::new(),
        downloaded_bytes: entry.size_bytes,
        total_bytes: entry.size_bytes,
        percent: 100.0,
        message: format!("正在解包并校验规则包 {}...", entry.display_name),
    });

    let p_str = orp_path.to_string_lossy().to_string();
    let imp_res = ipc::import_rule_pack(endpoint, &p_str, auto_enable)
        .map_err(|e| CtlError::runtime_offline(e.to_string()));
    let _ = fs::remove_file(&orp_path);
    drop(busy_guard);
    let imp = imp_res?;
    if !imp["ok"].as_bool().unwrap_or(false) {
        return Err(CtlError::internal(
            imp["error"].as_str().unwrap_or("导入规则包失败"),
        ));
    }
    updater.clear_last_error();
    on_progress(UpdateProgressEvent {
        kind: "rule".to_owned(),
        target_id: rule_id.to_owned(),
        stage: "done".to_owned(),
        mirror_name: String::new(),
        downloaded_bytes: entry.size_bytes,
        total_bytes: entry.size_bytes,
        percent: 100.0,
        message: format!("规则包 {} v{} 已安装并生效", entry.display_name, entry.version),
    });
    drop(_task_guard);
    Ok(imp)
}

/// 回滚至上次自动模型热更新前的旧模型，并记录手动钉选。
pub fn rollback_previous_model(
    endpoint: &str,
    updater: &UpdaterService,
) -> CtlResult<UpdaterStateSnapshot> {
    let prev = updater
        .snapshot()
        .settings
        .previous_model_id
        .ok_or_else(|| CtlError::invalid_argument("没有可回滚的上一版本模型记录"))?;
    let sw = ipc::switch_model(endpoint, &prev)
        .map_err(|e| CtlError::runtime_offline(e.to_string()))?;
    if !sw["ok"].as_bool().unwrap_or(false) {
        return Err(CtlError::internal(
            sw["error"].as_str().unwrap_or("回滚模型失败"),
        ));
    }
    updater.note_manual_model_switch(&prev);
    Ok(updater.snapshot())
}

/// 下载并校验 Windows 程序安装包（持有任务互斥锁）。
pub async fn download_app_update<F>(
    updater: &UpdaterService,
    version: &str,
    mut on_progress: F,
) -> CtlResult<(StagedAppUpdate, UpdaterStateSnapshot)>
where
    F: FnMut(UpdateProgressEvent),
{
    let Some(_task_guard) = lock::try_lock_update_task(updater.state_path())
        .map_err(CtlError::from_anyhow)?
    else {
        return Err(CtlError::task_busy("另一项更新任务正在运行中，请稍候"));
    };
    let staged = updater
        .download_app_installer(version, &mut on_progress)
        .await
        .map_err(CtlError::from_anyhow)?;
    on_progress(UpdateProgressEvent {
        kind: "app".to_owned(),
        target_id: staged.version.clone(),
        stage: "done".to_owned(),
        mirror_name: String::new(),
        downloaded_bytes: staged.size_bytes,
        total_bytes: staged.size_bytes,
        percent: 100.0,
        message: format!("v{} 安装包已下载并完成校验", staged.version),
    });
    // 显式释放任务锁后再生成最终快照，防止返回虚假的忙碌态
    drop(_task_guard);
    Ok((staged, updater.snapshot()))
}

/// 聚合快照：单次进程调用返回 Studio 主界面或托盘所需的全量状态，消除多子进程冷启动开销。
pub fn collect_snapshot(endpoint: &str, updater: &UpdaterService, tray_only: bool) -> Value {
    let status = ipc::get_status(endpoint).ok();
    let runtime_online = status.is_some();
    let active_model_id = status
        .as_ref()
        .and_then(|s| s["model_id"].as_str())
        .unwrap_or("")
        .to_owned();
    let models = if runtime_online {
        ipc::list_models(endpoint).ok()
    } else {
        None
    };
    let updater_snap = updater.snapshot();

    if tray_only {
        let offline_privacy = if runtime_online {
            status
                .as_ref()
                .and_then(|s| s["privacy_mode"].as_bool())
                .unwrap_or(false)
        } else {
            crate::config_bridge::load_config_from_disk_readonly(updater.config_path()).privacy_mode
        };
        return json!({
            "ok": true,
            "runtime_online": runtime_online,
            "privacy_mode": offline_privacy,
            "status": status,
            "models": models,
            "updater": updater_snap,
        });
    }

    let config = if runtime_online {
        ipc::get_config(endpoint).ok()
    } else {
        let cfg = crate::config_bridge::load_config_from_disk_readonly(updater.config_path());
        Some(json!({
            "type": "config",
            "ok": true,
            "runtime_online": false,
            "config_version": 0,
            "config": cfg,
            "model_id": "",
        }))
    };
    let schemes = if runtime_online {
        ipc::list_schemes(endpoint).ok()
    } else {
        None
    };
    let lexicon_packs = if runtime_online {
        ipc::list_lexicon_packs(endpoint).ok()
    } else {
        None
    };
    let rule_packs = if runtime_online {
        ipc::list_rule_packs(endpoint).ok()
    } else {
        None
    };
    let service_status = service::query_service_status_with_online(runtime_online);
    let telemetry_preview = updater.preview_telemetry_payload(&active_model_id);
    let learning = status
        .as_ref()
        .and_then(|s| s.get("learning").cloned())
        .unwrap_or_else(|| {
            let st = crate::learning_bridge::get_learning_status(
                endpoint,
                updater.config_path(),
                &crate::paths::default_learning_db_path(),
            );
            serde_json::to_value(st).unwrap_or(Value::Null)
        });

    json!({
        "ok": true,
        "runtime_online": runtime_online,
        "status": status,
        "config": config,
        "models": models,
        "lexicon_packs": lexicon_packs,
        "rule_packs": rule_packs,
        "schemes": schemes,
        "service": service_status,
        "updater": updater_snap,
        "telemetry_preview": telemetry_preview,
        "learning": learning,
    })
}

/// 一站式体检：合并 `otoha-runtime` 引擎体检、OS 服务/定时器状态与更新公钥状态。
pub fn run_doctor(endpoint: &str, updater: &UpdaterService) -> Value {
    let runtime_diag = ipc::run_diagnostics(endpoint).ok();
    let service_status = service::query_service_status_with_online(runtime_diag.is_some());
    let updater_snap = updater.snapshot();
    let (ed25519_count, pgp_count) = updater.trusted_key_count();

    let mut checks = runtime_diag
        .as_ref()
        .and_then(|d| d["checks"].as_array().cloned())
        .unwrap_or_default();

    if runtime_diag.is_none() {
        checks.insert(
            0,
            json!({
                "id": "runtime_ipc",
                "title": "本地推理引擎连接",
                "status": "error",
                "detail": format!("otoha-runtime 未响应（{endpoint}）"),
                "hint": "可点击顶部「立即启动」或运行 otohactl service start 拉起守护进程。",
            }),
        );
    }

    checks.push(json!({
        "id": "service_manager",
        "title": "系统服务托管状态",
        "status": if service_status.runtime_service_enabled { "ok" } else { "warn" },
        "detail": format!(
            "托管器 {} · runtime 服务{}（{}）· 定时更新{}（{}）",
            service_status.manager,
            if service_status.runtime_service_installed { "已安装" } else { "未安装" },
            if service_status.runtime_service_enabled { "已启用" } else { "未启用" },
            if service_status.update_timer_installed { "已安装" } else { "未安装" },
            if service_status.update_timer_enabled { "已启用" } else { "未启用" },
        ),
        "hint": if service_status.runtime_service_enabled {
            ""
        } else {
            "可运行 otohactl service install 注册系统级守护进程与定时更新任务。"
        },
    }));

    checks.push(json!({
        "id": "updater_keys",
        "title": "更新目录数字签名公钥环",
        "status": if ed25519_count + pgp_count > 0 { "ok" } else { "warn" },
        "detail": format!(
            "内置 OpenPGP 公钥 {pgp_count} 把、Ed25519 公钥 {ed25519_count} 把 · 更新源：{}",
            if updater_snap.effective_endpoint.is_empty() {
                "未配置"
            } else {
                &updater_snap.effective_endpoint
            }
        ),
        "hint": if ed25519_count + pgp_count > 0 {
            ""
        } else {
            "当前为开发构建（未注入官方发版公钥），仅影响在线签名目录校验。"
        },
    }));

    #[cfg(target_os = "linux")]
    checks.extend(service::linux::collect_linux_fcitx5_doctor_checks());

    let has_error = checks.iter().any(|c| c["status"] == "error");
    let lexicon = runtime_diag
        .as_ref()
        .and_then(|d| d.get("lexicon"))
        .cloned()
        .unwrap_or(Value::Null);
    json!({
        "ok": !has_error,
        "runtime_online": runtime_diag.is_some(),
        "endpoint": endpoint,
        "config_path": updater.config_path(),
        "state_path": updater.state_path(),
        "service": service_status,
        "checks": checks,
        "lexicon": lexicon,
        "runtime_diagnostics": runtime_diag,
    })
}
