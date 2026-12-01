//! 打包与生产路径改造集成测试：多目录模型枚举、四级词库回退、ORT 候选列表、无模型待机态与优雅关闭。
//!
//! 许可证：GPL-3.0-or-later

use otoha_runtime::{
    inference::{list_models_multi, ort_dylib_candidates},
    lexicon::resolve_lexicon_path,
    transport::client_roundtrip,
};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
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

fn write_fake_model(dir: &Path, sha: &str, step: u64) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("COMPLETE"), "ok\n").unwrap();
    let manifest = json!({
        "format_version": 2,
        "checkpoint_sha256": sha,
        "step": step,
        "config": {
            "decoder_layers": 3,
            "hidden": 256,
            "heads": 4,
            "max_length": 64,
            "tokens": 64,
            "engram_mode": "standard",
            "engram_max_ngram": 3,
            "engram_heads": 4,
            "pinyin_constrained_loss": true
        },
        "tokens": ["<pad>", "<bos>", "<eos>", "<unk>", "我"],
        "syllables": ["<pad>", "wo"],
        "legal": {"1": [4]},
        "engram": {
            "mode": "standard",
            "bucket_sizes": [64],
            "offsets": [0],
            "coefficients": [[1]]
        },
        "files": {}
    });
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
}

#[test]
fn multi_dir_model_discovery_prefers_user_dir_and_merges_system_dir() {
    let root = unique_tmp_dir("multi-models");
    let user_dir = root.join("user_models");
    let sys_dir = root.join("sys_models");
    write_fake_model(&user_dir.join("model-shared"), "sha-user-override", 200);
    write_fake_model(&user_dir.join("model-user-only"), "sha-user-only", 300);
    write_fake_model(&sys_dir.join("model-shared"), "sha-sys-base", 100);
    write_fake_model(&sys_dir.join("model-sys-only"), "sha-sys-only", 150);

    let list = list_models_multi(&[user_dir.clone(), sys_dir.clone()], "model-sys-only", "");
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].id, "model-sys-only");
    assert!(list[0].active);

    let shared = list.iter().find(|m| m.id == "model-shared").unwrap();
    assert_eq!(shared.checkpoint_sha256, "sha-user-override");
    assert_eq!(shared.step, 200);
    assert!(!shared.active);

    // 待机态下无任何模型标记为 active
    let standby = list_models_multi(&[user_dir, sys_dir], "", "");
    assert!(standby.iter().all(|m| !m.active));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn lexicon_four_tier_resolution_respects_priority() {
    let root = unique_tmp_dir("lex-resolve");
    let user_data = root.join("user_data");
    let exe_bin = root.join("app/bin");
    let exe_share_flat = root.join("app/share");
    let exe_share_nested = root.join("app/share/otoha");
    let sys_dir = root.join("sys_share");
    fs::create_dir_all(&user_data).unwrap();
    fs::create_dir_all(&exe_bin).unwrap();
    fs::create_dir_all(&exe_share_flat).unwrap();
    fs::create_dir_all(&exe_share_nested).unwrap();
    fs::create_dir_all(&sys_dir).unwrap();

    // 均不存在时回退至用户目录路径
    let fallback = resolve_lexicon_path(None, &user_data, Some(&exe_bin), &[sys_dir.clone()]);
    assert_eq!(fallback, user_data.join("otoha-lexicon.bin"));

    // 4 级：系统共享目录
    fs::write(sys_dir.join("otoha-lexicon.bin"), b"sys").unwrap();
    assert_eq!(
        resolve_lexicon_path(None, &user_data, Some(&exe_bin), &[sys_dir.clone()]),
        sys_dir.join("otoha-lexicon.bin")
    );

    // 3 级：程序相对 ../share/otoha-lexicon.bin（Windows 布局）
    fs::write(exe_share_flat.join("otoha-lexicon.bin"), b"win-share").unwrap();
    assert_eq!(
        resolve_lexicon_path(None, &user_data, Some(&exe_bin), &[sys_dir.clone()]),
        exe_bin.join("../share/otoha-lexicon.bin")
    );

    // 3 级：程序相对 ../share/otoha/otoha-lexicon.bin
    fs::write(exe_share_nested.join("otoha-lexicon.bin"), b"fhs-share").unwrap();
    assert_eq!(
        resolve_lexicon_path(None, &user_data, Some(&exe_bin), &[sys_dir.clone()]),
        exe_bin.join("../share/otoha/otoha-lexicon.bin")
    );

    // 3 级：程序同级目录
    fs::write(exe_bin.join("otoha-lexicon.bin"), b"exe").unwrap();
    assert_eq!(
        resolve_lexicon_path(None, &user_data, Some(&exe_bin), &[sys_dir.clone()]),
        exe_bin.join("otoha-lexicon.bin")
    );

    // 2 级：用户数据目录优先于程序目录与系统目录
    fs::write(user_data.join("otoha-lexicon.bin"), b"user").unwrap();
    assert_eq!(
        resolve_lexicon_path(None, &user_data, Some(&exe_bin), &[sys_dir.clone()]),
        user_data.join("otoha-lexicon.bin")
    );

    // 1 级：显式环境变量优先级最高
    let explicit = root.join("explicit.bin");
    assert_eq!(
        resolve_lexicon_path(
            Some(explicit.clone()),
            &user_data,
            Some(&exe_bin),
            &[sys_dir]
        ),
        explicit
    );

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
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        assert!(defaults.iter().any(|p| p == Path::new("/usr/lib/libonnxruntime.so")));
        assert_eq!(defaults.last().unwrap(), Path::new("libonnxruntime.so"));
    }
}

#[cfg(unix)]
#[test]
fn standby_mode_handles_status_compose_diagnostics_and_clean_shutdown() {
    let root = unique_tmp_dir("standby-daemon");
    let cfg_home = root.join("config");
    let data_home = root.join("data");
    let models_dir = root.join("empty_models");
    let sock = root.join("worker.sock");
    fs::create_dir_all(&cfg_home).unwrap();
    fs::create_dir_all(&data_home).unwrap();
    fs::create_dir_all(&models_dir).unwrap();

    let bin = env!("CARGO_BIN_EXE_otoha-runtime");
    let mut child = Command::new(bin)
        .args(["serve", "--auto", sock.to_str().unwrap()])
        .env("XDG_CONFIG_HOME", &cfg_home)
        .env("XDG_DATA_HOME", &data_home)
        .env("OTOHA_MODELS_DIR", &models_dir)
        .env("OTOHA_NO_SYSTEM_MODELS", "1")
        .env("OTOHA_LEXICON_PATH", root.join("missing-lexicon.bin"))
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
    assert_eq!(st["model_ready"], false);
    assert_eq!(st["model_id"], "");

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

    // diagnostics 在待机态正常响应且 model 项为 warn
    let diag = client_roundtrip(ep, &json!({"type": "diagnostics"}), Duration::from_secs(2))
        .expect("diagnostics 往返失败");
    assert_eq!(diag["ok"], true);
    let model_check = diag["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "model")
        .unwrap();
    assert_eq!(model_check["status"], "warn");

    // shutdown 优雅退出并清理套接字
    let bye = client_roundtrip(ep, &json!({"type": "shutdown"}), Duration::from_secs(2))
        .expect("shutdown 往返失败");
    assert_eq!(bye["ok"], true);

    let exit = child.wait().expect("等待子进程退出失败");
    assert!(exit.success(), "待机守护进程退出码非零：{exit}");
    assert!(!sock.exists(), "退出后应清理 Unix 域套接字");

    let _ = fs::remove_dir_all(&root);
}
