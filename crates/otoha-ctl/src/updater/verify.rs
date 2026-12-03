//! 更新目录 Ed25519 验签、多版本唯一首选不变式、防回放检查与文件 SHA-256 校验。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    error::CtlError,
    updater::types::{
        AnnouncementEntry, CatalogPayload, ModelReleaseEntry, SignedCatalogEnvelope,
    },
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use pgp::{
    composed::{Deserializable, DetachedSignature, SignedPublicKey},
    packet::SignatureType,
    types::KeyDetails,
};
use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::Read,
    path::Path,
};

/// 编译期可注入的受信任 Ed25519 公钥表 JSON（格式 `{"key_id":"<base64_32B>"}`）。
///
/// 建议线上同时预埋常用发版钥与冷备应急钥两把公钥，便于私钥遗失时平滑轮换。
const COMPILE_TIME_PUBKEYS_JSON: Option<&str> = option_env!("OTOHA_UPDATE_PUBKEYS_JSON");

/// 编译期可注入的受信任 OpenPGP (GPG) 公钥表 JSON（格式 `{"<40位主指纹>":"-----BEGIN PGP PUBLIC KEY BLOCK-----..."}`）。
const COMPILE_TIME_PGP_KEYS_JSON: Option<&str> = option_env!("OTOHA_UPDATE_PGP_KEYS_JSON");

/// 编译期可注入的默认更新服务基址（HTTPS）。
pub const COMPILE_TIME_UPDATE_BASE_URL: Option<&str> = option_env!("OTOHA_UPDATE_BASE_URL");

/// 双签名体系受信任公钥集合（同时支持 Ed25519 与 OpenPGP / GPG，可预埋主钥 + 冷备应急钥）。
#[derive(Debug, Clone, Default)]
pub struct TrustedKeyRing {
    /// `key_id -> Base64 32 字节原始 Ed25519 公钥`
    pub ed25519_keys: BTreeMap<String, String>,
    /// `40 位大写十六进制主指纹 -> ASCII Armored PGP 公钥块`
    pub pgp_keys: BTreeMap<String, String>,
}

/// 返回内置受信任公钥环（合并编译期注入的 Ed25519 与 OpenPGP 公钥）。
pub fn default_trusted_key_ring() -> TrustedKeyRing {
    let mut ring = TrustedKeyRing::default();
    if let Some(raw) = COMPILE_TIME_PUBKEYS_JSON
        && let Ok(parsed) = serde_json::from_str::<BTreeMap<String, String>>(raw)
    {
        for (k, v) in parsed {
            if !k.trim().is_empty() && !v.trim().is_empty() {
                ring.ed25519_keys
                    .insert(k.trim().to_owned(), v.trim().to_owned());
            }
        }
    }
    if let Some(raw) = COMPILE_TIME_PGP_KEYS_JSON
        && let Ok(parsed) = serde_json::from_str::<BTreeMap<String, String>>(raw)
    {
        for (k, v) in parsed {
            let fpr = k.trim().replace(' ', "").to_ascii_uppercase();
            if fpr.len() == 40 && !v.trim().is_empty() {
                ring.pgp_keys.insert(fpr, v.trim().to_owned());
            }
        }
    }
    ring
}

pub fn is_allowed_url(url: &str, allow_loopback_http: bool) -> bool {
    if url.is_empty() || url.len() > 1024 || url.chars().any(char::is_control) {
        return false;
    }
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    if host.is_empty() {
        return false;
    }
    if parsed.scheme() == "https" {
        return true;
    }
    if allow_loopback_http
        && parsed.scheme() == "http"
        && matches!(host, "127.0.0.1" | "localhost")
    {
        return true;
    }
    false
}

