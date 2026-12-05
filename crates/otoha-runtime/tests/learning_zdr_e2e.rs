//! 用户输入习惯学习（v2 纠错驱动 + OOV/冷门两阶段毕业 + 犯错自动遗忘）、神经 Beam-5 浅层融合、
//! 严格隐私模式（ZDR）与物理清除端到端测试。
//!
//! 许可证：GPL-3.0-or-later
#![cfg(unix)]

use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

struct Guard {
    child: Child,
    dir: PathBuf,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

struct SessionClient {
    writer: UnixStream,
    reader: BufReader<UnixStream>,
}

impl SessionClient {
    fn connect(sock: &Path) -> Self {
        let stream = UnixStream::connect(sock).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let reader = BufReader::new(stream.try_clone().unwrap());
        Self {
            writer: stream,
            reader,
        }
    }

    fn send_oneway(&mut self, v: Value) {
        let line = serde_json::to_string(&v).unwrap();
        self.writer.write_all(line.as_bytes()).unwrap();
        self.writer.write_all(b"\n").unwrap();
        self.writer.flush().unwrap();
    }

    fn call(&mut self, v: Value) -> Value {
        self.send_oneway(v);
        let mut resp = String::new();
        self.reader.read_line(&mut resp).unwrap();
        serde_json::from_str(resp.trim()).unwrap()
    }

