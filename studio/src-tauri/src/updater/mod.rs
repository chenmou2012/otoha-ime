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
        HeartbeatPayload, ModelReleaseEntry, SignedCatalogEnvelope, StagedAppUpdate,
        UpdateProgressEvent, UpdaterSettingsPatch, UpdaterStateSnapshot,
    },
    verify::{
        COMPILE_TIME_UPDATE_BASE_URL, TrustedKeyRing, announcement_matches,
        check_model_runtime_compat, default_trusted_key_ring, is_allowed_url, is_newer_version,
        verify_catalog_envelope_with_keys, verify_file_sha256_and_size,
    },
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use chrono::Utc;
use std::{
    path::PathBuf,
    sync::Mutex,
    time::Duration,
};

const MAX_AUTO_MODEL_FAILURES: u32 = 3;
const MAX_CATALOG_RESPONSE_BYTES: usize = 1024 * 1024;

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

struct UpdaterInner {
    cfg: UpdaterPersistedConfig,
    catalog: Option<CatalogPayload>,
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
    config_path: PathBuf,
    cache_dir: PathBuf,
    app_version: String,
    default_endpoint: String,
    trusted_keys: TrustedKeyRing,
    allow_loopback_http: bool,
    http: reqwest::Client,
    inner: Mutex<UpdaterInner>,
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

    /// 根据当前已验签目录中的 `feature_flags` 计算需要下发给 `otoha-runtime` 的配置补丁。
    ///
    /// 返回 `Some((patch_json, target_enabled, target_max_chars))`；若目录尚未加载或运行期状态已一致则返回 `None`。
    /// 仅当远程开关首次开启或远程默认字数上限发生变化时下发变更：
    /// - 日常 10 分钟轮询不会覆盖用户本地微调的 1~4 字阈值；
    /// - 若用户在「手感与隐私」设置中手动关闭该临时开关，稳态轮询同样尊重本地关闭选择，不会重新强制开启；
    /// - 当服务端主动关闭或移除开关时，自动同步关闭以恢复全长度神经网络推理。
    pub fn compute_runtime_feature_flag_patch(
        &self,
        runtime_current_enabled: bool,
    ) -> Option<(serde_json::Value, bool, u8)> {
        let mut g = self.inner.lock().unwrap();
        let catalog = g.catalog.as_ref()?;
        let (remote_enabled, remote_max_chars) = match &catalog.feature_flags.short_lexicon_only {
            Some(f) => (f.enabled, f.max_chars.clamp(1, 4)),
            None => (false, 2),
        };

        if remote_enabled {
            let initial_enable = g.cfg.last_synced_short_lexicon_enabled != Some(true);
            let max_chars_changed =
                g.cfg.last_synced_short_lexicon_max_chars != Some(remote_max_chars);

            // 用户在设置中主动关闭后，稳态 10 分钟轮询不再强制重新开启；
            // 若远程同时更新了推荐阈值，仅同步记录基线，避免用户日后自选字数开启时被旧基线覆盖。
            if !initial_enable && !runtime_current_enabled {
                if max_chars_changed {
                    g.cfg.last_synced_short_lexicon_max_chars = Some(remote_max_chars);
                    let _ = save_persisted_config(&self.config_path, &g.cfg);
                }
                return None;
            }
            if !initial_enable && !max_chars_changed {
                return None;
            }

            let mut patch = serde_json::Map::new();
            if initial_enable {
                patch.insert(
                    "classic_short_lexicon_enabled".to_owned(),
                    serde_json::Value::Bool(true),
                );
            }
            if max_chars_changed {
                patch.insert(
                    "classic_short_lexicon_max_chars".to_owned(),
                    serde_json::Value::Number(serde_json::Number::from(remote_max_chars)),
                );
            }
            return Some((serde_json::Value::Object(patch), true, remote_max_chars));
        }

        let enabled_needs_sync = runtime_current_enabled
            || g.cfg.last_synced_short_lexicon_enabled != Some(false);
        if !enabled_needs_sync {
            return None;
        }

        let mut patch = serde_json::Map::new();
        patch.insert(
            "classic_short_lexicon_enabled".to_owned(),
            serde_json::Value::Bool(false),
        );
        Some((serde_json::Value::Object(patch), false, remote_max_chars))
    }

