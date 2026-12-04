//! 与本地 `otoha-runtime` 守护进程通信的轻量 IPC 客户端封装。
//!
//! 许可证：GPL-3.0-or-later

use anyhow::Result;
use serde_json::{Value, json};
use std::time::Duration;

pub use otoha_protocol::client::{client_roundtrip as roundtrip, default_endpoint};

pub fn get_status(endpoint: &str) -> Result<Value> {
    roundtrip(endpoint, &json!({"type": "status"}), Duration::from_secs(2))
}

pub fn get_config(endpoint: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "get_config"}),
        Duration::from_secs(2),
    )
}

pub fn update_config(endpoint: &str, patch: Value) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "update_config", "patch": patch}),
        Duration::from_secs(2),
    )
}

pub fn list_models(endpoint: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "list_models"}),
        Duration::from_secs(2),
    )
}

pub fn switch_model(endpoint: &str, model_id: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "switch_model", "model_id": model_id}),
        Duration::from_secs(15),
    )
}

pub fn import_model(endpoint: &str, source_path: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "import_model", "source_path": source_path}),
        Duration::from_secs(30),
    )
}

pub fn list_schemes(endpoint: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "list_schemes"}),
        Duration::from_secs(2),
    )
}

pub fn get_custom_keymap(endpoint: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "get_custom_keymap"}),
        Duration::from_secs(2),
    )
}

pub fn save_custom_keymap(endpoint: &str, keymap: Value) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "save_custom_keymap", "keymap": keymap}),
        Duration::from_secs(2),
    )
}

pub fn get_user_phrases(endpoint: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "get_user_phrases"}),
        Duration::from_secs(2),
    )
}

pub fn save_user_phrases(endpoint: &str, phrases: Value) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "save_user_phrases", "phrases": phrases}),
        Duration::from_secs(2),
    )
}

pub fn import_user_phrases(endpoint: &str, raw_text: &str, merge: bool) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "import_user_phrases", "raw_text": raw_text, "merge": merge}),
        Duration::from_secs(5),
    )
}

pub fn get_stats(endpoint: &str, range: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "get_stats", "range": range}),
        Duration::from_secs(2),
    )
}

pub fn export_stats(endpoint: &str, range: &str, format: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "export_stats", "range": range, "format": format}),
        Duration::from_secs(5),
    )
}

pub fn reset_stats(endpoint: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "reset_stats"}),
        Duration::from_secs(2),
    )
}

pub fn get_learning_status(endpoint: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "get_learning_status"}),
        Duration::from_secs(2),
    )
}

pub fn list_learned_entries(
    endpoint: &str,
    query: Option<&str>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({
            "type": "list_learned_entries",
            "query": query,
            "limit": limit,
            "offset": offset,
        }),
        Duration::from_secs(3),
    )
}

pub fn forget_learned_entry(endpoint: &str, pinyin_key: &str, word: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({
            "type": "forget_learned_entry",
            "pinyin_key": pinyin_key,
            "word": word,
        }),
        Duration::from_secs(3),
    )
}

pub fn clear_learning(endpoint: &str, include_stats: bool) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({
            "type": "clear_learning",
            "include_stats": include_stats,
        }),
        Duration::from_secs(5),
    )
}

pub fn list_app_modes(endpoint: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({ "type": "list_app_modes" }),
        Duration::from_secs(2),
    )
}

pub fn reset_app_mode(endpoint: &str, app: Option<&str>) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({ "type": "reset_app_mode", "app": app }),
        Duration::from_secs(3),
    )
}

pub fn run_diagnostics(endpoint: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "diagnostics"}),
        Duration::from_secs(5),
    )
}

pub fn shutdown_worker(endpoint: &str) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "shutdown"}),
        Duration::from_secs(3),
    )
}

/// 通过本地 IPC 探测当前活跃模型 ID 与运行时版本（离线时回退为内置版本）。
pub fn query_runtime_identity(endpoint: &str) -> (bool, String, String) {
    match get_status(endpoint) {
        Ok(st) => {
            let mid = st["model_id"].as_str().unwrap_or("").to_owned();
            let rt_ver = st["runtime_version"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(env!("CARGO_PKG_VERSION"))
                .to_owned();
            (true, mid, rt_ver)
        }
        Err(_) => (false, String::new(), env!("CARGO_PKG_VERSION").to_owned()),
    }
}
