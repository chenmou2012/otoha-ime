//! Otoha Studio 更新检测、多版本目录、模型自动热更新与 Opt-in 匿名活跃度总控模块。
//!
//! 许可证：GPL-3.0-or-later
//! 隐私红线：
//! - 仅在 `otoha-studio` 内运行，`otoha-runtime` 与输入法前端保持零网络依赖；
//! - 用户未完成首次显式同意（`consent_decided == false`）前绝不发出任何网络请求；
//! - 仅当 `telemetry_enabled == true` 时，每 UTC 自然日至多发送一次 6 字段匿名心跳。

pub mod config;
pub mod download;
pub mod platform;
pub mod types;
pub mod verify;

mod sync;
#[cfg(test)]
mod tests;

use self::sync::FetchCatalogResult;
use crate::updater::{
    config::{
        UpdaterPersistedConfig, default_updater_config_path, default_updates_cache_dir,
        load_persisted_config, save_persisted_config,
    },
    download::{build_http_client, download_verified_asset},
    platform::{
        can_auto_update_app, can_uninstall_from_studio, current_arch, current_os,
        launch_windows_installer,
    },
    types::{
        AnnouncementEntry, AppReleaseEntry, BinaryAsset, CatalogPayload, ConsentSubmission,
        HeartbeatPayload, ModelReleaseEntry, StagedAppUpdate, UpdateProgressEvent,
        UpdaterSettingsPatch, UpdaterStateSnapshot,
    },
    verify::{
        COMPILE_TIME_UPDATE_BASE_URL, TrustedKeyRing, announcement_matches,
        check_model_runtime_compat, default_trusted_key_ring, is_allowed_url, is_newer_version,
        verify_catalog_envelope_with_keys, verify_file_sha256_and_size,
    },
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use chrono::Utc;
use std::{path::PathBuf, sync::Mutex};

pub(super) const MAX_AUTO_MODEL_FAILURES: u32 = 3;
pub(super) const MAX_CATALOG_RESPONSE_BYTES: usize = 1024 * 1024;

/// 异步取消安全 RAII 守卫：离开作用域（含 Future 被丢弃或异常返回）自动重置 `checking`。
struct CheckingGuard<'a>(&'a Mutex<UpdaterInner>);
impl Drop for CheckingGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut g) = self.0.lock() {
            g.checking = false;
        }
    }
}

/// 异步取消安全 RAII 守卫：离开作用域自动释放 `busy_task`（可跨下载与模型解包切换全程持有）。
pub struct BusyTaskGuard<'a>(&'a Mutex<UpdaterInner>);
impl Drop for BusyTaskGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut g) = self.0.lock() {
            g.busy_task = None;
        }
    }
}

pub(super) struct UpdaterInner {
    pub(super) cfg: UpdaterPersistedConfig,
    pub(super) catalog: Option<CatalogPayload>,
    verified_sig_format: Option<String>,
    verified_key_id: Option<String>,
    checking: bool,
    busy_task: Option<String>,
    last_error: Option<String>,
}

/// 一次更新检查的结果摘要（供后台调度器决定是否继续执行模型热更新或安装包预下载）。
#[derive(Debug, Clone)]
pub struct CheckOutcome {
    pub skipped_no_consent: bool,
    pub skipped_no_endpoint: bool,
    pub telemetry_sent: bool,
    pub auto_model_target: Option<ModelReleaseEntry>,
    pub auto_app_target: Option<(AppReleaseEntry, BinaryAsset)>,
}

/// 挂载在 Tauri 全局状态的更新服务单例。
pub struct UpdaterService {
    pub(super) config_path: PathBuf,
    cache_dir: PathBuf,
    pub(super) app_version: String,
    default_endpoint: String,
    pub(super) trusted_keys: TrustedKeyRing,
    pub(super) allow_loopback_http: bool,
    pub(super) http: reqwest::Client,
    pub(super) inner: Mutex<UpdaterInner>,
}

