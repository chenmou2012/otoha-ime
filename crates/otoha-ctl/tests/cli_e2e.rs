//! `otohactl` 薄型 CLI 端到端契约测试：稳定错误码/退出码、Unix Socket 直连、SAE 补丁命令与流式进度。
//!
//! 许可证：GPL-3.0-or-later

use serde_json::Value;
#[cfg(unix)]
use serde_json::json;
#[cfg(unix)]
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    thread,
};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

fn otohactl_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_otohactl"))
}

fn unique_sock_path(tag: &str) -> (PathBuf, String) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("otoha-ctl-{tag}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    #[cfg(unix)]
    let sock = dir.join("w.sock").to_string_lossy().into_owned();
    #[cfg(windows)]
    let sock = format!(r"\\.\pipe\otoha-ctl-test-{tag}-{}-{nanos}", std::process::id());
    (dir, sock)
}

fn run_ctl(sock: &str, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(otohactl_bin())
        .env("OTOHA_NO_NOTIFY", "1")
        .env("OTOHA_NO_AUTOSTART", "1")
        .arg("--socket")
        .arg(sock)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("拉起 otohactl 失败");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn offline_status_returns_runtime_offline_and_service_status_works() {
    let (dir, sock) = unique_sock_path("offline");

    let (code, stdout, _) = run_ctl(&sock, &["status", "--json"]);
    assert_eq!(code, 3, "离线 status 退出码应为 3，stdout={stdout}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["code"], "RUNTIME_OFFLINE");

    let (svc_code, svc_stdout, _) = run_ctl(&sock, &["service", "status", "--json"]);
    assert_eq!(svc_code, 0, "service status 应返回 0，stdout={svc_stdout}");
    let sv: Value = serde_json::from_str(svc_stdout.trim()).unwrap();
    assert_eq!(sv["ok"], true);
    assert_eq!(sv["service"]["platform"], std::env::consts::OS);
    assert_eq!(sv["service"]["runtime_online"], false);
    assert_eq!(sv["service"]["update_poll_interval_secs"], 21600);

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn mock_unix_socket_handles_sae_patch_stream_and_error_codes() {
    let (dir, sock) = unique_sock_path("mock");
    let listener = UnixListener::bind(&sock).unwrap();

    let server = thread::spawn(move || {
        for stream_res in listener.incoming().take(5) {
            let Ok(mut stream) = stream_res else {
                break;
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                continue;
            }
            let req: Value = serde_json::from_str(&line).unwrap();
            let ty = req["type"].as_str().unwrap_or("");
            match ty {
                "list_sae_patches" => {
                    let resp = json!({
                        "type": "sae_patches",
                        "ok": true,
                        "patches": [{
                            "patch_id": "yibu-tech",
                            "model_id": "otoha-v2-flash",
                            "patch_name": "yibu-tech",
                            "checkpoint_sha256": "a".repeat(64),
                            "source": "external",
                            "active": true,
                            "sites": ["dec_ctx_1"],
                            "total_features": 1,
                            "size_bytes": 3264,
                        }]
                    });
                    writeln!(stream, "{resp}").unwrap();
                }
                "activate_sae_patch" => {
                    let resp = json!({
                        "type": "activate_sae_patch",
                        "ok": true,
                        "model_id": req["model_id"],
                        "patch_id": req["patch_id"],
                        "active_patch_id": req["patch_id"],
                        "patches": [],
                    });
                    writeln!(stream, "{resp}").unwrap();
                }
                "updater_check_now" => {
                    let prog = json!({
                        "type": "progress",
                        "event": "progress",
                        "data": {
                            "kind": "model",
                            "target_id": "otoha-v2-flash",
                            "stage": "downloading",
                            "mirror_name": "r2",
                            "downloaded_bytes": 50,
                            "total_bytes": 100,
                            "percent": 50.0,
                            "message": "halfway"
                        }
                    });
                    writeln!(stream, "{prog}").unwrap();
                    let done = json!({
                        "type": "updater_check_now",
                        "ok": true,
                        "skipped_no_consent": false,
                        "skipped_no_endpoint": false,
                        "telemetry_sent": false,
                    });
                    writeln!(stream, "{done}").unwrap();
                }
                "updater_status" => {
                    let err = json!({
                        "type": "updater_status",
                        "ok": false,
                        "code": "CONSENT_REQUIRED",
                        "error": "尚未授权联网",
                    });
                    writeln!(stream, "{err}").unwrap();
                }
                _ => {
                    writeln!(stream, "{}", json!({"ok": true})).unwrap();
                }
            }
            stream.flush().unwrap();
        }
    });

    // 1. model patch list
    let (c1, out1, _) = run_ctl(&sock, &["model", "patch", "list", "--json"]);
    assert_eq!(c1, 0, "stdout={out1}");
    let v1: Value = serde_json::from_str(out1.trim()).unwrap();
    assert_eq!(v1["patches"][0]["patch_id"], "yibu-tech");

    // 2. model patch use
    let (c2, out2, _) = run_ctl(
        &sock,
        &[
            "model",
            "patch",
            "use",
            "yibu-tech",
            "--model",
            "otoha-v2-flash",
            "--json",
        ],
    );
    assert_eq!(c2, 0, "stdout={out2}");
    let v2: Value = serde_json::from_str(out2.trim()).unwrap();
    assert_eq!(v2["active_patch_id"], "yibu-tech");

    // 3. model patch disable
    let (c3, out3, _) = run_ctl(
        &sock,
        &[
            "model",
            "patch",
            "disable",
            "--model",
            "otoha-v2-flash",
            "--json",
        ],
    );
    assert_eq!(c3, 0, "stdout={out3}");
    let v3: Value = serde_json::from_str(out3.trim()).unwrap();
    assert!(v3["active_patch_id"].is_null());

    // 4. update check --json-stream
    let (c4, out4, _) = run_ctl(&sock, &["update", "check", "--json-stream"]);
    assert_eq!(c4, 0, "stdout={out4}");
    let lines: Vec<Value> = out4
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["event"], "progress");
    assert_eq!(lines[0]["data"]["percent"], 50.0);
    assert_eq!(lines[1]["event"], "result");
    assert_eq!(lines[1]["data"]["ok"], true);

    // 5. error code mapping CONSENT_REQUIRED -> 5
    let (c5, out5, _) = run_ctl(&sock, &["update", "status", "--json"]);
    assert_eq!(c5, 5, "stdout={out5}");
    let v5: Value = serde_json::from_str(out5.trim()).unwrap();
    assert_eq!(v5["code"], "CONSENT_REQUIRED");

    let _ = server.join();
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn app_mode_set_merges_overrides_trace_enable_uses_rfc3339_and_telemetry_checks_consent() {
    let (dir, sock) = unique_sock_path("regress");
    let listener = UnixListener::bind(&sock).unwrap();
    let pubkey_file = dir.join("pub.asc");
    fs::write(&pubkey_file, "-----BEGIN PGP PUBLIC KEY BLOCK-----\ntest\n-----END PGP PUBLIC KEY BLOCK-----\n").unwrap();

    let server = thread::spawn(move || {
        for stream_res in listener.incoming().take(5) {
            let Ok(mut stream) = stream_res else {
                break;
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                continue;
            }
            let req: Value = serde_json::from_str(&line).unwrap();
            let ty = req["type"].as_str().unwrap_or("");
            let resp = match ty {
                "get_config" => json!({
                    "type": "config",
                    "ok": true,
                    "config": {
                        "app_mode_overrides": {
                            "alacritty": "en"
                        }
                    }
                }),
                "update_config" => {
                    // 校验两种调用载荷都能直接反序列化为真实 ConfigPatch
                    let parsed: Result<otoha_protocol::types::ConfigPatch, _> =
                        serde_json::from_value(req["patch"].clone());
                    assert!(parsed.is_ok(), "patch 应符合 ConfigPatch schema: {req}");
                    json!({
                        "type": "config",
                        "ok": true,
                        "received_patch": req["patch"]
                    })
                }
                "validate_trace_public_key" => json!({
                    "type": "validate_trace_public_key",
                    "ok": true,
                    "key_info": {}
                }),
                "updater_update_settings" => json!({
                    "type": "updater_update_settings",
                    "ok": true,
                    "snapshot": {
                        "settings": {
                            "update_check_enabled": false,
                            "telemetry_enabled": false
                        }
                    }
                }),
                _ => json!({"ok": true}),
            };
            writeln!(stream, "{resp}").unwrap();
            stream.flush().unwrap();
        }
    });

    // 1. 非法模式在本地直接返回 INVALID_ARGUMENT (exit 2)
    let (c_bad, out_bad, _) = run_ctl(&sock, &["learning", "app-modes", "set", "firefox", "jp", "--json"]);
    assert_eq!(c_bad, 2, "stdout={out_bad}");
    assert_eq!(serde_json::from_str::<Value>(out_bad.trim()).unwrap()["code"], "INVALID_ARGUMENT");

    // 2. learning app-modes set 应保留已有 alacritty 覆盖，不覆盖清空
    let (c_app, out_app, _) = run_ctl(&sock, &["learning", "app-modes", "set", "firefox", "ZH", "--json"]);
    assert_eq!(c_app, 0, "stdout={out_app}");
    let v_app: Value = serde_json::from_str(out_app.trim()).unwrap();
    assert_eq!(v_app["received_patch"]["app_mode_overrides"]["alacritty"], "en");
    assert_eq!(v_app["received_patch"]["app_mode_overrides"]["firefox"], "zh");

    // 3. trace enable 必须发送 RFC3339 字符串 consented_at（能通过 ConfigPatch 反序列化）
    let (c_tr, out_tr, _) = run_ctl(
        &sock,
        &[
            "trace",
            "enable",
            "--pubkey-file",
            pubkey_file.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(c_tr, 0, "stdout={out_tr}");
    let v_tr: Value = serde_json::from_str(out_tr.trim()).unwrap();
    let ts = v_tr["received_patch"]["trace_capture"]["consented_at"]
        .as_str()
        .expect("consented_at 必须为 RFC3339 字符串");
    assert!(ts.ends_with('Z') && ts.contains('T'), "RFC3339 格式异常：{ts}");

    // 4. update_check_enabled=false 时 update telemetry enable 必须报错 CONSENT_REQUIRED (exit 5)
    let (c_tel, out_tel, _) = run_ctl(&sock, &["update", "telemetry", "enable", "--json"]);
    assert_eq!(c_tel, 5, "stdout={out_tel}");
    assert_eq!(
        serde_json::from_str::<Value>(out_tel.trim()).unwrap()["code"],
        "CONSENT_REQUIRED"
    );

    let _ = server.join();
    let _ = fs::remove_dir_all(&dir);
}
