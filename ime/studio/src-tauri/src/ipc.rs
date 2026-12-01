//! 与 `otoha-runtime` 通信的跨平台本地 IPC 客户端（Linux/macOS UDS，Windows Named Pipe）。
//!
//! 许可证：GPL-3.0-or-later

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::time::Duration;

pub fn default_endpoint() -> String {
    #[cfg(unix)]
    {
        if let Ok(p) = std::env::var("OTOHA_WORKER_SOCKET")
            && !p.is_empty()
        {
            return p;
        }
        let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
        format!("{runtime}/otoha/worker.sock")
    }
    #[cfg(windows)]
    {
        if let Ok(p) = std::env::var("OTOHA_WORKER_PIPE")
            && !p.is_empty()
        {
            return p;
        }
        r"\\.\pipe\otoha-worker".to_owned()
    }
}

#[cfg(unix)]
pub fn roundtrip(endpoint: &str, req: &Value, timeout: Duration) -> Result<Value> {
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixStream,
    };
    let mut stream = UnixStream::connect(endpoint)
        .with_context(|| format!("无法连接到 OtohaRuntime（{endpoint}）"))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    writeln!(stream, "{req}")?;
    stream.flush()?;
    let mut line = String::new();
    let n = BufReader::new(stream).read_line(&mut line)?;
    anyhow::ensure!(n > 0, "OtohaRuntime 关闭了连接");
    Ok(serde_json::from_str(&line)?)
}

#[cfg(windows)]
pub fn roundtrip(endpoint: &str, req: &Value, timeout: Duration) -> Result<Value> {
    use std::{
        fs::OpenOptions,
        io::{BufRead, BufReader, Write},
        thread,
        time::Instant,
    };
    const ERROR_PIPE_BUSY: i32 = 231;
    let deadline = Instant::now() + timeout;
    let mut file = loop {
        match OpenOptions::new().read(true).write(true).open(endpoint) {
            Ok(f) => break f,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(e) => {
                return Err(e).with_context(|| format!("无法连接到 OtohaRuntime（{endpoint}）"));
            }
        }
    };
    writeln!(file, "{req}")?;
    file.flush()?;
    let mut line = String::new();
    let n = BufReader::new(file).read_line(&mut line)?;
    anyhow::ensure!(n > 0, "OtohaRuntime 关闭了连接");
    Ok(serde_json::from_str(&line)?)
}

pub fn get_status(endpoint: &str) -> Result<Value> {
    roundtrip(endpoint, &json!({"type": "status"}), Duration::from_secs(2))
}

pub fn get_config(endpoint: &str) -> Result<Value> {
    roundtrip(endpoint, &json!({"type": "get_config"}), Duration::from_secs(2))
}

pub fn update_config(endpoint: &str, patch: Value) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "update_config", "patch": patch}),
        Duration::from_secs(2),
    )
}

pub fn list_models(endpoint: &str) -> Result<Value> {
    roundtrip(endpoint, &json!({"type": "list_models"}), Duration::from_secs(2))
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
    roundtrip(endpoint, &json!({"type": "list_schemes"}), Duration::from_secs(2))
}

pub fn get_custom_keymap(endpoint: &str) -> Result<Value> {
    roundtrip(endpoint, &json!({"type": "get_custom_keymap"}), Duration::from_secs(2))
}

pub fn save_custom_keymap(endpoint: &str, keymap: Value) -> Result<Value> {
    roundtrip(
        endpoint,
        &json!({"type": "save_custom_keymap", "keymap": keymap}),
        Duration::from_secs(2),
    )
}

pub fn get_user_phrases(endpoint: &str) -> Result<Value> {
    roundtrip(endpoint, &json!({"type": "get_user_phrases"}), Duration::from_secs(2))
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
    roundtrip(endpoint, &json!({"type": "reset_stats"}), Duration::from_secs(2))
}

pub fn run_diagnostics(endpoint: &str) -> Result<Value> {
    roundtrip(endpoint, &json!({"type": "diagnostics"}), Duration::from_secs(5))
}

pub fn shutdown_worker(endpoint: &str) -> Result<Value> {
    roundtrip(endpoint, &json!({"type": "shutdown"}), Duration::from_secs(3))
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
