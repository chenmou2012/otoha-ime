//! Otoha Studio 与 `otoha-runtime` 通信的本地 IPC 轻量包装（复用 `otoha-protocol`）。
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixListener,
        thread,
    };

    #[test]
    fn roundtrip_talks_to_local_unix_socket() {
        let dir = std::env::temp_dir().join(format!("otoha-studio-ipc-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let sock = dir.join("mock.sock");
        let _ = fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).unwrap();
        let handle = thread::spawn(move || {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(stream.try_clone().unwrap())
                    .read_line(&mut line)
                    .unwrap();
                let req: Value = serde_json::from_str(&line).unwrap();
                let reply = match req["type"].as_str().unwrap_or("") {
                    "status" => json!({"type":"status","model_ready":true,"enabled":true}),
                    "update_config" => json!({"type":"config","ok":true,"config_version":2}),
                    "get_stats" => json!({"type":"stats","report":{"range":"today"}}),
                    "list_schemes" => json!({"type":"schemes","ok":true,"schemes":[]}),
                    _ => json!({"ok":false}),
                };
                writeln!(stream, "{reply}").unwrap();
            }
        });

        let ep = sock.to_str().unwrap();
        assert_eq!(get_status(ep).unwrap()["model_ready"], true);
        assert_eq!(
            update_config(ep, json!({"beam_width": 4})).unwrap()["config_version"],
            2
        );
        assert_eq!(get_stats(ep, "today").unwrap()["report"]["range"], "today");
        assert_eq!(list_schemes(ep).unwrap()["ok"], true);

        handle.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }
}
