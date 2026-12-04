//! 端到端 Compose IPC、热切方案、模糊音、简繁切换、自定义短语与自适应剪枝集成测试。
//!
//! 许可证：GPL-3.0-or-later
#![cfg(unix)]

use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
#[cfg(unix)]
fn compose_schemes_fuzzy_s2t_tools_and_pruning_e2e() {
    let root = repo_root();
    let model = std::env::var_os("OTOHA_TEST_OMP_MODEL")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("packaging/dist/otoha-20261202a.omp"));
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

    let tmp = std::env::temp_dir().join(format!("otoha-compose-e2e-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let sock = tmp.join("worker.sock");
    let cfg_path = tmp.join("config.json");
    let stats_path = tmp.join("stats.sqlite3");
    let learning_path = tmp.join("user_learning.db");
    let up_path = tmp.join("user_phrases.json");
    let models_dir = tmp.join("models");

    let mut child = Command::new(env!("CARGO_BIN_EXE_otoha-runtime"))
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

    // debug 构建下纯 Rust zstd 解包与 SHA-256 校验较大 .omp 模型耗时数秒，预留充足轮询窗口
    for _ in 0..400 {
        if sock.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(sock.exists(), "守护进程未能按期监听 socket");

    let ep = sock.to_str().unwrap();
    let call = |v: Value| -> Value {
        otoha_runtime::transport::client_roundtrip(ep, &v, Duration::from_secs(5)).unwrap()
    };

    // 1. 全拼整句组句
    let r1 = call(json!({
        "type": "compose", "version": 1, "session": 1, "request": 1,
        "raw": "woaixiedaima", "seg_start": 0, "confirmed": "", "full_raw": "woaixiedaima",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r1["candidates"][0]["text"], "我爱写代码");
    assert_eq!(r1["candidates"][0]["source"], "otoha");
    assert_eq!(r1["display_preedit"], "wo'ai'xie'dai'ma");
    assert_eq!(r1["prev_syllable_cut"], 10);

    // 2. 热切小鹤双拼（零重启、零重新部署），并验证逐键（含第 3 键仅声母与误敲尾键）绝不空窗
    let u1 = call(json!({"type": "update_config", "patch": {"input_scheme": "flypy"}}));
    assert_eq!(u1["ok"], true);
    assert_eq!(u1["config"]["scheme_uses_semicolon"], false);
    for (idx, raw) in ["j", "jb", "jbt", "jbtm", "jbtmt", "jbtmtm", "jbtmtmqivn"]
        .iter()
        .enumerate()
    {
        let r = call(json!({
            "type": "compose", "version": 1, "session": 2, "request": 100 + idx,
            "raw": raw, "seg_start": 0, "confirmed": "", "full_raw": raw,
            "cycle_index": 0, "allow_hint": false, "client_config_version": 0
        }));
        let arr = r["candidates"].as_array().unwrap();
        assert!(!arr.is_empty(), "小鹤双拼逐键输入 `{raw}` 不应出现空候选");
        if *raw == "jbt" || *raw == "jbtm" {
            assert_eq!(arr[0]["text"], "今天", "小鹤 `{raw}` 首位应为「今天」");
        }
        if *raw == "jbt" {
            assert_eq!(r["display_preedit"], "jin't");
            assert_eq!(r["prev_syllable_cut"], 2);
            assert!(r.get("display_aux").is_none());
        }
        if *raw == "jbtm" {
            assert_eq!(r["display_preedit"], "jin'tian");
            assert_eq!(r["prev_syllable_cut"], 2);
            assert!(r.get("display_aux").is_none());
        }
    }
    let r2 = call(json!({
        "type": "compose", "version": 1, "session": 1, "request": 2,
        "raw": "jbtm", "seg_start": 0, "confirmed": "", "full_raw": "jbtm",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r2["candidates"][0]["text"], "今天");

    // 2.5 全拼单声母（含 n/m/i/u/v）、1 字 + 声母（nih/wom）与多声母简拼（nh/wm/zhg/zgr）均永不空窗
    let _ = call(json!({"type": "update_config", "patch": {"input_scheme": "full_pinyin"}}));
    for (idx, raw) in ["n", "m", "i", "u", "v", "ni", "nih", "wom", "nh", "wm", "zhg", "zgr"]
        .iter()
        .enumerate()
    {
        let r = call(json!({
            "type": "compose", "version": 1, "session": 3, "request": 200 + idx,
            "raw": raw, "seg_start": 0, "confirmed": "", "full_raw": raw,
            "cycle_index": 0, "allow_hint": false, "client_config_version": 0
        }));
        let arr = r["candidates"].as_array().unwrap();
        assert!(!arr.is_empty(), "全拼输入 `{raw}` 不应出现空候选");
        if *raw == "nih" || *raw == "nh" {
            let top12: Vec<&str> = arr.iter().take(12).filter_map(|c| c["text"].as_str()).collect();
            assert!(
                top12.contains(&"你好"),
                "全拼 `{raw}` 前 12 候选应包含「你好」，实际：{top12:?}"
            );
        }
        if *raw == "wom" || *raw == "wm" {
            let top8: Vec<&str> = arr.iter().take(8).filter_map(|c| c["text"].as_str()).collect();
            assert!(
                top8.contains(&"我们"),
                "全拼 `{raw}` 前 8 候选应包含「我们」，实际：{top8:?}"
            );
        }
    }

    // 2.6 全拼简码与简全混拼端到端真实神经解码校验（含贝叶斯先验融合 Top-1、长句混拼、局部选词续解、首屏多义直出与开关关闭）
    let abbr_top1_cases: &[(&str, &[&str])] = &[
        ("wm", &["我们"]),
        ("wsm", &["为什么"]),
        ("zhg", &["中国"]),
        ("zgr", &["中国人"]),
        ("zgrm", &["中国人民"]),
        ("bhys", &["不好意思"]),
        ("nhao", &["你好", "您好"]),
        ("wshi", &["我是"]),
        ("jtian", &["今天"]),
        ("wshizgr", &["我是中国人"]),
        ("woshizgr", &["我是中国人"]),
        ("xianzzenmban", &["现在怎么办"]),
        ("wmjtianxiangquchfan", &["我们今天想去吃饭"]),
        ("wjintianqu", &["我今天去"]),
        ("buhaoyis", &["不好意思"]),
    ];
    for (idx, &(raw, expected)) in abbr_top1_cases.iter().enumerate() {
        let r = call(json!({
            "type": "compose", "version": 1, "session": 4, "request": 300 + idx,
            "raw": raw, "seg_start": 0, "confirmed": "", "full_raw": raw,
            "cycle_index": 0, "allow_hint": false, "client_config_version": 0
        }));
        let arr = r["candidates"].as_array().unwrap();
        let top1 = arr[0]["text"].as_str().unwrap_or("");
        assert!(
            expected.contains(&top1),
            "全拼简码/混拼 `{raw}` 首选应命中 {expected:?}，实际首选：`{top1}`，前 3：{:?}",
            arr.iter().take(3).filter_map(|c| c["text"].as_str()).collect::<Vec<_>>()
        );
        if raw == "wshizgr" {
            assert_eq!(arr[0]["preedit"], "wo shi zhong guo ren");
            assert_eq!(r["display_preedit"], "w'shi'z'g'r");
            assert_eq!(r["prev_syllable_cut"], 6);
            assert!(r.get("display_aux").is_none());
        }
    }

    // 高频多义短简拼 `shj` 首屏应同时包含 时间 / 手机 / 世界
    let r_shj = call(json!({
        "type": "compose", "version": 1, "session": 4, "request": 350,
        "raw": "shj", "seg_start": 0, "confirmed": "", "full_raw": "shj",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    let shj_top7: Vec<&str> = r_shj["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .take(7)
        .filter_map(|c| c["text"].as_str())
        .collect();
    for must in ["时间", "手机", "世界"] {
        assert!(
            shj_top7.contains(&must),
            "`shj` 首屏 7 候选应包含「{must}」，实际：{shj_top7:?}"
        );
    }

    // 局部选词续解：先输入 `wshizgr`，点选「我是」后剩余 `zgr` 应续解出「中国人」
    let _ = call(json!({
        "type": "compose", "version": 1, "session": 5, "request": 400,
        "raw": "wshizgr", "seg_start": 0, "confirmed": "", "full_raw": "wshizgr",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    let r_cont = call(json!({
        "type": "compose", "version": 1, "session": 5, "request": 401,
        "raw": "zgr", "seg_start": 4, "confirmed": "我是", "full_raw": "wshizgr",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_cont["candidates"][0]["text"], "中国人");

    // 关闭 abbr_pinyin_enabled 后，长句混拼 `wshizgr` 不再走词图还音
    let u_off = call(json!({"type": "update_config", "patch": {"abbr_pinyin_enabled": false}}));
    assert_eq!(u_off["config"]["abbr_pinyin_enabled"], false);
    let r_off = call(json!({
        "type": "compose", "version": 1, "session": 6, "request": 410,
        "raw": "wshizgr", "seg_start": 0, "confirmed": "", "full_raw": "wshizgr",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_ne!(r_off["candidates"][0]["text"], "我是中国人");
    let _ = call(json!({"type": "update_config", "patch": {"abbr_pinyin_enabled": true}}));

    // 2.7 临时特性开关：<= x 字（默认 2，可配置 1~4）跳过神经网络推理，直出传统词库
    let r_nihao_neural = call(json!({
        "type": "compose", "version": 1, "session": 7, "request": 420,
        "raw": "nihao", "seg_start": 0, "confirmed": "", "full_raw": "nihao",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_nihao_neural["candidates"][0]["text"], "你好");
    assert_eq!(r_nihao_neural["candidates"][0]["source"], "otoha");

    let u_short_on = call(json!({
        "type": "update_config",
        "patch": {"classic_short_lexicon_enabled": true}
    }));
    assert_eq!(u_short_on["config"]["classic_short_lexicon_enabled"], true);
    assert_eq!(u_short_on["config"]["classic_short_lexicon_max_chars"], 2);

    // 默认 <= 2 字：2 字 `nihao` / 多路径 `fangan` / 简拼 `zhg` 均直出传统词库，3 字 `zhongguoren` 仍走神经网络
    let r_nihao_lex = call(json!({
        "type": "compose", "version": 1, "session": 7, "request": 421,
        "raw": "nihao", "seg_start": 0, "confirmed": "", "full_raw": "nihao",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_nihao_lex["candidates"][0]["text"], "你好");
    assert_eq!(r_nihao_lex["candidates"][0]["source"], "otoha_lex");
    assert_eq!(r_nihao_lex["candidates"][0]["underline_bytes"], 0);

    let r_fangan_lex = call(json!({
        "type": "compose", "version": 1, "session": 7, "request": 422,
        "raw": "fangan", "seg_start": 0, "confirmed": "", "full_raw": "fangan",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_fangan_lex["candidates"][0]["source"], "otoha_lex");
    let fangan_top5: Vec<&str> = r_fangan_lex["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .take(5)
        .filter_map(|c| c["text"].as_str())
        .collect();
    assert!(
        fangan_top5.contains(&"方案") && fangan_top5.contains(&"反感"),
        "多路径 `fangan` 直出传统词库应合并「方案」与「反感」，实际：{fangan_top5:?}"
    );

    let r_zhg_lex = call(json!({
        "type": "compose", "version": 1, "session": 7, "request": 423,
        "raw": "zhg", "seg_start": 0, "confirmed": "", "full_raw": "zhg",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_zhg_lex["candidates"][0]["source"], "otoha_lex");
    assert_eq!(r_zhg_lex["candidates"][0]["text"], "中国");

    let r_3char_neural = call(json!({
        "type": "compose", "version": 1, "session": 7, "request": 424,
        "raw": "zhongguoren", "seg_start": 0, "confirmed": "", "full_raw": "zhongguoren",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_3char_neural["candidates"][0]["text"], "中国人");
    assert_eq!(r_3char_neural["candidates"][0]["source"], "otoha");

    // 上调阈值至 4 字：3 字与 4 字改为直出传统词库，5 字长句仍走神经网络
    let u_short_4 = call(json!({
        "type": "update_config",
        "patch": {"classic_short_lexicon_max_chars": 4}
    }));
    assert_eq!(u_short_4["config"]["classic_short_lexicon_max_chars"], 4);

    let r_3char_lex = call(json!({
        "type": "compose", "version": 1, "session": 7, "request": 425,
        "raw": "zhongguoren", "seg_start": 0, "confirmed": "", "full_raw": "zhongguoren",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_3char_lex["candidates"][0]["text"], "中国人");
    assert_eq!(r_3char_lex["candidates"][0]["source"], "otoha_lex");

    let r_4char_lex = call(json!({
        "type": "compose", "version": 1, "session": 7, "request": 426,
        "raw": "buhaoyisi", "seg_start": 0, "confirmed": "", "full_raw": "buhaoyisi",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_4char_lex["candidates"][0]["text"], "不好意思");
    assert_eq!(r_4char_lex["candidates"][0]["source"], "otoha_lex");

    let r_5char_neural = call(json!({
        "type": "compose", "version": 1, "session": 7, "request": 427,
        "raw": "wshizgr", "seg_start": 0, "confirmed": "", "full_raw": "wshizgr",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_5char_neural["candidates"][0]["text"], "我是中国人");
    assert_eq!(r_5char_neural["candidates"][0]["source"], "otoha");

    // 关闭开关后立刻恢复神经网络推理
    let _ = call(json!({
        "type": "update_config",
        "patch": {"classic_short_lexicon_enabled": false, "classic_short_lexicon_max_chars": 2}
    }));
    let r_nihao_restored = call(json!({
        "type": "compose", "version": 1, "session": 7, "request": 428,
        "raw": "nihao", "seg_start": 0, "confirmed": "", "full_raw": "nihao",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_nihao_restored["candidates"][0]["text"], "你好");
    assert_eq!(r_nihao_restored["candidates"][0]["source"], "otoha");

    // 3. 热切微软双拼（含分号 `;` -> ing）
    let u2 = call(json!({"type": "update_config", "patch": {"input_scheme": "mspy"}}));
    assert_eq!(u2["config"]["scheme_uses_semicolon"], true);
    let r3 = call(json!({
        "type": "compose", "version": 1, "session": 1, "request": 3,
        "raw": "m;tm", "seg_start": 0, "confirmed": "", "full_raw": "m;tm",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r3["candidates"][0]["text"], "明天");

    // 4. 切回全拼 + 开启模糊音 z/zh：zongguo -> 中国
    let _ = call(json!({
        "type": "update_config",
        "patch": {
            "input_scheme": "full_pinyin",
            "fuzzy_pinyin": { "enabled": true, "z_zh": true }
        }
    }));
    let r4 = call(json!({
        "type": "compose", "version": 1, "session": 1, "request": 4,
        "raw": "zongguo", "seg_start": 0, "confirmed": "", "full_raw": "zongguo",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r4["candidates"][0]["text"], "中国");
    assert_eq!(r4["display_preedit"], "zong'guo");

    // 5. 繁体中文实时输出
    let _ = call(json!({"type": "update_config", "patch": {"traditional_chinese": true}}));
    let r5 = call(json!({
        "type": "compose", "version": 1, "session": 1, "request": 5,
        "raw": "woaixiedaima", "seg_start": 0, "confirmed": "", "full_raw": "woaixiedaima",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r5["candidates"][0]["text"], "我愛寫代碼");
    let _ = call(json!({"type": "update_config", "patch": {"traditional_chinese": false}}));

    // 6. 自定义短语（含多行与动态占位符）、计算器工具、离线符号联想、1-edit 笔误容错与句中中英混输
    let _ = call(json!({
        "type": "save_user_phrases",
        "phrases": [
            {"id":"p1","code":"otohadev","text":"音羽研发组","weight":200,"scheme_filter":"","enabled":true},
            {"id":"p2","code":"sigdyn","text":"音羽团队\n日期：$date\n预算：$$99","weight":200,"scheme_filter":"","enabled":true}
        ]
    }));
    let r6 = call(json!({
        "type": "compose", "version": 1, "session": 1, "request": 6,
        "raw": "otohadev", "seg_start": 0, "confirmed": "", "full_raw": "otohadev",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r6["candidates"][0]["text"], "音羽研发组");
    assert_eq!(r6["candidates"][0]["source"], "otoha_user");

    let r6_dyn = call(json!({
        "type": "compose", "version": 1, "session": 1, "request": 601,
        "raw": "sigdyn", "seg_start": 0, "confirmed": "", "full_raw": "sigdyn",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    let dyn_text = r6_dyn["candidates"][0]["text"].as_str().unwrap();
    assert!(dyn_text.starts_with("音羽团队\n日期："));
    assert!(dyn_text.contains("\n预算：$99"));
    assert!(!dyn_text.contains("$date"));

    let r7 = call(json!({
        "type": "compose", "version": 1, "session": 1, "request": 7,
        "raw": "=128*64", "seg_start": 0, "confirmed": "", "full_raw": "=128*64",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r7["candidates"][0]["text"], "8192");
    assert_eq!(r7["candidates"][0]["source"], "otoha_tool");

    // 6.2 离线符号联想（始终排在中文首选之后）
    let r_sym = call(json!({
        "type": "compose", "version": 1, "session": 1, "request": 701,
        "raw": "jiantou", "seg_start": 0, "confirmed": "", "full_raw": "jiantou",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_sym["candidates"][0]["text"], "箭头");
    let sym_list: Vec<&str> = r_sym["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["text"].as_str())
        .collect();
    assert!(
        sym_list.contains(&"→"),
        "输入 jiantou 应在中文首选之后附带箭头符号候选：{sym_list:?}"
    );

    // 6.3 全拼 1-edit 笔误容错（换位 `zhognwen`、重复击键 `zhonngwen`）
    let r_typo1 = call(json!({
        "type": "compose", "version": 1, "session": 1, "request": 702,
        "raw": "zhognwen", "seg_start": 0, "confirmed": "", "full_raw": "zhognwen",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_typo1["candidates"][0]["text"], "中文");
    let r_typo2 = call(json!({
        "type": "compose", "version": 1, "session": 1, "request": 703,
        "raw": "zhonngwen", "seg_start": 0, "confirmed": "", "full_raw": "zhonngwen",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_typo2["candidates"][0]["text"], "中文");

    // 6.4 句中中英混输自动直通与显式隔音引号混输
    let r_mix1 = call(json!({
        "type": "compose", "version": 1, "session": 1, "request": 704,
        "raw": "woyongrustxiedaima", "seg_start": 0, "confirmed": "", "full_raw": "woyongrustxiedaima",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_mix1["candidates"][0]["text"], "我用Rust写代码");
    let mix1_texts: Vec<&str> = r_mix1["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["text"].as_str())
        .collect();
    assert!(mix1_texts.contains(&"我用 Rust 写代码"));

    let r_mix2 = call(json!({
        "type": "compose", "version": 1, "session": 1, "request": 705,
        "raw": "woxihuan'otoha'shurufa", "seg_start": 0, "confirmed": "", "full_raw": "woxihuan'otoha'shurufa",
        "cycle_index": 0, "allow_hint": false, "client_config_version": 0
    }));
    assert_eq!(r_mix2["candidates"][0]["text"], "我喜欢Otoha输入法");

    // 7. 方案列表、环境体检与统计导出（含自适应剪枝步数遥测）
    let schemes = call(json!({"type": "list_schemes"}));
    assert_eq!(schemes["schemes"].as_array().unwrap().len(), 9);
    let diag = call(json!({"type": "diagnostics"}));
    assert_eq!(diag["ok"], true);
    assert_eq!(diag["lexicon"]["loaded"], true);
    let stats = call(json!({"type": "get_stats", "range": "today"}));
    assert!(stats["report"]["overview"]["beam_steps_pruned"].as_u64().unwrap() > 0);
    let exp = call(json!({"type": "export_stats", "range": "today", "format": "csv"}));
    assert_eq!(exp["ok"], true);

    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_dir_all(&tmp);
}
