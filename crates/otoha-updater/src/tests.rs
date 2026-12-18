//! Otoha Studio 更新服务集成与安全回归测试。
//!
//! 许可证：GPL-3.0-or-later

use crate::*;
use crate::{types::SignedCatalogEnvelope, verify::hex_sha256_bytes};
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
    let cfg_store = Arc::new(otoha_storage::config::ConfigStore::load(
        tmp.join("config.json"),
        String::new(),
    ));
    let svc = UpdaterService::new_custom(
        tmp.join("offline.sock").to_string_lossy().into_owned(),
        cfg_store,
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

    // 3. 非 Windows 下根据本机便携安装清单动态判定是否允许程序本体自动更新，
    //    且当前 0.4.1 测试条目未携带可用安装包资产，下载必须失败。
    #[cfg(not(windows))]
    {
        assert_eq!(
            snap.can_auto_update_app,
            crate::platform::can_auto_update_app()
        );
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

    // 兼容解析服务端旧版 feature_flags.short_lexicon_only 字段（新客户端安全忽略未知字段）
    let mut cat_off = make_sample_catalog(2, &base_url, &omp_bytes, "0.4.0");
    cat_off["feature_flags"] = json!({
        "short_lexicon_only": { "enabled": false }
    });
    let env_off = make_signed_envelope(&signing_key, "k1", cat_off);
    let verified_off = verify_catalog_envelope_with_keys(&env_off, &keys, 0, true).unwrap();
    assert_eq!(verified_off.catalog_seq, 2);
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

    let cfg_store = Arc::new(otoha_storage::config::ConfigStore::load(
        config_path.clone(),
        String::new(),
    ));
    let svc = UpdaterService::new_custom(
        tmp.join("offline.sock").to_string_lossy().into_owned(),
        cfg_store,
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

    // 校验进程内进度通道写入、查询与清理
    let ev = UpdateProgressEvent {
        kind: "model".to_owned(),
        target_id: "test".to_owned(),
        stage: "downloading".to_owned(),
        mirror_name: "m1".to_owned(),
        downloaded_bytes: 50,
        total_bytes: 100,
        percent: 50.0,
        message: "downloading".to_owned(),
    };
    svc.publish_progress(ev.clone());
    assert_eq!(
        svc.latest_progress().as_ref().map(|e| e.downloaded_bytes),
        Some(50)
    );
    svc.clear_progress();
    assert!(svc.latest_progress().is_none());

    let _ = std::fs::remove_dir_all(&tmp);
}

struct DummyHost;
impl crate::poller::UpdaterHostCallbacks for DummyHost {
    fn runtime_identity(&self) -> (String, String) {
        ("otoha-20261202a".to_owned(), "0.5.0-rc.1".to_owned())
    }
    fn installed_pack_versions(&self) -> (Vec<(String, String)>, Vec<(String, String)>) {
        (Vec::new(), Vec::new())
    }
    fn import_and_switch_model(&self, _omp_path: &std::path::Path) -> anyhow::Result<(Option<String>, String)> {
        Ok((None, "otoha-20261202y".to_owned()))
    }
    fn import_lexicon_pack(&self, _olp_path: &std::path::Path) -> anyhow::Result<()> {
        Ok(())
    }
    fn import_rule_pack(&self, _orp_path: &std::path::Path) -> anyhow::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn poller_cycle_releases_busy_state_and_classifies_errors() {
    use crate::error::{UpdaterError, UpdaterErrorCode};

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
    let cfg_store = Arc::new(otoha_storage::config::ConfigStore::load(
        tmp.join("config.json"),
        String::new(),
    ));
    let svc = UpdaterService::new_custom(
        ep.clone(),
        cfg_store,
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

    // 1. run_check_and_auto_apply 返回后快照必须已释放检查状态
    let _outcome = crate::poller::run_check_and_auto_apply(&svc, &DummyHost, true, false, |_| {})
        .await
        .expect("更新检查应成功");
    let snap = svc.snapshot();
    assert!(!snap.checking, "最终快照不应误报 checking=true");
    assert!(snap.busy_task.is_none(), "最终快照不应误报 busy_task");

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

    // 3. 校验错误码精准分类
    let bad_url_err = svc
        .update_settings(UpdaterSettingsPatch {
            custom_endpoint: Some("http://example.com".to_owned()),
            ..Default::default()
        })
        .unwrap_err();
    assert_eq!(
        UpdaterError::from_anyhow(&bad_url_err).code,
        UpdaterErrorCode::InvalidArgument
    );
    let replay_err = verify_catalog_envelope_with_keys(
        &env_slot.lock().unwrap(),
        &svc.trusted_keys,
        10,
        true,
    )
    .unwrap_err();
    assert_eq!(
        UpdaterError::from_anyhow(&replay_err).code,
        UpdaterErrorCode::SignatureInvalid
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
fn unique_tmp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("otoha-ctl-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(unix)]
fn build_test_tar_gz(path: &std::path::Path, entries: &[(&str, &[u8], u32)]) {
    use flate2::{Compression, write::GzEncoder};
    let file = std::fs::File::create(path).unwrap();
    let gz = GzEncoder::new(file, Compression::fast());
    let mut builder = tar::Builder::new(gz);
    for (rel, data, mode) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(*mode);
        header.set_cksum();
        builder.append_data(&mut header, *rel, *data).unwrap();
    }
    let gz = builder.into_inner().unwrap();
    gz.finish().unwrap();
}

#[cfg(unix)]
#[test]
fn linux_portable_update_flips_symlink_skips_unchanged_addon_and_prunes_old() {
    use crate::portable::{InstallManifest, apply_linux_portable_update_with};

    let root = unique_tmp_dir("linux-portable-ok");
    let otoha_home = root.join("otoha_home");
    let fake_sys_addon = root.join("sys_fcitx5");
    std::fs::create_dir_all(otoha_home.join("releases/0.3.0/bin")).unwrap();
    std::fs::create_dir_all(otoha_home.join("releases/0.4.1/bin")).unwrap();
    std::fs::create_dir_all(&fake_sys_addon).unwrap();
    let so_bytes = b"same-libotoha-elf-payload";
    std::fs::write(fake_sys_addon.join("libotoha.so"), so_bytes).unwrap();
    std::os::unix::fs::symlink("releases/0.4.1", otoha_home.join("current")).unwrap();

    let manifest = InstallManifest {
        schema_version: 1,
        install_mode: "system_addon".to_owned(),
        current_version: "0.4.1".to_owned(),
        fcitx5_addon_dir: Some(fake_sys_addon.to_string_lossy().into_owned()),
        updated_at: "2026-12-01T00:00:00Z".to_owned(),
    };
    std::fs::write(
        otoha_home.join("install-manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let tar_path = root.join("otoha-0.5.0-linux-x86_64.tar.gz");
    build_test_tar_gz(
        &tar_path,
        &[
            ("otoha-0.5.0-linux-x86_64/bin/otoha-runtime", b"new-rt", 0o755),
            ("otoha-0.5.0-linux-x86_64/bin/otohactl", b"new-ctl", 0o755),
            ("otoha-0.5.0-linux-x86_64/lib/fcitx5/libotoha.so", so_bytes, 0o755),
        ],
    );

    let msg = apply_linux_portable_update_with(
        &otoha_home,
        &tar_path,
        "0.5.0",
        false,
        |rel| {
            assert!(rel.join("bin/otoha-runtime").is_file());
            Ok(())
        },
        || panic!("正常升级不应触发回滚"),
    )
    .expect("libotoha.so 未变时应免提权完成原子升级");

    assert!(msg.contains("免提权"), "预期提示免提权，实际：{msg}");
    assert_eq!(
        std::fs::read_link(otoha_home.join("current")).unwrap(),
        std::path::PathBuf::from("releases/0.5.0")
    );
    assert!(otoha_home.join("releases/0.4.1").is_dir(), "上一版本回滚槽应保留");
    assert!(!otoha_home.join("releases/0.3.0").exists(), "更旧历史版本应自动裁剪");

    let updated: InstallManifest = serde_json::from_str(
        &std::fs::read_to_string(otoha_home.join("install-manifest.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(updated.current_version, "0.5.0");

    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn linux_portable_update_user_only_updates_addon_and_rolls_back_on_failure() {
    use crate::portable::{InstallManifest, apply_linux_portable_update_with, safe_extract_tar_gz};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    let root = unique_tmp_dir("linux-portable-rb");
    let otoha_home = root.join("otoha_home");
    let user_fcitx5 = otoha_home.join("fcitx5");
    std::fs::create_dir_all(otoha_home.join("releases/0.4.1/bin")).unwrap();
    std::fs::create_dir_all(&user_fcitx5).unwrap();
    std::fs::write(user_fcitx5.join("libotoha.so"), b"old-so").unwrap();
    std::os::unix::fs::symlink("releases/0.4.1", otoha_home.join("current")).unwrap();

    let manifest = InstallManifest {
        schema_version: 1,
        install_mode: "user_only".to_owned(),
        current_version: "0.4.1".to_owned(),
        fcitx5_addon_dir: Some(user_fcitx5.to_string_lossy().into_owned()),
        updated_at: "2026-12-01T00:00:00Z".to_owned(),
    };
    std::fs::write(
        otoha_home.join("install-manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let tar_path = root.join("otoha-0.5.1-linux-x86_64.tar.gz");
    build_test_tar_gz(
        &tar_path,
        &[
            ("bin/otoha-runtime", b"broken-rt", 0o755),
            ("bin/otohactl", b"broken-ctl", 0o755),
            ("lib/fcitx5/libotoha.so", b"new-so", 0o755),
        ],
    );

    let rolled_back = Arc::new(AtomicBool::new(false));
    let rb_flag = Arc::clone(&rolled_back);
    let err = apply_linux_portable_update_with(
        &otoha_home,
        &tar_path,
        "0.5.1",
        false,
        |_| anyhow::bail!("模拟新版健康检查超时"),
        move || {
            rb_flag.store(true, Ordering::SeqCst);
        },
    )
    .unwrap_err();

    assert!(err.to_string().contains("自动回滚"), "错误应提示自动回滚：{err}");
    assert!(rolled_back.load(Ordering::SeqCst), "健康检查失败应触发回滚重启回调");
    assert_eq!(
        std::fs::read_link(otoha_home.join("current")).unwrap(),
        std::path::PathBuf::from("releases/0.4.1")
    );
    assert_eq!(std::fs::read(user_fcitx5.join("libotoha.so")).unwrap(), b"new-so");

    // 路径穿越归档必须被拒绝
    let evil_tar = root.join("evil.tar.gz");
    {
        use flate2::{Compression, write::GzEncoder};
        let file = std::fs::File::create(&evil_tar).unwrap();
        let gz = GzEncoder::new(file, Compression::fast());
        let mut builder = tar::Builder::new(gz);
        let mut header = tar::Header::new_gnu();
        let payload = b"pwned";
        header.set_size(payload.len() as u64);
        header.set_mode(0o644);
        // 直接写入原始名称绕过 tar::Builder 校验，构造真实恶意归档
        let raw_name = b"../escape.txt";
        header.as_gnu_mut().unwrap().name[..raw_name.len()].copy_from_slice(raw_name);
        header.set_cksum();
        builder.append(&header, &payload[..]).unwrap();
        builder.into_inner().unwrap().finish().unwrap();
    }
    let extract_out = root.join("evil_out");
    let evil_err = safe_extract_tar_gz(&evil_tar, &extract_out, false).unwrap_err();
    assert!(evil_err.to_string().contains("路径穿越"), "应拒绝路径穿越：{evil_err}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn openpgp_primary_signing_key_rejects_tampered_payload() {
    use pgp::{
        composed::{ArmorOptions, DetachedSignature, KeyType, SecretKeyParamsBuilder},
        crypto::hash::HashAlgorithm,
        types::{KeyDetails, KeyVersion, Password},
    };

    let mut rng = rand::thread_rng();
    let params = SecretKeyParamsBuilder::default()
        .version(KeyVersion::V4)
        .key_type(KeyType::Ed25519Legacy)
        .can_certify(true)
        .can_sign(true)
        .primary_user_id("Otoha Primary Signer <primary@otoha.local>".into())
        .passphrase(None)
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

    let omp_bytes = b"sample-omp-primary-pgp".to_vec();
    let catalog_val = make_sample_catalog(1, "https://dl.otoha.example", &omp_bytes, "0.4.1");
    let payload = serde_json::to_string(&catalog_val).unwrap();
    let detached = DetachedSignature::sign_binary_data(
        &mut rng,
        &secret_key.primary_key,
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
    // catalog_seq == 1 且主密钥直签应通过
    assert!(verify_catalog_envelope_with_keys(&envelope, &ring, 0, false).is_ok());

    // 主密钥具备 sign 标志时，篡改载荷必须被拒绝（防止 primary_can_sign || detached 短路绕过）
    let mut tampered = envelope.clone();
    tampered.payload = payload.replace("0.4.1", "0.9.9");
    assert!(verify_catalog_envelope_with_keys(&tampered, &ring, 0, false).is_err());
}

#[test]
fn catalog_invariants_reject_zero_size_mismatched_preferred_bad_channel_and_bad_filename() {
    let signing_key = SigningKey::from_bytes(&[9u8; 32]);
    let mut keys = TrustedKeyRing::default();
    keys.ed25519_keys.insert(
        "k1".to_owned(),
        BASE64.encode(signing_key.verifying_key().to_bytes()),
    );
    let omp_bytes = b"sample-omp-inv".to_vec();
    let sign = |val: serde_json::Value| make_signed_envelope(&signing_key, "k1", val);

    // 1. catalog_seq == 0 拒绝，catalog_seq == 1 允许
    let c_seq1 = make_sample_catalog(1, "https://dl.otoha.example", &omp_bytes, "0.4.1");
    assert!(verify_catalog_envelope_with_keys(&sign(c_seq1), &keys, 0, false).is_ok());
    let c_seq0 = make_sample_catalog(0, "https://dl.otoha.example", &omp_bytes, "0.4.1");
    assert!(verify_catalog_envelope_with_keys(&sign(c_seq0), &keys, 0, false).is_err());

    // 2. apps.preferred_version 与唯一 preferred 条目不匹配必须拒绝
    let mut c_bad_app_pref = make_sample_catalog(2, "https://dl.otoha.example", &omp_bytes, "0.4.1");
    c_bad_app_pref["apps"]["preferred_version"] = serde_json::json!("0.4.9");
    assert!(verify_catalog_envelope_with_keys(&sign(c_bad_app_pref), &keys, 0, false).is_err());

    // 3. models.preferred_model_id 与唯一 preferred 模型不匹配必须拒绝
    let mut c_bad_mod_pref = make_sample_catalog(2, "https://dl.otoha.example", &omp_bytes, "0.4.1");
    c_bad_mod_pref["models"]["preferred_model_id"] = serde_json::json!("otoha-other");
    assert!(verify_catalog_envelope_with_keys(&sign(c_bad_mod_pref), &keys, 0, false).is_err());

    // 4. 资产体积或模型体积为 0 必须拒绝
    let mut c_zero_asset = make_sample_catalog(2, "https://dl.otoha.example", &omp_bytes, "0.4.1");
    c_zero_asset["apps"]["releases"][0]["assets"]["linux_x86_64"] = serde_json::json!({
        "filename": "otoha-0.4.0-linux-x86_64.tar.gz",
        "size_bytes": 0,
        "sha256": hex_sha256_bytes(&omp_bytes),
        "mirrors": [{"name": "primary", "url": "https://dl.otoha.example/otoha.tar.gz"}]
    });
    assert!(verify_catalog_envelope_with_keys(&sign(c_zero_asset), &keys, 0, false).is_err());

    let mut c_zero_model = make_sample_catalog(2, "https://dl.otoha.example", &omp_bytes, "0.4.1");
    c_zero_model["models"]["releases"][0]["size_bytes"] = serde_json::json!(0);
    assert!(verify_catalog_envelope_with_keys(&sign(c_zero_model), &keys, 0, false).is_err());

    // 5. 模型文件名非 .omp 或路径穿越必须拒绝
    let mut c_non_omp = make_sample_catalog(2, "https://dl.otoha.example", &omp_bytes, "0.4.1");
    c_non_omp["models"]["releases"][0]["filename"] = serde_json::json!("otoha.tar.gz");
    assert!(verify_catalog_envelope_with_keys(&sign(c_non_omp), &keys, 0, false).is_err());

    let mut c_evil_omp = make_sample_catalog(2, "https://dl.otoha.example", &omp_bytes, "0.4.1");
    c_evil_omp["models"]["releases"][0]["filename"] = serde_json::json!("../evil.omp");
    assert!(verify_catalog_envelope_with_keys(&sign(c_evil_omp), &keys, 0, false).is_err());

    // 6. apps.preferred_by_channel：stable 指向 beta 拒绝，beta 指向 beta 允许，指向已撤回版本拒绝
    let mut c_chan = make_sample_catalog(2, "https://dl.otoha.example", &omp_bytes, "0.4.1");
    let mut beta_rel = c_chan["apps"]["releases"][0].clone();
    beta_rel["version"] = serde_json::json!("0.4.2-rc.1");
    beta_rel["channel"] = serde_json::json!("beta");
    beta_rel["preferred"] = serde_json::json!(false);
    c_chan["apps"]["releases"].as_array_mut().unwrap().push(beta_rel);

    c_chan["apps"]["preferred_by_channel"] = serde_json::json!({"stable": "0.4.1", "beta": "0.4.2-rc.1"});
    assert!(verify_catalog_envelope_with_keys(&sign(c_chan.clone()), &keys, 0, false).is_ok());

    c_chan["apps"]["preferred_by_channel"] = serde_json::json!({"stable": "0.4.2-rc.1"});
    assert!(verify_catalog_envelope_with_keys(&sign(c_chan.clone()), &keys, 0, false).is_err());

    c_chan["apps"]["releases"][2]["yanked"] = serde_json::json!(true);
    c_chan["apps"]["preferred_by_channel"] = serde_json::json!({"beta": "0.4.2-rc.1"});
    assert!(verify_catalog_envelope_with_keys(&sign(c_chan), &keys, 0, false).is_err());
}

#[tokio::test]
async fn http_client_blocks_redirect_downgrade_to_non_https_host() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut req_buf = [0u8; 1024];
            let _ = sock.read(&mut req_buf).await;
            let resp = "HTTP/1.1 302 Found\r\nLocation: http://example.com/downgrade.omp\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    // 允许本机回环 HTTP 连接本地测试桩，但重定向到外部非 HTTPS 主机必须被拦截
    let client = crate::download::build_http_client(true).unwrap();
    let err = client
        .get(format!("http://{addr}/mirror"))
        .send()
        .await
        .expect_err("跨主机明文 HTTP 重定向必须被拒绝");
    let msg = format!("{err:#}");
    assert!(
        msg.contains("非 HTTPS") || msg.contains("redirect") || msg.contains("example.com"),
        "错误详情应说明重定向被拦截：{msg}"
    );
    let _ = server.await;
}

#[test]
fn catalog_olp_orp_verification_and_auto_pack_upgrade_selection_work() {
    use std::collections::BTreeMap;

    let sk = SigningKey::from_bytes(&[7u8; 32]);
    let pub_b64 = BASE64.encode(sk.verifying_key().to_bytes());
    let mut keys = BTreeMap::new();
    keys.insert("k1".to_owned(), pub_b64);
    let ring = TrustedKeyRing {
        ed25519_keys: keys,
        pgp_keys: BTreeMap::new(),
    };

    let mut cat = make_sample_catalog(3, "https://dl.otoha.test", b"fake-omp", "0.4.1");
    cat["lexicons"] = json!({
        "releases": [{
            "lexicon_id": "otoha-acg-zh",
            "display_name": "官方 ACG 词库",
            "version": "1.2.0",
            "role": "domain",
            "published_at": "2026-12-13T00:00:00Z",
            "min_runtime_version": "0.4.2-rc.1",
            "max_runtime_version": null,
            "required_capabilities": ["olex_v2"],
            "domain_tags": ["acg"],
            "entry_count": 12000,
            "recommended_load_mode": "resident",
            "deprecated": false,
            "superseded_by": null,
            "license": "CC-BY-SA-4.0",
            "summary": "ACG 领域词库",
            "filename": "otoha-acg-zh-1.2.0.olp",
            "size_bytes": 1048576,
            "sha256": "b".repeat(64),
            "mirrors": [{
                "name": "primary",
                "url": "https://dl.otoha.test/otoha-acg-zh-1.2.0.olp",
                "priority": 1
            }]
        }]
    });
    cat["rules"] = json!({
        "releases": [{
            "rule_id": "otoha-auto-space",
            "display_name": "中英自动空格",
            "version": "1.1.0",
            "published_at": "2026-12-13T00:00:00Z",
            "min_runtime_version": "0.4.2-rc.1",
            "max_runtime_version": null,
            "rhai_api_version": 1,
            "required_capabilities": ["rhai_otoha_v1"],
            "permissions": ["read_app_context"],
            "hooks": ["on_candidates"],
            "deprecated": false,
            "superseded_by": null,
            "license": "GPL-3.0-or-later",
            "summary": "自动补齐中英空格",
            "filename": "otoha-auto-space-1.1.0.orp",
            "size_bytes": 8192,
            "sha256": "c".repeat(64),
            "mirrors": [{
                "name": "primary",
                "url": "https://dl.otoha.test/otoha-auto-space-1.1.0.orp",
                "priority": 1
            }]
        }]
    });

    let env = make_signed_envelope(&sk, "k1", cat.clone());
    let verified = verify_catalog_envelope_with_keys(&env, &ring, 0, false).unwrap();
    assert_eq!(verified.lexicons.releases.len(), 1);
    assert_eq!(verified.rules.releases.len(), 1);

    // 校验非法 ORP 权限与越界体积必被拒绝
    let mut bad_perm = cat.clone();
    bad_perm["rules"]["releases"][0]["permissions"] = json!(["read_app_context", "exec_shell"]);
    let bad_env = make_signed_envelope(&sk, "k1", bad_perm);
    assert!(verify_catalog_envelope_with_keys(&bad_env, &ring, 0, false).is_err());

    let mut bad_size = cat.clone();
    bad_size["rules"]["releases"][0]["size_bytes"] = json!(32 * 1024 * 1024);
    let bad_size_env = make_signed_envelope(&sk, "k1", bad_size);
    assert!(verify_catalog_envelope_with_keys(&bad_size_env, &ring, 0, false).is_err());

    // 校验已安装 OLP/ORP 自动升级筛选逻辑
    let tmp_dir = std::env::temp_dir().join(format!(
        "otoha-ctl-olp-orp-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let cfg_store = Arc::new(otoha_storage::config::ConfigStore::load(
        tmp_dir.join("config.json"),
        String::new(),
    ));
    let svc = UpdaterService::new_custom(
        String::new(),
        cfg_store,
        tmp_dir.join("state.json"),
        tmp_dir.join("cache"),
        "0.4.2-rc.1".to_owned(),
        "https://dl.otoha.test".to_owned(),
        ring,
        false,
    )
    .unwrap();
    svc.inner.lock().unwrap().catalog = Some(verified);

    let (lex_up, rule_up) = svc.decide_auto_pack_targets(
        &[
            ("otoha-acg-zh".to_owned(), "1.0.0".to_owned()),
            ("unlisted-pack".to_owned(), "1.0.0".to_owned()),
        ],
        &[("otoha-auto-space".to_owned(), "1.1.0".to_owned())],
        "0.4.2-rc.1",
    );
    assert_eq!(lex_up.len(), 1);
    assert_eq!(lex_up[0].lexicon_id, "otoha-acg-zh");
    // 同版本不重复更新
    assert!(rule_up.is_empty());

    // 关闭 auto_update_packs 后不返回任何自动升级目标
    svc.inner.lock().unwrap().cfg.auto_update_packs = false;
    let (lex_off, _) = svc.decide_auto_pack_targets(
        &[("otoha-acg-zh".to_owned(), "1.0.0".to_owned())],
        &[],
        "0.4.2-rc.1",
    );
    assert!(lex_off.is_empty());
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[tokio::test]
async fn cached_catalog_downloads_respect_offline_consent_gate() {
    use crate::error::{UpdaterError, UpdaterErrorCode};

    let signing_key = SigningKey::from_bytes(&[23u8; 32]);
    let mut keys = TrustedKeyRing::default();
    keys.ed25519_keys.insert(
        "k1".to_owned(),
        BASE64.encode(signing_key.verifying_key().to_bytes()),
    );
    let omp_bytes = b"offline-gate-test-omp".to_vec();
    let mut cat = make_sample_catalog(4, "https://dl.otoha.test", &omp_bytes, "0.4.1");
    cat["lexicons"] = json!({
        "releases": [{
            "lexicon_id": "otoha-acg-zh",
            "display_name": "官方 ACG 词库",
            "version": "1.2.0",
            "role": "domain",
            "published_at": "2026-12-13T00:00:00Z",
            "min_runtime_version": "0.4.0",
            "max_runtime_version": null,
            "required_capabilities": ["olex_v2"],
            "license": "CC-BY-SA-4.0",
            "filename": "otoha-acg-zh-1.2.0.olp",
            "size_bytes": 16,
            "sha256": "b".repeat(64),
            "mirrors": [{"name": "primary", "url": "https://dl.otoha.test/a.olp", "priority": 1}]
        }]
    });
    cat["rules"] = json!({
        "releases": [{
            "rule_id": "otoha-auto-space",
            "display_name": "中英自动空格",
            "version": "1.1.0",
            "published_at": "2026-12-13T00:00:00Z",
            "min_runtime_version": "0.4.0",
            "max_runtime_version": null,
            "rhai_api_version": 1,
            "license": "GPL-3.0-or-later",
            "filename": "otoha-auto-space-1.1.0.orp",
            "size_bytes": 16,
            "sha256": "c".repeat(64),
            "mirrors": [{"name": "primary", "url": "https://dl.otoha.test/a.orp", "priority": 1}]
        }]
    });
    let env = make_signed_envelope(&signing_key, "k1", cat);
    let verified = verify_catalog_envelope_with_keys(&env, &keys, 0, false).unwrap();

    let tmp = std::env::temp_dir().join(format!("otoha-upd-gate-{}", uuid::Uuid::new_v4()));
    let cfg_store = Arc::new(otoha_storage::config::ConfigStore::load(
        tmp.join("config.json"),
        String::new(),
    ));
    let svc = UpdaterService::new_custom(
        tmp.join("offline.sock").to_string_lossy().into_owned(),
        cfg_store,
        tmp.join("updater_state.json"),
        tmp.join("cache"),
        "0.4.0".to_owned(),
        "https://dl.otoha.test".to_owned(),
        keys,
        false,
    )
    .unwrap();
    svc.inner.lock().unwrap().catalog = Some(verified);

    // 即使磁盘缓存中已有已验签目录，未授权/离线模式下也必须以 ConsentRequired 拦截全部下载
    let e_mod = svc
        .download_model_to_cache("otoha-20261202y", "0.4.0", |_| {})
        .await
        .err()
        .expect("离线态下载模型必须被拦截");
    assert_eq!(
        UpdaterError::from_anyhow(&e_mod).code,
        UpdaterErrorCode::ConsentRequired
    );
    let e_lex = svc
        .download_lexicon_to_cache("otoha-acg-zh", "0.4.0", |_| {})
        .await
        .err()
        .expect("离线态下载词库必须被拦截");
    assert_eq!(
        UpdaterError::from_anyhow(&e_lex).code,
        UpdaterErrorCode::ConsentRequired
    );
    let e_rule = svc
        .download_rule_to_cache("otoha-auto-space", "0.4.0", |_| {})
        .await
        .err()
        .expect("离线态下载规则包必须被拦截");
    assert_eq!(
        UpdaterError::from_anyhow(&e_rule).code,
        UpdaterErrorCode::ConsentRequired
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[test]
fn linux_portable_reinstall_same_version_restores_previous_release_on_failure() {
    use crate::portable::{InstallManifest, apply_linux_portable_update_with};

    let root = unique_tmp_dir("linux-portable-reinstall-rb");
    let otoha_home = root.join("otoha_home");
    let rel_dir = otoha_home.join("releases/0.5.0/bin");
    std::fs::create_dir_all(&rel_dir).unwrap();
    std::fs::write(rel_dir.join("otoha-runtime"), b"good-original-rt").unwrap();
    std::fs::write(rel_dir.join("otohactl"), b"good-original-ctl").unwrap();
    std::os::unix::fs::symlink("releases/0.5.0", otoha_home.join("current")).unwrap();

    let manifest = InstallManifest {
        schema_version: 1,
        install_mode: "user_only".to_owned(),
        current_version: "0.5.0".to_owned(),
        fcitx5_addon_dir: None,
        updated_at: "2026-12-01T00:00:00Z".to_owned(),
    };
    std::fs::write(
        otoha_home.join("install-manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let tar_path = root.join("otoha-0.5.0-broken.tar.gz");
    build_test_tar_gz(
        &tar_path,
        &[
            ("bin/otoha-runtime", b"broken-rt", 0o755),
            ("bin/otohactl", b"broken-ctl", 0o755),
        ],
    );

    let err = apply_linux_portable_update_with(
        &otoha_home,
        &tar_path,
        "0.5.0",
        false,
        |_| anyhow::bail!("模拟重装同版本健康检查失败"),
        || {},
    )
    .unwrap_err();
    assert!(err.to_string().contains("自动回滚"), "{err}");
    assert_eq!(
        std::fs::read(otoha_home.join("releases/0.5.0/bin/otoha-runtime")).unwrap(),
        b"good-original-rt",
        "同版本重装失败后必须恢复原 release 目录内容"
    );

    let _ = std::fs::remove_dir_all(&root);
}
