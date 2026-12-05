//! 更新目录拉取、匿名心跳上报、远程特性开关补丁计算与自动更新目标决策。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    MAX_AUTO_MODEL_FAILURES, MAX_CATALOG_RESPONSE_BYTES, UpdaterInner, UpdaterService,
};
use crate::updater::{
    platform::{can_auto_update_app, current_arch, current_os},
    types::{
        AppReleaseEntry, BinaryAsset, CatalogPayload, HeartbeatPayload, ModelReleaseEntry,
        SignedCatalogEnvelope,
    },
    verify::{check_model_runtime_compat, is_newer_version, verify_catalog_envelope_with_keys},
};
use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use std::{path::PathBuf, time::Duration};

pub(super) enum FetchCatalogResult {
    NotModified,
    Updated {
        envelope: SignedCatalogEnvelope,
        catalog: Box<CatalogPayload>,
        new_etag: Option<String>,
    },
}

impl UpdaterService {
    pub(super) async fn fetch_and_verify_catalog(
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
            && cl > MAX_CATALOG_RESPONSE_BYTES as u64
        {
            bail!("更新目录响应超过安全大小上限（{MAX_CATALOG_RESPONSE_BYTES} 字节）");
        }
        // 流式增量读取并在每块校验体积上限，防止分块传输（无 Content-Length）导致无界内存分配。
        let mut body_bytes = Vec::with_capacity(
            resp.content_length()
                .and_then(|cl| usize::try_from(cl).ok())
                .map(|cl| cl.min(MAX_CATALOG_RESPONSE_BYTES))
                .unwrap_or(8 * 1024),
        );
        let mut stream = resp.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            let chunk = chunk_res.context("读取更新目录响应体失败")?;
            if body_bytes.len().saturating_add(chunk.len()) > MAX_CATALOG_RESPONSE_BYTES {
                bail!("更新目录响应超过安全大小上限（{MAX_CATALOG_RESPONSE_BYTES} 字节）");
            }
            body_bytes.extend_from_slice(&chunk);
        }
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

    pub(super) async fn send_heartbeat_best_effort(
        &self,
        endpoint: &str,
        payload: &HeartbeatPayload,
    ) -> bool {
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

    pub(super) fn decide_auto_model_target_locked(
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
        if g.state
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

    pub(super) fn decide_auto_app_download_locked(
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

        if let Some(staged) = &g.state.staged_app_update
            && staged.version == rel.version
            && staged.sha256 == asset.sha256
            && PathBuf::from(&staged.path).is_file()
        {
            return None;
        }
        Some((rel.clone(), asset))
    }
}
