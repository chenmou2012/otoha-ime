//! 内建异步后台更新轮询器（替代 `otoha-update.timer`）：
//! - 每 6 小时以 `If-None-Match` 轻量检查一次签名目录；
//! - 仅在 `consent_decided && update_check_enabled` 时发起网络请求；
//! - 仅在 `telemetry_enabled` 时每 UTC 自然日至多发送一次 6 字段匿名心跳；
//! - 严格隔离在独立 Tokio 任务中运行，绝不阻塞主推理工作线程。
//!
//! 许可证：GPL-3.0-or-later

use crate::{UpdaterService, types::UpdateProgressEvent};
use anyhow::Result;
use std::{
    path::Path,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

/// 已安装的扩展词库包与规则包版本列表：`(lexicons: [(id, ver)], rules: [(id, ver)])`。
pub type InstalledPackVersions = (Vec<(String, String)>, Vec<(String, String)>);

/// 守护进程宿主回调接口，用于后台自动下载完成后热导入/热切换模型与扩展包。
pub trait UpdaterHostCallbacks: Send + Sync + 'static {
    /// 返回当前活跃模型 ID 与运行时版本号 `(active_model_id, runtime_version)`。
    fn runtime_identity(&self) -> (String, String);

    /// 返回当前已安装的扩展词库包与规则包版本列表。
    fn installed_pack_versions(&self) -> InstalledPackVersions;

    /// 导入本地已校验 `.omp` 并切换为活跃模型，返回 `(prev_model_id, new_model_id)`。
    fn import_and_switch_model(&self, omp_path: &Path) -> Result<(Option<String>, String)>;

    /// 导入本地已校验 `.olp` 词库包并热重载。
    fn import_lexicon_pack(&self, olp_path: &Path) -> Result<()>;

    /// 导入本地已校验 `.orp` 规则包并热重载。
    fn import_rule_pack(&self, orp_path: &Path) -> Result<()>;
}

/// 执行一次完整的更新检查与可选自动应用流程（供后台 6h 轮询与显式 `UpdaterCheckNow` RPC 复用）。
pub async fn run_check_and_auto_apply<F>(
    service: &UpdaterService,
    host: &dyn UpdaterHostCallbacks,
    force_manual: bool,
    apply_auto_actions: bool,
    mut on_progress: F,
) -> Result<crate::CheckOutcome>
where
    F: FnMut(UpdateProgressEvent) + Send,
{
    let (active_model_id, runtime_version) = host.runtime_identity();
    let outcome = service
        .check_now(&active_model_id, &runtime_version, force_manual)
        .await?;

    if !apply_auto_actions || outcome.skipped_no_consent || outcome.skipped_no_endpoint {
        return Ok(outcome);
    }

    // 1. 自动模型热更新（仅在未钉选且允许自动更新时触发）
    if let Some(ref target) = outcome.auto_model_target {
        match service
            .download_model_to_cache(&target.model_id, &runtime_version, |ev| {
                service.publish_progress(ev.clone());
                on_progress(ev);
            })
            .await
        {
            Ok((entry, omp_path, _guard)) => {
                let import_ev = UpdateProgressEvent {
                    kind: "model".to_owned(),
                    target_id: entry.model_id.clone(),
                    stage: "importing".to_owned(),
                    mirror_name: String::new(),
                    downloaded_bytes: entry.size_bytes,
                    total_bytes: entry.size_bytes,
                    percent: 100.0,
                    message: format!("正在自动热切换模型 {}...", entry.display_name),
                };
                service.publish_progress(import_ev.clone());
                on_progress(import_ev);

                match host.import_and_switch_model(&omp_path) {
                    Ok((prev_id, new_id)) => {
                        service.record_auto_model_swap(prev_id, &new_id);
                    }
                    Err(e) => {
                        service.record_auto_model_failure(&entry.model_id, &e.to_string());
                    }
                }
                let _ = std::fs::remove_file(&omp_path);
                service.clear_progress();
            }
            Err(e) => {
                service.record_auto_model_failure(&target.model_id, &e.to_string());
                service.clear_progress();
            }
        }
    }

    // 2. 自动静默更新已安装的官方 OLP 词库包与 ORP 规则包
    let (installed_lex, installed_rules) = host.installed_pack_versions();
    let (lex_targets, rule_targets) =
        service.decide_auto_pack_targets(&installed_lex, &installed_rules, &runtime_version);
    for lex in lex_targets {
        if let Ok((_entry, olp_path, _guard)) = service
            .download_lexicon_to_cache(&lex.lexicon_id, &runtime_version, |ev| {
                service.publish_progress(ev.clone());
                on_progress(ev);
            })
            .await
        {
            let _ = host.import_lexicon_pack(&olp_path);
            let _ = std::fs::remove_file(&olp_path);
            service.clear_progress();
        }
    }
    for rule in rule_targets {
        if let Ok((_entry, orp_path, _guard)) = service
            .download_rule_to_cache(&rule.rule_id, &runtime_version, |ev| {
                service.publish_progress(ev.clone());
                on_progress(ev);
            })
            .await
        {
            let _ = host.import_rule_pack(&orp_path);
            let _ = std::fs::remove_file(&orp_path);
            service.clear_progress();
        }
    }

    // 3. 自动静默预下载 Linux 便携版程序更新包（需用户手动确认安装或下次重启应用）
    if let Some((ref rel, _)) = outcome.auto_app_target {
        let _ = service
            .download_app_installer(&rel.version, |ev| {
                service.publish_progress(ev.clone());
                on_progress(ev);
            })
            .await;
        service.clear_progress();
    }

    Ok(outcome)
}

/// 启动守护进程内建周期后台轮询任务（每 6 小时执行一次，替代旧版 `otoha-update.timer`）。
pub fn spawn_background_poller(
    service: Arc<UpdaterService>,
    host: Arc<dyn UpdaterHostCallbacks>,
    initial_delay: Duration,
) -> tokio::task::JoinHandle<()> {
    service
        .background_poller_active
        .store(true, Ordering::Relaxed);
    let interval_secs = service.poll_interval_secs().max(60);
    tokio::spawn(async move {
        if !initial_delay.is_zero() {
            tokio::time::sleep(initial_delay).await;
        }
        let mut ticker = tokio::time::interval(Duration::from_secs(interval_secs));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            if !service.is_update_check_allowed() {
                continue;
            }
            let _ = run_check_and_auto_apply(&service, host.as_ref(), false, true, |_| {}).await;
        }
    })
}
