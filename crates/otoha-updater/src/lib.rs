//! `otoha-updater`：签名更新目录校验、多镜像下载、Linux 原子热升级与 6h 后台轮询服务。
//!
//! 安全与隐私红线：
//! - 全工作区**唯一**包含网络栈（`reqwest`/`rustls`）的 crate，仅嵌入单一 `otoha-runtime` 守护进程，且完全隔离在独立 Tokio 后台任务中；
//! - 用户未完成首次显式同意（`consent_decided == false`）前绝不发出任何网络请求；
//! - 仅当 `telemetry_enabled == true` 时，每 UTC 自然日至多发送一次 6 字段匿名心跳；
//! - 用户偏好持久化在共享 `ConfigStore`（`config.json::updater`），运行态与验签目录缓存持久化在 `updater_state.json`。
//!
//! 许可证：GPL-3.0-or-later

pub mod download;
pub mod error;
pub mod platform;
pub mod poller;
pub mod portable;
pub mod state;
pub mod types;
pub mod verify;

mod sync;
#[cfg(test)]
mod tests;

use self::{
    download::{build_http_client, download_verified_asset},
    error::UpdaterError,
    platform::{apply_platform_app_update, can_auto_update_app, current_arch, current_os},
    state::{
        UpdaterPersistedState, migrate_legacy_studio_updater_if_needed, mutate_persisted_state,
    },
    sync::FetchCatalogResult,
    types::{
        AnnouncementEntry, AppReleaseEntry, BinaryAsset, CatalogPayload, ConsentSubmission,
        DEFAULT_UPDATE_POLL_INTERVAL_SECS, HeartbeatPayload, LexiconReleaseEntry,
        ModelReleaseEntry, RuleReleaseEntry, StagedAppUpdate, UpdateProgressEvent,
        UpdaterSettingsPatch, UpdaterStateSnapshot,
    },
    verify::{
        COMPILE_TIME_UPDATE_BASE_URL, TrustedKeyRing, announcement_matches,
        check_lexicon_runtime_compat, check_model_runtime_compat, check_rule_runtime_compat,
        default_trusted_key_ring, is_allowed_url, is_newer_version,
        verify_catalog_envelope_with_keys, verify_file_sha256_and_size,
    },
};
use anyhow::{Context, Result};
use chrono::Utc;
use otoha_protocol::types::{UpdaterConfig, UpdaterConfigPatch};
use otoha_storage::{
    config::ConfigStore,
    paths::{default_updater_state_path, default_updates_cache_dir},
};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::broadcast;

/// 按当前操作系统生成不支持内建自动更新时的升级引导文案。
fn unsupported_app_update_message(os: &str) -> &'static str {
    if os == "macos" {
        "macOS 社区版暂不支持内建程序自动更新，请通过对应的 macOS 发行包或 Homebrew 升级（模型仍支持在推理中心直接热更新）"
    } else {
        "当前安装方式不支持内建自动更新，请使用官方安装脚本升级：curl -fsSL https://dl.otoha.madoromi.dev/install.sh | sh"
    }
}

pub(crate) const MAX_AUTO_MODEL_FAILURES: u32 = 3;
pub(crate) const MAX_CATALOG_RESPONSE_BYTES: usize = 1024 * 1024;

struct CheckingGuard<'a>(&'a Mutex<UpdaterInner>);
impl Drop for CheckingGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut g) = self.0.lock() {
            g.checking = false;
        }
    }
}

pub struct BusyTaskGuard<'a>(&'a Mutex<UpdaterInner>);
impl Drop for BusyTaskGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut g) = self.0.lock() {
            g.busy_task = None;
        }
    }
}

pub(crate) struct UpdaterInner {
    pub(crate) cfg: UpdaterConfig,
    pub(crate) state: UpdaterPersistedState,
    pub(crate) catalog: Option<CatalogPayload>,
    verified_sig_format: Option<String>,
    verified_key_id: Option<String>,
    checking: bool,
    busy_task: Option<String>,
    last_error: Option<String>,
}

/// 一次更新检查的结果摘要。
#[derive(Debug, Clone)]
pub struct CheckOutcome {
    pub skipped_no_consent: bool,
    pub skipped_no_endpoint: bool,
    pub telemetry_sent: bool,
    pub auto_model_target: Option<ModelReleaseEntry>,
    pub auto_app_target: Option<(AppReleaseEntry, BinaryAsset)>,
}

/// 守护进程常驻更新服务（内建进程内进度广播与 6h 后台轮询状态）。
pub struct UpdaterService {
    pub(crate) runtime_endpoint: String,
    pub(crate) config_store: Arc<ConfigStore>,
    pub(crate) state_path: PathBuf,
    cache_dir: PathBuf,
    pub(crate) app_version: String,
    default_endpoint: String,
    pub(crate) trusted_keys: TrustedKeyRing,
    pub(crate) allow_loopback_http: bool,
    pub(crate) http: reqwest::Client,
    pub(crate) state_io_lock: Mutex<()>,
    pub(crate) inner: Mutex<UpdaterInner>,
    pub(crate) background_poller_active: AtomicBool,
    poll_interval_secs: u64,
    progress_tx: broadcast::Sender<UpdateProgressEvent>,
    latest_progress: Mutex<Option<UpdateProgressEvent>>,
}

