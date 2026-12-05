//! `otohactl` 二进制端到端契约测试：错误码、退出码、离线配置、文件锁冲突与聚合快照。
//!
//! 许可证：GPL-3.0-or-later

use serde_json::Value;
#[cfg(unix)]
use serde_json::json;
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
    let short_id = &uuid::Uuid::new_v4().simple().to_string()[..8];
    // macOS 下 `std::env::temp_dir()` 指向较长的 `/var/folders/...`，Unix 套接字路径易超过 104 字节 SUN_LEN 上限，
    // 因此在 Unix 平台固定使用 `/tmp` 下的短目录名以保证跨平台兼容。
    #[cfg(unix)]
    let base = PathBuf::from("/tmp");
    #[cfg(not(unix))]
    let base = std::env::temp_dir();
    let dir = base.join(format!("otoha-e2e-{tag}-{short_id}"));
    let cfg = dir.join("config/config.json");
    let state = dir.join("state");
    let cache = dir.join("cache");
    let sock = dir.join("m.sock").to_string_lossy().into_owned();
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
    let learning_db = state.join("user_learning.db");
    let stats_db = state.join("stats.sqlite3");
    let mut cmd = Command::new(otohactl_bin());
    cmd.env("OTOHA_CONFIG_PATH", cfg)
        .env("OTOHA_STATE_DIR", state)
        .env("OTOHA_CACHE_DIR", cache)
        .env("OTOHA_LEARNING_DB_PATH", &learning_db)
        .env("OTOHA_STATS_PATH", &stats_db)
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

