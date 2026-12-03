//! Otoha Studio 更新服务集成与安全回归测试。
//!
//! 许可证：GPL-3.0-or-later

use super::*;
use crate::updater::{types::SignedCatalogEnvelope, verify::hex_sha256_bytes};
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
        tmp.join("offline.sock").to_string_lossy().into_owned(),
        tmp.join("config.json"),
        tmp.join("updater_state.json"),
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

    // 3. Linux 下硬禁止程序本体自动更新下载
    #[cfg(not(windows))]
    {
        assert!(!snap.can_auto_update_app);
        assert!(svc.download_app_installer("0.4.1", |_| {}).await.is_err());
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
                    .args([
                        "--batch",
                        "--passphrase",
                        "",
                        "--quick-add-key",
                        gpg_fpr,
                        "ed25519",
                        "sign",
                        "1y",
                    ])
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
    let (base_url, _, _) = spawn_mock_server(placeholder_env.clone(), omp_bytes.clone()).await;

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
        tmp.join("offline.sock").to_string_lossy().into_owned(),
        tmp.join("config.json"),
        tmp.join("updater_state.json"),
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

    // 3. 稳态 6 小时周期轮询不应重复下发补丁，从而保护用户本地调成的 1..=4 字阈值
    assert!(svc.compute_runtime_feature_flag_patch(true).is_none());

    // 3b. 用户在设置中手动关闭开关后，稳态 6 小时周期轮询必须尊重本地关闭，不得强制重新开启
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

#[test]
fn legacy_studio_updater_splits_into_config_and_state() {
    let tmp = std::env::temp_dir().join(format!("otoha-mig-test-{}", uuid::Uuid::new_v4()));
    let cfg_dir = tmp.join("config");
    let state_dir = tmp.join("state");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    let legacy_path = cfg_dir.join("studio_updater.json");
    let config_path = cfg_dir.join("config.json");
    let state_path = state_dir.join("updater_state.json");

    std::fs::write(
        &legacy_path,
        serde_json::to_vec_pretty(&json!({
            "consent_decided": true,
            "update_check_enabled": true,
            "telemetry_enabled": true,
            "client_id": "11111111-2222-4333-8444-555555555555",
            "auto_update_model": false,
            "model_update_scope": "current_track",
            "channel": "beta",
            "pinned_model_id": "otoha-20261129a-pro",
            "previous_model_id": "otoha-20261110",
            "last_verified_seq": 7,
            "dismissed_announcement_ids": ["ann-1"]
        }))
        .unwrap(),
    )
    .unwrap();

    let svc = UpdaterService::new_custom(
        tmp.join("offline.sock").to_string_lossy().into_owned(),
        config_path.clone(),
        state_path.clone(),
        tmp.join("cache"),
        "0.4.1".to_owned(),
        String::new(),
        TrustedKeyRing::default(),
        true,
    )
    .unwrap();

    let snap = svc.snapshot();
    assert!(snap.settings.consent_decided);
    assert!(snap.settings.update_check_enabled);
    assert!(snap.settings.telemetry_enabled);
    assert!(!snap.settings.auto_update_model);
    assert_eq!(snap.settings.model_update_scope, "current_track");
    assert_eq!(snap.settings.channel, "beta");
    assert_eq!(
        snap.settings.pinned_model_id.as_deref(),
        Some("otoha-20261129a-pro")
    );
    assert_eq!(
        snap.settings.client_id.as_deref(),
        Some("11111111-2222-4333-8444-555555555555")
    );
    assert_eq!(
        snap.settings.previous_model_id.as_deref(),
        Some("otoha-20261110")
    );
    assert_eq!(snap.verified_catalog_seq, 7);

    // 验证主配置 config.json 与运行态 updater_state.json 已分离落盘，且旧文件保留未删
    assert!(legacy_path.is_file());
    assert!(config_path.is_file());
    assert!(state_path.is_file());
    let main_cfg_raw = std::fs::read_to_string(&config_path).unwrap();
    assert!(main_cfg_raw.contains("otoha-20261129a-pro"));
    assert!(!main_cfg_raw.contains("11111111-2222-4333-8444-555555555555"));
    let state_raw = std::fs::read_to_string(&state_path).unwrap();
    assert!(state_raw.contains("11111111-2222-4333-8444-555555555555"));
    assert!(state_raw.contains("\"last_verified_seq\": 7"));

    // 回归验证：更新通道与遥测开关时，不得误清空已有的 pinned_model_id 与 custom_endpoint
    svc.update_settings(UpdaterSettingsPatch {
        custom_endpoint: Some("https://mirror.example.com".to_owned()),
        ..Default::default()
    })
    .unwrap();
    let after_channel = svc
        .update_settings(UpdaterSettingsPatch {
            channel: Some("stable".to_owned()),
            telemetry_enabled: Some(false),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        after_channel.settings.pinned_model_id.as_deref(),
        Some("otoha-20261129a-pro")
    );
    assert_eq!(
        after_channel.settings.custom_endpoint.as_deref(),
        Some("https://mirror.example.com")
    );
    assert_eq!(after_channel.settings.channel, "stable");

    // 回归验证：跨进程持 update-task.lock 时，snapshot() 应反映忙碌状态
    let _busy = crate::lock::try_lock_update_task(&state_path)
        .unwrap()
        .expect("测试应抢占任务锁");
    let busy_snap = svc.snapshot();
    assert!(busy_snap.checking);
    assert!(busy_snap.busy_task.is_some());
    drop(_busy);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn workflow_cycle_releases_task_lock_before_snapshot_and_clears_error() {
    use crate::error::{CtlError, ErrorCode};
    use crate::workflow;

    let signing_key = SigningKey::from_bytes(&[19u8; 32]);
    let pub_b64 = BASE64.encode(signing_key.verifying_key().to_bytes());
    let mut keys = TrustedKeyRing::default();
    keys.ed25519_keys.insert("k1".to_owned(), pub_b64);

    let omp_bytes = b"workflow-lock-test-omp".to_vec();
    let env_slot = Arc::new(Mutex::new(SignedCatalogEnvelope {
        key_id: "k1".to_owned(),
        sig_format: "ed25519".to_owned(),
        signature: String::new(),
        payload: String::new(),
    }));
    let (base_url, _cat_hits, _hb) = spawn_mock_server(env_slot.clone(), omp_bytes.clone()).await;
    let cat = make_sample_catalog(2, &base_url, &omp_bytes, "0.4.0");
    *env_slot.lock().unwrap() = make_signed_envelope(&signing_key, "k1", cat);

    let tmp = std::env::temp_dir().join(format!("otoha-wf-lock-{}", uuid::Uuid::new_v4()));
    let ep = tmp.join("offline.sock").to_string_lossy().into_owned();
    let svc = UpdaterService::new_custom(
        ep.clone(),
        tmp.join("config.json"),
        tmp.join("updater_state.json"),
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

    // 1. run_update_cycle 返回的最终快照必须已释放任务锁，不能处于虚假忙碌态
    let report = workflow::run_update_cycle(&ep, &svc, true, false, false, |_| {})
        .await
        .expect("更新检查应成功");
    assert!(!report.snapshot.checking, "最终快照不应误报 checking=true");
    assert!(
        report.snapshot.busy_task.is_none(),
        "最终快照不应误报 busy_task"
    );

    // 2. 写入模拟错误后，切回离线模式应清理陈旧 last_error
    svc.record_auto_model_failure("m1", "模拟网络错误");
    assert!(svc.snapshot().last_error.is_some());
    let after_deny = svc
        .submit_consent(ConsentSubmission {
            update_check_enabled: false,
            telemetry_enabled: false,
            auto_update_model: None,
        })
        .unwrap();
    assert!(
        after_deny.last_error.is_none(),
        "切回离线模式后应清除陈旧错误横幅"
    );

    // 3. 校验错误码精准分类（非 HTTPS 地址与缺少目录为 INVALID_ARGUMENT，回放为 SIGNATURE_INVALID）
    let bad_url_err = svc
        .update_settings(UpdaterSettingsPatch {
            custom_endpoint: Some("http://example.com".to_owned()),
            ..Default::default()
        })
        .unwrap_err();
    assert_eq!(
        CtlError::from_anyhow(bad_url_err).code,
        ErrorCode::InvalidArgument
    );
    let replay_err = verify_catalog_envelope_with_keys(
        &env_slot.lock().unwrap(),
        &svc.trusted_keys,
        10,
        true,
    )
    .unwrap_err();
    assert_eq!(
        CtlError::from_anyhow(replay_err).code,
        ErrorCode::SignatureInvalid
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