fn is_safe_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 160
        && !name.contains("..")
        && !name.contains('/')
        && !name.contains('\\')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn is_valid_sha256_hex(hex: &str) -> bool {
    hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn verify_ed25519_envelope(
    envelope: &SignedCatalogEnvelope,
    trusted_keys: &BTreeMap<String, String>,
) -> Result<()> {
    let pub_b64 = trusted_keys.get(&envelope.key_id).ok_or_else(|| {
        anyhow::Error::new(CtlError::signature_invalid(format!(
            "未信任的 Ed25519 公钥标识：{}",
            envelope.key_id
        )))
    })?;

    let pub_bytes = BASE64
        .decode(pub_b64.trim())
        .context("内置 Ed25519 公钥 Base64 解码失败")?;
    let pub_arr: [u8; 32] = pub_bytes
        .try_into()
        .map_err(|_| anyhow!("内置 Ed25519 公钥长度必须为 32 字节"))?;
    let verifying_key =
        VerifyingKey::from_bytes(&pub_arr).context("内置 Ed25519 公钥格式无效")?;

    let sig_bytes = BASE64
        .decode(envelope.signature.trim())
        .context("目录签名 Base64 解码失败")?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| anyhow!("目录 Ed25519 签名长度必须为 64 字节"))?;
    let signature = Signature::from_bytes(&sig_arr);

    verifying_key.verify(envelope.payload.as_bytes(), &signature).map_err(|_| {
        anyhow::Error::new(CtlError::signature_invalid(
            "目录 Ed25519 签名校验失败，载荷可能被篡改",
        ))
    })
}

fn is_key_expired(created_secs: u32, key_exp: Option<pgp::types::Duration>, now_secs: u64) -> bool {
    match key_exp {
        Some(dur) if dur.as_secs() > 0 => {
            u64::from(created_secs).saturating_add(u64::from(dur.as_secs())) < now_secs
        }
        _ => false,
    }
}

fn verify_openpgp_envelope(
    envelope: &SignedCatalogEnvelope,
    trusted_pgp_keys: &BTreeMap<String, String>,
) -> Result<()> {
    let expected_fpr = envelope.key_id.trim().to_ascii_uppercase();
    let armored_pub = trusted_pgp_keys.get(&expected_fpr).ok_or_else(|| {
        anyhow::Error::new(CtlError::signature_invalid(format!(
            "未信任的 OpenPGP 主密钥指纹：{expected_fpr}"
        )))
    })?;

    let (pubkey, _) = SignedPublicKey::from_string(armored_pub)
        .map_err(|e| anyhow!("解析内置 OpenPGP 公钥失败：{e}"))?;

    let actual_fpr: String = pubkey
        .primary_key
        .fingerprint()
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    if actual_fpr != expected_fpr {
        return Err(anyhow::Error::new(CtlError::signature_invalid(format!(
            "内置 OpenPGP 公钥指纹不匹配（预期 {expected_fpr}，实际 {actual_fpr}）"
        ))));
    }
    if !pubkey.details.revocation_signatures.is_empty() {
        return Err(anyhow::Error::new(CtlError::signature_invalid(
            "内置 OpenPGP 主密钥已包含吊销记录，拒绝验签",
        )));
    }

    // 验证主密钥与所有子密钥的密码学绑定签名（包含签名子密钥的反向绑定）
    pubkey
        .verify_bindings()
        .map_err(|e| anyhow!("OpenPGP 公钥绑定关系校验失败：{e}"))?;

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

    // 仅从主密钥自身签发的自签名中检索过期时间与能力标志（过滤外部第三方背书签名，防止绕过过期或污染能力位）
    let latest_direct_self_sig = pubkey
        .details
        .direct_signatures
        .iter()
        .filter(|s| is_primary_self_sig(s))
        .max_by_key(|s| s.created().map_or(0, |t| t.as_secs()));
    let latest_uid_self_sig = pubkey
        .details
        .users
        .iter()
        .flat_map(|u| u.signatures.iter())
        .filter(|s| is_primary_self_sig(s))
        .max_by_key(|s| s.created().map_or(0, |t| t.as_secs()));
    let latest_primary_self_sig = latest_direct_self_sig.or(latest_uid_self_sig);
    if let Some(psig) = latest_primary_self_sig
        && is_key_expired(primary_created, psig.key_expiration_time(), now_secs)
    {
        return Err(anyhow::Error::new(CtlError::signature_invalid(
            "内置 OpenPGP 主密钥已过期，拒绝验签",
        )));
    }

    let (detached, _) = DetachedSignature::from_string(envelope.signature.trim())
        .map_err(|e| anyhow!("解析 OpenPGP 分离签名块失败：{e}"))?;

    // 仅接受 Binary / Text 数据分离签名，防范密钥绑定签名等非数据签名类型混淆
    ensure!(
        matches!(
            detached.signature.typ(),
            Some(SignatureType::Binary | SignatureType::Text)
        ),
        "OpenPGP 签名类型必须为数据分离签名（Binary/Text）"
    );
    if let Some(sig_created) = detached.signature.created() {
        ensure!(
            !is_key_expired(
                sig_created.as_secs(),
                detached.signature.signature_expiration_time(),
                now_secs
            ),
            "OpenPGP 分离签名已过期，拒绝验签"
        );
    }

    // 1. 优先尝试已绑定、未吊销、未过期且具备签名能力的子密钥
    for subkey in &pubkey.public_subkeys {
        let revoked = subkey
            .signatures
            .iter()
            .any(|s| s.typ() == Some(SignatureType::SubkeyRevocation));
        if revoked {
            continue;
        }
        let latest_binding = subkey
            .signatures
            .iter()
            .filter(|s| s.typ() == Some(SignatureType::SubkeyBinding))
            .max_by_key(|s| s.created().map_or(0, |t| t.as_secs()));
        let Some(binding) = latest_binding else {
            continue;
        };
        if !binding.key_flags().sign() {
            continue;
        }
        if is_key_expired(
            subkey.key.created_at().as_secs(),
            binding.key_expiration_time(),
            now_secs,
        ) {
            continue;
        }
        if detached
            .verify(&subkey.key, envelope.payload.as_bytes())
            .is_ok()
        {
            return Ok(());
        }
    }

    // 2. 仅当主密钥自身允许签名（最新自签名含 sign 标志）时，允许由主密钥直接签发
    let primary_can_sign = latest_primary_self_sig.is_none_or(|s| s.key_flags().sign());
    if primary_can_sign
        && detached
            .verify(&pubkey.primary_key, envelope.payload.as_bytes())
            .is_ok()
    {
        return Ok(());
    }

    bail!("目录 OpenPGP 签名校验失败：签名不匹配有效且未过期的受信任主密钥或签名子密钥")
}