impl UpdaterService {
    /// 生产环境构造：加载本地 `studio_updater.json` 与编译期内置公钥环，并验证离线缓存目录。
    pub fn new() -> Result<Self> {
        let config_path = default_updater_config_path();
        let cache_dir = default_updates_cache_dir();
        let default_endpoint = COMPILE_TIME_UPDATE_BASE_URL
            .unwrap_or("")
            .trim()
            .trim_end_matches('/')
            .to_owned();
        let trusted_keys = default_trusted_key_ring();
        Self::new_custom(
            config_path,
            cache_dir,
            env!("CARGO_PKG_VERSION").to_owned(),
            default_endpoint,
            trusted_keys,
            false,
        )
    }

    /// 可注入路径、公钥环与端点的构造函数（用于本地集成测试与自定义部署）。
    pub fn new_custom(
        config_path: PathBuf,
        cache_dir: PathBuf,
        app_version: String,
        default_endpoint: String,
        trusted_keys: TrustedKeyRing,
        allow_loopback_http: bool,
    ) -> Result<Self> {
        let mut cfg = load_persisted_config(&config_path);

        // 清理已失效的暂存安装包记录
        if let Some(staged) = &cfg.staged_app_update
            && (!PathBuf::from(&staged.path).is_file()
                || !is_newer_version(&app_version, &staged.version))
        {
            cfg.staged_app_update = None;
        }

        // 启动时用内置公钥重新核验本地缓存信封，不信任未经验签的磁盘缓存
        let (catalog, verified_sig_format, verified_key_id) = match &cfg.cached_envelope {
            Some(env) => match verify_catalog_envelope_with_keys(
                env,
                &trusted_keys,
                cfg.last_verified_seq,
                allow_loopback_http,
            ) {
                Ok(cat) => (
                    Some(cat),
                    Some(env.sig_format.clone()),
                    Some(env.key_id.clone()),
                ),
                Err(_) => (None, None, None),
            },
            None => (None, None, None),
        };

        let http = build_http_client()?;
        Ok(Self {
            config_path,
            cache_dir,
            app_version,
            default_endpoint: default_endpoint.trim_end_matches('/').to_owned(),
            trusted_keys,
            allow_loopback_http,
            http,
            inner: Mutex::new(UpdaterInner {
                cfg,
                catalog,
                verified_sig_format,
                verified_key_id,
                checking: false,
                busy_task: None,
                last_error: None,
            }),
        })
    }

