//! `otohactl` 二进制端到端契约测试：错误码、退出码、离线配置、文件锁冲突与聚合快照。
//!
//! 许可证：GPL-3.0-or-later

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};

fn otohactl_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_otohactl"))
}

fn new_sandbox(tag: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("otohactl-e2e-{tag}-{}", uuid::Uuid::new_v4()));
    let cfg = dir.join("config/config.json");
    let state = dir.join("state");
    let cache = dir.join("cache");
    let sock = dir.join("mock.sock").to_string_lossy().into_owned();
    (dir, cfg, state, cache, sock)
}

fn run_ctl(
    cfg: &PathBuf,
    state: &PathBuf,
    cache: &PathBuf,
    sock: &str,
    args: &[&str],
    stdin_body: Option<&str>,
) -> (i32, String, String) {
    let mut cmd = Command::new(otohactl_bin());
    cmd.env("OTOHA_CONFIG_PATH", cfg)
        .env("OTOHA_STATE_DIR", state)
        .env("OTOHA_CACHE_DIR", cache)
        .env("OTOHA_NO_NOTIFY", "1")
        .env("OTOHA_NO_AUTOSTART", "1")
        .arg("--endpoint")
        .arg(sock)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin_body.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd.spawn().expect("拉起 otohactl 失败");
    if let Some(body) = stdin_body {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(body.as_bytes())
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn offline_status_returns_stable_error_code_and_tick_exits_zero() {
    let (dir, cfg, state, cache, sock) = new_sandbox("offline");

    // 1. 引擎离线时 status --json 返回稳定错误码 RUNTIME_OFFLINE 与退出码 3
    let (code, stdout, _) = run_ctl(&cfg, &state, &cache, &sock, &["status", "--json"], None);
    assert_eq!(code, 3, "离线 status 退出码应为 3，stdout={stdout}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["code"], "RUNTIME_OFFLINE");

    // 2. 未授权状态下 update tick --json 零联网快速退出 0，且统一输出 skipped/reason/skipped_no_consent
    let (code, stdout, _) = run_ctl(&cfg, &state, &cache, &sock, &["update", "tick", "--json"], None);
    assert_eq!(code, 0, "未授权 update tick 退出码应为 0，stdout={stdout}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["skipped"], true);
    assert_eq!(v["reason"], "no_consent");
    assert_eq!(v["skipped_no_consent"], true);

    // 2b. 非法方案名与非法短语 JSON 应直接返回 INVALID_ARGUMENT (2)，不得转发至离线 IPC 超时
    let (code_bad_scheme, stdout_bad_scheme, _) = run_ctl(
        &cfg,
        &state,
        &cache,
        &sock,
        &["scheme", "use", "nonexistent_scheme", "--json"],
        None,
    );
    assert_eq!(code_bad_scheme, 2, "非法方案应返回退出码 2，stdout={stdout_bad_scheme}");
    let (code_bad_ph, stdout_bad_ph, _) = run_ctl(
        &cfg,
        &state,
        &cache,
        &sock,
        &["phrases", "save", "--stdin", "--json"],
        Some(r#"{"bad":123}"#),
    );
    assert_eq!(code_bad_ph, 2, "非法短语 JSON 应返回退出码 2，stdout={stdout_bad_ph}");

    // 3. 离线经 --stdin 修改主配置，自动写入 config.json::updater
    let (code, stdout, _) = run_ctl(
        &cfg,
        &state,
        &cache,
        &sock,
        &["config", "patch", "--stdin", "--json"],
        Some(r#"{"beam_width":6,"updater":{"consent_decided":true,"update_check_enabled":true}}"#),
    );
    assert_eq!(code, 0, "离线 config patch 应成功，stdout={stdout}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["config"]["beam_width"], 6);
    assert_eq!(v["config"]["updater"]["consent_decided"], true);
    assert_eq!(v["config"]["updater"]["update_check_enabled"], true);

    // 4. 持有 update-task.lock 时，手动 update run 返回 TASK_BUSY(4)，定时 update tick 静默退出 0
    let state_file = state.join("updater_state.json");
    let _task_guard = otoha_ctl::lock::try_lock_update_task(&state_file)
        .unwrap()
        .expect("测试应成功抢占任务锁");
    let (code_run, stdout_run, _) = run_ctl(
        &cfg,
        &state,
        &cache,
        &sock,
        &["update", "run", "--force", "--json"],
        None,
    );
    assert_eq!(code_run, 4, "任务锁冲突时手动 update run 应返回退出码 4，stdout={stdout_run}");
    let vr: Value = serde_json::from_str(stdout_run.trim()).unwrap();
    assert_eq!(vr["code"], "TASK_BUSY");

    let (code_tick, stdout_tick, _) =
        run_ctl(&cfg, &state, &cache, &sock, &["update", "tick", "--json"], None);
    assert_eq!(code_tick, 0, "任务锁冲突时定时 tick 应静默退出 0，stdout={stdout_tick}");
    let vt: Value = serde_json::from_str(stdout_tick.trim()).unwrap();
    assert_eq!(vt["skipped"], true);
    assert_eq!(vt["reason"], "busy");
    assert_eq!(vt["skipped_busy"], true);

    drop(_task_guard);
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn snapshot_and_doctor_talk_to_mock_unix_runtime() {
    use std::{
        io::{BufRead, BufReader},
        os::unix::net::UnixListener,
        thread,
    };

    let (dir, cfg, state, cache, sock) = new_sandbox("snapshot");
    fs::create_dir_all(&dir).unwrap();
    let listener = UnixListener::bind(&sock).unwrap();

    // 持续处理 snapshot 与 doctor 期间的全部本地 IPC 请求，直到收到测试结束请求
    let handle = thread::spawn(move || {
        loop {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut line = String::new();
            if BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .is_err()
                || line.trim().is_empty()
            {
                continue;
            }
            let req: Value = serde_json::from_str(&line).unwrap();
            let typ = req["type"].as_str().unwrap_or("");
            if typ == "shutdown" {
                let _ = writeln!(stream, r#"{{"ok":true}}"#);
                break;
            }
            let reply = match typ {
                "status" => json!({
                    "type": "status",
                    "model_ready": true,
                    "enabled": true,
                    "model_id": "otoha-20261202y",
                    "input_scheme": "flypy",
                    "runtime_version": "0.4.1"
                }),
                "list_models" => json!({"type": "models", "ok": true, "models": []}),
                "get_config" => json!({"type": "config", "ok": true, "config_version": 1, "config": {}}),
                "list_schemes" => json!({"type": "schemes", "ok": true, "schemes": []}),
                "diagnostics" => json!({"type": "diagnostics", "ok": true, "checks": [{"id":"model","title":"模型","status":"ok","detail":"就绪","hint":""}]}),
                _ => json!({"ok": false}),
            };
            let _ = writeln!(stream, "{reply}");
        }
    });

    let (code, stdout, _) = run_ctl(&cfg, &state, &cache, &sock, &["snapshot", "--json"], None);
    assert_eq!(code, 0, "snapshot --json 应成功，stdout={stdout}");
    let snap: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(snap["ok"], true);
    assert_eq!(snap["runtime_online"], true);
    assert_eq!(snap["status"]["model_id"], "otoha-20261202y");
    assert!(snap["updater"]["settings"].is_object());
    assert!(snap["service"]["manager"].is_string());

    let (code, stdout, _) = run_ctl(&cfg, &state, &cache, &sock, &["doctor", "--json"], None);
    assert_eq!(code, 0, "doctor --json 应成功，stdout={stdout}");
    let doc: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(doc["runtime_online"], true);
    let checks = doc["checks"].as_array().unwrap();
    assert!(checks.iter().all(|c| c["title"].as_str().is_some_and(|t| !t.is_empty())), "{checks:?}");
    assert!(doc["checks"].as_array().unwrap().len() >= 3);

    let _ = otoha_ctl::ipc::shutdown_worker(&sock);
    handle.join().unwrap();
    let _ = fs::remove_dir_all(&dir);
}
