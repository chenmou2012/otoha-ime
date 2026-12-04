//! 打包与 OMP v1.0 模型标准集成测试：多目录枚举、版本门禁拦截、待机态方案与体检、优雅关闭。
//!
//! 许可证：GPL-3.0-or-later

use otoha_runtime::inference::{list_models_multi, ort_dylib_candidates};
#[cfg(unix)]
use otoha_runtime::transport::client_roundtrip;
use serde_json::json;
use sha2::{Digest, Sha256};
#[cfg(unix)]
use std::{
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

fn unique_tmp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("otoha-test-{tag}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_fake_omp_model(dir: &Path, model_id: &str, sha: &str, step: u64, min_rt: &str) {
    fs::create_dir_all(dir).unwrap();
    let manifest = json!({
        "spec_version": "1.0",
        "min_runtime_version": min_rt,
        "min_ort_api": 24,
        "required_capabilities": ["onnx_v2", "lm_head_f32", "decoder_engram_hanzi", "olex_v1"],
        "metadata": {
            "model_id": model_id,
            "display_name": format!("Test {model_id}"),
            "version": "1",
            "license": "Apache-2.0 AND GPL-3.0-or-later",
            "architecture": "8E3D-GatedAttn-Conv3-Engram64K"
        },
        "checkpoint_sha256": sha,
        "step": step,
        "components": {
            "neural_license": "Apache-2.0",
            "encoder": {
                "path": "encoder.onnx",
                "sha256": "1".repeat(64),
                "size_bytes": 16,
                "format": "onnx",
                "inputs": ["source"],
                "outputs": ["aligned_proj"]
            },
            "decoder": {
                "path": "decoder.onnx",
                "sha256": "2".repeat(64),
                "size_bytes": 16,
                "format": "onnx",
                "inputs": ["x", "pointer", "hashes"],
                "outputs": ["hidden"]
            },
            "lm_head": {
                "path": "lm_head.bin",
                "sha256": "3".repeat(64),
                "size_bytes": 272,
                "format": "raw_f32_le",
                "layout": "weights_row_major_then_bias",
                "rows": 16,
                "cols": 16,
                "has_bias": true
            }
        },
        "lexicon": {
            "path": "lexicon.olex",
            "sha256": "4".repeat(64),
            "size_bytes": 64,
            "olex_version": 1,
            "required_sections": [1, 2, 3, 4, 7],
            "syllable_normalization": "otoha_pinyin_v1",
            "license": "GPL-3.0-or-later",
            "source": "test"
        },
        "config": {
            "syllables": 2,
            "tokens": 16,
            "hidden": 16,
            "heads": 2,
            "decoder_layers": 1,
            "max_length": 32,
            "engram_mode": "hanzi",
            "engram_max_ngram": 2,
            "engram_heads": 1,
            "pinyin_constrained_loss": true
        },
        "tokens": ["<pad>", "<bos>", "<eos>", "<unk>", "我", "爱", "中", "国", "人", "音", "羽", "测", "试", "词", "库", "包"],
        "syllables": ["<pad>", "wo"],
        "legal": {"1": [4]},
        "engram": {
            "mode": "hanzi",
            "bucket_sizes": [64],
            "offsets": [0],
            "coefficients": [[1, 2]]
        }
    });
    let bytes = serde_json::to_vec_pretty(&manifest).unwrap();
    let m_sha = format!("{:x}", Sha256::digest(&bytes));
    fs::write(dir.join("manifest.json"), &bytes).unwrap();
    fs::write(
        dir.join("COMPLETE"),
        format!("spec=omp/1.0\nmanifest_sha256={m_sha}\n"),
    )
    .unwrap();
}

#[test]
fn multi_dir_model_discovery_prefers_user_dir_and_reports_incompatible_packs() {
    let root = unique_tmp_dir("multi-models");
    let user_dir = root.join("user_models");
    let sys_dir = root.join("sys_models");
    write_fake_omp_model(
        &user_dir.join("model-shared"),
        "model-shared",
        &"a".repeat(64),
        200,
        "0.4.0",
    );
    write_fake_omp_model(
        &user_dir.join("model-too-new"),
        "model-too-new",
        &"b".repeat(64),
        300,
        "9.9.0",
    );
    write_fake_omp_model(
        &sys_dir.join("model-shared"),
        "model-shared",
        &"c".repeat(64),
        100,
        "0.4.0",
    );
    write_fake_omp_model(
        &sys_dir.join("model-sys-only"),
        "model-sys-only",
        &"d".repeat(64),
        150,
        "0.4.0",
    );
    // 模拟遗留旧版目录（无 spec=omp/1.0）
    let legacy_dir = user_dir.join("legacy-v2");
    fs::create_dir_all(&legacy_dir).unwrap();
    fs::write(legacy_dir.join("COMPLETE"), "manifest_sha256=deadbeef\n").unwrap();
    fs::write(legacy_dir.join("manifest.json"), r#"{"format_version":2}"#).unwrap();

    let list = list_models_multi(&[user_dir.clone(), sys_dir.clone()], "model-sys-only", "");
    assert_eq!(list.len(), 4);
    assert_eq!(list[0].id, "model-sys-only");
    assert!(list[0].active);
    assert!(list[0].compatible);
    assert_eq!(list[0].spec_version, "1.0");

    let shared = list.iter().find(|m| m.id == "model-shared").unwrap();
    assert_eq!(shared.checkpoint_sha256, "a".repeat(64));
    assert_eq!(shared.step, 200);
    assert!(shared.compatible);
    assert!(!shared.active);

    let too_new = list.iter().find(|m| m.id == "model-too-new").unwrap();
    assert!(!too_new.compatible);
    assert!(!too_new.valid);
    assert!(
        too_new
            .incompatibility_reason
            .as_deref()
            .unwrap_or("")
            .contains("9.9.0")
    );

    let legacy = list.iter().find(|m| m.id == "legacy-v2").unwrap();
    assert!(!legacy.compatible);
    assert_eq!(legacy.spec_version, "unsupported");

    // 待机态下无任何模型标记为 active
    let standby = list_models_multi(&[user_dir, sys_dir], "", "");
    assert!(standby.iter().all(|m| !m.active));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn ort_candidates_honor_override_and_fallback_order() {
    let explicit = PathBuf::from("/custom/libonnxruntime.so");
    assert_eq!(
        ort_dylib_candidates(Some(explicit.clone()), Some(Path::new("/opt/bin"))),
        vec![explicit]
    );
    let defaults = ort_dylib_candidates(None, Some(Path::new("/opt/otoha/bin")));
    assert!(!defaults.is_empty());
    assert!(defaults[0].starts_with("/opt/otoha/bin"));
    #[cfg(target_os = "macos")]
    {
        assert!(
            defaults
                .iter()
                .any(|p| p == Path::new("/opt/homebrew/lib/libonnxruntime.dylib"))
        );
        assert_eq!(defaults.last().unwrap(), Path::new("libonnxruntime.dylib"));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        assert!(defaults.iter().any(|p| p == Path::new("/usr/lib/libonnxruntime.so")));
        assert_eq!(defaults.last().unwrap(), Path::new("libonnxruntime.so"));
    }
}

#[cfg(unix)]
#[test]
fn standby_mode_skips_incompatible_packs_and_serves_schemes_diagnostics_cleanly() {
    let root = unique_tmp_dir("standby-daemon");
    let cfg_home = root.join("config");
    let data_home = root.join("data");
    let models_dir = root.join("models");
    // macOS Unix Domain Socket 路径上限为 104 字节，需避免过长的 $TMPDIR 路径触发 bind 失败。
    let sock = PathBuf::from(format!("/tmp/otoha-standby-{}.sock", std::process::id()));
    let _ = fs::remove_file(&sock);
    fs::create_dir_all(&cfg_home).unwrap();
    fs::create_dir_all(&data_home).unwrap();
    fs::create_dir_all(&models_dir).unwrap();
    // 放入一个要求更高运行时版本的模型包，验证 --auto 会安全跳过并进入待机态而非崩溃。
    write_fake_omp_model(
        &models_dir.join("future-model"),
        "future-model",
        &"f".repeat(64),
        500,
        "9.9.0",
    );

    let bin = env!("CARGO_BIN_EXE_otoha-runtime");
    let mut child = Command::new(bin)
        .args(["serve", "--auto", sock.to_str().unwrap()])
        .env("XDG_CONFIG_HOME", &cfg_home)
        .env("XDG_DATA_HOME", &data_home)
        .env("OTOHA_MODELS_DIR", &models_dir)
        .env("OTOHA_NO_SYSTEM_MODELS", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("启动待机态 otoha-runtime 失败");

    let ep = sock.to_str().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ready_status = None;
    while Instant::now() < deadline {
        if let Ok(st) = client_roundtrip(ep, &json!({"type": "status"}), Duration::from_millis(300)) {
            ready_status = Some(st);
            break;
        }
        thread::sleep(Duration::from_millis(40));
    }
    let st = ready_status.expect("等待待机守护进程就绪超时");
    assert_eq!(st["runtime_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(st["model_ready"], false);
    assert_eq!(st["lexicon_ready"], false);
    assert_eq!(st["model_id"], "");

    // list_models 应展示不兼容模型并给出原因
    let models = client_roundtrip(ep, &json!({"type": "list_models"}), Duration::from_secs(2))
        .expect("list_models 往返失败");
    assert_eq!(models["models"][0]["id"], "future-model");
    assert_eq!(models["models"][0]["compatible"], false);

    // switch_model 尝试激活不兼容模型应返回明确版本错误
    let sw = client_roundtrip(
        ep,
        &json!({"type": "switch_model", "model_id": "future-model"}),
        Duration::from_secs(2),
    )
    .expect("switch_model 往返失败");
    assert_eq!(sw["ok"], false);
    assert!(sw["error"].as_str().unwrap_or("").contains("9.9.0"));

    // 待机态下 list_schemes 仍应返回完整的 9 套方案元信息
    let schemes = client_roundtrip(ep, &json!({"type": "list_schemes"}), Duration::from_secs(2))
        .expect("list_schemes 往返失败");
    assert_eq!(schemes["schemes"].as_array().unwrap().len(), 9);

    // compose 在无模型待机态应返回 error="no_model" 与只读引导候选
    let comp = client_roundtrip(
        ep,
        &json!({
            "type": "compose",
            "version": 1,
            "session": 42,
            "request": 1,
            "raw": "nihao",
            "full_raw": "nihao"
        }),
        Duration::from_secs(2),
    )
    .expect("compose 往返失败");
    assert_eq!(comp["error"], "no_model");
    assert_eq!(comp["candidates"][0]["text"], "Otoha 未安装模型包");
    assert_eq!(comp["candidates"][0]["source"], "otoha_no_model");

    // diagnostics 在待机态正常响应，model 与 lexicon 均为 warn 而非 error
    let diag = client_roundtrip(ep, &json!({"type": "diagnostics"}), Duration::from_secs(2))
        .expect("diagnostics 往返失败");
    assert_eq!(diag["ok"], true);
    let checks = diag["checks"].as_array().unwrap();
    let model_check = checks.iter().find(|c| c["id"] == "model").unwrap();
    let lex_check = checks.iter().find(|c| c["id"] == "lexicon").unwrap();
    assert_eq!(model_check["status"], "warn");
    assert_eq!(lex_check["status"], "warn");

    // shutdown 优雅退出并清理套接字
    let bye = client_roundtrip(ep, &json!({"type": "shutdown"}), Duration::from_secs(2))
        .expect("shutdown 往返失败");
    assert_eq!(bye["ok"], true);

    let exit = child.wait().expect("等待子进程退出失败");
    assert!(exit.success(), "待机守护进程退出码非零：{exit}");
    assert!(!sock.exists(), "退出后应清理 Unix 域套接字");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bundled_models_sort_after_user_models_and_descending_by_id_even_when_readonly() {
    let root = unique_tmp_dir("bundled-priority");
    let user_dir = root.join("user_models");
    let bundled_dir = root.join("bundled_models");

    write_fake_omp_model(
        &user_dir.join("otoha-20261205a"),
        "otoha-20261205a",
        &"1".repeat(64),
        100,
        "0.4.0",
    );
    write_fake_omp_model(
        &user_dir.join("otoha-20261210a"),
        "otoha-20261210a",
        &"2".repeat(64),
        200,
        "0.4.0",
    );
    write_fake_omp_model(
        &bundled_dir.join("otoha-20261202y"),
        "otoha-20261202y",
        &"3".repeat(64),
        150,
        "0.4.0",
    );
    write_fake_omp_model(
        &bundled_dir.join("otoha-20261208a"),
        "otoha-20261208a",
        &"4".repeat(64),
        180,
        "0.4.0",
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&bundled_dir, fs::Permissions::from_mode(0o555)).unwrap();
    }

    let list = list_models_multi(&[user_dir.clone(), bundled_dir.clone()], "", "");
    let ids: Vec<&str> = list.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "otoha-20261210a",
            "otoha-20261205a",
            "otoha-20261208a",
            "otoha-20261202y",
        ]
    );
    assert_eq!(list[0].source, "user");
    assert!(!list[0].read_only);
    assert_eq!(list[1].source, "user");
    assert!(!list[1].read_only);
    assert_eq!(list[2].source, "bundled");
    assert!(list[2].read_only);
    assert_eq!(list[3].source, "bundled");
    assert!(list[3].read_only);

    // 仅存在只读内置目录且用户目录为空时，仍按降序返回内置模型且不写盘
    let empty_user = root.join("empty_user");
    let bundled_only = list_models_multi(&[empty_user, bundled_dir.clone()], "", "");
    assert_eq!(bundled_only.len(), 2);
    assert_eq!(bundled_only[0].id, "otoha-20261208a");
    assert_eq!(bundled_only[0].source, "bundled");
    assert!(bundled_only[0].read_only);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&bundled_dir, fs::Permissions::from_mode(0o755));
    }
    let _ = fs::remove_dir_all(&root);
}