impl UpdaterService {
    /// 生产环境构造：绑定共享 `ConfigStore` 与默认运行态/缓存路径。
    pub fn new(runtime_endpoint: String, config_store: Arc<ConfigStore>) -> Result<Self> {
        let state_path = default_updater_state_path();
        let cache_dir = default_updates_cache_dir();
        let default_endpoint = COMPILE_TIME_UPDATE_BASE_URL
            .unwrap_or("")
            .trim()
            .trim_end_matches('/')
            .to_owned();
        let trusted_keys = default_trusted_key_ring();
        let allow_loopback =
            std::env::var("OTOHA_ALLOW_LOOPBACK_UPDATE_HTTP").is_ok_and(|v| v == "1");
        Self::new_custom(
            runtime_endpoint,
            config_store,
            state_path,
            cache_dir,
            env!("CARGO_PKG_VERSION").to_owned(),
            default_endpoint,
            trusted_keys,
            allow_loopback,
        )
    }

    /// 可注入路径、公钥环与端点的构造函数（用于本地集成测试与自定义部署）。
    #[allow(clippy::too_many_arguments)]
    pub fn new_custom(
        runtime_endpoint: String,
        config_store: Arc<ConfigStore>,
        state_path: PathBuf,
        cache_dir: PathBuf,
        app_version: String,
        default_endpoint: String,
        trusted_keys: TrustedKeyRing,
        allow_loopback_http: bool,
    ) -> Result<Self> {
        let (cfg, mut state) = migrate_legacy_studio_updater_if_needed(&config_store, &state_path)?;

        if let Some(staged) = &state.staged_app_update
            && (!PathBuf::from(&staged.path).is_file()
                || !is_newer_version(&app_version, &staged.version))
        {
            state.staged_app_update = None;
        }

        let (catalog, verified_sig_format, verified_key_id) = match &state.cached_envelope {
            Some(env) => match verify_catalog_envelope_with_keys(
                env,
                &trusted_keys,
                state.last_verified_seq,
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

        let persisted_err = state.last_error.clone();
        let http = build_http_client(allow_loopback_http)?;
        let (progress_tx, _) = broadcast::channel(64);
        Ok(Self {
            runtime_endpoint,
            config_store,
            state_path,
            cache_dir,
            app_version,
            default_endpoint: default_endpoint.trim_end_matches('/').to_owned(),
            trusted_keys,
            allow_loopback_http,
            http,
            state_io_lock: Mutex::new(()),
            inner: Mutex::new(UpdaterInner {
                cfg,
                state,
                catalog,
                verified_sig_format,
                verified_key_id,
                checking: false,
                busy_task: None,
                last_error: persisted_err,
            }),
            background_poller_active: AtomicBool::new(false),
            poll_interval_secs: DEFAULT_UPDATE_POLL_INTERVAL_SECS,
            progress_tx,
            latest_progress: Mutex::new(None),
        })
    }

    pub fn state_path(&self) -> &PathBuf {
        &self.state_path
    }

    pub fn config_path(&self) -> &PathBuf {
        self.config_store.path()
    }

    pub fn is_background_poller_active(&self) -> bool {
        self.background_poller_active.load(Ordering::Relaxed)
    }

    pub fn poll_interval_secs(&self) -> u64 {
        self.poll_interval_secs
    }

    pub fn trusted_key_count(&self) -> (usize, usize) {
        (
            self.trusted_keys.ed25519_keys.len(),
            self.trusted_keys.pgp_keys.len(),
        )
    }

    /// 广播并缓存最新一条下载/导入进度事件（供 RPC 轮询与流式订阅读取）。
    pub fn publish_progress(&self, ev: UpdateProgressEvent) {
        if let Ok(mut guard) = self.latest_progress.lock() {
            *guard = Some(ev.clone());
        }
        let _ = self.progress_tx.send(ev);
    }

    /// 清除当前活跃进度快照（任务结束时调用）。
    pub fn clear_progress(&self) {
        if let Ok(mut guard) = self.latest_progress.lock() {
            *guard = None;
        }
    }

    /// 返回当前正在进行中的最近一条进度事件（空闲时返回 `None`）。
    pub fn latest_progress(&self) -> Option<UpdateProgressEvent> {
        self.latest_progress.lock().ok().and_then(|g| g.clone())
    }

    /// 订阅守护进程内进度广播流。
    pub fn subscribe_progress(&self) -> broadcast::Receiver<UpdateProgressEvent> {
        self.progress_tx.subscribe()
    }

    fn effective_endpoint_from(&self, cfg: &UpdaterConfig) -> String {
        cfg.custom_endpoint
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.default_endpoint)
            .trim()
            .trim_end_matches('/')
            .to_owned()
    }

    /// 获取供 Studio 与 CLI 展示的完整更新状态快照。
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
                        .state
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
            background_poller_active: self.is_background_poller_active(),
            poll_interval_secs: self.poll_interval_secs,
            endpoint_configured: !effective_endpoint.is_empty(),
            effective_endpoint,
            checking: g.checking,
            busy_task: g.busy_task.clone(),
            last_checked_at: g.state.last_checked_at.clone(),
            last_error: g.last_error.clone().or_else(|| g.state.last_error.clone()),
            verified_sig_format: g.verified_sig_format.clone(),
            verified_key_id: g.verified_key_id.clone(),
            verified_catalog_seq: g.state.last_verified_seq,
            settings: g.state.to_settings_view(&g.cfg),
            app_update_available,
            preferred_app_release,
            staged_app_update: g.state.staged_app_update.clone(),
            catalog: g.catalog.clone(),
            active_announcements,
            all_matching_announcements,
        }
    }

    pub fn is_consent_decided(&self) -> bool {
        self.inner.lock().unwrap().cfg.consent_decided
    }

    pub fn is_update_check_allowed(&self) -> bool {
        let g = self.inner.lock().unwrap();
        g.cfg.consent_decided && g.cfg.update_check_enabled
    }

    /// 若 `ConfigStore` 中的 `updater` 配置通过 `UpdateConfig` RPC 发生了变更，刷新内存镜像。
    pub fn sync_from_config_store(&self) {
        let cfg = self.config_store.snapshot().1.updater;
        let next_state = mutate_persisted_state(
            &self.state_io_lock,
            &self.state_path,
            cfg.telemetry_enabled,
            |_| {},
        );
        let mut g = self.inner.lock().unwrap();
        g.cfg = cfg;
        if let Ok(st) = next_state {
            g.state = st;
        }
    }

    /// 保存首次联网授权选择（写入共享 `ConfigStore` 并同步运行态 UUID）。
    pub fn submit_consent(&self, req: ConsentSubmission) -> Result<UpdaterStateSnapshot> {
        let patch = UpdaterConfigPatch {
            consent_decided: Some(true),
            update_check_enabled: Some(req.update_check_enabled),
            telemetry_enabled: Some(req.update_check_enabled && req.telemetry_enabled),
            auto_update_model: req.auto_update_model,
            ..Default::default()
        };
        let next_cfg = self.config_store.apply_updater_patch(patch)?;
        let next_state = mutate_persisted_state(
            &self.state_io_lock,
            &self.state_path,
            next_cfg.telemetry_enabled,
            |st| {
                st.last_error = None;
            },
        )?;
        {
            let mut g = self.inner.lock().unwrap();
            g.cfg = next_cfg;
            g.state = next_state;
            g.last_error = None;
        }
        Ok(self.snapshot())
    }

    /// 修改更新检测、匿名统计与自动更新偏好。
    pub fn update_settings(&self, patch: UpdaterSettingsPatch) -> Result<UpdaterStateSnapshot> {
        let mut reset_etag = false;
        let custom_endpoint_patch = if let Some(ep) = patch.custom_endpoint {
            let trimmed = ep.trim().trim_end_matches('/').to_owned();
            if !trimmed.is_empty() && !is_allowed_url(&trimmed, self.allow_loopback_http) {
                return Err(anyhow::Error::new(UpdaterError::invalid_argument(
                    "自定义更新服务地址必须为合法 https:// 链接",
                )));
            }
            reset_etag = true;
            Some(if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            })
        } else {
            None
        };

        let cfg_patch = UpdaterConfigPatch {
            consent_decided: Some(true),
            update_check_enabled: patch.update_check_enabled,
            telemetry_enabled: patch.telemetry_enabled,
            auto_update_model: patch.auto_update_model,
            auto_update_packs: patch.auto_update_packs,
            model_update_scope: patch.model_update_scope,
            auto_download_app_update: patch
                .auto_download_app_update
                .map(|v| v && can_auto_update_app()),
            channel: patch.channel,
            pinned_model_id: None,
            custom_endpoint: custom_endpoint_patch,
        };
        let next_cfg = self.config_store.apply_updater_patch(cfg_patch)?;
        let clear_err = !next_cfg.update_check_enabled || reset_etag;
        let next_state = mutate_persisted_state(
            &self.state_io_lock,
            &self.state_path,
            next_cfg.telemetry_enabled,
            |st| {
                if reset_etag {
                    st.last_etag = None;
                }
                if clear_err {
                    st.last_error = None;
                }
            },
        )?;
        {
            let mut g = self.inner.lock().unwrap();
            g.cfg = next_cfg;
            g.state = next_state;
            if clear_err {
                g.last_error = None;
            }
        }
        Ok(self.snapshot())
    }

    /// 立即重置本地匿名随机 UUIDv4。
    pub fn reset_telemetry_id(&self) -> Result<UpdaterStateSnapshot> {
        let telemetry_enabled = self.inner.lock().unwrap().cfg.telemetry_enabled;
        if !telemetry_enabled {
            return Err(anyhow::Error::new(UpdaterError::invalid_argument(
                "匿名活跃统计当前处于关闭状态，未分配匿名 ID",
            )));
        }
        let next_state = mutate_persisted_state(&self.state_io_lock, &self.state_path, true, |st| {
            st.client_id = Some(uuid::Uuid::new_v4().to_string());
            st.last_telemetry_utc_day = None;
        })?;
        self.inner.lock().unwrap().state = next_state;
        Ok(self.snapshot())
    }

    /// 预览严格 6 字段匿名上报 JSON 载荷。
    pub fn preview_telemetry_payload(&self, active_model_id: &str) -> HeartbeatPayload {
        let g = self.inner.lock().unwrap();
        HeartbeatPayload {
            client_id: g
                .state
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

    /// 折叠指定公告。
    pub fn dismiss_announcement(&self, ann_id: &str) -> Result<UpdaterStateSnapshot> {
        let telemetry = self.inner.lock().unwrap().cfg.telemetry_enabled;
        let next_state =
            mutate_persisted_state(&self.state_io_lock, &self.state_path, telemetry, |st| {
                if !st.dismissed_announcement_ids.iter().any(|x| x == ann_id) {
                    st.dismissed_announcement_ids.push(ann_id.to_owned());
                }
            })?;
        self.inner.lock().unwrap().state = next_state;
        Ok(self.snapshot())
    }

    /// 用户手动切换模型时同步钉选标记。
    pub fn note_manual_model_switch(&self, model_id: &str) {
        let (is_tracked_preferred, telemetry) = {
            let g = self.inner.lock().unwrap();
            let tracked = g.catalog.as_ref().is_some_and(|cat| {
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
            (tracked, g.cfg.telemetry_enabled)
        };

        let next_pin = if is_tracked_preferred {
            None
        } else {
            Some(model_id.to_owned())
        };
        if let Ok(next_cfg) = self.config_store.apply_updater_patch(UpdaterConfigPatch {
            pinned_model_id: Some(next_pin),
            ..Default::default()
        }) {
            self.inner.lock().unwrap().cfg = next_cfg;
        }
        if let Ok(next_state) =
            mutate_persisted_state(&self.state_io_lock, &self.state_path, telemetry, |st| {
                st.last_auto_updated_model_id = None;
            })
        {
            self.inner.lock().unwrap().state = next_state;
        }
    }

    /// 解除手动模型钉选，恢复自动跟随官方首选模型。
    pub fn unpin_model(&self) -> Result<UpdaterStateSnapshot> {
        let next_cfg = self.config_store.apply_updater_patch(UpdaterConfigPatch {
            pinned_model_id: Some(None),
            ..Default::default()
        })?;
        let next_state = mutate_persisted_state(
            &self.state_io_lock,
            &self.state_path,
            next_cfg.telemetry_enabled,
            |st| {
                st.failed_model_attempts.clear();
            },
        )?;
        {
            let mut g = self.inner.lock().unwrap();
            g.cfg = next_cfg;
            g.state = next_state;
        }
        Ok(self.snapshot())
    }

    /// 记录自动热更新完成后的上一模型 ID，支持回滚。
    pub fn record_auto_model_swap(&self, prev_model_id: Option<String>, new_model_id: &str) {
        let telemetry = self.inner.lock().unwrap().cfg.telemetry_enabled;
        if let Ok(next_state) =
            mutate_persisted_state(&self.state_io_lock, &self.state_path, telemetry, |st| {
                if let Some(prev) = prev_model_id.filter(|s| !s.is_empty() && s != new_model_id) {
                    st.previous_model_id = Some(prev);
                }
                st.last_auto_updated_model_id = Some(new_model_id.to_owned());
                st.failed_model_attempts.remove(new_model_id);
                st.last_error = None;
            })
        {
            let mut g = self.inner.lock().unwrap();
            g.state = next_state;
            g.last_error = None;
        }
    }

    /// 记录自动模型更新失败次数（满 3 次自动退避）并落盘错误摘要。
    pub fn record_auto_model_failure(&self, model_id: &str, err_msg: &str) {
        let telemetry = self.inner.lock().unwrap().cfg.telemetry_enabled;
        let err_owned = err_msg.to_owned();
        let next_state =
            mutate_persisted_state(&self.state_io_lock, &self.state_path, telemetry, |st| {
                let entry = st
                    .failed_model_attempts
                    .entry(model_id.to_owned())
                    .or_insert(0);
                *entry = entry.saturating_add(1);
                st.last_error = Some(err_owned.clone());
            });
        let mut g = self.inner.lock().unwrap();
        if let Ok(st) = next_state {
            g.state = st;
        }
        g.last_error = Some(err_owned);
    }

    /// 返回可用于自动更新回滚的上一模型 ID。
    pub fn previous_model_id(&self) -> Option<String> {
        self.inner.lock().unwrap().state.previous_model_id.clone()
    }

    /// 清除内存与磁盘持久化的最近一次错误摘要。
    pub fn clear_last_error(&self) {
        let telemetry = self.inner.lock().unwrap().cfg.telemetry_enabled;
        self.persist_last_error(telemetry, None);
    }

    fn persist_last_error(&self, telemetry_enabled: bool, err: Option<String>) {
        let next_state = mutate_persisted_state(
            &self.state_io_lock,
            &self.state_path,
            telemetry_enabled,
            |st| {
                st.last_error = err.clone();
            },
        );
        let mut g = self.inner.lock().unwrap();
        if let Ok(st) = next_state {
            g.state = st;
        }
        g.last_error = err;
    }

    /// 执行一次更新目录拉取、验签与可选匿名心跳上报。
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
                    return Err(anyhow::Error::new(UpdaterError::consent_required(
                        "当前处于离线模式或尚未授权联网检测，请先运行 otohactl update consent 或在设置中开启「更新检测」",
                    )));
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
                let telemetry = g.cfg.telemetry_enabled;
                drop(g);
                self.persist_last_error(telemetry, Some("尚未配置更新服务端点地址".to_owned()));
                return Ok(CheckOutcome {
                    skipped_no_consent: false,
                    skipped_no_endpoint: true,
                    telemetry_sent: false,
                    auto_model_target: None,
                    auto_app_target: None,
                });
            }
            if !is_allowed_url(&ep, self.allow_loopback_http) {
                let msg = format!("拒绝不安全的更新服务地址（仅允许 https://）：{ep}");
                let telemetry = g.cfg.telemetry_enabled;
                drop(g);
                self.persist_last_error(telemetry, Some(msg.clone()));
                return Err(anyhow::Error::new(UpdaterError::invalid_argument(msg)));
            }
            if g.checking {
                return Err(anyhow::Error::new(UpdaterError::task_busy(
                    "更新检查正在进行中，请稍候",
                )));
            }
            g.checking = true;
            g.last_error = None;

            let today_utc = Utc::now().format("%Y-%m-%d").to_string();
            let send_telemetry = g.cfg.telemetry_enabled
                && g.state.client_id.is_some()
                && g.state.last_telemetry_utc_day.as_deref() != Some(today_utc.as_str());
            let hb = send_telemetry.then(|| HeartbeatPayload {
                client_id: g.state.client_id.clone().unwrap_or_default(),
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
            let effective_etag = g.catalog.as_ref().and_then(|_| g.state.last_etag.clone());
            (
                ep,
                effective_etag,
                g.state.last_verified_seq,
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

        let outcome = match fetch_res {
            Ok(FetchCatalogResult::NotModified) => {
                let now_iso = Utc::now().to_rfc3339();
                let today_utc = Utc::now().format("%Y-%m-%d").to_string();
                let telemetry_now = self.inner.lock().unwrap().cfg.telemetry_enabled;
                let next_state = mutate_persisted_state(
                    &self.state_io_lock,
                    &self.state_path,
                    telemetry_now,
                    |st| {
                        st.last_checked_at = Some(now_iso);
                        st.last_error = None;
                        if telemetry_sent && telemetry_now {
                            st.last_telemetry_utc_day = Some(today_utc);
                        }
                    },
                );
                let mut g = self.inner.lock().unwrap();
                if let Ok(st) = next_state {
                    g.state = st;
                }
                g.last_error = None;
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
            }
            Ok(FetchCatalogResult::Updated {
                envelope,
                catalog,
                new_etag,
            }) => {
                let now_iso = Utc::now().to_rfc3339();
                let today_utc = Utc::now().format("%Y-%m-%d").to_string();
                let cat_seq = catalog.catalog_seq;
                let cat_pub = catalog.published_at.clone();
                let env_for_state = envelope.clone();
                let telemetry_now = self.inner.lock().unwrap().cfg.telemetry_enabled;
                let next_state = mutate_persisted_state(
                    &self.state_io_lock,
                    &self.state_path,
                    telemetry_now,
                    |st| {
                        st.last_verified_seq = cat_seq;
                        st.last_verified_published_at = Some(cat_pub);
                        st.last_checked_at = Some(now_iso);
                        st.last_etag = new_etag;
                        st.cached_envelope = Some(env_for_state);
                        st.last_error = None;
                        if telemetry_sent && telemetry_now {
                            st.last_telemetry_utc_day = Some(today_utc);
                        }
                    },
                );
                let mut g = self.inner.lock().unwrap();
                if let Ok(st) = next_state {
                    g.state = st;
                }
                g.verified_sig_format = Some(envelope.sig_format);
                g.verified_key_id = Some(envelope.key_id);
                g.catalog = Some(*catalog);
                g.last_error = None;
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
            }
            Err(e) => {
                let telemetry_now = self.inner.lock().unwrap().cfg.telemetry_enabled;
                self.persist_last_error(telemetry_now, Some(e.to_string()));
                return Err(e);
            }
        };

        Ok(outcome)
    }

    /// 查找并下载指定 `.omp` 模型至暂存目录并完成 SHA-256 核验。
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
            if !g.cfg.consent_decided || !g.cfg.update_check_enabled {
                return Err(anyhow::Error::new(UpdaterError::consent_required(
                    "当前处于离线模式或尚未授权联网检测，请先运行 otohactl update consent 或在设置中开启「更新检测」",
                )));
            }
            if g.busy_task.is_some() {
                return Err(anyhow::Error::new(UpdaterError::task_busy(
                    "已有其他更新下载任务正在执行，请稍候",
                )));
            }
            let cat = g.catalog.as_ref().ok_or_else(|| {
                anyhow::Error::new(UpdaterError::invalid_argument(
                    "尚未获取签名更新目录，请先检查更新",
                ))
            })?;
            let m = cat
                .models
                .releases
                .iter()
                .find(|x| x.model_id == model_id)
                .cloned()
                .ok_or_else(|| {
                    anyhow::Error::new(UpdaterError::invalid_argument(format!(
                        "在线目录中未找到模型：{model_id}"
                    )))
                })?;
            if let Err(reason) = check_model_runtime_compat(&m, runtime_version) {
                return Err(anyhow::Error::new(UpdaterError::invalid_argument(format!(
                    "模型 {model_id} 与当前运行时不兼容：{reason}"
                ))));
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
            let telemetry = self.inner.lock().unwrap().cfg.telemetry_enabled;
            self.persist_last_error(telemetry, Some(e.to_string()));
        }

        let verified_path = res?;
        Ok((model, verified_path, busy_guard))
    }

    /// 计算当前需要后台自动更新的已安装官方 OLP 词库包与 ORP 规则包列表。
    pub fn decide_auto_pack_targets(
        &self,
        installed_lexicons: &[(String, String)],
        installed_rules: &[(String, String)],
        runtime_version: &str,
    ) -> (Vec<LexiconReleaseEntry>, Vec<RuleReleaseEntry>) {
        let g = self.inner.lock().unwrap();
        if !g.cfg.auto_update_packs {
            return (Vec::new(), Vec::new());
        }
        let Some(cat) = g.catalog.as_ref() else {
            return (Vec::new(), Vec::new());
        };
        let mut lex_targets = Vec::new();
        for (id, cur_ver) in installed_lexicons {
            if let Some(entry) = cat
                .lexicons
                .releases
                .iter()
                .find(|x| x.lexicon_id == *id && !x.deprecated)
                && is_newer_version(cur_ver, &entry.version)
                && check_lexicon_runtime_compat(entry, runtime_version).is_ok()
            {
                lex_targets.push(entry.clone());
            }
        }
        let mut rule_targets = Vec::new();
        for (id, cur_ver) in installed_rules {
            if let Some(entry) = cat
                .rules
                .releases
                .iter()
                .find(|x| x.rule_id == *id && !x.deprecated)
                && is_newer_version(cur_ver, &entry.version)
                && check_rule_runtime_compat(entry, runtime_version).is_ok()
            {
                rule_targets.push(entry.clone());
            }
        }
        (lex_targets, rule_targets)
    }

    /// 查找并下载指定官方 `.olp` 词库包至暂存目录并完成精确体积与 SHA-256 核验。
    pub async fn download_lexicon_to_cache<F>(
        &self,
        lexicon_id: &str,
        runtime_version: &str,
        on_progress: F,
    ) -> Result<(LexiconReleaseEntry, PathBuf, BusyTaskGuard<'_>)>
    where
        F: FnMut(UpdateProgressEvent),
    {
        let entry = {
            let mut g = self.inner.lock().unwrap();
            if !g.cfg.consent_decided || !g.cfg.update_check_enabled {
                return Err(anyhow::Error::new(UpdaterError::consent_required(
                    "当前处于离线模式或尚未授权联网检测，请先运行 otohactl update consent 或在设置中开启「更新检测」",
                )));
            }
            if g.busy_task.is_some() {
                return Err(anyhow::Error::new(UpdaterError::task_busy(
                    "已有其他更新下载任务正在执行，请稍候",
                )));
            }
            let cat = g.catalog.as_ref().ok_or_else(|| {
                anyhow::Error::new(UpdaterError::invalid_argument(
                    "尚未获取签名更新目录，请先检查更新",
                ))
            })?;
            let found = cat
                .lexicons
                .releases
                .iter()
                .find(|x| x.lexicon_id == lexicon_id)
                .cloned()
                .ok_or_else(|| {
                    anyhow::Error::new(UpdaterError::invalid_argument(format!(
                        "官方目录中未找到扩展词库包：{lexicon_id}"
                    )))
                })?;
            if let Err(reason) = check_lexicon_runtime_compat(&found, runtime_version) {
                return Err(anyhow::Error::new(UpdaterError::invalid_argument(format!(
                    "词库包 {lexicon_id} 与当前运行时不兼容：{reason}"
                ))));
            }
            g.busy_task = Some(format!("lexicon:{lexicon_id}"));
            found
        };
        let busy_guard = BusyTaskGuard(&self.inner);

        let dest = self.cache_dir.join(&entry.filename);
        let res = download_verified_asset(
            &self.http,
            "lexicon",
            &entry.lexicon_id,
            &entry.mirrors,
            &dest,
            entry.size_bytes,
            &entry.sha256,
            self.allow_loopback_http,
            on_progress,
        )
        .await;

        if let Err(e) = &res {
            let telemetry = self.inner.lock().unwrap().cfg.telemetry_enabled;
            self.persist_last_error(telemetry, Some(e.to_string()));
        }

        let verified_path = res?;
        Ok((entry, verified_path, busy_guard))
    }

    /// 查找并下载指定官方 `.orp` 规则包至暂存目录并完成精确体积与 SHA-256 核验。
    pub async fn download_rule_to_cache<F>(
        &self,
        rule_id: &str,
        runtime_version: &str,
        on_progress: F,
    ) -> Result<(RuleReleaseEntry, PathBuf, BusyTaskGuard<'_>)>
    where
        F: FnMut(UpdateProgressEvent),
    {
        let entry = {
            let mut g = self.inner.lock().unwrap();
            if !g.cfg.consent_decided || !g.cfg.update_check_enabled {
                return Err(anyhow::Error::new(UpdaterError::consent_required(
                    "当前处于离线模式或尚未授权联网检测，请先运行 otohactl update consent 或在设置中开启「更新检测」",
                )));
            }
            if g.busy_task.is_some() {
                return Err(anyhow::Error::new(UpdaterError::task_busy(
                    "已有其他更新下载任务正在执行，请稍候",
                )));
            }
            let cat = g.catalog.as_ref().ok_or_else(|| {
                anyhow::Error::new(UpdaterError::invalid_argument(
                    "尚未获取签名更新目录，请先检查更新",
                ))
            })?;
            let found = cat
                .rules
                .releases
                .iter()
                .find(|x| x.rule_id == rule_id)
                .cloned()
                .ok_or_else(|| {
                    anyhow::Error::new(UpdaterError::invalid_argument(format!(
                        "官方目录中未找到规则包：{rule_id}"
                    )))
                })?;
            if let Err(reason) = check_rule_runtime_compat(&found, runtime_version) {
                return Err(anyhow::Error::new(UpdaterError::invalid_argument(format!(
                    "规则包 {rule_id} 与当前运行时不兼容：{reason}"
                ))));
            }
            g.busy_task = Some(format!("rule:{rule_id}"));
            found
        };
        let busy_guard = BusyTaskGuard(&self.inner);

        let dest = self.cache_dir.join(&entry.filename);
        let res = download_verified_asset(
            &self.http,
            "rule",
            &entry.rule_id,
            &entry.mirrors,
            &dest,
            entry.size_bytes,
            &entry.sha256,
            self.allow_loopback_http,
            on_progress,
        )
        .await;

        if let Err(e) = &res {
            let telemetry = self.inner.lock().unwrap().cfg.telemetry_enabled;
            self.persist_last_error(telemetry, Some(e.to_string()));
        }

        let verified_path = res?;
        Ok((entry, verified_path, busy_guard))
    }

    /// 下载并核验 Linux 自托管便携程序升级包。
    pub async fn download_app_installer<F>(
        &self,
        version: &str,
        on_progress: F,
    ) -> Result<StagedAppUpdate>
    where
        F: FnMut(UpdateProgressEvent),
    {
        if !can_auto_update_app() {
            let msg = unsupported_app_update_message(current_os());
            return Err(anyhow::Error::new(UpdaterError::unsupported(msg)));
        }

        let (rel, asset) = {
            let mut g = self.inner.lock().unwrap();
            if !g.cfg.consent_decided || !g.cfg.update_check_enabled {
                return Err(anyhow::Error::new(UpdaterError::consent_required(
                    "当前处于离线模式或尚未授权联网检测，请先运行 otohactl update consent 或在设置中开启「更新检测」",
                )));
            }
            if g.busy_task.is_some() {
                return Err(anyhow::Error::new(UpdaterError::task_busy(
                    "已有其他更新下载任务正在执行，请稍候",
                )));
            }
            let cat = g.catalog.as_ref().ok_or_else(|| {
                anyhow::Error::new(UpdaterError::invalid_argument(
                    "尚未获取签名更新目录，请先检查更新",
                ))
            })?;
            let rel = cat
                .apps
                .releases
                .iter()
                .find(|r| r.version == version && !r.yanked)
                .cloned()
                .ok_or_else(|| {
                    anyhow::Error::new(UpdaterError::invalid_argument(format!(
                        "目录中未找到可用程序版本：{version}"
                    )))
                })?;
            let asset_key = format!("{}-{}", current_os(), current_arch());
            let asset = rel.assets.get(&asset_key).cloned().ok_or_else(|| {
                anyhow::Error::new(UpdaterError::invalid_argument(format!(
                    "版本 {version} 未提供 {asset_key} 安装包"
                )))
            })?;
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

        let telemetry_now = self.inner.lock().unwrap().cfg.telemetry_enabled;
        let path = match res {
            Ok(p) => p,
            Err(e) => {
                self.persist_last_error(telemetry_now, Some(e.to_string()));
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
        let staged_clone = staged.clone();
        let next_state = mutate_persisted_state(
            &self.state_io_lock,
            &self.state_path,
            telemetry_now,
            |st| {
                st.staged_app_update = Some(staged_clone);
                st.last_error = None;
            },
        )?;
        {
            let mut g = self.inner.lock().unwrap();
            g.state = next_state;
            g.last_error = None;
        }
        Ok(staged)
    }

    /// 对照已验签目录二次校验本地暂存程序包后执行 Linux 原子槽位升级与 5s 健康检查回滚。
    pub fn apply_staged_app_update(&self, version: &str, relaunch_studio: bool) -> Result<String> {
        if !can_auto_update_app() {
            let msg = unsupported_app_update_message(current_os());
            return Err(anyhow::Error::new(UpdaterError::unsupported(msg)));
        }
        let (staged, auth_asset, telemetry) = {
            let g = self.inner.lock().unwrap();
            let staged = g.state.staged_app_update.clone().ok_or_else(|| {
                anyhow::Error::new(UpdaterError::invalid_argument(
                    "当前没有已下载就绪的程序升级包",
                ))
            })?;
            let cat = g.catalog.as_ref().ok_or_else(|| {
                anyhow::Error::new(UpdaterError::invalid_argument(
                    "尚未加载经数字签名核验的目录，拒绝执行程序升级",
                ))
            })?;
            let asset_key = format!("{}-{}", current_os(), current_arch());
            let rel = cat
                .apps
                .releases
                .iter()
                .find(|r| r.version == version && !r.yanked)
                .ok_or_else(|| {
                    anyhow::Error::new(UpdaterError::invalid_argument(format!(
                        "已验签目录中不存在可用版本：{version}"
                    )))
                })?;
            let asset = rel.assets.get(&asset_key).cloned().ok_or_else(|| {
                anyhow::Error::new(UpdaterError::invalid_argument(format!(
                    "已验签目录中缺少 {asset_key} 安装包校验信息"
                )))
            })?;
            (staged, asset, g.cfg.telemetry_enabled)
        };
        if staged.version != version {
            return Err(anyhow::Error::new(UpdaterError::invalid_argument(format!(
                "待安装版本不匹配：请求 {version}，当前已就绪 {}",
                staged.version
            ))));
        }

        let cache_canon = std::fs::canonicalize(&self.cache_dir)
            .with_context(|| format!("定位更新缓存目录失败：{}", self.cache_dir.display()))?;
        let path_canon = std::fs::canonicalize(&staged.path)
            .with_context(|| format!("待安装文件不存在：{}", staged.path))?;
        if !path_canon.starts_with(&cache_canon) {
            return Err(anyhow::Error::new(UpdaterError::signature_invalid(
                "待安装文件路径越界，已拒绝执行升级",
            )));
        }
        verify_file_sha256_and_size(&path_canon, &auth_asset.sha256, auth_asset.size_bytes)
            .context("执行安装前对照已验签目录二次校验 SHA-256 失败，已中止升级")?;
        let msg = apply_platform_app_update(
            &path_canon,
            version,
            &self.runtime_endpoint,
            relaunch_studio,
        )?;
        let _ = std::fs::remove_file(&path_canon);
        if let Ok(next_state) =
            mutate_persisted_state(&self.state_io_lock, &self.state_path, telemetry, |st| {
                st.staged_app_update = None;
                st.last_error = None;
            })
        {
            let mut g = self.inner.lock().unwrap();
            g.state = next_state;
            g.last_error = None;
        }
        Ok(msg)
    }
}

#[cfg(test)]
mod platform_hint_tests {
    use super::*;

    #[test]
    fn unsupported_update_message_matches_os() {
        let mac_msg = unsupported_app_update_message("macos");
        assert!(mac_msg.contains("macOS"));
        assert!(mac_msg.contains("Homebrew"));
        assert!(!mac_msg.contains("install.sh"));

        let linux_msg = unsupported_app_update_message("linux");
        assert!(linux_msg.contains("install.sh"));
    }
}