    fn compose(&mut self, session: u64, req: u64, raw: &str) -> Value {
        self.call(json!({
            "type": "compose",
            "version": 1,
            "session": session,
            "request": req,
            "raw": raw,
            "seg_start": 0,
            "confirmed": "",
            "full_raw": raw,
            "cycle_index": 0,
            "allow_hint": false,
            "client_config_version": 0
        }))
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn wait_socket(sock: &Path) {
    for _ in 0..400 {
        if sock.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("守护进程未能按期监听 socket: {}", sock.display());
}

/// 不依赖外部 `.omp` 模型包的守护进程测试：覆盖观察态、毕业态、单字禁入、隐私模式无痕阻断、
/// 退出恢复、单条遗忘防复活以及一键物理清除（保留手动短语 + 可选清空统计库）。
#[test]
fn learning_ipc_privacy_zdr_and_physical_purge_without_model() {
    // macOS 下 `std::env::temp_dir()` 路径较长，固定使用 `/tmp` 下短目录名以避免 Unix 套接字超过 104 字节 SUN_LEN 上限。
    let dir = PathBuf::from("/tmp").join(format!(
        "otoha-zdr-ipc-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
            % 1_000_000
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let sock = dir.join("worker.sock");
    let cfg_path = dir.join("config.json");
    let stats_path = dir.join("stats.sqlite3");
    let learning_path = dir.join("user_learning.db");
    let up_path = dir.join("user_phrases.json");
    let models_dir = dir.join("models");
    fs::create_dir_all(&models_dir).unwrap();

    let child = Command::new(env!("CARGO_BIN_EXE_otoha-runtime"))
        .args(["serve", "--auto", sock.to_str().unwrap()])
        .env("OTOHA_CONFIG_PATH", &cfg_path)
        .env("OTOHA_STATS_PATH", &stats_path)
        .env("OTOHA_LEARNING_DB_PATH", &learning_path)
        .env("OTOHA_USER_PHRASES_PATH", &up_path)
        .env("OTOHA_MODELS_DIR", &models_dir)
        .env("OTOHA_NO_SYSTEM_MODELS", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _guard = Guard {
        child,
        dir: dir.clone(),
    };
    wait_socket(&sock);
    let mut cli = SessionClient::connect(&sock);

    // 1. 初始状态：默认开启习惯学习、关闭隐私模式，惰性建库尚未落盘
    let st0 = cli.call(json!({"type": "status"}));
    assert_eq!(st0["learning_enabled"], true);
    assert_eq!(st0["privacy_mode"], false);
    assert_eq!(st0["learning"]["db_exists"], false);
    assert!(!learning_path.exists());

    // 保存一条手动短语 + 一条正常打字统计，验证默认清除保留两者
    let sp = cli.call(json!({
        "type": "save_user_phrases",
        "phrases": [{
            "id": "up_keep",
            "code": "yx",
            "text": "keep@example.com",
            "weight": 100,
            "scheme_filter": "all",
            "enabled": true
        }]
    }));
    assert_eq!(sp["ok"], true);
    cli.send_oneway(json!({
        "type": "commit_stats",
        "event": {
            "chars": 2,
            "syllables": 2,
            "keystrokes": 6,
            "backspaces": 0,
            "duration_ms": 400,
            "source": "otoha_top1",
            "scheme": "full_pinyin",
            "model_id": "",
            "punct_commit": false,
            "hint_shown": false,
            "tab_cycles": 0
        }
    }));
    let stats_before = cli.call(json!({"type": "get_stats", "range": "all"}));
    assert_eq!(stats_before["report"]["overview"]["commits_total"], 1);

    // 2. 单字与默认首位接受绝不入库
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 9,
            "pieces": [{"preedit": "zuo", "text": "作", "candidate_index": 2, "source": "otoha_lex"}]
        }
    }));
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 9,
            "pieces": [{"preedit": "jin tian", "text": "今天", "candidate_index": 0, "source": "otoha"}]
        }
    }));
    assert_eq!(cli.call(json!({"type": "list_learned_entries"}))["total"], 0);

    // 3. 第 1 次分段造词「音羽」→ 进入观察态 (1/2)，第 2 次确认 → 毕业为正式态 (2/2)
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 10,
            "pieces": [
                {"preedit": "yin", "text": "音", "candidate_index": 1, "source": "otoha_word"},
                {"preedit": "yu", "text": "羽", "candidate_index": 1, "source": "otoha_word"}
            ]
        }
    }));
    let list1 = cli.call(json!({"type": "list_learned_entries", "query": "音羽"}));
    assert_eq!(list1["total"], 1);
    assert_eq!(list1["entries"][0]["pinyin_key"], "yin yu");
    assert_eq!(list1["entries"][0]["stage"], "observing");
    assert_eq!(list1["entries"][0]["explicit_count"], 1);
    assert_eq!(list1["entries"][0]["required_count"], 2);
    assert_eq!(list1["entries"][0]["origin"], "oov_segment");

    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 10,
            "pieces": [
                {"preedit": "yin yu", "text": "音羽", "candidate_index": 1, "source": "otoha_lex"}
            ]
        }
    }));
    let list2 = cli.call(json!({"type": "list_learned_entries", "query": "音羽"}));
    assert_eq!(list2["entries"][0]["stage"], "active");
    assert_eq!(list2["entries"][0]["explicit_count"], 2);

    // 4. 开启隐私模式（严格无痕 ZDR）：验证 0600 权限、隐私期零泄露与零磁盘变更
    let u_priv = cli.call(json!({"type": "update_config", "patch": {"privacy_mode": true}}));
    assert_eq!(u_priv["ok"], true);
    if learning_path.exists() {
        let mode = fs::metadata(&learning_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let mtime_before = learning_path
        .exists()
        .then(|| fs::metadata(&learning_path).unwrap().modified().unwrap());

    let list_priv = cli.call(json!({"type": "list_learned_entries"}));
    assert_eq!(list_priv["privacy_mode"], true);
    assert_eq!(list_priv["total"], 0);

    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 11,
            "pieces": [
                {"preedit": "mi", "text": "秘", "candidate_index": 1, "source": "otoha_word"},
                {"preedit": "ma", "text": "码", "candidate_index": 1, "source": "otoha_word"}
            ]
        }
    }));
    cli.send_oneway(json!({
        "type": "commit_stats",
        "event": {
            "chars": 4,
            "syllables": 4,
            "keystrokes": 10,
            "backspaces": 0,
            "duration_ms": 500,
            "source": "otoha_top1",
            "scheme": "full_pinyin",
            "model_id": "",
            "punct_commit": false,
            "hint_shown": false,
            "tab_cycles": 0
        }
    }));
    assert_eq!(
        cli.call(json!({"type": "get_stats", "range": "all"}))["report"]["overview"]["commits_total"],
        1
    );
    if let Some(prev_mt) = mtime_before {
        assert_eq!(prev_mt, fs::metadata(&learning_path).unwrap().modified().unwrap());
    }

    // 5. 退出隐私模式：恢复「音羽」，隐私期提交「密码」绝不存在
    let _ = cli.call(json!({"type": "update_config", "patch": {"privacy_mode": false}}));
    let list_after_priv = cli.call(json!({"type": "list_learned_entries"}));
    let words: Vec<&str> = list_after_priv["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["word"].as_str())
        .collect();
    assert!(words.contains(&"音羽"));
    assert!(!words.contains(&"密码"));

    // 6. 单条遗忘 + 墓碑防复活
    let fg = cli.call(json!({"type": "forget_learned_entry", "pinyin_key": "yin yu", "word": "音羽"}));
    assert_eq!(fg["ok"], true);
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 12,
            "pieces": [
                {"preedit": "yin", "text": "音", "candidate_index": 1, "source": "otoha_word"},
                {"preedit": "yu", "text": "羽", "candidate_index": 1, "source": "otoha_word"}
            ]
        }
    }));
    assert_eq!(
        cli.call(json!({"type": "list_learned_entries", "query": "音羽"}))["total"],
        0
    );

    // 再造一条词条以验证物理清除
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 13,
            "pieces": [
                {"preedit": "xing", "text": "星", "candidate_index": 1, "source": "otoha_word"},
                {"preedit": "lan", "text": "岚", "candidate_index": 1, "source": "otoha_word"}
            ]
        }
    }));

    // 7. 一键物理清除（include_stats=false 保留手动短语与 stats.db；include_stats=true 一并清空 stats.db）
    let clr1 = cli.call(json!({"type": "clear_learning", "include_stats": false}));
    assert_eq!(clr1["ok"], true);
    assert!(!learning_path.exists());
    for suf in ["-wal", "-shm", "-journal"] {
        let mut p = learning_path.as_os_str().to_os_string();
        p.push(suf);
        assert!(!PathBuf::from(p).exists());
    }
    assert_eq!(
        cli.call(json!({"type": "get_user_phrases"}))["phrases"][0]["text"],
        "keep@example.com"
    );
    assert_eq!(
        cli.call(json!({"type": "get_stats", "range": "all"}))["report"]["overview"]["commits_total"],
        1
    );

    let clr2 = cli.call(json!({"type": "clear_learning", "include_stats": true}));
    assert_eq!(clr2["ok"], true);
    assert_eq!(
        cli.call(json!({"type": "get_stats", "range": "all"}))["report"]["overview"]["commits_total"],
        0
    );
}