/// 验证目录签名信封（自动兼容 Ed25519 与 OpenPGP / GPG）、解析载荷并强制校检防回放序号与唯一首选不变式。
pub fn verify_catalog_envelope_with_keys(
    envelope: &SignedCatalogEnvelope,
    trusted_keys: &TrustedKeyRing,
    min_seq: u64,
    allow_loopback_http: bool,
) -> Result<CatalogPayload> {
    match envelope.sig_format.as_str() {
        "" | "ed25519" => verify_ed25519_envelope(envelope, &trusted_keys.ed25519_keys)?,
        "openpgp" => verify_openpgp_envelope(envelope, &trusted_keys.pgp_keys)?,
        other => bail!("不支持的目录签名格式：{other}"),
    }

    let catalog: CatalogPayload =
        serde_json::from_str(&envelope.payload).context("解析目录 JSON 载荷失败")?;

    ensure!(
        catalog.schema_version == 1,
        "不支持的更新目录协议版本：{}",
        catalog.schema_version
    );
    ensure!(catalog.catalog_seq >= 1, "catalog_seq 必须为正整数");
    if catalog.catalog_seq < min_seq {
        return Err(anyhow::Error::new(CtlError::signature_invalid(format!(
            "检测到旧序号目录回放（本地已验证 seq={min_seq}，收到 seq={}）",
            catalog.catalog_seq
        ))));
    }
    DateTime::parse_from_rfc3339(&catalog.published_at)
        .context("catalog.published_at 时间格式非法")?;

    // 校验程序多版本目录与唯一首选版本
    ensure!(
        Version::parse(&catalog.apps.preferred_version).is_ok(),
        "apps.preferred_version 不是合法 SemVer"
    );
    ensure!(
        !catalog.apps.releases.is_empty(),
        "apps.releases 不能为空"
    );
    let mut seen_apps = HashSet::new();
    let mut pref_app_cnt = 0usize;
    let mut pref_app_matched = false;
    for r in &catalog.apps.releases {
        ensure!(
            Version::parse(&r.version).is_ok(),
            "存在非法程序版本号：{}",
            r.version
        );
        ensure!(
            seen_apps.insert(r.version.clone()),
            "存在重复程序版本号：{}",
            r.version
        );
        if let Some(url) = &r.release_page_url {
            ensure!(
                is_allowed_url(url, allow_loopback_http),
                "程序发布页链接仅允许 https://：{url}"
            );
        }
        for asset in r.assets.values() {
            ensure!(
                is_safe_filename(&asset.filename),
                "资产文件名非法：{}",
                asset.filename
            );
            ensure!(asset.size_bytes > 0, "资产体积必须大于 0");
            ensure!(
                is_valid_sha256_hex(&asset.sha256),
                "资产 SHA-256 格式非法：{}",
                asset.filename
            );
            ensure!(!asset.mirrors.is_empty(), "资产至少需配置一个镜像源");
            for m in &asset.mirrors {
                ensure!(
                    is_allowed_url(&m.url, allow_loopback_http),
                    "资产镜像链接仅允许 https://：{}",
                    m.url
                );
            }
        }
        if r.preferred {
            pref_app_cnt += 1;
            ensure!(!r.yanked, "首选程序版本不能为撤回态");
            if r.version == catalog.apps.preferred_version {
                pref_app_matched = true;
            }
        }
    }
    ensure!(
        pref_app_cnt == 1 && pref_app_matched,
        "apps.releases 必须且仅有一条首选记录并匹配 apps.preferred_version"
    );
    for (ch, ver) in &catalog.apps.preferred_by_channel {
        ensure!(
            matches!(ch.as_str(), "stable" | "beta"),
            "apps.preferred_by_channel 包含未知通道：{ch}"
        );
        let target = catalog
            .apps
            .releases
            .iter()
            .find(|r| r.version == *ver && !r.yanked)
            .ok_or_else(|| {
                anyhow!("apps.preferred_by_channel.{ch} 引用了不存在或已撤回的版本：{ver}")
            })?;
        ensure!(
            !(ch == "stable" && target.channel != "stable"),
            "apps.preferred_by_channel.stable 不能指向非稳定通道版本：{ver}"
        );
    }

    // 校验模型多版本目录与唯一首选模型
    ensure!(
        !catalog.models.releases.is_empty(),
        "models.releases 不能为空"
    );
    let mut seen_models = HashSet::new();
    let mut pref_model_cnt = 0usize;
    let mut pref_model_matched = false;
    for m in &catalog.models.releases {
        ensure!(
            seen_models.insert(m.model_id.clone()),
            "存在重复模型标识：{}",
            m.model_id
        );
        ensure!(
            Version::parse(&m.min_runtime_version).is_ok(),
            "模型 min_runtime_version 非法：{}",
            m.min_runtime_version
        );
        if let Some(max_rt) = &m.max_runtime_version {
            ensure!(
                Version::parse(max_rt).is_ok(),
                "模型 max_runtime_version 非法：{max_rt}"
            );
        }
        ensure!(
            is_safe_filename(&m.filename) && m.filename.ends_with(".omp"),
            "模型文件名必须为安全 .omp：{}",
            m.filename
        );
        ensure!(m.size_bytes > 0, "模型体积必须大于 0");
        ensure!(
            is_valid_sha256_hex(&m.sha256),
            "模型 SHA-256 格式非法：{}",
            m.model_id
        );
        ensure!(!m.mirrors.is_empty(), "模型至少需配置一个镜像源");
        for mirror in &m.mirrors {
            ensure!(
                is_allowed_url(&mirror.url, allow_loopback_http),
                "模型镜像链接仅允许 https://：{}",
                mirror.url
            );
        }
        if m.preferred {
            pref_model_cnt += 1;
            ensure!(!m.deprecated, "首选模型不能为弃用态");
            if m.model_id == catalog.models.preferred_model_id {
                pref_model_matched = true;
            }
        }
    }
    ensure!(
        pref_model_cnt == 1 && pref_model_matched,
        "models.releases 必须且仅有一条首选记录并匹配 models.preferred_model_id"
    );
    for (tr, mid) in &catalog.models.preferred_by_track {
        ensure!(
            matches!(tr.as_str(), "flagship" | "lite" | "beta"),
            "models.preferred_by_track 包含未知轨道：{tr}"
        );
        let target = catalog
            .models
            .releases
            .iter()
            .find(|m| m.model_id == *mid && !m.deprecated)
            .ok_or_else(|| {
                anyhow!("models.preferred_by_track.{tr} 引用了不存在或已弃用的模型：{mid}")
            })?;
        ensure!(
            target.track == *tr,
            "models.preferred_by_track.{tr} 所指模型 {mid} 属于轨道 {}",
            target.track
        );
    }

    // 校验公告外链安全
    for a in &catalog.announcements {
        if let Some(url) = &a.action_url {
            ensure!(
                is_allowed_url(url, allow_loopback_http),
                "公告外链仅允许 https://：{url}"
            );
        }
    }

    // 校验可选远程特性开关参数范围
    if let Some(flag) = &catalog.feature_flags.short_lexicon_only {
        ensure!(
            (1..=4).contains(&flag.max_chars),
            "feature_flags.short_lexicon_only.max_chars 必须在 1..=4 范围内（收到 {}）",
            flag.max_chars
        );
    }

    Ok(catalog)
}

