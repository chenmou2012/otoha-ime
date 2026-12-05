//! 加密输入诊断语料采集的控制面桥接层（在线走 `otoha-runtime` IPC，离线安全回落；全栈零私钥接触）。
//!
//! 许可证：GPL-3.0-or-later

use crate::{config_bridge, ipc, paths};
use anyhow::{Context, Result, anyhow, bail, ensure};
use chrono::{DateTime, Utc};
use otoha_protocol::types::{
    TRACE_CONSENT_MANIFEST_VERSION, TraceKeyInfo, TraceStatus,
};
use pgp::{
    composed::{ArmorOptions, Deserializable, SignedPublicKey},
    packet::SignatureType,
    types::KeyDetails,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

const MAX_PUBLIC_KEY_BYTES: usize = 256 * 1024;

/// 离线纯公钥校验（与 `otoha-runtime` 规则完全一致，严格拒绝私钥块）。
pub fn validate_public_key_offline(raw: &[u8]) -> Result<TraceKeyInfo> {
    ensure!(!raw.is_empty(), "OpenPGP 公钥内容不能为空");
    ensure!(
        raw.len() <= MAX_PUBLIC_KEY_BYTES,
        "OpenPGP 公钥体积超过 256 KiB 上限"
    );
    if let Ok(as_str) = std::str::from_utf8(raw) {
        let trimmed = as_str.trim();
        ensure!(!trimmed.is_empty(), "OpenPGP 公钥内容不能为空");
        if trimmed.contains("BEGIN PGP PRIVATE KEY BLOCK")
            || trimmed.contains("BEGIN PGP SECRET KEY BLOCK")
        {
            bail!("检测到 OpenPGP 私钥块，请仅导入公钥（-----BEGIN PGP PUBLIC KEY BLOCK-----），切勿将私钥交给 Otoha");
        }
    }

    let pubkey = if let Ok(as_str) = std::str::from_utf8(raw)
        && as_str.contains("-----BEGIN PGP PUBLIC KEY BLOCK-----")
    {
        let (k, _) = SignedPublicKey::from_string(as_str.trim())
            .map_err(|e| anyhow!("解析 ASCII Armored OpenPGP 公钥失败：{e}"))?;
        k
    } else {
        SignedPublicKey::from_bytes(raw)
            .map_err(|e| anyhow!("解析 OpenPGP 公钥失败（请确认导入的是有效的公钥文件而非私钥）：{e}"))?
    };

    if !pubkey.details.revocation_signatures.is_empty() {
        bail!("该 OpenPGP 主密钥已包含吊销记录，不可用于加密");
    }
    pubkey
        .verify_bindings()
        .map_err(|e| anyhow!("OpenPGP 公钥密码学绑定签名校验失败：{e}"))?;

    let now_secs = Utc::now().timestamp().max(0) as u64;
    let primary_created = pubkey.primary_key.created_at().as_secs();
    let primary_fp = pubkey.primary_key.fingerprint();
    let primary_kid = pubkey.primary_key.legacy_key_id();

    let is_primary_self_sig = |sig: &pgp::packet::Signature| -> bool {
        let valid_type = matches!(
            sig.typ(),
            Some(
                SignatureType::Key
                    | SignatureType::CertGeneric
                    | SignatureType::CertPersona
                    | SignatureType::CertCasual
                    | SignatureType::CertPositive
            )
        );
        if !valid_type {
            return false;
        }
        let fprs = sig.issuer_fingerprint();
        if !fprs.is_empty() {
            return fprs.iter().any(|fp| fp.as_bytes() == primary_fp.as_bytes());
        }
        sig.issuer_key_id().iter().any(|kid| **kid == primary_kid)
    };

    let key_exp_ts = |created: u32, dur: Option<pgp::types::Duration>| -> Option<u64> {
        let d = dur?;
        if d.as_secs() == 0 {
            return None;
        }
        Some(u64::from(created).saturating_add(u64::from(d.as_secs())))
    };

    let latest_primary_sig = pubkey
        .details
        .direct_signatures
        .iter()
        .chain(pubkey.details.users.iter().flat_map(|u| u.signatures.iter()))
        .filter(|s| is_primary_self_sig(s))
        .max_by_key(|s| s.created().map_or(0, |t| t.as_secs()));

    let mut primary_expires_ts = None;
    if let Some(sig) = latest_primary_sig
        && let Some(exp_ts) = key_exp_ts(primary_created, sig.key_expiration_time())
    {
        if exp_ts < now_secs {
            bail!("该 OpenPGP 主密钥已过期，请续期或更换有效公钥");
        }
        primary_expires_ts = Some(exp_ts);
    }

    let mut best_subkey: Option<(u32, Option<u64>, String)> = None;
    for sub in &pubkey.public_subkeys {
        if !sub.key.algorithm().can_encrypt() {
            continue;
        }
        if sub
            .signatures
            .iter()
            .any(|s| s.typ() == Some(SignatureType::SubkeyRevocation))
        {
            continue;
        }
        let Some(bind_sig) = sub
            .signatures
            .iter()
            .filter(|s| s.typ() == Some(SignatureType::SubkeyBinding))
            .max_by_key(|s| s.created().map_or(0, |t| t.as_secs()))
        else {
            continue;
        };
        let flags = bind_sig.key_flags();
        if !flags.encrypt_comms() && !flags.encrypt_storage() {
            continue;
        }
        let sub_created = sub.key.created_at().as_secs();
        let sub_exp = key_exp_ts(sub_created, bind_sig.key_expiration_time());
        if let Some(exp_ts) = sub_exp
            && exp_ts < now_secs
        {
            continue;
        }
        let effective_exp = match (primary_expires_ts, sub_exp) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if best_subkey
            .as_ref()
            .is_none_or(|(prev_created, _, _)| sub_created >= *prev_created)
        {
            best_subkey = Some((sub_created, effective_exp, format!("{:?}", sub.key.algorithm())));
        }
    }

    let (enc_alg, expires_ts) = if let Some((_, exp, alg)) = best_subkey {
        (alg, exp)
    } else {
        let primary_can_enc = pubkey.primary_key.algorithm().can_encrypt()
            && latest_primary_sig.is_none_or(|sig| {
                let f = sig.key_flags();
                f.encrypt_comms() || f.encrypt_storage()
            });
        ensure!(
            primary_can_enc,
            "该 OpenPGP 公钥不包含可用的未过期加密子密钥（或具备加密能力的主密钥）"
        );
        (format!("{:?}", pubkey.primary_key.algorithm()), primary_expires_ts)
    };

    let fingerprint: String = primary_fp
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    let primary_uid = pubkey
        .details
        .users
        .first()
        .map(|u| String::from_utf8_lossy(u.id.id()).trim().to_owned())
        .unwrap_or_default();
    let armored_public_key = pubkey
        .to_armored_string(ArmorOptions::default())
        .context("规范化编码 OpenPGP 公钥失败")?;
    let expires_at = expires_ts
        .and_then(|s| DateTime::<Utc>::from_timestamp(s as i64, 0).map(|dt| dt.to_rfc3339()));

    Ok(TraceKeyInfo {
        fingerprint,
        primary_uid,
        encryption_subkey_alg: enc_alg,
        expires_at,
        armored_public_key,
    })
}

/// 校验 OpenPGP 公钥（优先经在线 `otoha-runtime` 校验，离线时自动回落本地纯公钥校验）。
pub fn validate_public_key(endpoint: &str, raw: &[u8]) -> Result<TraceKeyInfo> {
    if let Ok(as_str) = std::str::from_utf8(raw)
        && as_str.contains("-----BEGIN PGP PUBLIC KEY BLOCK-----")
        && let Ok(reply) = ipc::validate_trace_public_key(endpoint, as_str)
    {
        if reply["ok"].as_bool() == Some(true) {
            return serde_json::from_value(reply["key_info"].clone())
                .context("解析公钥校验结果失败");
        }
        if let Some(err) = reply["error"].as_str() {
            bail!("{err}");
        }
    }
    validate_public_key_offline(raw)
}

/// 扫描密文目录统计文件数与总字节数（不跟随符号链接）。
pub fn scan_trace_dir(root_dir: &Path) -> (u64, u64) {
    let Ok(meta) = fs::symlink_metadata(root_dir) else {
        return (0, 0);
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return (0, 0);
    }
    let mut files = 0u64;
    let mut bytes = 0u64;
    if let Ok(entries) = fs::read_dir(root_dir) {
        for ent in entries.flatten() {
            let p = ent.path();
            let Ok(m) = fs::symlink_metadata(&p) else {
                continue;
            };
            if m.file_type().is_symlink() {
                continue;
            }
            if m.is_file() && p.to_string_lossy().ends_with(".jsonl.pgp") {
                files += 1;
                bytes = bytes.saturating_add(m.len());
            } else if m.is_dir()
                && let Ok(sub) = fs::read_dir(&p)
            {
                for sent in sub.flatten() {
                    let sp = sent.path();
                    if let Ok(sm) = fs::symlink_metadata(&sp)
                        && !sm.file_type().is_symlink()
                        && sm.is_file()
                        && sp.to_string_lossy().ends_with(".jsonl.pgp")
                    {
                        files += 1;
                        bytes = bytes.saturating_add(sm.len());
                    }
                }
            }
        }
    }
    (files, bytes)
}

/// 离线删除全部 `.jsonl.pgp` / `.tmp` 密文分片与空日期目录（拒绝跟随符号链接）。
pub fn delete_trace_dir_offline(root_dir: &Path) -> Result<()> {
    let Ok(meta) = fs::symlink_metadata(root_dir) else {
        return Ok(());
    };
    ensure!(
        !meta.file_type().is_symlink(),
        "拒绝删除符号链接目录：{}",
        root_dir.display()
    );
    if !meta.is_dir() {
        return Ok(());
    }
    for ent in fs::read_dir(root_dir)? {
        let ent = ent?;
        let p = ent.path();
        let m = fs::symlink_metadata(&p)?;
        if m.file_type().is_symlink() {
            continue;
        }
        if m.is_file() {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name.ends_with(".jsonl.pgp") || name.ends_with(".tmp") {
                fs::remove_file(&p)?;
            }
        } else if m.is_dir() {
            for sent in fs::read_dir(&p)? {
                let sent = sent?;
                let sp = sent.path();
                let sm = fs::symlink_metadata(&sp)?;
                if !sm.file_type().is_symlink() && sm.is_file() {
                    let name = sp.file_name().and_then(|s| s.to_str()).unwrap_or("");
                    if name.ends_with(".jsonl.pgp") || name.ends_with(".tmp") {
                        fs::remove_file(&sp)?;
                    }
                }
            }
            let _ = fs::remove_dir(&p);
        }
    }
    Ok(())
}

/// 查询加密诊断语料采集状态（在线优先走 IPC，离线回落读 `config.json` 并扫描密文目录）。
pub fn get_trace_status(endpoint: &str) -> Result<TraceStatus> {
    if let Ok(reply) = ipc::get_trace_status(endpoint)
        && reply["ok"].as_bool() == Some(true)
        && let Ok(st) = serde_json::from_value::<TraceStatus>(reply["status"].clone())
    {
        return Ok(st);
    }
    let cfg_path = paths::default_config_path();
    let cfg = config_bridge::load_config_from_disk_readonly(&cfg_path);
    let trace_dir = paths::default_trace_dir();
    let (disk_files, disk_bytes) = scan_trace_dir(&trace_dir);
    Ok(TraceStatus {
        enabled: cfg.trace_capture.enabled,
        active: false,
        paused_by_privacy: cfg.trace_capture.enabled && cfg.privacy_mode,
        recipient_fingerprint: cfg.trace_capture.recipient_fingerprint,
        recipient_uid: cfg.trace_capture.recipient_uid,
        recipient_key_alg: cfg.trace_capture.recipient_key_alg,
        consented_at: cfg.trace_capture.consented_at,
        consent_manifest_version: cfg.trace_capture.consent_manifest_version,
        max_disk_mib: cfg.trace_capture.max_disk_mib,
        record_intermediate_composes: cfg.trace_capture.record_intermediate_composes,
        blocked_keyword_count: cfg.trace_capture.blocked_keywords.len(),
        buffered_records: 0,
        buffered_bytes: 0,
        blocked_by_keyword_total: 0,
        dropped_queue_full_total: 0,
        written_records_total: 0,
        disk_files,
        disk_bytes,
        storage_dir: trace_dir.display().to_string(),
        last_flush_at: None,
        last_error: None,
    })
}

/// 立即将内存中待落盘缓冲加密落盘。
pub fn flush_trace_now(endpoint: &str) -> Result<TraceStatus> {
    let reply = ipc::flush_trace_now(endpoint).context("本地推理服务离线，无法刷盘内存缓冲")?;
    if reply["ok"].as_bool() != Some(true) {
        bail!(
            "{}",
            reply["error"]
                .as_str()
                .unwrap_or("加密诊断语料立即落盘失败")
        );
    }
    serde_json::from_value(reply["status"].clone()).context("解析刷盘状态失败")
}

/// 一键清空内存缓冲并物理删除全部加密诊断密文文件（在线走 IPC，离线直删本地目录）。
pub fn clear_trace_data(endpoint: &str) -> Result<TraceStatus> {
    if let Ok(reply) = ipc::clear_trace_data(endpoint) {
        if reply["ok"].as_bool() == Some(true) {
            return serde_json::from_value(reply["status"].clone())
                .context("解析清空状态失败");
        }
        if let Some(err) = reply["error"].as_str() {
            bail!("{err}");
        }
    }
    delete_trace_dir_offline(&paths::default_trace_dir())?;
    get_trace_status(endpoint)
}

/// 构造启用加密采集的配置补丁（须在用户完成清单阅读与 10 秒等待后调用）。
pub fn build_enable_patch(key_info: &TraceKeyInfo) -> Value {
    json!({
        "trace_capture": {
            "enabled": true,
            "recipient_public_key": key_info.armored_public_key,
            "consented_at": Utc::now().to_rfc3339(),
            "consent_manifest_version": TRACE_CONSENT_MANIFEST_VERSION
        }
    })
}

/// 构造关闭加密采集的配置补丁。
pub fn build_disable_patch(discard_buffer: bool) -> Value {
    json!({
        "trace_capture": {
            "enabled": false,
            "discard_buffer": discard_buffer
        }
    })
}