    /// 记录远程特性开关已成功同步至 `otoha-runtime`，避免后续轮询重复覆写用户本地配置。
    pub fn mark_runtime_feature_flags_synced(&self, enabled: bool, max_chars: u8) {
        let mut g = self.inner.lock().unwrap();
        g.cfg.last_synced_short_lexicon_enabled = Some(enabled);
        if enabled {
            g.cfg.last_synced_short_lexicon_max_chars = Some(max_chars.clamp(1, 4));
        } else {
            g.cfg.last_synced_short_lexicon_max_chars = None;
        }
        let _ = save_persisted_config(&self.config_path, &g.cfg);
    }

    /// 执行一次更新目录拉取、Ed25519 验签与可选匿名心跳上报。
    ///
    /// - 若用户尚未授权或关闭联网，则零网络请求直接返回；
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

    async fn fetch_and_verify_catalog(
        &self,
        endpoint: &str,
        etag: Option<&str>,
        min_seq: u64,
    ) -> Result<FetchCatalogResult> {
        let url = format!("{endpoint}/v1/catalog");
        let mut req = self.http.get(&url).timeout(Duration::from_secs(15));
        if let Some(tag) = etag {
            req = req.header(reqwest::header::IF_NONE_MATCH, tag);
        }
        let resp = req
            .send()
            .await
            .with_context(|| format!("连接更新服务失败：{url}"))?;

        if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(FetchCatalogResult::NotModified);
        }
        if !resp.status().is_success() {
            bail!("更新目录拉取失败（HTTP {}）", resp.status());
        }

        let new_etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        if let Some(cl) = resp.content_length()
            && cl as usize > MAX_CATALOG_RESPONSE_BYTES
        {
            bail!("更新目录响应超过安全大小上限（{MAX_CATALOG_RESPONSE_BYTES} 字节）");
        }
        let body_bytes = resp
            .bytes()
            .await
            .context("读取更新目录响应体失败")?;
        ensure!(
            body_bytes.len() <= MAX_CATALOG_RESPONSE_BYTES,
            "更新目录响应超过安全大小上限（{MAX_CATALOG_RESPONSE_BYTES} 字节）"
        );
        let envelope: SignedCatalogEnvelope = serde_json::from_slice(&body_bytes)
            .context("解析更新目录签名信封 JSON 失败")?;
        let catalog = verify_catalog_envelope_with_keys(
            &envelope,
            &self.trusted_keys,
            min_seq,
            self.allow_loopback_http,
        )?;
        Ok(FetchCatalogResult::Updated {
            envelope,
            catalog: Box::new(catalog),
            new_etag,
        })
    }

    async fn send_heartbeat_best_effort(&self, endpoint: &str, payload: &HeartbeatPayload) -> bool {
        let url = format!("{endpoint}/v1/telemetry/heartbeat");
        match self
            .http
            .post(&url)
            .timeout(Duration::from_secs(8))
            .json(payload)
            .send()
            .await
        {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        }
    }

    fn decide_auto_model_target_locked(
        &self,
        g: &UpdaterInner,
        active_model_id: &str,
        runtime_version: &str,
    ) -> Option<ModelReleaseEntry> {
        if !g.cfg.auto_update_model || g.cfg.pinned_model_id.is_some() {
            return None;
        }
        let cat = g.catalog.as_ref()?;
        let target_id = if g.cfg.model_update_scope == "current_track" {
            let cur_track = cat
                .models
                .releases
                .iter()
                .find(|m| m.model_id == active_model_id)
                .map(|m| m.track.as_str());
            cur_track
                .and_then(|tr| cat.models.preferred_by_track.get(tr))
                .map(String::as_str)
                .unwrap_or(cat.models.preferred_model_id.as_str())
        } else {
            cat.models.preferred_model_id.as_str()
        };

        if target_id == active_model_id {
            return None;
        }
        if g.cfg
            .failed_model_attempts
            .get(target_id)
            .copied()
            .unwrap_or(0)
            >= MAX_AUTO_MODEL_FAILURES
        {
            return None;
        }

        let entry = cat
            .models
            .releases
            .iter()
            .find(|m| m.model_id == target_id && !m.deprecated)?;
        if check_model_runtime_compat(entry, runtime_version).is_err() {
            return None;
        }
        Some(entry.clone())
    }

    fn decide_auto_app_download_locked(
        &self,
        g: &UpdaterInner,
    ) -> Option<(AppReleaseEntry, BinaryAsset)> {
        if !can_auto_update_app() || !g.cfg.auto_download_app_update {
            return None;
        }
        let cat = g.catalog.as_ref()?;
        let target_ver = cat
            .apps
            .preferred_by_channel
            .get(&g.cfg.channel)
            .map(String::as_str)
            .unwrap_or(cat.apps.preferred_version.as_str());
        let rel = cat
            .apps
            .releases
            .iter()
            .find(|r| r.version == target_ver && !r.yanked)?;
        if !is_newer_version(&self.app_version, &rel.version) {
            return None;
        }
        let asset_key = format!("{}-{}", current_os(), current_arch());
        let asset = rel.assets.get(&asset_key)?.clone();

        // 若本地已存在同版本且哈希一致的暂存安装包，则跳过重复下载
        if let Some(staged) = &g.cfg.staged_app_update
            && staged.version == rel.version
            && staged.sha256 == asset.sha256
            && PathBuf::from(&staged.path).is_file()
        {
            return None;
        }
        Some((rel.clone(), asset))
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

    /// 严格依据已验签目录中的权威哈希二次核验本地暂存的程序安装包，并校验路径位于缓存目录内后再启动升级。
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
                .ok_or_else(|| anyhow!("当前没有已下载就绪的程序安装包"))?;
            let cat = g
                .catalog
                .as_ref()
                .ok_or_else(|| anyhow!("尚未加载经数字签名核验的目录，拒绝执行安装"))?;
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
            "待安装文件路径越界，已拒绝执行安装"
        );
        verify_file_sha256_and_size(&path_canon, &auth_asset.sha256, auth_asset.size_bytes)
            .context("执行安装前对照已验签目录二次校验 SHA-256 失败，已中止升级")?;
        launch_windows_installer(&path_canon)
    }
}