/// 比较两个 SemVer 字符串，`candidate > current` 返回 `true`。
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (Version::parse(current), Version::parse(candidate)) {
        (Ok(cur), Ok(cand)) => cand > cur,
        _ => false,
    }
}

/// 检查在线模型包是否兼容当前 `otoha-runtime` 版本。
pub fn check_model_runtime_compat(
    model: &ModelReleaseEntry,
    runtime_version: &str,
) -> std::result::Result<(), String> {
    let Ok(rt) = Version::parse(runtime_version) else {
        return Err(format!("无法解析当前运行时版本：{runtime_version}"));
    };
    let Ok(min_v) = Version::parse(&model.min_runtime_version) else {
        return Err(format!(
            "模型 min_runtime_version 非法：{}",
            model.min_runtime_version
        ));
    };
    if rt < min_v {
        return Err(format!(
            "需要 otoha-runtime >= {}（当前 {}）",
            model.min_runtime_version, runtime_version
        ));
    }
    if let Some(max_raw) = &model.max_runtime_version
        && let Ok(max_v) = Version::parse(max_raw)
        && rt > max_v
    {
        return Err(format!(
            "仅支持 otoha-runtime <= {}（当前 {}）",
            max_raw, runtime_version
        ));
    }
    Ok(())
}

/// 判断公告在当前时间、平台与程序版本下是否应生效。
pub fn announcement_matches(
    ann: &AnnouncementEntry,
    os: &str,
    app_version: &str,
    now: DateTime<Utc>,
) -> bool {
    if let Ok(starts) = DateTime::parse_from_rfc3339(&ann.starts_at)
        && now < starts.with_timezone(&Utc)
    {
        return false;
    }
    if let Some(exp) = &ann.expires_at
        && let Ok(expires) = DateTime::parse_from_rfc3339(exp)
        && now > expires.with_timezone(&Utc)
    {
        return false;
    }
    if let Some(targets) = &ann.target_os
        && !targets.is_empty()
        && !targets.iter().any(|t| t == os)
    {
        return false;
    }
    if let Ok(cur) = Version::parse(app_version) {
        if let Some(min_v) = &ann.min_app_version
            && let Ok(parsed) = Version::parse(min_v)
            && cur < parsed
        {
            return false;
        }
        if let Some(max_v) = &ann.max_app_version
            && let Ok(parsed) = Version::parse(max_v)
            && cur > parsed
        {
            return false;
        }
    }
    true
}

/// 流式校验本地文件的精确字节数与小写 SHA-256。
pub fn verify_file_sha256_and_size(
    path: &Path,
    expected_sha256: &str,
    expected_size: u64,
) -> Result<()> {
    let meta = std::fs::metadata(path)
        .with_context(|| format!("读取待校验文件元数据失败：{}", path.display()))?;
    if meta.len() != expected_size {
        return Err(anyhow::Error::new(CtlError::signature_invalid(format!(
            "文件体积不匹配：预期 {} 字节，实际 {} 字节",
            expected_size,
            meta.len()
        ))));
    }
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let actual_hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    if actual_hex != expected_sha256 {
        return Err(anyhow::Error::new(CtlError::signature_invalid(format!(
            "SHA-256 校验不匹配：预期 {expected_sha256}，实际 {actual_hex}"
        ))));
    }
    Ok(())
}

/// 计算任意 `Read` 流的小写十六进制 SHA-256（用于流式下载与单测）。
pub fn hex_sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
