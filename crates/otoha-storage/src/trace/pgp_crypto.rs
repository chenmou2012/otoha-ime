//! 纯 Rust OpenPGP 公钥校验与本地加密模块（零网络依赖、全栈零私钥接触）。
//!
//! 许可证：GPL-3.0-or-later
//! 仅接收用户提供的 OpenPGP 公钥，拒绝私钥误粘贴；落盘密文采用标准 RFC 4880
//! ZLIB + SEIPD v1 (AES-256 + MDC) 格式，可直接由标准 `gpg --decrypt` / `sq decrypt` 解密。

use anyhow::{Context, Result, anyhow, bail, ensure};
use chrono::{DateTime, Utc};
use otoha_protocol::types::TraceKeyInfo;
use pgp::{
    composed::{ArmorOptions, Deserializable, MessageBuilder, SignedPublicKey},
    crypto::sym::SymmetricKeyAlgorithm,
    packet::SignatureType,
    types::{CompressionAlgorithm, KeyDetails},
};
use rand_core::OsRng;
use zeroize::Zeroize;

/// 允许导入的单个 OpenPGP 公钥文件上限（256 KiB，防止恶意超大输入）。
const MAX_PUBLIC_KEY_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy)]
enum EncryptionTarget {
    Subkey(usize),
    Primary,
}

/// 经完整绑定签名、过期与吊销校验后的加密接收方公钥。
#[derive(Clone)]
pub struct ValidatedRecipientKey {
    pub info: TraceKeyInfo,
    pubkey: SignedPublicKey,
    target: EncryptionTarget,
}

fn format_fingerprint_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

fn format_utc_secs(secs: u64) -> Option<String> {
    DateTime::<Utc>::from_timestamp(secs as i64, 0).map(|dt| dt.to_rfc3339())
}

fn key_expiration_ts(created_secs: u32, key_exp: Option<pgp::types::Duration>) -> Option<u64> {
    let dur = key_exp?;
    if dur.as_secs() == 0 {
        return None;
    }
    let exp_ts = u64::from(created_secs).saturating_add(u64::from(dur.as_secs()));
    Some(exp_ts)
}

/// 校验用户提供的 OpenPGP 公钥（兼容 ASCII Armored `.asc` 与二进制 `.gpg` / `.pub`），
/// 严格拒绝私钥块，并选出可用的加密子钥（或具备加密能力的主密钥）。
pub fn validate_recipient_public_key(raw: &[u8]) -> Result<ValidatedRecipientKey> {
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
            .map_err(|e| anyhow!("解析 OpenPGP 公钥失败（请确认导入的是有效的公钥文件而非私钥或损坏数据）：{e}"))?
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

    let latest_primary_sig = pubkey
        .details
        .direct_signatures
        .iter()
        .chain(
            pubkey
                .details
                .users
                .iter()
                .flat_map(|u| u.signatures.iter()),
        )
        .filter(|s| is_primary_self_sig(s))
        .max_by_key(|s| s.created().map_or(0, |t| t.as_secs()));

    let mut primary_expires_ts: Option<u64> = None;
    if let Some(sig) = latest_primary_sig
        && let Some(exp_ts) = key_expiration_ts(primary_created, sig.key_expiration_time())
    {
        if exp_ts < now_secs {
            bail!("该 OpenPGP 主密钥已过期，请续期或更换有效公钥");
        }
        primary_expires_ts = Some(exp_ts);
    }

    // 优先从全部有效子密钥中选择最新的加密子密钥（跳过已吊销、已过期或不支持加密的子密钥）
    let mut best_subkey: Option<(usize, u32, Option<u64>, String)> = None;
    for (idx, sub) in pubkey.public_subkeys.iter().enumerate() {
        if !sub.key.algorithm().can_encrypt() {
            continue;
        }
        let revoked = sub
            .signatures
            .iter()
            .any(|s| s.typ() == Some(SignatureType::SubkeyRevocation));
        if revoked {
            continue;
        }
        let latest_bind = sub
            .signatures
            .iter()
            .filter(|s| s.typ() == Some(SignatureType::SubkeyBinding))
            .max_by_key(|s| s.created().map_or(0, |t| t.as_secs()));
        let Some(bind_sig) = latest_bind else {
            continue;
        };
        let flags = bind_sig.key_flags();
        if !flags.encrypt_comms() && !flags.encrypt_storage() {
            continue;
        }
        let sub_created = sub.key.created_at().as_secs();
        let sub_exp = key_expiration_ts(sub_created, bind_sig.key_expiration_time());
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
            .is_none_or(|(_, prev_created, _, _)| sub_created >= *prev_created)
        {
            best_subkey = Some((idx, sub_created, effective_exp, format!("{:?}", sub.key.algorithm())));
        }
    }

    let (target, enc_alg, expires_ts) = if let Some((idx, _, exp, alg)) = best_subkey {
        (EncryptionTarget::Subkey(idx), alg, exp)
    } else {
        // 无加密子密钥时，仅当主密钥自身存在自签名且具备加密算法与加密用途标志时才允许使用主密钥加密
        let primary_can_enc = pubkey.primary_key.algorithm().can_encrypt()
            && latest_primary_sig.is_some_and(|sig| {
                let f = sig.key_flags();
                f.encrypt_comms() || f.encrypt_storage()
            });
        ensure!(
            primary_can_enc,
            "该 OpenPGP 公钥不包含可用的未过期加密子密钥（或具备加密能力的主密钥），无法用于加密"
        );
        (
            EncryptionTarget::Primary,
            format!("{:?}", pubkey.primary_key.algorithm()),
            primary_expires_ts,
        )
    };

    let primary_uid = pubkey
        .details
        .users
        .first()
        .map(|u| String::from_utf8_lossy(u.id.id()).trim().to_owned())
        .unwrap_or_default();
    let armored_public_key = pubkey
        .to_armored_string(ArmorOptions::default())
        .context("规范化编码 OpenPGP 公钥失败")?;
    let info = TraceKeyInfo {
        fingerprint: format_fingerprint_hex(primary_fp.as_bytes()),
        primary_uid,
        encryption_subkey_alg: enc_alg,
        expires_at: expires_ts.and_then(format_utc_secs),
        armored_public_key,
    };

    Ok(ValidatedRecipientKey {
        info,
        pubkey,
        target,
    })
}