#[test]
fn privacy_and_learning_cli_offline_e2e() {
    let (dir, cfg, state, cache, sock) = new_sandbox("learning-cli");
    fs::create_dir_all(&state).unwrap();

    // 1. 初始状态：默认开启学习、关闭隐私模式
    let (code, stdout, _) = run_ctl(&cfg, &state, &cache, &sock, &["privacy", "status", "--json"], None);
    assert_eq!(code, 0, "privacy status 应成功，stdout={stdout}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["privacy_mode"], false);
    assert_eq!(v["learning_enabled"], true);

    // 2. 在沙箱预置一个真实 SQLite user_learning.db 和 stats.sqlite3 以验证离线列表、遗忘、隐私阻断与物理清除
    let db_path = state.join("user_learning.db");
    let stats_path = state.join("stats.sqlite3");
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE learned_phrases (
                pinyin_key TEXT NOT NULL,
                word TEXT NOT NULL,
                abbr_key TEXT NOT NULL,
                explicit_count INTEGER NOT NULL DEFAULT 0,
                default_count INTEGER NOT NULL DEFAULT 0,
                origin TEXT NOT NULL DEFAULT 'pick',
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (pinyin_key, word)
            );
            CREATE TABLE personal_bigrams (
                prev_word TEXT NOT NULL,
                word TEXT NOT NULL,
                count INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (prev_word, word)
            ) WITHOUT ROWID;
            CREATE TABLE forgotten_tombstones (
                pinyin_key TEXT NOT NULL,
                word TEXT NOT NULL,
                forgotten_at INTEGER NOT NULL,
                PRIMARY KEY (pinyin_key, word)
            );
            INSERT INTO learned_phrases VALUES ('yin yu', '音羽', 'yy', 3, 1, 'segment', 100, 200);
            INSERT INTO learned_phrases VALUES ('xing he', '星河', 'xh', 2, 0, 'pick', 100, 180);",
        )
        .unwrap();
    }
    fs::write(&stats_path, b"dummy-stats").unwrap();

    // 3. 离线列出已学习词条
    let (code, stdout, _) = run_ctl(&cfg, &state, &cache, &sock, &["learning", "list", "--json"], None);
    assert_eq!(code, 0, "learning list 应成功，stdout={stdout}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["privacy_mode"], false);
    assert_eq!(v["total"], 2);
    assert_eq!(v["entries"][0]["word"], "音羽");

    // 4. 开启隐私模式后，离线 learning list 也不得泄露词条
    let (code, stdout, _) = run_ctl(&cfg, &state, &cache, &sock, &["privacy", "on", "--json"], None);
    assert_eq!(code, 0, "privacy on 应成功，stdout={stdout}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["privacy_mode"], true);

    let (code, stdout, _) = run_ctl(&cfg, &state, &cache, &sock, &["learning", "status", "--json"], None);
    assert_eq!(code, 0, "隐私模式下 learning status 应成功且返回 0 计数，stdout={stdout}");
    let st_priv: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(st_priv["status"]["privacy_mode"], true);
    assert_eq!(st_priv["status"]["phrase_count"], 0);
    assert_eq!(st_priv["status"]["active_count"], 0);

    let (code, stdout, _) = run_ctl(&cfg, &state, &cache, &sock, &["learning", "list", "--json"], None);
    assert_eq!(code, 0, "隐私模式下 learning list 应成功并返回空列表，stdout={stdout}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["privacy_mode"], true);
    assert_eq!(v["total"], 0);
    assert!(v["entries"].as_array().unwrap().is_empty());

    // 验证 config set 支持 privacy_mode 与 learning_enabled
    let (code, _, _) = run_ctl(&cfg, &state, &cache, &sock, &["config", "set", "learning_enabled", "false", "--json"], None);
    assert_eq!(code, 0, "config set learning_enabled 应成功");
    let (code, _, _) = run_ctl(&cfg, &state, &cache, &sock, &["config", "set", "learning_enabled", "true", "--json"], None);
    assert_eq!(code, 0, "config set learning_enabled 恢复应成功");
    assert_eq!(
        otoha_ctl::paths::default_stats_db_path()
            .file_name()
            .and_then(|n| n.to_str()),
        Some("stats.sqlite3")
    );

    // 5. 关闭隐私模式后恢复可见，并验证单条遗忘
    let (code, _, _) = run_ctl(&cfg, &state, &cache, &sock, &["privacy", "off", "--json"], None);
    assert_eq!(code, 0);
    let (code, stdout, _) = run_ctl(
        &cfg,
        &state,
        &cache,
        &sock,
        &["learning", "forget", "yin'yu", "音羽", "--json"],
        None,
    );
    assert_eq!(code, 0, "learning forget 应成功，stdout={stdout}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["removed"], true);

    let (code, stdout, _) = run_ctl(&cfg, &state, &cache, &sock, &["learning", "list", "--json"], None);
    assert_eq!(code, 0);
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["total"], 1);
    assert_eq!(v["entries"][0]["word"], "星河");

    // 6. 物理清除（默认保留 stats.sqlite3，带 --include-stats 则一并清除）
    let (code, stdout, _) = run_ctl(
        &cfg,
        &state,
        &cache,
        &sock,
        &["learning", "clear", "--yes", "--json"],
        None,
    );
    assert_eq!(code, 0, "learning clear 应成功，stdout={stdout}");
    assert!(!db_path.exists(), "清除后 user_learning.db 必须物理删除");
    assert!(stats_path.exists(), "未带 --include-stats 时应保留 stats.sqlite3");

    let (code, _, _) = run_ctl(
        &cfg,
        &state,
        &cache,
        &sock,
        &["learning", "clear", "--include-stats", "--yes", "--json"],
        None,
    );
    assert_eq!(code, 0);
    assert!(!stats_path.exists(), "带 --include-stats 时应物理清除 stats.sqlite3");

    // 7. 停用/启用习惯学习
    let (code, stdout, _) = run_ctl(&cfg, &state, &cache, &sock, &["learning", "disable", "--json"], None);
    assert_eq!(code, 0);
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["learning_enabled"], false);
    let (code, stdout, _) = run_ctl(&cfg, &state, &cache, &sock, &["learning", "enable", "--json"], None);
    assert_eq!(code, 0);
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["learning_enabled"], true);

    // 8. 按应用初始中英文模式：set / list / reset
    let (code, stdout, _) = run_ctl(
        &cfg,
        &state,
        &cache,
        &sock,
        &["learning", "app-modes", "set", "alacritty", "en", "--json"],
        None,
    );
    assert_eq!(code, 0, "app-modes set 应成功，stdout={stdout}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["mode"], "en");

    let (code, stdout, _) = run_ctl(
        &cfg,
        &state,
        &cache,
        &sock,
        &["learning", "app-modes", "list", "--json"],
        None,
    );
    assert_eq!(code, 0, "app-modes list 应成功，stdout={stdout}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["ok"], true);
    let arr = v["entries"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["app"], "alacritty");
    assert_eq!(arr[0]["override_mode"], "en");
    assert_eq!(arr[0]["effective_mode"], "en");

    let (code, stdout, _) = run_ctl(
        &cfg,
        &state,
        &cache,
        &sock,
        &["learning", "app-modes", "set", "alacritty", "auto", "--json"],
        None,
    );
    assert_eq!(code, 0, "app-modes set auto 应成功，stdout={stdout}");
    let (code, stdout, _) = run_ctl(
        &cfg,
        &state,
        &cache,
        &sock,
        &["learning", "app-modes", "list", "--json"],
        None,
    );
    assert_eq!(code, 0);
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert!(v["entries"].as_array().unwrap().is_empty());

    let (code, stdout, _) = run_ctl(
        &cfg,
        &state,
        &cache,
        &sock,
        &["learning", "app-modes", "reset", "--json"],
        None,
    );
    assert_eq!(code, 0, "app-modes reset 应成功，stdout={stdout}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn serve_stdio_reuses_single_process_and_exits_cleanly_on_eof() {
    let (dir, cfg, state, cache, sock) = new_sandbox("serve-stdio");
    fs::create_dir_all(&state).unwrap();

    let payload = [
        r#"{"id":1,"argv":["config","get"]}"#,
        r#"{"id":2,"argv":["config","patch","--stdin"],"stdin_json":{"beam_width":4}}"#,
        r#"{"id":3,"argv":["config","get","beam_width"]}"#,
        r#"{"id":4,"argv":["serve-stdio"]}"#,
        r#"{"id":5,"argv":["unknown-cmd"]}"#,
    ]
    .join("\n")
        + "\n";

    let (code, stdout, stderr) = run_ctl(
        &cfg,
        &state,
        &cache,
        &sock,
        &["serve-stdio"],
        Some(&payload),
    );
    assert_eq!(code, 0, "serve-stdio 遇到 EOF 应优雅退出 0，stderr={stderr}");
    let lines: Vec<Value> = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 5, "应逐条返回 5 行响应，实际 stdout={stdout}");

    assert_eq!(lines[0]["id"], 1);
    assert_eq!(lines[0]["ok"], true);
    assert!(lines[0]["data"]["config"].is_object());

    assert_eq!(lines[1]["id"], 2);
    assert_eq!(lines[1]["ok"], true);
    assert_eq!(lines[1]["data"]["config"]["beam_width"], 4);

    assert_eq!(lines[2]["id"], 3);
    assert_eq!(lines[2]["ok"], true);
    assert_eq!(lines[2]["data"]["value"], 4);

    assert_eq!(lines[3]["id"], 4);
    assert_eq!(lines[3]["ok"], false);
    assert_eq!(lines[3]["code"], "INVALID_ARGUMENT");

    assert_eq!(lines[4]["id"], 5);
    assert_eq!(lines[4]["ok"], false);
    assert_eq!(lines[4]["code"], "INVALID_ARGUMENT");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn trace_validate_key_stdin_rejects_oversized_payload() {
    let (dir, cfg, state, cache, sock) = new_sandbox("stdin-limit");
    fs::create_dir_all(&state).unwrap();

    // 构造超过 256 KiB 上限的标准输入载荷，确认 CLI 直接拒绝而非静默截断。
    let oversized = "A".repeat(256 * 1024 + 16);
    let (code, stdout, _) = run_ctl(
        &cfg,
        &state,
        &cache,
        &sock,
        &["trace", "validate-key", "--stdin", "--json"],
        Some(&oversized),
    );
    assert_eq!(code, 2, "超限标准输入应返回 INVALID_ARGUMENT(2)，stdout={stdout}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["code"], "INVALID_ARGUMENT");

    let _ = fs::remove_dir_all(&dir);
}