enum FetchCatalogResult {
    NotModified,
    Updated {
        envelope: SignedCatalogEnvelope,
        catalog: Box<CatalogPayload>,
        new_etag: Option<String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::verify::hex_sha256_bytes;
    use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn make_signed_envelope(
        signing_key: &SigningKey,
        key_id: &str,
        payload_val: serde_json::Value,
    ) -> SignedCatalogEnvelope {
        let payload = serde_json::to_string(&payload_val).unwrap();
        let sig = signing_key.sign(payload.as_bytes());
        SignedCatalogEnvelope {
            sig_format: "ed25519".to_owned(),
            key_id: key_id.to_owned(),
            signature: BASE64.encode(sig.to_bytes()),
            payload,
        }
    }

    fn make_sample_catalog(
        seq: u64,
        base_url: &str,
        omp_bytes: &[u8],
        app_version: &str,
    ) -> serde_json::Value {
        let sha = hex_sha256_bytes(omp_bytes);
        json!({
            "schema_version": 1,
            "catalog_seq": seq,
            "published_at": "2026-12-02T10:30:00Z",
            "apps": {
                "preferred_version": app_version,
                "preferred_by_channel": { "stable": app_version },
                "releases": [
                    {
                        "version": "0.4.0",
                        "channel": "stable",
                        "preferred": app_version == "0.4.0",
                        "published_at": "2026-12-02T10:00:00Z",
                        "yanked": false,
                        "security_fix": false,
                        "notes_md": "初始版本",
                        "release_page_url": "https://github.com/sakura-madoromi/otoha-ime/releases/tag/v0.4.0",
                        "linux_hint": "yay -Syu otoha",
                        "assets": {}
                    },
                    {
                        "version": "0.4.1",
                        "channel": "stable",
                        "preferred": app_version == "0.4.1",
                        "published_at": "2026-12-03T10:00:00Z",
                        "yanked": false,
                        "security_fix": true,
                        "notes_md": "修复安全问题",
                        "release_page_url": "https://github.com/sakura-madoromi/otoha-ime/releases/tag/v0.4.1",
                        "linux_hint": "yay -Syu otoha",
                        "assets": {}
                    }
                ]
            },
            "models": {
                "preferred_model_id": "otoha-20261202y",
                "preferred_by_track": {
                    "flagship": "otoha-20261202y",
                    "lite": "otoha-20261129a-pro"
                },
                "releases": [
                    {
                        "model_id": "otoha-20261202y",
                        "display_name": "Otoha 2026.12 DPO 旗舰版",
                        "version": "2026.12.02-y",
                        "track": "flagship",
                        "preferred": true,
                        "recommended_for_track": true,
                        "published_at": "2026-12-02T10:00:00Z",
                        "min_runtime_version": "0.4.0",
                        "max_runtime_version": null,
                        "required_capabilities": ["onnx_v2"],
                        "deprecated": false,
                        "superseded_by": null,
                        "license": "Apache-2.0 AND GPL-3.0-or-later",
                        "summary": "首选旗舰版",
                        "filename": "otoha-20261202y.omp",
                        "size_bytes": omp_bytes.len(),
                        "sha256": sha,
                        "mirrors": [
                            { "name": "BadMirror", "url": format!("{base_url}/bad.omp"), "priority": 1 },
                            { "name": "GoodMirror", "url": format!("{base_url}/good.omp"), "priority": 2 }
                        ]
                    },
                    {
                        "model_id": "otoha-20261129a-pro",
                        "display_name": "Otoha 轻量版",
                        "version": "2026.11.29-pro",
                        "track": "lite",
                        "preferred": false,
                        "recommended_for_track": true,
                        "published_at": "2026-11-29T10:00:00Z",
                        "min_runtime_version": "0.4.0",
                        "max_runtime_version": null,
                        "required_capabilities": ["onnx_v2"],
                        "deprecated": false,
                        "superseded_by": null,
                        "license": "Apache-2.0 AND GPL-3.0-or-later",
                        "summary": "轻量 30 MiB 轨道",
                        "filename": "otoha-20261129a-pro.omp",
                        "size_bytes": omp_bytes.len(),
                        "sha256": sha,
                        "mirrors": [
                            { "name": "GoodMirror", "url": format!("{base_url}/good.omp"), "priority": 1 }
                        ]
                    }
                ]
            },
            "announcements": [
                {
                    "id": "ann-all-1",
                    "level": "info",
                    "title": "全平台公告",
                    "body": "欢迎体验新版 Otoha。",
                    "action_label": "查看",
                    "action_url": "https://github.com/sakura-madoromi/otoha-ime",
                    "target_os": null,
                    "min_app_version": "0.4.0",
                    "max_app_version": null,
                    "starts_at": "2026-01-01T00:00:00Z",
                    "expires_at": "2099-01-01T00:00:00Z",
                    "dismissible": true
                }
            ]
        })
    }

    async fn spawn_mock_server(
        envelope: Arc<Mutex<SignedCatalogEnvelope>>,
        omp_bytes: Vec<u8>,
    ) -> (String, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let catalog_hits = Arc::new(AtomicUsize::new(0));
        let telemetry_hits = Arc::new(AtomicUsize::new(0));
        let cat_hits_c = catalog_hits.clone();
        let tel_hits_c = telemetry_hits.clone();

        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let env_c = envelope.clone();
                let omp_c = omp_bytes.clone();
                let ch = cat_hits_c.clone();
                let th = tel_hits_c.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16384];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let parts: Vec<&str> = first_line.split_whitespace().collect();
                    let (method, path) = (
                        parts.first().copied().unwrap_or(""),
                        parts.get(1).copied().unwrap_or(""),
                    );
                    if method == "GET" && path == "/v1/catalog" {
                        ch.fetch_add(1, Ordering::SeqCst);
                        let body = serde_json::to_string(&*env_c.lock().unwrap()).unwrap();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if method == "POST" && path == "/v1/telemetry/heartbeat" {
                        th.fetch_add(1, Ordering::SeqCst);
                        let body = r#"{"ok":true,"recorded":true}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if method == "GET" && path == "/bad.omp" {
                        let resp = "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if method == "GET" && path == "/good.omp" {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            omp_c.len()
                        );
                        let _ = sock.write_all(header.as_bytes()).await;
                        let _ = sock.write_all(&omp_c).await;
                    }
                });
            }
        });

        (format!("http://{addr}"), catalog_hits, telemetry_hits)
    }

    #[tokio::test]
    async fn opt_in_gate_ed25519_verification_mirror_fallback_and_pinning_work() {
        let mut rng = rand_core::OsRng;
        let signing_key = SigningKey::generate(&mut rng);
        let pub_b64 = BASE64.encode(signing_key.verifying_key().to_bytes());
        let mut keys = TrustedKeyRing::default();
        keys.ed25519_keys.insert("k1".to_owned(), pub_b64);

        let omp_bytes = b"fake-omp-zstd-payload-for-sha256-verification".to_vec();
        let placeholder_env = Arc::new(Mutex::new(SignedCatalogEnvelope {
            sig_format: "ed25519".into(),
            key_id: "k1".into(),
            signature: String::new(),
            payload: String::new(),
        }));
        let (base_url, cat_hits, tel_hits) =
            spawn_mock_server(placeholder_env.clone(), omp_bytes.clone()).await;

        let catalog_v1 = make_sample_catalog(2, &base_url, &omp_bytes, "0.4.1");
        *placeholder_env.lock().unwrap() = make_signed_envelope(&signing_key, "k1", catalog_v1);

        let tmp = std::env::temp_dir().join(format!("otoha-upd-test-{}", uuid::Uuid::new_v4()));
        let svc = UpdaterService::new_custom(
            tmp.join("studio_updater.json"),
            tmp.join("cache"),
            "0.4.0".to_owned(),
            base_url.clone(),
            keys,
            true,
        )
        .unwrap();

        // 1. 首次未授权前，自动检查必须零网络请求
        let skipped = svc.check_now("otoha-20261202a", "0.4.0", false).await.unwrap();
        assert!(skipped.skipped_no_consent);
        assert_eq!(cat_hits.load(Ordering::SeqCst), 0);
        assert_eq!(tel_hits.load(Ordering::SeqCst), 0);

        // 2. 仅同意更新检测（不同意遥测）：能拉取并验签目录，但零遥测请求
        svc.submit_consent(ConsentSubmission {
            update_check_enabled: true,
            telemetry_enabled: false,
            auto_update_model: Some(true),
        })
        .unwrap();
        let out = svc.check_now("otoha-20261202a", "0.4.0", true).await.unwrap();
        assert!(!out.telemetry_sent);
        assert_eq!(cat_hits.load(Ordering::SeqCst), 1);
        assert_eq!(tel_hits.load(Ordering::SeqCst), 0);
        assert_eq!(
            out.auto_model_target.as_ref().map(|m| m.model_id.as_str()),
            Some("otoha-20261202y")
        );

        // 无论 Linux 或 Windows，均能检测到新程序版本 0.4.1 与公告
        let snap = svc.snapshot();
        assert!(snap.app_update_available);
        assert_eq!(
            snap.preferred_app_release.as_ref().map(|r| r.version.as_str()),
            Some("0.4.1")
        );
        assert_eq!(snap.active_announcements.len(), 1);

        // 3. Linux 下硬禁止程序本体自动更新下载；Windows 与 macOS 允许程序安装包更新与面板卸载
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            assert!(!snap.can_auto_update_app);
            assert!(svc.download_app_installer("0.4.1", |_| {}).await.is_err());
        }
        #[cfg(target_os = "macos")]
        {
            assert!(snap.can_auto_update_app);
            assert!(snap.can_uninstall_from_studio);
        }

        // 4. 多镜像自动回退（BadMirror 503 -> GoodMirror 200 + SHA-256 校验通过）
        let (model, path, _busy_guard) = svc
            .download_model_to_cache("otoha-20261202y", "0.4.0", |_| {})
            .await
            .unwrap();
        assert_eq!(model.model_id, "otoha-20261202y");
        assert!(path.is_file());
        drop(_busy_guard);

        // 验证 Windows verbatim 路径前缀剥离（避免 ShellExecuteW 拒绝 \\?\ 路径）
        assert_eq!(
            crate::updater::platform::strip_windows_verbatim_prefix(
                r"\\?\C:\Users\Alice\AppData\Local\Otoha\updates\Otoha-Setup-0.4.0-x64.exe"
            ),
            r"C:\Users\Alice\AppData\Local\Otoha\updates\Otoha-Setup-0.4.0-x64.exe"
        );
        assert_eq!(
            crate::updater::platform::strip_windows_verbatim_prefix(
                r"\\?\UNC\server\share\Otoha-Setup.exe"
            ),
            r"\\server\share\Otoha-Setup.exe"
        );

        // 遥测关闭态不允许重置分配匿名 ID
        assert!(svc.reset_telemetry_id().is_err());

        // 5. 手动切换回非首选轻量模型触发钉选保护，下次检查不再自动切回首选
        svc.note_manual_model_switch("otoha-20261129a-pro");
        let out_pinned = svc
            .check_now("otoha-20261129a-pro", "0.4.0", true)
            .await
            .unwrap();
        assert!(out_pinned.auto_model_target.is_none());

        // 6. 开启匿名统计后，同一 UTC 自然日多次检查仅上报 1 次心跳
        svc.update_settings(UpdaterSettingsPatch {
            telemetry_enabled: Some(true),
            ..Default::default()
        })
        .unwrap();
        let out_t1 = svc.check_now("otoha-20261129a-pro", "0.4.0", true).await.unwrap();
        assert!(out_t1.telemetry_sent);
        let out_t2 = svc.check_now("otoha-20261129a-pro", "0.4.0", true).await.unwrap();
        assert!(!out_t2.telemetry_sent);
        assert_eq!(tel_hits.load(Ordering::SeqCst), 1);

        // 7. 服务端回放旧序号 seq=1 目录必须被拒绝
        let old_cat = make_sample_catalog(1, &base_url, &omp_bytes, "0.4.0");
        *placeholder_env.lock().unwrap() = make_signed_envelope(&signing_key, "k1", old_cat);
        assert!(svc.check_now("otoha-20261129a-pro", "0.4.0", true).await.is_err());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn openpgp_detached_signature_with_signing_subkey_verifies_and_rejects_tamper() {
        use pgp::{
            composed::{
                ArmorOptions, DetachedSignature, KeyType, SecretKeyParamsBuilder,
                SubkeyParamsBuilder,
            },
            crypto::hash::HashAlgorithm,
            types::{KeyDetails, KeyVersion, Password},
        };

        let mut rng = rand::thread_rng();
        let params = SecretKeyParamsBuilder::default()
            .version(KeyVersion::V4)
            .key_type(KeyType::Ed25519Legacy)
            .can_certify(true)
            .can_sign(false)
            .primary_user_id("Otoha Release <release@otoha.local>".into())
            .passphrase(None)
            .subkey(
                SubkeyParamsBuilder::default()
                    .version(KeyVersion::V4)
                    .key_type(KeyType::Ed25519Legacy)
                    .can_sign(true)
                    .passphrase(None)
                    .build()
                    .unwrap(),
            )
            .build()
            .unwrap();

        let secret_key = params.generate(&mut rng).unwrap();
        let public_key = secret_key.to_public_key();
        let armored_pub = public_key.to_armored_string(ArmorOptions::default()).unwrap();
        let primary_fpr: String = public_key
            .primary_key
            .fingerprint()
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect();

        let omp_bytes = b"sample-omp-openpgp".to_vec();
        let catalog_val = make_sample_catalog(3, "https://dl.otoha.example", &omp_bytes, "0.4.1");
        let payload = serde_json::to_string(&catalog_val).unwrap();

        // 使用独立签名子密钥签发分离签名（与个人 GPG 主密钥冷存、子密钥日常发版完全一致）
        let subkey = &secret_key.secret_subkeys[0];
        let detached = DetachedSignature::sign_binary_data(
            &mut rng,
            &subkey.key,
            &Password::empty(),
            HashAlgorithm::Sha256,
            payload.as_bytes(),
        )
        .unwrap();
        let armored_sig = detached.to_armored_string(ArmorOptions::default()).unwrap();

        let mut ring = TrustedKeyRing::default();
        ring.pgp_keys.insert(primary_fpr.clone(), armored_pub);

        let envelope = SignedCatalogEnvelope {
            sig_format: "openpgp".to_owned(),
            key_id: primary_fpr,
            signature: armored_sig,
            payload: payload.clone(),
        };
        let verified = verify_catalog_envelope_with_keys(&envelope, &ring, 1, false).unwrap();
        assert_eq!(verified.catalog_seq, 3);
        assert_eq!(verified.models.preferred_model_id, "otoha-20261202y");

        // 篡改一个字节即被 OpenPGP 验签拒绝
        let mut tampered = envelope.clone();
        tampered.payload = payload.replace("0.4.1", "0.4.9");
        assert!(verify_catalog_envelope_with_keys(&tampered, &ring, 1, false).is_err());

        // 若宿主环境存在真实 gpg，额外验证本机 GnuPG 签发的子密钥分离签名能被纯 Rust rPGP 验签通过
        if std::process::Command::new("gpg")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            let tmpd = std::env::temp_dir().join(format!("otoha-gpg-interop-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&tmpd).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmpd, std::fs::Permissions::from_mode(0o700));
            }
            let gen_out = std::process::Command::new("gpg")
                .env("GNUPGHOME", &tmpd)
                .args([
                    "--batch",
                    "--passphrase",
                    "",
                    "--quick-gen-key",
                    "Otoha Interop <interop@otoha.local>",
                    "ed25519",
                    "cert",
                    "1y",
                ])
                .output()
                .unwrap();
            if gen_out.status.success() {
                let fpr_out = std::process::Command::new("gpg")
                    .env("GNUPGHOME", &tmpd)
                    .args(["--with-colons", "--fingerprint"])
                    .output()
                    .unwrap();
                let fpr_text = String::from_utf8_lossy(&fpr_out.stdout);
                if let Some(gpg_fpr) = fpr_text.lines().find_map(|l| {
                    let cols: Vec<&str> = l.split(':').collect();
                    (cols.first() == Some(&"fpr")).then(|| cols.get(9).copied()).flatten()
                }) {
                    let _ = std::process::Command::new("gpg")
                        .env("GNUPGHOME", &tmpd)
                        .args(["--batch", "--passphrase", "", "--quick-add-key", gpg_fpr, "ed25519", "sign", "1y"])
                        .output();
                    let pub_out = std::process::Command::new("gpg")
                        .env("GNUPGHOME", &tmpd)
                        .args(["--armor", "--export", gpg_fpr])
                        .output()
                        .unwrap();
                    let payload_path = tmpd.join("payload.json");
                    std::fs::write(&payload_path, payload.as_bytes()).unwrap();
                    let sig_out = std::process::Command::new("gpg")
                        .env("GNUPGHOME", &tmpd)
                        .args([
                            "--batch",
                            "--yes",
                            "--armor",
                            "--detach-sign",
                            "--local-user",
                            gpg_fpr,
                            "-o",
                            "-",
                        ])
                        .arg(&payload_path)
                        .output()
                        .unwrap();
                    assert!(sig_out.status.success());

                    let mut gpg_ring = TrustedKeyRing::default();
                    gpg_ring.pgp_keys.insert(
                        gpg_fpr.to_ascii_uppercase(),
                        String::from_utf8_lossy(&pub_out.stdout).into_owned(),
                    );
                    let gpg_env = SignedCatalogEnvelope {
                        sig_format: "openpgp".to_owned(),
                        key_id: gpg_fpr.to_ascii_uppercase(),
                        signature: String::from_utf8_lossy(&sig_out.stdout).into_owned(),
                        payload: payload.clone(),
                    };
                    let ok = verify_catalog_envelope_with_keys(&gpg_env, &gpg_ring, 1, false)
                        .expect("真实 GnuPG 签名应被纯 Rust rPGP 验签通过");
                    assert_eq!(ok.catalog_seq, 3);
                }
            }
            let _ = std::fs::remove_dir_all(&tmpd);
        }
    }

    #[tokio::test]
    async fn remote_feature_flags_sync_preserves_local_override_and_validates_range() {
        let mut rng = rand_core::OsRng;
        let signing_key = SigningKey::generate(&mut rng);
        let pub_b64 = BASE64.encode(signing_key.verifying_key().to_bytes());
        let mut keys = TrustedKeyRing::default();
        keys.ed25519_keys.insert("k1".to_owned(), pub_b64);

        let omp_bytes = b"fake-omp-feature-flag-test".to_vec();
        let placeholder_env = Arc::new(Mutex::new(SignedCatalogEnvelope {
            sig_format: "ed25519".into(),
            key_id: "k1".into(),
            signature: String::new(),
            payload: String::new(),
        }));
        let (base_url, _, _) =
            spawn_mock_server(placeholder_env.clone(), omp_bytes.clone()).await;

        // 1. 越界 max_chars (0 / 5) 必须在验签阶段拒绝
        for bad_max in [0u8, 5u8] {
            let mut bad_cat = make_sample_catalog(2, &base_url, &omp_bytes, "0.4.0");
            bad_cat["feature_flags"] = json!({
                "short_lexicon_only": { "enabled": true, "max_chars": bad_max }
            });
            let bad_env = make_signed_envelope(&signing_key, "k1", bad_cat);
            assert!(
                verify_catalog_envelope_with_keys(&bad_env, &keys, 0, true).is_err(),
                "max_chars={bad_max} 应被校验器拒绝"
            );
        }

        // 2. 服务端开启 short_lexicon_only（缺省 max_chars 默认 2）
        let mut cat_on = make_sample_catalog(2, &base_url, &omp_bytes, "0.4.0");
        cat_on["feature_flags"] = json!({
            "short_lexicon_only": { "enabled": true }
        });
        *placeholder_env.lock().unwrap() = make_signed_envelope(&signing_key, "k1", cat_on);

        let tmp = std::env::temp_dir().join(format!("otoha-ff-test-{}", uuid::Uuid::new_v4()));
        let svc = UpdaterService::new_custom(
            tmp.join("studio_updater.json"),
            tmp.join("cache"),
            "0.4.0".to_owned(),
            base_url.clone(),
            keys,
            true,
        )
        .unwrap();
        svc.submit_consent(ConsentSubmission {
            update_check_enabled: true,
            telemetry_enabled: false,
            auto_update_model: Some(false),
        })
        .unwrap();

        svc.check_now("otoha-20261202y", "0.4.0", true)
            .await
            .unwrap();
        let (patch1, en1, max1) = svc
            .compute_runtime_feature_flag_patch(false)
            .expect("首次同步应生成开启补丁");
        assert!(en1);
        assert_eq!(max1, 2);
        assert_eq!(
            patch1,
            json!({
                "classic_short_lexicon_enabled": true,
                "classic_short_lexicon_max_chars": 2
            })
        );
        svc.mark_runtime_feature_flags_synced(en1, max1);

        // 3. 稳态 10 分钟轮询不应重复下发补丁，从而保护用户本地调成的 1..=4 字阈值
        assert!(svc.compute_runtime_feature_flag_patch(true).is_none());

        // 3b. 用户在设置中手动关闭开关后，稳态 10 分钟轮询必须尊重本地关闭，不得强制重新开启
        assert!(svc.compute_runtime_feature_flag_patch(false).is_none());

        // 4. 服务端将远程推荐阈值调整为 3 字（seq=3），若用户保持开启则仅下发 max_chars 变更
        let mut cat_max3 = make_sample_catalog(3, &base_url, &omp_bytes, "0.4.0");
        cat_max3["feature_flags"] = json!({
            "short_lexicon_only": { "enabled": true, "max_chars": 3 }
        });
        *placeholder_env.lock().unwrap() = make_signed_envelope(&signing_key, "k1", cat_max3);
        svc.check_now("otoha-20261202y", "0.4.0", true)
            .await
            .unwrap();
        let (patch2, en2, max2) = svc
            .compute_runtime_feature_flag_patch(true)
            .expect("远程 max_chars 调整应生成补丁");
        assert!(en2);
        assert_eq!(max2, 3);
        assert_eq!(patch2, json!({ "classic_short_lexicon_max_chars": 3 }));
        svc.mark_runtime_feature_flags_synced(en2, max2);

        // 4b. 若用户此时处于手动关闭状态且远程再次改推荐阈值为 4 字（seq=4），依然保持关闭不强行打开
        let mut cat_max4 = make_sample_catalog(4, &base_url, &omp_bytes, "0.4.0");
        cat_max4["feature_flags"] = json!({
            "short_lexicon_only": { "enabled": true, "max_chars": 4 }
        });
        *placeholder_env.lock().unwrap() = make_signed_envelope(&signing_key, "k1", cat_max4);
        svc.check_now("otoha-20261202y", "0.4.0", true)
            .await
            .unwrap();
        assert!(svc.compute_runtime_feature_flag_patch(false).is_none());
        // 用户后续若手动切回自选字数（开启状态），稳态轮询不应再拿旧的 4 字变更覆盖其自选值
        assert!(svc.compute_runtime_feature_flag_patch(true).is_none());

        // 5. 服务端关闭或移除 feature_flags（seq=5），应下发关闭补丁恢复纯神经推理
        let cat_off = make_sample_catalog(5, &base_url, &omp_bytes, "0.4.0");
        *placeholder_env.lock().unwrap() = make_signed_envelope(&signing_key, "k1", cat_off);
        svc.check_now("otoha-20261202y", "0.4.0", true)
            .await
            .unwrap();
        let (patch3, en3, _) = svc
            .compute_runtime_feature_flag_patch(true)
            .expect("服务端移除 feature_flags 应生成关闭补丁");
        assert!(!en3);
        assert_eq!(patch3, json!({ "classic_short_lexicon_enabled": false }));
        svc.mark_runtime_feature_flags_synced(en3, 2);
        assert!(svc.compute_runtime_feature_flag_patch(false).is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