/// 真实 `.omp` 模型端到端验证：
/// 1. 单字与 OLEX 前 5 常见词永不入库且零污染；
/// 2. 首次 OOV 分段造词进入观察态（精确输入温和排第 2 位、绝不进 Beam-5）；
/// 3. 二次确认后毕业进入 Beam-5 整句浅融合与次选简拼（排在 OLEX 基础简拼之后）；
/// 4. 隐私模式即时隔离与退出恢复；
/// 5. 已生效词条在首选位置连续 2 次被用户改选后自动降权并自动遗忘；
/// 6. 8 字长句 `Tab` 轮换纠错自动 Diff 抽出 2 字 OOV 新词（不存整句）。
#[test]
fn learning_beam_fusion_and_zdr_with_real_omp_model() {
    let root = repo_root();
    let model = std::env::var_os("OTOHA_TEST_OMP_MODEL")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("packaging/dist/otoha-20261202y.omp"));
    let model = if model.exists() {
        model
    } else {
        root.join("packaging/dist/otoha-20261202a.omp")
    };
    let ort = match std::env::var_os("ORT_DYLIB_PATH")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        Some(p) if p.is_file() => p,
        _ => match otoha_runtime::inference::probe_ort_info() {
            Ok(info) => PathBuf::from(info.path),
            Err(_) => return,
        },
    };
    if !model.exists() {
        return;
    }

    let dir = PathBuf::from("/tmp").join(format!(
        "otoha-zdr-omp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
            % 1_000_000
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let sock = dir.join("worker.sock");
    let cfg_path = dir.join("config.json");
    let stats_path = dir.join("stats.sqlite3");
    let learning_path = dir.join("user_learning.db");
    let up_path = dir.join("user_phrases.json");
    let models_dir = dir.join("models");

    let child = Command::new(env!("CARGO_BIN_EXE_otoha-runtime"))
        .args(["serve", model.to_str().unwrap(), sock.to_str().unwrap()])
        .env("ORT_DYLIB_PATH", &ort)
        .env("OTOHA_CONFIG_PATH", &cfg_path)
        .env("OTOHA_STATS_PATH", &stats_path)
        .env("OTOHA_LEARNING_DB_PATH", &learning_path)
        .env("OTOHA_USER_PHRASES_PATH", &up_path)
        .env("OTOHA_MODELS_DIR", &models_dir)
        .env("OTOHA_NO_SYSTEM_MODELS", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _guard = Guard {
        child,
        dir: dir.clone(),
    };
    wait_socket(&sock);
    let mut cli = SessionClient::connect(&sock);

    // 1. 基线输出 & 验证单字/常见同音词/无错常见词绝不入库
    let base_sent = cli.compose(1, 1, "woxihuanyinyushurufa");
    let base_top1 = base_sent["candidates"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned();

    // 模拟用户打常见词「今天」（无错）、常见同音改选「她的」（OLEX 前 5）、单字改选「作」
    let _ = cli.compose(1, 2, "jintian");
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 1,
            "pieces": [{"preedit": "jin tian", "text": "今天", "candidate_index": 0, "source": "otoha"}]
        }
    }));
    let _ = cli.compose(1, 3, "tade");
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 1,
            "pieces": [{"preedit": "ta de", "text": "她的", "candidate_index": 1, "source": "otoha_lex"}]
        }
    }));
    let _ = cli.compose(1, 4, "zuo");
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 1,
            "pieces": [{"preedit": "zuo", "text": "作", "candidate_index": 2, "source": "otoha_lex"}]
        }
    }));
    assert_eq!(
        cli.call(json!({"type": "list_learned_entries"}))["total"],
        0,
        "单字、无错常见词与 OLEX 前 5 常见同音词绝不能入库"
    );

    // 2. 第 1 次纠错造出 OOV 新词「音羽」→ 进入观察态 (1/2)
    let short_base = cli.compose(2, 10, "yinyu");
    let short_base_top1 = short_base["candidates"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 2,
            "pieces": [
                {"preedit": "yin", "text": "音", "candidate_index": 1, "source": "otoha_word"},
                {"preedit": "yu", "text": "羽", "candidate_index": 1, "source": "otoha_word"}
            ]
        }
    }));
    let list_obs = cli.call(json!({"type": "list_learned_entries", "query": "音羽"}));
    assert_eq!(list_obs["total"], 1);
    assert_eq!(list_obs["entries"][0]["stage"], "observing");

    // 观察态校验：精确输入 yinyu 时不覆盖神经首选，而是温和排在第 2 位；整句不进 Beam-5
    let obs_short = cli.compose(2, 11, "yinyu");
    assert_eq!(
        obs_short["candidates"][0]["text"].as_str().unwrap(),
        short_base_top1,
        "观察态绝不能覆盖神经首选"
    );
    assert_eq!(
        obs_short["candidates"][1]["text"], "音羽",
        "观察态词条在精确输入拼音时应温和排在第 2 位，实际：{:?}",
        obs_short["candidates"]
    );
    let obs_sent = cli.compose(2, 12, "woxihuanyinyushurufa");
    assert_eq!(
        obs_sent["candidates"][0]["text"].as_str().unwrap(),
        base_top1,
        "观察态词条绝不注入 Beam-5 整句"
    );

    // 3. 第 2 次主动确认「音羽」（点选第 2 位）→ 毕业为正式态 (2/2)
    let _ = cli.compose(2, 13, "yinyu");
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 2,
            "pieces": [
                {"preedit": "yin yu", "text": "音羽", "candidate_index": 1, "source": "otoha_lex"}
            ]
        }
    }));
    let list_act = cli.call(json!({"type": "list_learned_entries", "query": "音羽"}));
    assert_eq!(list_act["entries"][0]["stage"], "active");

    // 3a. 精确输入 yinyu 首位命中「音羽」
    let act_short = cli.compose(3, 20, "yinyu");
    assert_eq!(act_short["candidates"][0]["text"], "音羽");

    // 3b. 简拼 yy：基础高频 OLEX 简拼保持在前，已毕业「音羽」排在其后且不抢占首位
    let abbr_r = cli.compose(3, 21, "yy");
    let abbr_texts: Vec<&str> = abbr_r["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["text"].as_str())
        .collect();
    assert_ne!(abbr_texts[0], "音羽", "已学简拼不得抢占基础 OLEX 高频简拼首位");
    assert!(
        abbr_texts.contains(&"音羽"),
        "已毕业新词简拼 yy 应作为次选露出：{abbr_texts:?}"
    );

    // 3c. Beam-5 整句浅融合：woxihuanyinyushurufa 首位产出「我喜欢音羽输入法」
    let fused_sent = cli.compose(3, 22, "woxihuanyinyushurufa");
    assert!(
        fused_sent["candidates"][0]["text"]
            .as_str()
            .unwrap()
            .contains("音羽"),
        "毕业后整句神经解码应融合输出包含「音羽」，实际={}",
        fused_sent["candidates"][0]["text"]
    );

    // 4. 隐私模式即时回退基线，正常中文输入不受损，退出后恢复
    let _ = cli.call(json!({"type": "update_config", "patch": {"privacy_mode": true}}));
    let priv_sent = cli.compose(4, 30, "woxihuanyinyushurufa");
    assert_eq!(priv_sent["candidates"][0]["text"].as_str().unwrap(), base_top1);
    assert_eq!(
        cli.compose(4, 31, "woaixiedaima")["candidates"][0]["text"],
        "我爱写代码"
    );
    let _ = cli.call(json!({"type": "update_config", "patch": {"privacy_mode": false}}));
    assert!(
        cli.compose(4, 32, "woxihuanyinyushurufa")["candidates"][0]["text"]
            .as_str()
            .unwrap()
            .contains("音羽")
    );

    // 5. 自学习词条犯错自动降权与连续 2 次犯错自动遗忘
    // 5a. 第 1 次犯错：首选给出「我喜欢音羽输入法」，用户主动改回「我喜欢音域输入法」
    let _ = cli.compose(5, 40, "woxihuanyinyushurufa");
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 5,
            "pieces": [{
                "preedit": "wo xi huan yin yu shu ru fa",
                "text": base_top1,
                "candidate_index": 1,
                "source": "otoha_alt"
            }]
        }
    }));
    let after_r1 = cli.call(json!({"type": "list_learned_entries", "query": "音羽"}));
    assert_eq!(after_r1["total"], 1);
    assert_eq!(after_r1["entries"][0]["reject_count"], 1);
    assert_eq!(after_r1["entries"][0]["consecutive_rejects"], 1);

    // 5b. 连续第 2 次犯错（在 yinyu 首选再次被用户改选为「银鱼」）：立即触发自动遗忘
    let _ = cli.compose(5, 41, "yinyu");
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 5,
            "pieces": [{
                "preedit": "yin yu",
                "text": short_base_top1,
                "candidate_index": 1,
                "source": "otoha_alt"
            }]
        }
    }));
    assert_eq!(
        cli.call(json!({"type": "list_learned_entries", "query": "音羽"}))["total"],
        0,
        "连续 2 次首选犯错后应触发自动遗忘"
    );
    assert_eq!(
        cli.compose(5, 42, "woxihuanyinyushurufa")["candidates"][0]["text"]
            .as_str()
            .unwrap(),
        base_top1,
        "自动遗忘后整句应立即恢复基线输出"
    );

    // 6. 8 字长句 Tab 整句纠错 Diff 精准提取 2 字 OOV「音羽」（绝不存 8 字整句）
    let _ = cli.compose(6, 50, "woxihuanyinyushurufa");
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 6,
            "pieces": [{
                "preedit": "wo xi huan yin yu shu ru fa",
                "text": "我喜欢音羽输入法",
                "candidate_index": 0,
                "source": "otoha_alt"
            }]
        }
    }));
    let tab_learned = cli.call(json!({"type": "list_learned_entries"}));
    assert_eq!(tab_learned["total"], 1);
    assert_eq!(tab_learned["entries"][0]["word"], "音羽");
    assert_eq!(tab_learned["entries"][0]["pinyin_key"], "yin yu");
    assert_eq!(tab_learned["entries"][0]["stage"], "observing");

    // 7. 模糊音（in/ing）+ 2 字短词神经预测 + 双拼（flypy）尾段续写 + 候选栏原地遗忘标记全验证
    let _ = cli.call(json!({
        "type": "update_config",
        "patch": {
            "fuzzy_pinyin": {
                "enabled": true,
                "in_ing": true
            }
        }
    }));

    // 7a. 观察态「音羽」(yin yu) 在输入模糊音 yingyu 时应温和露出并携带原存储键 yin yu
    let fuzzy_obs = cli.compose(7, 60, "yingyu");
    let obs_cand = fuzzy_obs["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["text"] == "音羽")
        .expect("开启 in/ing 模糊音时，短词直出应露出观察态「音羽」");
    assert_eq!(obs_cand["learned_pinyin_key"], "yin yu");
    assert_eq!(obs_cand["learned_word"], "音羽");

    // 7b. 通过模糊音 ying yu 再次确认「音羽」→ 应复用并毕业原 yin yu 记录，绝不拆成两条重复词条
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 7,
            "pieces": [{
                "preedit": "ying yu",
                "text": "音羽",
                "candidate_index": 1,
                "source": "otoha_lex"
            }]
        }
    }));
    let after_fuzzy_grad = cli.call(json!({"type": "list_learned_entries", "query": "音羽"}));
    assert_eq!(after_fuzzy_grad["total"], 1, "跨模糊音毕业不应产生重复记录");
    assert_eq!(after_fuzzy_grad["entries"][0]["pinyin_key"], "yin yu");
    assert_eq!(after_fuzzy_grad["entries"][0]["stage"], "active");

    // 7c. 毕业后输入模糊音 yingyu（2 字短词直出）首位应命中「音羽」且携带原存储遗忘键
    let fuzzy_act = cli.compose(7, 61, "yingyu");
    assert_eq!(fuzzy_act["candidates"][0]["text"], "音羽");
    assert_eq!(fuzzy_act["candidates"][0]["learned_pinyin_key"], "yin yu");
    assert_eq!(fuzzy_act["candidates"][0]["learned_word"], "音羽");

    // 7d. 神经整句包含已生效学习词时，首选整句同样携带可遗忘词条元信息
    let neural_tagged = cli.compose(7, 62, "woxihuanyinyushurufa");
    assert!(
        neural_tagged["candidates"][0]["text"]
            .as_str()
            .unwrap()
            .contains("音羽"),
        "模糊音开启下 woxihuanyinyushurufa 首位应包含「音羽」，实际={:?}，词条={:?}",
        neural_tagged["candidates"][0],
        after_fuzzy_grad
    );
    assert_eq!(neural_tagged["candidates"][0]["learned_pinyin_key"], "yin yu");
    assert_eq!(neural_tagged["candidates"][0]["learned_word"], "音羽");

    // 7d-2. 软模糊音先验校验：即使已学精确词「音羽」，强语境 `woxueyinyu` 下「我学英语」仍不被解码端硬锁死，可在首位或 Tab 备选出现
    let strong_fuzzy_ctx = cli.compose(7, 63, "woxueyinyu");
    let strong_fuzzy_alt = cli.call(json!({
        "type": "compose",
        "version": 1,
        "session": 7,
        "request": 64,
        "raw": "woxueyinyu",
        "full_raw": "woxueyinyu",
        "seg_start": 0,
        "confirmed": "",
        "cycle_index": 1
    }));
    let strong_top1 = strong_fuzzy_ctx["candidates"][0]["text"]
        .as_str()
        .unwrap_or("");
    let strong_alt1 = strong_fuzzy_alt["candidates"][0]["text"]
        .as_str()
        .unwrap_or("");
    assert!(
        strong_top1 == "我学英语" || strong_alt1 == "我学英语",
        "软模糊音先验下 woxueyinyu 应允许「我学英语」出现（首位={strong_top1}, Tab备选={strong_alt1}）"
    );

    // 7e. 切换小鹤双拼（flypy）：3 键未完尾段 `yby`（yin + y 声母）应提前续写出已毕业「音羽」
    let _ = cli.call(json!({
        "type": "update_config",
        "patch": { "input_scheme": "flypy" }
    }));
    let dp_partial = cli.compose(8, 70, "yby");
    assert_eq!(dp_partial["is_partial"], true);
    let dp_cand = dp_partial["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["text"] == "音羽")
        .expect("小鹤双拼未完尾段 yby 应提前续写出已毕业学习词「音羽」");
    assert_eq!(dp_cand["learned_pinyin_key"], "yin yu");
    assert_eq!(dp_cand["learned_word"], "音羽");

    // 7f. 切回全拼，在模糊音 yingyu 首选为「音羽」时改选他词，应准确命中原 yin yu 记录并累计犯错
    let _ = cli.call(json!({
        "type": "update_config",
        "patch": { "input_scheme": "full_pinyin" }
    }));
    let _ = cli.compose(9, 80, "yingyu");
    cli.send_oneway(json!({
        "type": "commit_learn",
        "event": {
            "session": 9,
            "pieces": [{
                "preedit": "ying yu",
                "text": "英语",
                "candidate_index": 1,
                "source": "otoha_lex"
            }]
        }
    }));
    let after_fuzzy_reject = cli.call(json!({"type": "list_learned_entries", "query": "音羽"}));
    assert_eq!(after_fuzzy_reject["entries"][0]["reject_count"], 1);
    assert_eq!(after_fuzzy_reject["entries"][0]["consecutive_rejects"], 1);

    // 7g. 模拟候选栏原地快捷键遗忘：按候选携带的 (yin yu, 音羽) 发 forget_learned_entry 后即刻重刷清除「音羽」
    let fg = cli.call(json!({
        "type": "forget_learned_entry",
        "pinyin_key": "yin yu",
        "word": "音羽"
    }));
    assert_eq!(fg["ok"], true);
    assert_eq!(fg["removed"], true);
    let after_hotkey_forget = cli.compose(9, 81, "woxihuanyinyushurufa");
    assert!(
        !after_hotkey_forget["candidates"][0]["text"]
            .as_str()
            .unwrap()
            .contains("音羽"),
        "原地遗忘后整句首选不应再包含「音羽」"
    );
    assert!(
        after_hotkey_forget["candidates"][0]
            .get("learned_pinyin_key")
            .is_none(),
        "普通基线候选绝不能携带自学习遗忘标记"
    );
    // 关闭模糊音后应完全恢复初始基线输出
    let _ = cli.call(json!({
        "type": "update_config",
        "patch": { "fuzzy_pinyin": { "enabled": false } }
    }));
    let after_reset_fuzzy = cli.compose(9, 82, "woxihuanyinyushurufa");
    assert_eq!(
        after_reset_fuzzy["candidates"][0]["text"].as_str().unwrap(),
        base_top1
    );

    // 8. 按应用初始中英文自动学习、手动固定优先与 ZDR 严格无痕隔离
    let q0 = cli.call(json!({"type": "app_mode_query", "app": "alacritty"}));
    assert_eq!(q0["mode"], "zh");
    // 2 次强英文纠偏（权重 3.0 * 2 = 6.0）后自动翻转为英文默认态
    cli.send_oneway(json!({"type": "app_mode_event", "app": "alacritty", "mode": "en", "strong": true}));
    cli.send_oneway(json!({"type": "app_mode_event", "app": "alacritty", "mode": "en", "strong": true}));
    let q1 = cli.call(json!({"type": "app_mode_query", "app": "alacritty"}));
    assert_eq!(q1["mode"], "en");
    assert_eq!(q1["source"], "learned");

    let modes = cli.call(json!({"type": "list_app_modes"}));
    assert_eq!(modes["ok"], true);
    let entries = modes["entries"].as_array().unwrap();
    let alac = entries
        .iter()
        .find(|e| e["app"] == "alacritty")
        .expect("list_app_modes 应包含 alacritty");
    assert_eq!(alac["effective_mode"], "en");

    // 隐私模式（ZDR）下忽略自动学习（退回 zh），但仍生效 config.json 中的手动固定偏好
    let _ = cli.call(json!({
        "type": "update_config",
        "patch": {
            "privacy_mode": true,
            "app_mode_overrides": { "kitty": "en" }
        }
    }));
    let q_priv_auto = cli.call(json!({"type": "app_mode_query", "app": "alacritty"}));
    assert_eq!(q_priv_auto["mode"], "zh");
    let q_priv_pin = cli.call(json!({"type": "app_mode_query", "app": "kitty"}));
    assert_eq!(q_priv_pin["mode"], "en");
    assert_eq!(q_priv_pin["source"], "override");

    // 关闭隐私模式后恢复 alacritty 自动学习态，并验证 reset_app_mode 仅清自动统计不动手动固定
    let _ = cli.call(json!({
        "type": "update_config",
        "patch": { "privacy_mode": false }
    }));
    assert_eq!(
        cli.call(json!({"type": "app_mode_query", "app": "alacritty"}))["mode"],
        "en"
    );
    let rst = cli.call(json!({"type": "reset_app_mode", "app": "alacritty"}));
    assert_eq!(rst["ok"], true);
    assert_eq!(rst["removed"], true);
    assert_eq!(
        cli.call(json!({"type": "app_mode_query", "app": "alacritty"}))["mode"],
        "zh"
    );
    assert_eq!(
        cli.call(json!({"type": "app_mode_query", "app": "kitty"}))["mode"],
        "en"
    );
}