    fn effective_endpoint_from(&self, cfg: &UpdaterPersistedConfig) -> String {
        cfg.custom_endpoint
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.default_endpoint)
            .trim()
            .trim_end_matches('/')
            .to_owned()
    }

    /// 获取供前端与托盘展示的完整状态快照。
    pub fn snapshot(&self) -> UpdaterStateSnapshot {
        let g = self.inner.lock().unwrap();
        let now = Utc::now();
        let os = current_os();
        let effective_endpoint = self.effective_endpoint_from(&g.cfg);

        let preferred_app_release = g.catalog.as_ref().and_then(|cat| {
            let target_ver = cat
                .apps
                .preferred_by_channel
                .get(&g.cfg.channel)
                .map(String::as_str)
                .unwrap_or(cat.apps.preferred_version.as_str());
            cat.apps
                .releases
                .iter()
                .find(|r| r.version == target_ver && !r.yanked)
                .or_else(|| cat.apps.releases.iter().find(|r| r.preferred && !r.yanked))
                .cloned()
        });

        let app_update_available = preferred_app_release
            .as_ref()
            .is_some_and(|rel| is_newer_version(&self.app_version, &rel.version));

        let mut all_matching_announcements: Vec<AnnouncementEntry> = Vec::new();
        let mut active_announcements: Vec<AnnouncementEntry> = Vec::new();
        if let Some(cat) = &g.catalog {
            for ann in &cat.announcements {
                if announcement_matches(ann, os, &self.app_version, now) {
                    all_matching_announcements.push(ann.clone());
                    let dismissed = g
                        .cfg
                        .dismissed_announcement_ids
                        .iter()
                        .any(|id| id == &ann.id);
                    if !dismissed || !ann.dismissible {
                        active_announcements.push(ann.clone());
                    }
                }
            }
        }

        UpdaterStateSnapshot {
            app_version: self.app_version.clone(),
            os: os.to_owned(),
            arch: current_arch().to_owned(),
            can_auto_update_app: can_auto_update_app(),
            can_uninstall_from_studio: can_uninstall_from_studio(),
            endpoint_configured: !effective_endpoint.is_empty(),
            effective_endpoint,
            checking: g.checking,
            busy_task: g.busy_task.clone(),
            last_checked_at: g.cfg.last_checked_at.clone(),
            last_error: g.last_error.clone(),
            verified_sig_format: g.verified_sig_format.clone(),
            verified_key_id: g.verified_key_id.clone(),
            verified_catalog_seq: g.cfg.last_verified_seq,
            settings: g.cfg.to_view(),
            app_update_available,
            preferred_app_release,
            staged_app_update: g.cfg.staged_app_update.clone(),
            catalog: g.catalog.clone(),
            active_announcements,
            all_matching_announcements,
        }
    }

    /// 判断当前是否已获用户同意允许联网检查更新。
    pub fn is_update_check_allowed(&self) -> bool {
        let g = self.inner.lock().unwrap();
        g.cfg.consent_decided && g.cfg.update_check_enabled
    }

    /// 保存首次联网授权弹窗结果。
    pub fn submit_consent(&self, req: ConsentSubmission) -> Result<UpdaterStateSnapshot> {
        {
            let mut g = self.inner.lock().unwrap();
            g.cfg.consent_decided = true;
            g.cfg.update_check_enabled = req.update_check_enabled;
            // 若未开启联网更新检测，则同时关闭匿名统计
            g.cfg.telemetry_enabled = req.update_check_enabled && req.telemetry_enabled;
            if let Some(auto_model) = req.auto_update_model {
                g.cfg.auto_update_model = auto_model;
            }
            if !g.cfg.telemetry_enabled {
                g.cfg.client_id = None;
                g.cfg.last_telemetry_utc_day = None;
            }
            g.cfg.sanitize();
            save_persisted_config(&self.config_path, &g.cfg)?;
        }
        Ok(self.snapshot())
    }

    /// 修改更新检测、匿名统计与自动更新偏好。
    pub fn update_settings(&self, patch: UpdaterSettingsPatch) -> Result<UpdaterStateSnapshot> {
        {
            let mut g = self.inner.lock().unwrap();
            g.cfg.consent_decided = true;
            if let Some(v) = patch.update_check_enabled {
                g.cfg.update_check_enabled = v;
                if !v {
                    g.cfg.telemetry_enabled = false;
                }
            }
            if let Some(v) = patch.telemetry_enabled {
                g.cfg.telemetry_enabled = v && g.cfg.update_check_enabled;
                if !g.cfg.telemetry_enabled {
                    g.cfg.client_id = None;
                    g.cfg.last_telemetry_utc_day = None;
                }
            }
            if let Some(v) = patch.auto_update_model {
                g.cfg.auto_update_model = v;
            }
            if let Some(v) = patch.model_update_scope {
                g.cfg.model_update_scope = v;
            }
            if let Some(v) = patch.auto_download_app_update {
                g.cfg.auto_download_app_update = v && can_auto_update_app();
            }
            if let Some(v) = patch.channel {
                g.cfg.channel = v;
            }
            if let Some(ep) = patch.custom_endpoint {
                let trimmed = ep.trim().trim_end_matches('/').to_owned();
                if !trimmed.is_empty() {
                    if !is_allowed_url(&trimmed, self.allow_loopback_http) {
                        bail!("自定义更新服务地址必须为合法 https:// 链接");
                    }
                    g.cfg.custom_endpoint = Some(trimmed);
                } else {
                    g.cfg.custom_endpoint = None;
                }
                g.cfg.last_etag = None;
            }
            g.cfg.sanitize();
            save_persisted_config(&self.config_path, &g.cfg)?;
        }
        Ok(self.snapshot())
    }

    /// 立即重置本地匿名随机 UUIDv4，断开与历史日期的留存关联（仅在开启遥测时允许分配新 ID）。
    pub fn reset_telemetry_id(&self) -> Result<UpdaterStateSnapshot> {
        {
            let mut g = self.inner.lock().unwrap();
            ensure!(
                g.cfg.telemetry_enabled,
                "匿名活跃统计当前处于关闭状态，未分配匿名 ID"
            );
            g.cfg.client_id = Some(uuid::Uuid::new_v4().to_string());
            g.cfg.last_telemetry_utc_day = None;
            save_persisted_config(&self.config_path, &g.cfg)?;
        }
        Ok(self.snapshot())
    }

    /// 返回用户透明预览的精确匿名上报 JSON 载荷（完全与线上发送结构一致）。
    pub fn preview_telemetry_payload(&self, active_model_id: &str) -> HeartbeatPayload {
        let g = self.inner.lock().unwrap();
        HeartbeatPayload {
            client_id: g
                .cfg
                .client_id
                .clone()
                .unwrap_or_else(|| "<关闭态不分配 ID>".to_owned()),
            os: current_os().to_owned(),
            arch: current_arch().to_owned(),
            app_version: self.app_version.clone(),
            model_id: if active_model_id.trim().is_empty() {
                "none".to_owned()
            } else {
                active_model_id.trim().to_owned()
            },
            channel: g.cfg.channel.clone(),
        }
    }

    /// 折叠指定公告，不再在顶部横幅重复弹出。
    pub fn dismiss_announcement(&self, ann_id: &str) -> Result<UpdaterStateSnapshot> {
        {
            let mut g = self.inner.lock().unwrap();
            if !g.cfg.dismissed_announcement_ids.iter().any(|x| x == ann_id) {
                g.cfg.dismissed_announcement_ids.push(ann_id.to_owned());
                g.cfg.sanitize();
                save_persisted_config(&self.config_path, &g.cfg)?;
            }
        }
        Ok(self.snapshot())
    }

    /// 当用户手动切换模型时同步更新钉选状态，防止后台自动更新把用户刚切回的旧版又切回去。
    ///
    /// 若切换目标是当前自动更新跟踪策略下的目标模型（全局首选，或 `current_track` 模式下该轨道推荐模型），
    /// 则自动解除钉选以便继续平滑接收后续新版本。
    pub fn note_manual_model_switch(&self, model_id: &str) {
        let mut g = self.inner.lock().unwrap();
        let is_tracked_preferred = g.catalog.as_ref().is_some_and(|cat| {
            if model_id == cat.models.preferred_model_id {
                return true;
            }
            if g.cfg.model_update_scope == "current_track" {
                return cat
                    .models
                    .releases
                    .iter()
                    .find(|m| m.model_id == model_id)
                    .and_then(|m| cat.models.preferred_by_track.get(&m.track))
                    .is_some_and(|track_pref| track_pref == model_id);
            }
            false
        });
        if is_tracked_preferred {
            g.cfg.pinned_model_id = None;
            g.cfg.last_auto_updated_model_id = None;
        } else {
            g.cfg.pinned_model_id = Some(model_id.to_owned());
            g.cfg.last_auto_updated_model_id = None;
        }
        let _ = save_persisted_config(&self.config_path, &g.cfg);
    }

    /// 解除手动模型钉选，恢复自动跟随官方首选模型。
    pub fn unpin_model(&self) -> Result<UpdaterStateSnapshot> {
        {
            let mut g = self.inner.lock().unwrap();
            g.cfg.pinned_model_id = None;
            g.cfg.failed_model_attempts.clear();
            save_persisted_config(&self.config_path, &g.cfg)?;
        }
        Ok(self.snapshot())
    }

    /// 记录自动热更新完成后的上一模型 ID，支持用户一键回滚。
    pub fn record_auto_model_swap(&self, prev_model_id: Option<String>, new_model_id: &str) {
        let mut g = self.inner.lock().unwrap();
        if let Some(prev) = prev_model_id.filter(|s| !s.is_empty() && s != new_model_id) {
            g.cfg.previous_model_id = Some(prev);
        }
        g.cfg.last_auto_updated_model_id = Some(new_model_id.to_owned());
        g.cfg.failed_model_attempts.remove(new_model_id);
        let _ = save_persisted_config(&self.config_path, &g.cfg);
    }

    /// 记录自动模型更新失败次数（满 3 次自动退避）。
    pub fn record_auto_model_failure(&self, model_id: &str, err_msg: &str) {
        let mut g = self.inner.lock().unwrap();
        let entry = g
            .cfg
            .failed_model_attempts
            .entry(model_id.to_owned())
            .or_insert(0);
        *entry = entry.saturating_add(1);
        g.last_error = Some(err_msg.to_owned());
        let _ = save_persisted_config(&self.config_path, &g.cfg);
    }

    /// 执行一次更新目录拉取、验签与可选匿名心跳上报。
    ///
    /// - 若用户尚未授权或关闭联网，则不发出网络请求直接返回；
    /// - 不会自动执行磁盘下载，下载目标由返回的 `CheckOutcome` 交由外层异步调度执行。
    pub async fn check_now(
        &self,
        active_model_id: &str,
        runtime_version: &str,
        force_manual: bool,
    ) -> Result<CheckOutcome> {
        let (endpoint, etag, min_seq, telemetry_eligible, telemetry_payload) = {
            let mut g = self.inner.lock().unwrap();
            if !g.cfg.consent_decided || !g.cfg.update_check_enabled {
                if force_manual {
                    bail!("当前处于离线模式或尚未授权联网检测，请先在设置中开启「更新检测」");
                }
                return Ok(CheckOutcome {
                    skipped_no_consent: true,
                    skipped_no_endpoint: false,
                    telemetry_sent: false,
                    auto_model_target: None,
                    auto_app_target: None,
                });
            }
            let ep = self.effective_endpoint_from(&g.cfg);
            if ep.is_empty() {
                g.last_error = Some("尚未配置更新服务端点地址".to_owned());
                return Ok(CheckOutcome {
                    skipped_no_consent: false,
                    skipped_no_endpoint: true,
                    telemetry_sent: false,
                    auto_model_target: None,
                    auto_app_target: None,
                });
            }
            if g.checking {
                bail!("更新检查正在进行中，请稍候");
            }
            g.checking = true;
            g.last_error = None;

            let today_utc = Utc::now().format("%Y-%m-%d").to_string();
            let send_telemetry = g.cfg.telemetry_enabled
                && g.cfg.client_id.is_some()
                && g.cfg.last_telemetry_utc_day.as_deref() != Some(today_utc.as_str());
            let hb = send_telemetry.then(|| HeartbeatPayload {
                client_id: g.cfg.client_id.clone().unwrap_or_default(),
                os: current_os().to_owned(),
                arch: current_arch().to_owned(),
                app_version: self.app_version.clone(),
                model_id: if active_model_id.trim().is_empty() {
                    "none".to_owned()
                } else {
                    active_model_id.trim().to_owned()
                },
                channel: g.cfg.channel.clone(),
            });
            // 仅当内存已有验签通过的目录时才携带 If-None-Match，避免公钥轮换后收到 304 导致目录长期为空
            let effective_etag = g.catalog.as_ref().and_then(|_| g.cfg.last_etag.clone());
            (
                ep,
                effective_etag,
                g.cfg.last_verified_seq,
                send_telemetry,
                hb,
            )
        };
        let _checking_guard = CheckingGuard(&self.inner);

        let fetch_res = self
            .fetch_and_verify_catalog(&endpoint, etag.as_deref(), min_seq)
            .await;

        let mut telemetry_sent = false;
        if fetch_res.is_ok()
            && telemetry_eligible
            && let Some(hb) = telemetry_payload
        {
            telemetry_sent = self.send_heartbeat_best_effort(&endpoint, &hb).await;
        }

        let outcome = {
            let mut g = self.inner.lock().unwrap();
            match fetch_res {
                Ok(FetchCatalogResult::NotModified) => {
                    g.cfg.last_checked_at = Some(Utc::now().to_rfc3339());
                    if telemetry_sent {
                        g.cfg.last_telemetry_utc_day =
                            Some(Utc::now().format("%Y-%m-%d").to_string());
                    }
                    let _ = save_persisted_config(&self.config_path, &g.cfg);
                }
                Ok(FetchCatalogResult::Updated {
                    envelope,
                    catalog,
                    new_etag,
                }) => {
                    g.cfg.last_verified_seq = catalog.catalog_seq;
                    g.cfg.last_verified_published_at = Some(catalog.published_at.clone());
                    g.cfg.last_checked_at = Some(Utc::now().to_rfc3339());
                    g.cfg.last_etag = new_etag;
                    g.cfg.cached_envelope = Some(envelope.clone());
                    if telemetry_sent {
                        g.cfg.last_telemetry_utc_day =
                            Some(Utc::now().format("%Y-%m-%d").to_string());
                    }
                    g.verified_sig_format = Some(envelope.sig_format);
                    g.verified_key_id = Some(envelope.key_id);
                    g.catalog = Some(*catalog);
                    g.last_error = None;
                    let _ = save_persisted_config(&self.config_path, &g.cfg);
                }
                Err(e) => {
                    g.last_error = Some(e.to_string());
                    return Err(e);
                }
            }

            let auto_model_target =
                self.decide_auto_model_target_locked(&g, active_model_id, runtime_version);
            let auto_app_target = self.decide_auto_app_download_locked(&g);

            CheckOutcome {
                skipped_no_consent: false,
                skipped_no_endpoint: false,
                telemetry_sent,
                auto_model_target,
                auto_app_target,
            }
        };

        Ok(outcome)
    }

    /// 查找并下载指定 `.omp` 模型至暂存目录并完成 SHA-256 核验（Linux 与 Windows 均支持）。
    ///
    /// 返回的 `BusyTaskGuard` 由调用方持有直至 `import_model` / `switch_model` 及临时文件清理完成，
    /// 防止解包导入期间并发触发同名模型下载覆盖暂存文件。
    pub async fn download_model_to_cache<F>(
        &self,
        model_id: &str,
        runtime_version: &str,
        on_progress: F,
    ) -> Result<(ModelReleaseEntry, PathBuf, BusyTaskGuard<'_>)>
    where
        F: FnMut(UpdateProgressEvent),
    {
        let model = {
            let mut g = self.inner.lock().unwrap();
            if g.busy_task.is_some() {
                bail!("已有其他更新下载任务正在执行，请稍候");
            }
            let cat = g
                .catalog
                .as_ref()
                .ok_or_else(|| anyhow!("尚未获取签名更新目录，请先检查更新"))?;
            let m = cat
                .models
                .releases
                .iter()
                .find(|x| x.model_id == model_id)
                .cloned()
                .ok_or_else(|| anyhow!("在线目录中未找到模型：{model_id}"))?;
            if let Err(reason) = check_model_runtime_compat(&m, runtime_version) {
                bail!("模型 {model_id} 与当前运行时不兼容：{reason}");
            }
            g.busy_task = Some(format!("model:{model_id}"));
            m
        };
        let busy_guard = BusyTaskGuard(&self.inner);

        let dest = self.cache_dir.join(&model.filename);
        let res = download_verified_asset(
            &self.http,
            "model",
            &model.model_id,
            &model.mirrors,
            &dest,
            model.size_bytes,
            &model.sha256,
            self.allow_loopback_http,
            on_progress,
        )
        .await;

        if let Err(e) = &res {
            let mut g = self.inner.lock().unwrap();
            g.last_error = Some(e.to_string());
        }

        let verified_path = res?;
        Ok((model, verified_path, busy_guard))
    }

    /// 下载并核验 Windows 程序安装包（Linux 端编译期与运行期双重禁止）。
    pub async fn download_app_installer<F>(
        &self,
        version: &str,
        on_progress: F,
    ) -> Result<StagedAppUpdate>
    where
        F: FnMut(UpdateProgressEvent),
    {
        if !can_auto_update_app() {
            bail!("Linux 端不支持程序本体自动更新，请使用系统包管理器（pacman / apt / dnf）升级 otoha");
        }

        let (rel, asset) = {
            let mut g = self.inner.lock().unwrap();
            if g.busy_task.is_some() {
                bail!("已有其他更新下载任务正在执行，请稍候");
            }
            let cat = g
                .catalog
                .as_ref()
                .ok_or_else(|| anyhow!("尚未获取签名更新目录，请先检查更新"))?;
            let rel = cat
                .apps
                .releases
                .iter()
                .find(|r| r.version == version && !r.yanked)
                .cloned()
                .ok_or_else(|| anyhow!("目录中未找到可用程序版本：{version}"))?;
            let asset_key = format!("{}-{}", current_os(), current_arch());
            let asset = rel
                .assets
                .get(&asset_key)
                .cloned()
                .ok_or_else(|| anyhow!("版本 {version} 未提供 {asset_key} 安装包"))?;
            g.busy_task = Some(format!("app:{version}"));
            (rel, asset)
        };
        let _busy_guard = BusyTaskGuard(&self.inner);

        let dest = self.cache_dir.join(&asset.filename);
        let res = download_verified_asset(
            &self.http,
            "app",
            &rel.version,
            &asset.mirrors,
            &dest,
            asset.size_bytes,
            &asset.sha256,
            self.allow_loopback_http,
            on_progress,
        )
        .await;

        let mut g = self.inner.lock().unwrap();
        let path = match res {
            Ok(p) => p,
            Err(e) => {
                g.last_error = Some(e.to_string());
                return Err(e);
            }
        };

        let staged = StagedAppUpdate {
            version: rel.version,
            filename: asset.filename,
            path: path.to_string_lossy().to_string(),
            sha256: asset.sha256,
            size_bytes: asset.size_bytes,
            staged_at: Utc::now().to_rfc3339(),
        };
        g.cfg.staged_app_update = Some(staged.clone());
        g.last_error = None;
        save_persisted_config(&self.config_path, &g.cfg)?;
        Ok(staged)
    }

    /// 严格依据已验签目录中的权威哈希二次核验本地暂存的 Windows 安装包，并校验路径位于缓存目录内后再以 UAC 提权启动升级。
    pub fn apply_staged_windows_update(&self, version: &str) -> Result<()> {
        if !can_auto_update_app() {
            bail!("Linux 端不支持程序本体自动更新，请使用系统包管理器升级");
        }
        let (staged, auth_asset) = {
            let g = self.inner.lock().unwrap();
            let staged = g
                .cfg
                .staged_app_update
                .clone()
                .ok_or_else(|| anyhow!("当前没有已下载就绪的 Windows 安装包"))?;
            let cat = g
                .catalog
                .as_ref()
                .ok_or_else(|| anyhow!("尚未加载经数字签名核验的目录，拒绝执行提权安装"))?;
            let asset_key = format!("{}-{}", current_os(), current_arch());
            let rel = cat
                .apps
                .releases
                .iter()
                .find(|r| r.version == version && !r.yanked)
                .ok_or_else(|| anyhow!("已验签目录中不存在可用版本：{version}"))?;
            let asset = rel
                .assets
                .get(&asset_key)
                .cloned()
                .ok_or_else(|| anyhow!("已验签目录中缺少 {asset_key} 安装包校验信息"))?;
            (staged, asset)
        };
        if staged.version != version {
            bail!(
                "待安装版本不匹配：请求 {version}，当前已就绪 {}",
                staged.version
            );
        }

        // 不信任未签名配置文件里的任意路径或哈希：路径必须严格落在受管缓存目录内，哈希与体积以验签目录为准
        let cache_canon = std::fs::canonicalize(&self.cache_dir)
            .with_context(|| format!("定位更新缓存目录失败：{}", self.cache_dir.display()))?;
        let path_canon = std::fs::canonicalize(&staged.path)
            .with_context(|| format!("待安装文件不存在：{}", staged.path))?;
        ensure!(
            path_canon.starts_with(&cache_canon),
            "待安装文件路径越界，已拒绝 UAC 提权执行"
        );
        verify_file_sha256_and_size(&path_canon, &auth_asset.sha256, auth_asset.size_bytes)
            .context("执行安装前对照已验签目录二次校验 SHA-256 失败，已中止升级")?;
        launch_windows_installer(&path_canon)
    }
}
