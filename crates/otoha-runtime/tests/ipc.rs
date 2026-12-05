//! Unix 域套接字真实守护进程集成测试（使用独立临时运行时目录）。
#![cfg(unix)]
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
struct Worker(std::process::Child, std::path::PathBuf);
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = fs::remove_dir_all(&self.1);
    }
}
fn send(stream: &mut UnixStream, value: Value) {
    writeln!(stream, "{value}").unwrap();
}
fn receive(reader: &mut BufReader<UnixStream>) -> Value {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}
#[test]
fn real_worker_latest_request_protocol_error_and_peer_permissions() {
    let Ok(model) = std::env::var("OTOHA_TEST_MODEL") else {
        return;
    };
    let root = std::env::temp_dir().join(format!("otoha-ipc-test-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let socket = root.join("worker.sock");
    let config_path = root.join("config.json");
    let stats_path = root.join("stats.sqlite3");
    let learning_path = root.join("user_learning.db");
    let phrases_path = root.join("user_phrases.json");
    let keymap_path = root.join("custom_double_pinyin.json");
    let models_dir = std::path::Path::new(&model)
        .parent()
        .unwrap()
        .to_path_buf();
    let model_id = std::path::Path::new(&model)
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let child = Command::new(env!("CARGO_BIN_EXE_otoha-runtime"))
        .env("OTOHA_CONFIG_PATH", &config_path)
        .env("OTOHA_STATS_PATH", &stats_path)
        .env("OTOHA_LEARNING_DB_PATH", &learning_path)
        .env("OTOHA_USER_PHRASES_PATH", &phrases_path)
        .env("OTOHA_CUSTOM_KEYMAP_PATH", &keymap_path)
        .env("OTOHA_MODELS_DIR", &models_dir)
        .args(["serve", &model, socket.to_str().unwrap()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _guard = Worker(child, root.clone());
    let begin = Instant::now();
    while !socket.exists() {
        assert!(begin.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        fs::metadata(&socket).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let mut stream = UnixStream::connect(&socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    send(&mut stream, json!({"type":"status"}));
    let status = receive(&mut reader);
    assert_eq!(status["model_ready"], true);
    assert_eq!(status["enabled"], true);
    assert_eq!(status["partial_completion_enabled"], true);
    assert!(status.get("capture_ready").is_none());

    for request in 1..=40 {
        send(
            &mut stream,
            json!({"type":"predict","version":1,"session":1,"request":request,"pinyin":["ni","hao"],"spans":[{"start":0,"end":2},{"start":2,"end":5}]}),
        );
    }
    loop {
        let result = receive(&mut reader);
        if result["request"] == 40 {
            assert_eq!(result["hypotheses"][0]["text"], "你好");
            assert!(result["elapsed_ms"].as_f64().unwrap() < 300.);
            assert!(result["config"].is_object());
            break;
        }
    }

    // Prefix-constrained Beam-5 continuation test.
    send(
        &mut stream,
        json!({
            "type":"predict","version":1,"session":1,"request":405,
            "pinyin":["chu","fa","qian","qing","jian","cha"],
            "spans":[
                {"start":0,"end":3},{"start":3,"end":5},{"start":5,"end":9},
                {"start":9,"end":13},{"start":13,"end":17},{"start":17,"end":20}
            ],
            "prefix":"处罚前"
        }),
    );
    let pref_res = receive(&mut reader);
    assert_eq!(pref_res["request"], 405);
    assert!(pref_res["error"].is_null(), "prefix predict error: {pref_res}");
    let pref_hyps = pref_res["hypotheses"].as_array().unwrap();
    assert!(!pref_hyps.is_empty());
    for h in pref_hyps {
        let text = h["text"].as_str().unwrap();
        assert!(text.starts_with("处罚前"), "prefix not respected: {text}");
        assert_eq!(text.chars().count(), 6);
    }

    // Multi-path confidence-gated segmentation tests.
    send(
        &mut stream,
        json!({
            "type":"predict","version":1,"session":1,"request":406,
            "pinyin":["wo","qu","xian","wan"],
            "spans":[{"start":0,"end":2},{"start":2,"end":4},{"start":4,"end":8},{"start":8,"end":11}],
            "alternatives":[["wo","qu","xi","an","wan"]],
            "scheme":"otoha_rime_ice"
        }),
    );
    let xian_res = receive(&mut reader);
    assert_eq!(xian_res["request"], 406);
    assert!(xian_res["error"].is_null());
    assert_eq!(xian_res["hypotheses"][0]["text"], "我去西安玩");

    send(
        &mut stream,
        json!({
            "type":"predict","version":1,"session":1,"request":407,
            "pinyin":["wo","xian","zou","le"],
            "spans":[{"start":0,"end":2},{"start":2,"end":6},{"start":6,"end":9},{"start":9,"end":11}],
            "alternatives":[["wo","xi","an","zou","le"]]
        }),
    );
    let xianzou_res = receive(&mut reader);
    assert_eq!(xianzou_res["hypotheses"][0]["text"], "我先走了");
    assert_eq!(xianzou_res["hypotheses"][0]["path_index"], 0);

    send(
        &mut stream,
        json!({
            "type":"predict","version":1,"session":1,"request":408,
            "pinyin":["wo","hen","fang","an"],
            "spans":[{"start":0,"end":2},{"start":2,"end":5},{"start":5,"end":9},{"start":9,"end":11}],
            "alternatives":[["wo","hen","fan","gan"]]
        }),
    );
    let fangan_res = receive(&mut reader);
    assert_eq!(fangan_res["hypotheses"][0]["text"], "我很反感");
    assert_eq!(fangan_res["hypotheses"][0]["path_index"], 1);

    // Live config update + excluded_apps (privacy passthrough) vs stats_excluded_apps (stats-only).
    send(
        &mut stream,
        json!({"type":"update_config","patch":{"excluded_apps":["keepassxc"],"stats_excluded_apps":["wechat"],"beam_width":4,"partial_completion_enabled":false}}),
    );
    let cfg_res = receive(&mut reader);
    assert_eq!(cfg_res["ok"], true);
    assert_eq!(cfg_res["config"]["beam_width"], 4);
    assert_eq!(cfg_res["config"]["partial_completion_enabled"], false);
    assert_eq!(cfg_res["config"]["excluded_apps"][0], "keepassxc");
    assert_eq!(cfg_res["config"]["stats_excluded_apps"][0], "wechat");

    send(
        &mut stream,
        json!({
            "type":"predict","version":1,"session":1,"request":409,
            "pinyin":["ni","hao"],"spans":[{"start":0,"end":2},{"start":2,"end":5}],
            "app":"keepassxc"
        }),
    );
    let excl_res = receive(&mut reader);
    assert_eq!(excl_res["error"], "private");

    // 仅排除统计的应用（wechat）仍照常提供推理预测，绝不误判为隐私禁用
    send(
        &mut stream,
        json!({
            "type":"predict","version":1,"session":1,"request":4095,
            "pinyin":["ni","hao"],"spans":[{"start":0,"end":2},{"start":2,"end":5}],
            "app":"wechat"
        }),
    );
    let stats_only_res = receive(&mut reader);
    assert!(stats_only_res["error"].is_null());
    assert_eq!(stats_only_res["hypotheses"][0]["text"], "你好");

    // Privacy-safe typing stats + reset.
    send(
        &mut stream,
        json!({"type":"commit_stats","event":{"session":1,"chars":5,"syllables":5,"source":"otoha","candidate_index":0,"input_scheme":"otoha_rime_ice"}}),
    );
    send(
        &mut stream,
        json!({"type":"commit_stats","event":{"session":1,"chars":4,"syllables":4,"source":"otoha","candidate_index":0,"input_scheme":"otoha_rime_ice","app":"keepassxc"}}),
    );
    send(
        &mut stream,
        json!({"type":"commit_stats","event":{"session":1,"chars":6,"syllables":6,"source":"otoha","candidate_index":0,"input_scheme":"otoha_rime_ice","app":"wechat"}}),
    );
    send(&mut stream, json!({"type":"get_stats","range":"today"}));
    let stats_res = receive(&mut reader);
    assert_eq!(stats_res["report"]["overview"]["commits_total"], 1);
    assert_eq!(stats_res["report"]["overview"]["chars_total"], 5);
    assert_eq!(stats_res["report"]["sources"]["otoha_top1"], 1);

    send(&mut stream, json!({"type":"reset_stats"}));
    assert_eq!(receive(&mut reader)["ok"], true);
    send(&mut stream, json!({"type":"get_stats","range":"all"}));
    assert_eq!(receive(&mut reader)["report"]["overview"]["commits_total"], 0);

    // List models & hot reload active model in-place without restarting worker.
    send(&mut stream, json!({"type":"list_models"}));
    let models_res = receive(&mut reader);
    assert!(models_res["models"].as_array().unwrap().iter().any(|m| m["id"] == model_id));
    send(&mut stream, json!({"type":"switch_model","model_id":model_id}));
    let sw_res = receive(&mut reader);
    assert_eq!(sw_res["ok"], true, "switch_model failed: {sw_res}");
    send(
        &mut stream,
        json!({"type":"predict","version":1,"session":1,"request":410,"pinyin":["ni","hao"],"spans":[{"start":0,"end":2},{"start":2,"end":5}]}),
    );
    assert_eq!(receive(&mut reader)["hypotheses"][0]["text"], "你好");

    // 大体积用户短语批量保存（> 64 KiB）应正常处理，不被旧 64 KiB 行上限截断。
    let big_phrases: Vec<serde_json::Value> = (0..1200)
        .map(|i| {
            json!({
                "id": format!("bulk_{i}"),
                "code": format!("k{i:04}"),
                "text": format!("批量短语条目_{i:04}"),
                "weight": 100,
                "scheme_filter": "all",
                "enabled": true
            })
        })
        .collect();
    send(
        &mut stream,
        json!({"type":"save_user_phrases","phrases":big_phrases}),
    );
    let bulk_res = receive(&mut reader);
    assert_eq!(bulk_res["ok"], true, "大批量短语保存失败: {bulk_res}");
    assert_eq!(bulk_res["phrases"].as_array().unwrap().len(), 1200);
    // 清理测试短语以免干扰后续用例
    send(&mut stream, json!({"type":"save_user_phrases","phrases":[]}));
    assert_eq!(receive(&mut reader)["ok"], true);

    // 非 ASCII 原始编码传入 compose 时不得触发 UTF-8 切片 panic，推理线程仍保持可用。
    send(
        &mut stream,
        json!({"type":"compose","version":1,"session":1,"request":411,"raw":"测试中文","seg_start":0}),
    );
    let non_ascii_res = receive(&mut reader);
    assert!(non_ascii_res["error"].is_null());
    send(
        &mut stream,
        json!({"type":"compose","version":1,"session":1,"request":412,"raw":"nihao","seg_start":0}),
    );
    let after_non_ascii = receive(&mut reader);
    assert_eq!(after_non_ascii["candidates"][0]["text"], "你好");

    // 禁用神经引擎后，即使同一会话此前产生过缓存，Tab 轮换与未完尾段也不得继续吐出旧神经缓存。
    send(
        &mut stream,
        json!({"type":"update_config","patch":{"enabled":false}}),
    );
    assert_eq!(receive(&mut reader)["ok"], true);
    send(
        &mut stream,
        json!({"type":"compose","version":1,"session":1,"request":413,"raw":"nihaow","seg_start":0}),
    );
    let disabled_partial = receive(&mut reader);
    assert!(
        disabled_partial["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["source"] != "otoha_top1" && c["source"] != "otoha_alt"),
        "关闭神经引擎后仍返回了神经缓存候选: {disabled_partial}"
    );
    send(
        &mut stream,
        json!({"type":"update_config","patch":{"enabled":true}}),
    );
    assert_eq!(receive(&mut reader)["ok"], true);

    // Protocol error & oversized frame handling (> 4 MiB).
    send(
        &mut stream,
        json!({"type":"predict","version":99,"session":1,"request":41,"pinyin":["ni"],"spans":[{"start":0,"end":2}]}),
    );
    assert!(!receive(&mut reader)["error"].is_null());
    send(&mut stream, json!({"type":"status"}));
    assert_eq!(receive(&mut reader)["model_ready"], true);
    let mut oversized = UnixStream::connect(&socket).unwrap();
    let _ = oversized.write_all(&vec![b'x'; 4 * 1024 * 1024 + 64]);
    drop(oversized);
    send(&mut stream, json!({"type":"status"}));
    assert_eq!(receive(&mut reader)["model_ready"], true);
}

#[test]
fn real_context_v2_t2s_warmup_toggle_and_hysteresis() {
    let Ok(model) = std::env::var("OTOHA_TEST_MODEL") else {
        return;
    };
    let manifest_text = fs::read_to_string(std::path::Path::new(&model).join("manifest.json"))
        .unwrap_or_default();
    if !manifest_text.contains("\"context_v2\"") {
        return;
    }

    let root = std::env::temp_dir().join(format!("otoha-ctx-v2-test-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let socket = root.join("worker.sock");
    let config_path = root.join("config.json");
    let stats_path = root.join("stats.sqlite3");
    let learning_path = root.join("user_learning.db");
    let phrases_path = root.join("user_phrases.json");
    let keymap_path = root.join("custom_double_pinyin.json");
    let models_dir = std::path::Path::new(&model).parent().unwrap().to_path_buf();

    let child = Command::new(env!("CARGO_BIN_EXE_otoha-runtime"))
        .env("OTOHA_CONFIG_PATH", &config_path)
        .env("OTOHA_STATS_PATH", &stats_path)
        .env("OTOHA_LEARNING_DB_PATH", &learning_path)
        .env("OTOHA_USER_PHRASES_PATH", &phrases_path)
        .env("OTOHA_CUSTOM_KEYMAP_PATH", &keymap_path)
        .env("OTOHA_MODELS_DIR", &models_dir)
        .args(["serve", &model, socket.to_str().unwrap()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _guard = Worker(child, root.clone());
    let begin = Instant::now();
    while !socket.exists() {
        assert!(begin.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }

    let mut stream = UnixStream::connect(&socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());

    // 1. ContextWarmup 低优先级预热后，简体前文与繁体前文（经 OLEX 单字繁转简）均能稳定消歧
    send(
        &mut stream,
        json!({
            "type": "context_warmup",
            "session": 101,
            "app": "org.kde.kate",
            "context_before_cursor": "我们在化学实验室里做"
        }),
    );
    std::thread::sleep(Duration::from_millis(50));
    send(
        &mut stream,
        json!({
            "type": "compose",
            "version": 1,
            "session": 101,
            "request": 1,
            "raw": "shiyan",
            "seg_start": 0,
            "context_before_cursor": "我们在化学实验室里做"
        }),
    );
    let simp_res = receive(&mut reader);
    assert!(simp_res["error"].is_null(), "simp compose err: {simp_res}");
    assert_eq!(simp_res["candidates"][0]["text"], "实验");

    // 繁体前文经 OLEX 单字繁转简后与简体前文得到一致消歧结果
    send(
        &mut stream,
        json!({
            "type": "compose",
            "version": 1,
            "session": 102,
            "request": 2,
            "raw": "shiyan",
            "seg_start": 0,
            "context_before_cursor": "我們在化學實驗室裡做"
        }),
    );
    let trad_res = receive(&mut reader);
    assert!(trad_res["error"].is_null(), "trad compose err: {trad_res}");
    assert_eq!(trad_res["candidates"][0]["text"], "实验");

    // 2. 用户总开关 context_disambiguation_enabled=false 立即回落 0-ctx 并刷新配置镜像
    send(
        &mut stream,
        json!({"type": "update_config", "patch": {"context_disambiguation_enabled": false}}),
    );
    let cfg_off = receive(&mut reader);
    assert_eq!(cfg_off["ok"], true);
    assert_eq!(cfg_off["config"]["context_disambiguation_enabled"], false);

    // 开关关闭时 context_warmup 静默忽略，compose 仍正常返回非空候选且不报错
    send(
        &mut stream,
        json!({
            "type": "context_warmup",
            "session": 101,
            "context_before_cursor": "请把这批货物的包装拆开检查"
        }),
    );
    send(
        &mut stream,
        json!({
            "type": "compose",
            "version": 1,
            "session": 101,
            "request": 3,
            "raw": "nihao",
            "seg_start": 0,
            "context_before_cursor": "请把这批货物的包装拆开检查"
        }),
    );
    let off_res = receive(&mut reader);
    assert!(off_res["error"].is_null());
    assert_eq!(off_res["candidates"][0]["text"], "你好");

    // 恢复开关并连续追加超过 64 字符长文，验证 [48, 64] 迟滞滑窗全流程无异常
    send(
        &mut stream,
        json!({"type": "update_config", "patch": {"context_disambiguation_enabled": true}}),
    );
    assert_eq!(receive(&mut reader)["ok"], true);

    let mut long_ctx = String::new();
    for step in 0..20usize {
        long_ctx.push_str("今天天气不错");
        send(
            &mut stream,
            json!({
                "type": "compose",
                "version": 1,
                "session": 101,
                "request": 10 + step,
                "raw": "shiyan",
                "seg_start": 0,
                "context_before_cursor": long_ctx
            }),
        );
        let res = receive(&mut reader);
        assert!(res["error"].is_null(), "long ctx step {step} err: {res}");
        assert!(!res["candidates"].as_array().unwrap().is_empty());
    }
}