/// 使用已校验的接收方 OpenPGP 公钥将明文字节压缩并加密为标准 RFC 4880 二进制 OpenPGP 密文（SEIPD v1 AES-256）。
pub fn encrypt_jsonl_for_recipient(
    recipient: &ValidatedRecipientKey,
    filename: &str,
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    let mut owned_plain = plaintext.to_vec();
    let res = (|| -> Result<Vec<u8>> {
        let mut builder =
            MessageBuilder::from_reader(filename.to_owned(), std::io::Cursor::new(owned_plain.as_slice()));
        builder.compression(CompressionAlgorithm::ZLIB);
        let mut enc_builder = builder.seipd_v1(OsRng, SymmetricKeyAlgorithm::AES256);
        match recipient.target {
            EncryptionTarget::Subkey(idx) => {
                let sub = recipient
                    .pubkey
                    .public_subkeys
                    .get(idx)
                    .ok_or_else(|| anyhow!("加密子密钥下标越界"))?;
                enc_builder
                    .encrypt_to_key(OsRng, sub)
                    .map_err(|e| anyhow!("使用 OpenPGP 子密钥加密失败：{e}"))?;
            }
            EncryptionTarget::Primary => {
                enc_builder
                    .encrypt_to_key(OsRng, &recipient.pubkey.primary_key)
                    .map_err(|e| anyhow!("使用 OpenPGP 主密钥加密失败：{e}"))?;
            }
        }
        enc_builder
            .to_vec(OsRng)
            .map_err(|e| anyhow!("封包 OpenPGP 密文失败：{e}"))
    })();
    owned_plain.zeroize();
    res
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use pgp::{
        composed::{
            EncryptionCaps, KeyType, Message, SecretKeyParamsBuilder, SignedSecretKey,
            SubkeyParamsBuilder,
        },
        types::Password,
    };

    pub(crate) fn generate_test_keypair() -> (SignedSecretKey, String) {
        let params = SecretKeyParamsBuilder::default()
            .key_type(KeyType::Ed25519Legacy)
            .can_certify(true)
            .can_sign(true)
            .primary_user_id("Otoha Trace Test <trace-test@example.invalid>".into())
            .subkey(
                SubkeyParamsBuilder::default()
                    .key_type(KeyType::ECDH(
                        pgp::crypto::ecc_curve::ECCCurve::Curve25519Legacy,
                    ))
                    .can_encrypt(EncryptionCaps::All)
                    .build()
                    .unwrap(),
            )
            .build()
            .unwrap();
        let secret = params.generate(OsRng).unwrap();
        let pub_armored = SignedPublicKey::from(secret.clone())
            .to_armored_string(ArmorOptions::default())
            .unwrap();
        (secret, pub_armored)
    }

    pub(crate) fn decrypt_with_test_secret(secret: &SignedSecretKey, ciphertext: &[u8]) -> Vec<u8> {
        let mut msg = Message::from_bytes(ciphertext).unwrap();
        msg = msg.decrypt(&Password::empty(), secret).unwrap();
        if msg.is_compressed() {
            msg = msg.decompress().unwrap();
        }
        msg.as_data_vec().unwrap()
    }

    #[test]
    fn validates_public_key_rejects_private_key_and_roundtrips_ciphertext() {
        let (secret, pub_armored) = generate_test_keypair();
        let sec_armored = secret.to_armored_string(ArmorOptions::default()).unwrap();

        // 严禁接受私钥块
        let sec_err = validate_recipient_public_key(sec_armored.as_bytes())
            .err()
            .expect("私钥块必须被拒绝");
        assert!(sec_err.to_string().contains("私钥"));

        // 合法公钥应解析出 40 位指纹、UID 与加密子密钥
        let validated = validate_recipient_public_key(pub_armored.as_bytes()).unwrap();
        assert_eq!(validated.info.fingerprint.len(), 40);
        assert!(validated.info.primary_uid.contains("Otoha Trace Test"));

        let sample = "{\"text\":\"明天上午十点开会\",\"app\":\"wechat\"}\n";
        let ciphertext =
            encrypt_jsonl_for_recipient(&validated, "trace-test.jsonl", sample.as_bytes()).unwrap();
        // 密文中绝不得出现原始中文或字段明文
        assert!(
            !ciphertext
                .windows("明天上午十点开会".len())
                .any(|w| w == "明天上午十点开会".as_bytes())
        );
        assert!(
            !ciphertext
                .windows(b"wechat".len())
                .any(|w| w == b"wechat")
        );

        let decrypted = decrypt_with_test_secret(&secret, &ciphertext);
        assert_eq!(String::from_utf8(decrypted).unwrap(), sample);
    }

    #[test]
    fn real_gnupg_cli_can_decrypt_runtime_ciphertext_when_gpg_available() {
        use std::process::Command;
        if Command::new("gpg").arg("--version").output().is_err() {
            return;
        }
        // macOS 默认 TMPDIR（/var/folders/...）较长，叠加 gpg-agent 套接字名会超出 Unix 104 字节路径上限，
        // Unix 测试优先使用 /tmp 下的短目录名。
        let base_tmp = if cfg!(unix) {
            std::path::PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        let tmp = base_tmp.join(format!(
            "ogpg-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_subsec_nanos()
        ));
        let gnupg_home = tmp.join("g");
        std::fs::create_dir_all(&gnupg_home).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&gnupg_home, std::fs::Permissions::from_mode(0o700));
        }

        let batch_path = tmp.join("gen.batch");
        std::fs::write(
            &batch_path,
            "Key-Type: eddsa\nKey-Curve: ed25519\nKey-Usage: cert,sign\n\
             Subkey-Type: ecdh\nSubkey-Curve: cv25519\nSubkey-Usage: encrypt\n\
             Name-Real: Otoha Interop Test\nName-Email: interop@example.invalid\n\
             Expire-Date: 0\n%no-protection\n%commit\n",
        )
        .unwrap();

        let gen_out = Command::new("gpg")
            .env("GNUPGHOME", &gnupg_home)
            .args(["--batch", "--quiet", "--gen-key"])
            .arg(&batch_path)
            .output()
            .unwrap();
        assert!(
            gen_out.status.success(),
            "gpg --gen-key 失败: {}",
            String::from_utf8_lossy(&gen_out.stderr)
        );

        let exported = Command::new("gpg")
            .env("GNUPGHOME", &gnupg_home)
            .args(["--batch", "--armor", "--export", "interop@example.invalid"])
            .output()
            .unwrap();
        assert!(exported.status.success());

        let validated = validate_recipient_public_key(&exported.stdout)
            .expect("GnuPG 导出的 Ed25519/Cv25519 公钥必须通过校验");
        assert_eq!(validated.info.fingerprint.len(), 40);

        let sample = "{\"schema_version\":1,\"committed_text\":\"测试真实GnuPG互通解密\"}\n";
        let ciphertext =
            encrypt_jsonl_for_recipient(&validated, "otoha-trace-interop.jsonl", sample.as_bytes())
                .unwrap();
        let ct_path = tmp.join("sample.jsonl.pgp");
        std::fs::write(&ct_path, &ciphertext).unwrap();

        let dec = Command::new("gpg")
            .env("GNUPGHOME", &gnupg_home)
            .args(["--batch", "--yes", "--quiet", "--decrypt"])
            .arg(&ct_path)
            .output()
            .unwrap();
        assert!(
            dec.status.success(),
            "gpg --decrypt 失败: {}",
            String::from_utf8_lossy(&dec.stderr)
        );
        assert_eq!(String::from_utf8(dec.stdout).unwrap(), sample);

        let _ = Command::new("gpgconf")
            .env("GNUPGHOME", &gnupg_home)
            .args(["--kill", "gpg-agent"])
            .output();
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
