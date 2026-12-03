#![cfg(unix)]
use otoha_studio_lib::ipc;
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
fn studio_ipc_end_to_end_against_real_runtime() {
    let Ok(model) = std::env::var("OTOHA_TEST_MODEL") else {
        return;
    };
    let runtime = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../target/release/otoha-runtime");
    if !runtime.is_file() {
        return;
    }

    let dir = std::env::temp_dir().join(format!("otoha-studio-e2e-{}", std::process::id()));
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

    let st = ipc::get_status(ep).unwrap();
    assert_eq!(st["model_ready"], true);
    assert!(!st["model_id"].as_str().unwrap_or("").is_empty());
    assert_eq!(st["enabled"], true);

    let upd = ipc::update_config(
        ep,
        json!({
            "beam_width": 4,
            "max_word_candidates": 3,
            "excluded_apps": ["keepassxc"]
        }),
    )
    .unwrap();
    assert_eq!(upd["ok"], true);
    assert_eq!(upd["config"]["beam_width"], 4);
    assert_eq!(upd["config"]["excluded_apps"], json!(["keepassxc"]));

    let cfg_now = ipc::get_config(ep).unwrap();
    assert_eq!(cfg_now["config"]["max_word_candidates"], 3);

    let list = ipc::list_models(ep).unwrap();
    let models_arr = list["models"].as_array().unwrap();
    assert!(
        models_arr.iter().any(|m| m["id"] == "model-primary")
            && models_arr.iter().any(|m| m["id"] == "model-alt"),
        "models_dir 中的两个测试模型均应被扫描到: {list}"
    );

    let sw = ipc::switch_model(ep, "model-alt").unwrap();
    assert_eq!(sw["ok"], true);
    assert_eq!(sw["model_id"], "model-alt");

    let stats_rep = ipc::get_stats(ep, "today").unwrap();
    assert_eq!(stats_rep["report"]["range"], "today");

    let exported = ipc::export_stats(ep, "today", "json").unwrap();
    assert_eq!(exported["ok"], true);
    assert!(exported["content"].as_str().unwrap_or("").contains("overview"));

    let schemes = ipc::list_schemes(ep).unwrap();
    assert_eq!(schemes["ok"], true);
    assert_eq!(schemes["schemes"].as_array().unwrap().len(), 9);

    let phrases = ipc::save_user_phrases(
        ep,
        json!([
            {
                "id": "t1",
                "code": "yx",
                "text": "test@example.com",
                "weight": 100,
                "scheme_filter": "all",
                "enabled": true
            }
        ]),
    )
    .unwrap();
    assert_eq!(phrases["ok"], true);
    let got_phrases = ipc::get_user_phrases(ep).unwrap();
    assert_eq!(got_phrases["phrases"].as_array().unwrap().len(), 1);

    let diag = ipc::run_diagnostics(ep).unwrap();
    assert!(!diag["checks"].as_array().unwrap().is_empty());

    let reset = ipc::reset_stats(ep).unwrap();
    assert_eq!(reset["ok"], true);

    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_dir_all(&dir);
}
