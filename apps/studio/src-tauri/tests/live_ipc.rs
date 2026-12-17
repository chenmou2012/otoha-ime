#![cfg(unix)]
//! Studio 后端直连本地 `otoha-runtime` Unix Socket 的端到端测试。
//!
//! 许可证：GPL-3.0-or-later

use otoha_studio_lib::ctl;
use serde_json::json;
use std::{
    fs,
    os::unix::fs::symlink,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

#[test]
fn studio_direct_socket_end_to_end_against_real_runtime() {
    let Ok(model) = std::env::var("OTOHA_TEST_MODEL") else {
        return;
    };
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let runtime = manifest_dir.join("../../../target/release/otoha-runtime");
    if !runtime.is_file() {
        return;
    }

    let dir = PathBuf::from(format!("/tmp/otoha-studio-e2e-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let models_dir = dir.join("models");
    fs::create_dir_all(&models_dir).unwrap();
    let m1 = models_dir.join("model-primary");
    let m2 = models_dir.join("model-alt");
    symlink(&model, &m1).unwrap();
    symlink(&model, &m2).unwrap();

    let sock = dir.join("worker.sock");
    let cfg = dir.join("config.json");
    let stats = dir.join("stats.sqlite3");
    let phrases_file = dir.join("user_phrases.json");
    let keymap_file = dir.join("custom_double_pinyin.json");
    let mut child = Command::new(&runtime)
        .args(["serve", m1.to_str().unwrap(), sock.to_str().unwrap()])
        .env("OTOHA_CONFIG_PATH", &cfg)
        .env("OTOHA_STATS_PATH", &stats)
        .env("OTOHA_USER_PHRASES_PATH", &phrases_file)
        .env("OTOHA_CUSTOM_KEYMAP_PATH", &keymap_file)
        .env("OTOHA_MODELS_DIR", &models_dir)
        .env("OTOHA_NO_SYSTEM_MODELS", "1")
        .env("OTOHA_DISABLE_BG_POLLER", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    for _ in 0..50 {
        if sock.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(sock.exists(), "worker socket did not come up");

    let ep = sock.to_str().unwrap();

    let snap = ctl::rpc_at_blocking(
        ep,
        &json!({"type": "get_studio_snapshot", "tray": false}),
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(snap["runtime_online"], true);
    assert_eq!(snap["status"]["model_ready"], true);

    let upd = ctl::rpc_at_blocking(
        ep,
        &json!({
            "type": "update_config",
            "patch": {
                "beam_width": 4,
                "max_word_candidates": 3,
                "excluded_apps": ["keepassxc"]
            }
        }),
        Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(upd["ok"], true);
    assert_eq!(upd["config"]["beam_width"], 4);

    let sw = ctl::rpc_at_blocking(
        ep,
        &json!({"type": "switch_model", "model_id": "model-alt"}),
        Duration::from_secs(15),
    )
    .unwrap();
    assert_eq!(sw["ok"], true);
    assert_eq!(sw["model_id"], "model-alt");

    let _ = ctl::rpc_at_blocking(ep, &json!({"type": "shutdown"}), Duration::from_secs(3));
    let _ = child.wait();
    let _ = fs::remove_dir_all(&dir);
}
