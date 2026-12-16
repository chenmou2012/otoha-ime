//! 拼音/双拼切分、1-edit 笔误纠错与全拼简码还音单元测试。
//!
//! 许可证：GPL-3.0-or-later

use super::*;
use std::path::{Path, PathBuf};

fn test_lexicon_path() -> PathBuf {
    if let Some(p) = std::env::var_os("OTOHA_TEST_LEXICON").filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    crate::storage::config::default_data_dir().join("otoha-lexicon.bin")
}

#[test]
fn all_8_schemes_work() {
    let path = test_lexicon_path();
    if !path.is_file() {
        return;
    }
    let lex = Lexicon::open(&path).unwrap();
    let custom = load_custom_double_pinyin(Path::new("/nonexistent-custom-keymap.json"));
    let engine = PinyinEngine::build(&lex, custom);

    // 全拼加权词图多路径：woquxianwan 应同时产出 wo'qu'xi'an'wan 与 wo'qu'xian'wan 进入 Top-3
    let fp = engine.parse_paths("full_pinyin", "woquxianwan", 0, 3, &lex);
    assert!(!fp.is_empty());
    assert!(
        fp.iter().any(|p| path_signature(p) == "wo'qu'xian'wan"),
        "woquxianwan Top-3 应包含 wo'qu'xian'wan，实际：{:?}",
        fp.iter().map(|p| path_signature(p)).collect::<Vec<_>>()
    );
    assert!(
        fp.iter().any(|p| path_signature(p) == "wo'qu'xi'an'wan"),
        "woquxianwan Top-3 应包含 wo'qu'xi'an'wan，实际：{:?}",
        fp.iter().map(|p| path_signature(p)).collect::<Vec<_>>()
    );

    // 小鹤双拼：jbtm -> jin'tian；vsgorf -> zhong'guo'ren
    let fly = engine.parse_paths("flypy", "jbtm", 0, 3, &lex);
    assert_eq!(path_signature(&fly[0]), "jin'tian");
    let fly_zgr = engine.parse_paths("flypy", "vsgorf", 0, 3, &lex);
    assert_eq!(path_signature(&fly_zgr[0]), "zhong'guo'ren");

    // 微软双拼（含分号 `;` -> ing）：m;tm = ming tian
    assert!(engine.scheme_uses_semicolon("mspy"));
    assert!(engine.scheme_uses_semicolon("sogou"));
    assert!(engine.scheme_uses_semicolon("ziguang"));
    assert!(!engine.scheme_uses_semicolon("flypy"));
    let mspy = engine.parse_paths("mspy", "m;tm", 0, 3, &lex);
    assert_eq!(path_signature(&mspy[0]), "ming'tian");

    // 自然码：jntm -> jin'tian
    let zrm = engine.parse_paths("zrm", "jntm", 0, 3, &lex);
    assert_eq!(path_signature(&zrm[0]), "jin'tian");

    // 智能 ABC：zh=a, ong=s -> asgo = zhong'guo
    let abc = engine.parse_paths("abc", "asgo", 0, 3, &lex);
    assert_eq!(path_signature(&abc[0]), "zhong'guo");

    // 紫光：zh=u, ong=h -> uhgo = zhong'guo
    let zg = engine.parse_paths("ziguang", "uhgo", 0, 3, &lex);
    assert_eq!(path_signature(&zg[0]), "zhong'guo");

    // 拼音加加：zh=v, ong=y -> vygo = zhong'guo
    let jj = engine.parse_paths("jiajia", "vygo", 0, 3, &lex);
    assert_eq!(path_signature(&jj[0]), "zhong'guo");

    // 全拼单声母 `m`/`n` 不应被当作完整音节截断前缀；单音节 + 未完声母须正常产出 partial
    assert!(engine.parse_paths("full_pinyin", "n", 0, 3, &lex).is_empty());
    assert!(engine.parse_paths("full_pinyin", "m", 0, 3, &lex).is_empty());
    assert!(!engine.collect_tail_syllable_ids("full_pinyin", "n").is_empty());
    assert!(!engine.collect_tail_syllable_ids("full_pinyin", "m").is_empty());

    let nih = engine.parse_with_tail("full_pinyin", "nih", 0, 3, 1, true, &lex);
    assert!(
        nih.partial && !nih.restored && nih.paths.len() == 1 && path_signature(&nih.paths[0]) == "ni"
    );
    let wom = engine.parse_with_tail("full_pinyin", "wom", 0, 3, 1, true, &lex);
    assert!(wom.partial && !wom.restored && path_signature(&wom.paths[0]) == "wo");

    // 小鹤双拼第 3 键（1 完整音节 + 1 声母）及尾双键误敲恢复
    let jbt = engine.parse_with_tail("flypy", "jbt", 0, 3, 1, true, &lex);
    assert!(jbt.partial && !jbt.restored && path_signature(&jbt.paths[0]) == "jin");
    let typo = engine.parse_with_tail("flypy", "jbtmtmqivn", 0, 3, 1, true, &lex);
    assert!(typo.partial && !typo.restored && path_signature(&typo.paths[0]) == "jin'tian'tian'qi");

    // 全拼声母简拼拆分
    assert_eq!(engine.split_initial_tokens("nh"), Some(vec![(0, 1), (1, 2)]));
    assert_eq!(engine.split_initial_tokens("zhg"), Some(vec![(0, 2), (2, 3)]));
}

#[test]
fn full_pinyin_abbr_and_mixed_restoration() {
    let path = test_lexicon_path();
    if !path.is_file() {
        return;
    }
    let lex = Lexicon::open(&path).unwrap();
    let custom = load_custom_double_pinyin(Path::new("/nonexistent-custom-keymap.json"));
    let engine = PinyinEngine::build(&lex, custom);

    // 1. 正常全拼不触发还音
    for normal in ["woquxianwan", "jintian", "fangan", "zhongguo"] {
        let r = engine.parse_with_tail("full_pinyin", normal, 0, 3, 1, true, &lex);
        assert!(
            !r.partial && !r.restored && !r.paths.is_empty(),
            "正常全拼 {normal} 不应触发还音"
        );
    }

    // 2. 日常全拼打字中途单个未完尾段：走 partial 路径，不误触发还音
    for mid in ["nih", "wom", "xianz", "jintiant", "zhongguor", "buhaoyis"] {
        let r = engine.parse_with_tail("full_pinyin", mid, 0, 3, 1, true, &lex);
        assert!(
            r.partial && !r.restored && !r.paths.is_empty(),
            "单未完尾段 {mid} 应保持 partial=true, restored=false，实际：{r:?}"
        );
    }

    // 3. 纯简拼、词内简全混拼与长句混拼词图还音校验（目标路径应落入 Top-3）
    let cases: &[(&str, &[&str])] = &[
        ("nh", &["nv'hai", "ni'hui", "nan'hai", "nin'hao", "ni'hao"]),
        ("wm", &["wo'men"]),
        ("wsm", &["wei'shen'me"]),
        ("zhg", &["zhong'guo"]),
        ("zgr", &["zhong'guo'ren"]),
        ("zgrm", &["zhong'guo'ren'min"]),
        ("bhys", &["bu'hao'yi'si"]),
        ("nhao", &["ni'hao", "nin'hao"]),
        ("wshi", &["wo'shi"]),
        ("jtian", &["jin'tian"]),
        ("zhguo", &["zhong'guo"]),
        ("zguo", &["zhong'guo"]),
        ("wshizgr", &["wo'shi'zhong'guo'ren"]),
        ("woshizgr", &["wo'shi'zhong'guo'ren"]),
        ("jintianzhg", &["jin'tian'zhong'guo"]),
        ("xianzzenmban", &["xian'zai'zen'me'ban"]),
        ("wmjtianxiangquchfan", &["wo'men'jin'tian'xiang'qu'chi'fan"]),
        ("wjintianqu", &["wo'jin'tian'qu"]),
        ("jintianwsm", &["jin'tian'wei'shen'me"]),
    ];
    for &(raw, accepted) in cases {
        let r = engine.parse_with_tail("full_pinyin", raw, 0, 3, 1, true, &lex);
        let sigs: Vec<String> = r.paths.iter().map(|p| path_signature(p)).collect();
        assert!(
            r.restored && !r.partial,
            "用例 {raw} 应命中词图还音（restored=true, partial=false），实际：{sigs:?}"
        );
        assert!(
            sigs.iter().any(|s| accepted.contains(&s.as_str())),
            "用例 {raw} 期望命中 {accepted:?} 之一，实际还原路径：{sigs:?}"
        );
    }

    // 4. 字节偏移对齐校验：wshizgr 局部选词「我是」后的切分结束位置应精确为字节 4
    let ws = engine.parse_with_tail("full_pinyin", "wshizgr", 0, 3, 1, true, &lex);
    assert_eq!(ws.paths[0][0].start, 0);
    assert_eq!(ws.paths[0][0].end, 1);
    assert_eq!(ws.paths[0][1].start, 1);
    assert_eq!(ws.paths[0][1].end, 4);
    assert_eq!(ws.paths[0][2].start, 4);
    assert_eq!(ws.paths[0][4].end, 7);

    // 5. 末尾误敲非法字符回退防闪烁：nhaov -> partial=true, restored=true (prefix nhao)
    let typo = engine.parse_with_tail("full_pinyin", "nhaov", 0, 3, 1, true, &lex);
    assert!(typo.partial && typo.restored && typo.partial_end == 4);

    // 6. 关闭 abbr_pinyin_enabled 时彻底关闭还音
    let off = engine.parse_with_tail("full_pinyin", "wshizgr", 0, 3, 1, false, &lex);
    assert!(!off.restored);

    // 7. 非 ASCII 或空输入不得触发 UTF-8 字节边界切片 panic
    assert_eq!(split_initial_final(""), ("", ""));
    assert_eq!(split_initial_final("测试"), ("", "测试"));
    for bad in ["测试", "ni好", "好ni", "zh测", "中"] {
        let _ = engine.split_initial_tokens(bad);
        let _ = engine.longest_full_prefix_len(bad);
        let _ = engine.parse_with_tail("full_pinyin", bad, 0, 3, 1, true, &lex);
        let _ = engine.parse_with_tail("flypy", bad, 0, 3, 1, false, &lex);
    }
}

/// 构造一份最小合法 OLEX v1 词库并打开（无外部文件依赖，保证 CI 与单机全平台必跑）。
fn build_test_olex_v1(singles: &[(&str, &str, u32)], phrases: &[(&[&str], &str, u32)]) -> Lexicon {
    use crate::engine::lexicon::pack_phrase_key;
    use sha2::{Digest, Sha256};

    const HEADER_SIZE: usize = 64;
    const DIR_ENTRY_SIZE: usize = 24;
    let mut pool = Vec::<u8>::new();
    let mut add_str = |s: &str| -> (u32, u16) {
        let off = pool.len() as u32;
        pool.extend_from_slice(s.as_bytes());
        (off, s.len() as u16)
    };

    let mut syl_to_id = std::collections::HashMap::<&str, u16>::new();
    let mut sec1 = Vec::<u8>::new();
    sec1.extend_from_slice(&0u32.to_le_bytes());
    sec1.extend_from_slice(&0u32.to_le_bytes());
    let mut sec2 = Vec::<u8>::new();
    sec2.extend_from_slice(&0u32.to_le_bytes());
    sec2.extend_from_slice(&0u32.to_le_bytes());
    let mut sec3 = Vec::<u8>::new();
    let mut single_cursor = 0u32;

    for &(syl, ch, w) in singles {
        let sid = (syl_to_id.len() + 1) as u16;
        syl_to_id.insert(syl, sid);
        let (so, sl) = add_str(syl);
        sec1.extend_from_slice(&so.to_le_bytes());
        sec1.extend_from_slice(&(sl as u32).to_le_bytes());
        let (co, cl) = add_str(ch);
        sec2.extend_from_slice(&single_cursor.to_le_bytes());
        sec2.extend_from_slice(&1u32.to_le_bytes());
        sec3.extend_from_slice(&co.to_le_bytes());
        sec3.extend_from_slice(&cl.to_le_bytes());
        sec3.extend_from_slice(&0u16.to_le_bytes());
        sec3.extend_from_slice(&w.to_le_bytes());
        single_cursor += 1;
    }

    let mut phrase_rows: Vec<(u64, u32, u16, u32)> = phrases
        .iter()
        .map(|&(syls, text, w)| {
            let ids: Vec<u16> = syls.iter().map(|s| syl_to_id[s]).collect();
            let key = pack_phrase_key(&ids).expect("合法 2–4 音节键");
            let (to, tl) = add_str(text);
            (key, to, tl, w)
        })
        .collect();
    phrase_rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.3.cmp(&a.3)));
    let mut sec4 = Vec::<u8>::new();
    for (key, to, tl, w) in &phrase_rows {
        sec4.extend_from_slice(&key.to_le_bytes());
        sec4.extend_from_slice(&to.to_le_bytes());
        sec4.extend_from_slice(&tl.to_le_bytes());
        sec4.extend_from_slice(&0u16.to_le_bytes());
        sec4.extend_from_slice(&w.to_le_bytes());
    }

    let syl_cnt = syl_to_id.len() as u32;
    let mut body = vec![0u8; 7 * DIR_ENTRY_SIZE];
    let push_sec = |b: &mut Vec<u8>, data: &[u8]| -> (u64, u64) {
        let off = (HEADER_SIZE + b.len()) as u64;
        b.extend_from_slice(data);
        (off, data.len() as u64)
    };
    let (pool_off, pool_len) = push_sec(&mut body, &pool);
    let (s1_off, s1_len) = push_sec(&mut body, &sec1);
    let (s2_off, s2_len) = push_sec(&mut body, &sec2);
    let (s3_off, s3_len) = push_sec(&mut body, &sec3);
    let (s4_off, s4_len) = push_sec(&mut body, &sec4);
    let (s5_off, s5_len) = push_sec(&mut body, &[]);
    let (s8_off, s8_len) = push_sec(&mut body, &[]);

    let entries: [(u32, u64, u64, u32); 7] = [
        (1, s1_off, s1_len, syl_cnt + 1),
        (2, s2_off, s2_len, syl_cnt + 1),
        (3, s3_off, s3_len, single_cursor),
        (4, s4_off, s4_len, phrase_rows.len() as u32),
        (5, s5_off, s5_len, 0),
        (7, pool_off, pool_len, pool.len() as u32),
        (8, s8_off, s8_len, 0),
    ];
    for (i, (k, off, len, cnt)) in entries.into_iter().enumerate() {
        let base = i * DIR_ENTRY_SIZE;
        body[base..base + 4].copy_from_slice(&k.to_le_bytes());
        body[base + 4..base + 12].copy_from_slice(&off.to_le_bytes());
        body[base + 12..base + 20].copy_from_slice(&len.to_le_bytes());
        body[base + 20..base + 24].copy_from_slice(&cnt.to_le_bytes());
    }
    let digest = Sha256::digest(&body);
    let mut raw = Vec::with_capacity(HEADER_SIZE + body.len());
    raw.extend_from_slice(b"OLEX");
    raw.extend_from_slice(&1u32.to_le_bytes());
    raw.extend_from_slice(&0u32.to_le_bytes());
    raw.extend_from_slice(&syl_cnt.to_le_bytes());
    raw.extend_from_slice(&7u32.to_le_bytes());
    raw.extend_from_slice(&[0u8; 12]);
    raw.extend_from_slice(digest.as_slice());
    raw.extend_from_slice(&body);

    let tmp = std::env::temp_dir().join(format!("otoha-olex-v1-{}.bin", uuid::Uuid::new_v4()));
    std::fs::write(&tmp, &raw).unwrap();
    let lex = Lexicon::open(&tmp).unwrap();
    let _ = std::fs::remove_file(&tmp);
    lex
}

#[test]
fn pinyin_engine_all_9_schemes_adversarial_utf8_fuzz() {
    let path = test_lexicon_path();
    let lex = if path.is_file() {
        Lexicon::open(&path).unwrap()
    } else {
        // CI 无本机词库时自建最小 OLEX v1 文件以保证全平台必跑
        build_test_olex_v1(
            &[
                ("ni", "你", 1000), ("hao", "好", 1000), ("shi", "世", 1000),
                ("jie", "界", 1000), ("zhong", "中", 1000), ("guo", "国", 1000),
                ("an", "安", 1000), ("ang", "昂", 1000), ("en", "恩", 1000),
                ("eng", "鞥", 1000), ("in", "因", 1000), ("ing", "应", 1000),
                ("li", "力", 1000), ("fa", "发", 1000), ("ha", "哈", 1000),
                ("ri", "日", 1000), ("zi", "字", 1000), ("zhi", "知", 1000),
                ("ci", "词", 1000), ("chi", "吃", 1000), ("si", "思", 1000),
            ],
            &[(&["ni", "hao"], "你好", 5000)],
        )
    };
    let custom = load_custom_double_pinyin(Path::new("/nonexistent-custom-keymap.json"));
    let engine = PinyinEngine::build(&lex, custom);
    let schemes = [
        "full_pinyin",
        "flypy",
        "zrm",
        "mspy",
        "sogou",
        "abc",
        "ziguang",
        "jiajia",
        "custom",
    ];
    let tokens = [
        "ni", "hao", "shi", "jie", "zh", "ch", "sh", "an", "ang", "en", "eng", "in", "ing",
        "l", "n", "f", "h", "v", "u", "'", ";", " ", "1", "A", "中", "😀", "\0", "\n",
    ];

    let mut rng: u64 = 0x517C_C1B7_2722_0A95;
    let next_u64 = |s: &mut u64| -> u64 {
        *s ^= *s << 13;
        *s ^= *s >> 7;
        *s ^= *s << 17;
        *s
    };

    for step in 0..1_200usize {
        let scheme = schemes[step % schemes.len()];
        let segs = (next_u64(&mut rng) as usize) % 10;
        let mut raw = String::new();
        for _ in 0..segs {
            raw.push_str(tokens[(next_u64(&mut rng) as usize) % tokens.len()]);
        }
        let abbr = (step & 1) == 0;
        let res = engine.parse_with_tail(scheme, &raw, 0, 3, 1, abbr, &lex);
        assert!(res.partial_end <= raw.len());
        assert!(raw.is_char_boundary(res.partial_end));
        for path in &res.paths {
            let mut prev_end = 0usize;
            for syl in path {
                assert!(syl.start <= syl.end && syl.end <= raw.len());
                assert!(raw.is_char_boundary(syl.start) && raw.is_char_boundary(syl.end));
                assert!(syl.start >= prev_end);
                prev_end = syl.end;
            }
        }
    }
}

#[test]
fn typo_1edit_guards_work() {
    let lex = build_test_olex_v1(
        &[
            ("zhong", "中", 500), ("zong", "总", 200),
            ("wen", "文", 500), ("weng", "翁", 100),
            ("jin", "今", 500), ("tian", "天", 500),
            ("ba", "吧", 100), ("ma", "吗", 100),
        ],
        &[
            (&["zhong", "wen"], "中文", 500_000),
            (&["jin", "tian"], "今天", 500_000),
        ],
    );

    let engine = PinyinEngine::build(
        &lex,
        load_custom_double_pinyin(Path::new("/nonexistent-custom-keymap.json")),
    );

    // 1-edit 笔误容错：相邻换位（zhognwen -> zhong'wen）与重复键去重（zhonngwen / jintiann）
    let lq = LexiconQueryEngine::from_lexicon(&lex);
    let swap_paths = engine
        .try_typo_1edit_paths("zhognwen", 2, 3, lq)
        .expect("相邻换位应命中 中文");
    assert_eq!(path_signature(&swap_paths[0]), "zhong'wen");
    assert_eq!(swap_paths[0][0].start, 2);
    assert_eq!(swap_paths[0][1].end, 10);

    let dedup_paths = engine
        .try_typo_1edit_paths("zhonngwen", 0, 3, lq)
        .expect("误连击去重应命中 中文");
    assert_eq!(path_signature(&dedup_paths[0]), "zhong'wen");
    assert_eq!(dedup_paths[0][0].start, 0);
    assert_eq!(dedup_paths[0][0].end, 6);
    assert_eq!(dedup_paths[0][1].start, 6);
    assert_eq!(dedup_paths[0][1].end, 9);

    let dedup_tail = engine
        .try_typo_1edit_paths("jintiann", 0, 3, lq)
        .expect("尾字母重击应命中 今天");
    assert_eq!(path_signature(&dedup_tail[0]), "jin'tian");
    assert_eq!(dedup_tail[0][1].end, 8);

    // 未命中词库词组的 1-edit（bmaa -> ba'ma 无二字词条）必须拒绝，避免误改
    assert!(engine.try_typo_1edit_paths("bmaa", 0, 3, lq).is_none());
}

#[test]
fn full_lattice_handles_multi_ambiguity_long_sentence_over_14_syllables() {
    // 构造 16+ 音节长句，包含三处同时存在的歧义点：`xian/xi'an`、`ping'an/pin'gan`、`fang'an/fan'gan`
    let lex = build_test_olex_v1(
        &[
            ("wo", "我", 600_000),
            ("xian", "先", 300_000),
            ("zai", "在", 500_000),
            ("qu", "去", 400_000),
            ("xi", "西", 300_000),
            ("an", "安", 350_000),
            ("kan", "看", 400_000),
            ("yi", "一", 800_000),
            ("xia", "下", 400_000),
            ("ping", "平", 300_000),
            ("pin", "品", 200_000),
            ("gan", "感", 300_000),
            ("yin", "银", 250_000),
            ("hang", "行", 350_000),
            ("de", "的", 1_000_000),
            ("fang", "方", 500_000),
            ("fan", "反", 300_000),
        ],
        &[
            (&["xian", "zai"], "现在", 800_000),
            (&["wo", "qu"], "我去", 200_000),
            (&["xi", "an"], "西安", 400_000),
            (&["yi", "xia"], "一下", 700_000),
            (&["ping", "an"], "平安", 600_000),
            (&["pin", "gan"], "品感", 50_000),
            (&["yin", "hang"], "银行", 700_000),
            (&["fang", "an"], "方案", 750_000),
            (&["fan", "gan"], "反感", 120_000),
            (&["ping", "an", "yin", "hang"], "平安银行", 500_000),
        ],
    );
    let engine = PinyinEngine::build(
        &lex,
        load_custom_double_pinyin(Path::new("/nonexistent-custom-keymap.json")),
    );
    let lq = LexiconQueryEngine::from_lexicon(&lex);
    let raw = "woxianzaiquxiankanyixiapinganyinhangdefangan";
    let (paths, deltas) = engine.parse_paths_with_query("full_pinyin", raw, 0, 3, lq);
    assert!(paths.len() >= 2, "长句多歧义应产出多条候选切分，实际：{:?}", paths);
    assert_eq!(paths.len(), deltas.len());
    assert_eq!(deltas[0], 0.0);
    let expected = "wo'xian'zai'qu'xi'an'kan'yi'xia'ping'an'yin'hang'de'fang'an";
    assert_eq!(paths[0].len(), 16, "验证路径音节数严格大于旧版 14 上限");
    assert_eq!(
        path_signature(&paths[0]),
        expected,
        "16 音节三歧义长句最优切分应一步命中，实际：{:?}",
        paths.iter().map(|p| path_signature(p)).collect::<Vec<_>>()
    );
}

#[test]
fn full_lattice_anti_oversplitting_and_explicit_apostrophe() {
    let lex = build_test_olex_v1(
        &[
            // 背景占位音节，使合成词库的单字/词组配分函数接近真实全量词库量级
            ("ba", "把", 1_800_000_000),
            ("zhong", "中", 7_000_000),
            ("guo", "过", 7_000_000),
            ("gu", "古", 600_000),
            ("o", "哦", 3_500_000),
            ("jin", "进", 2_700_000),
            ("tian", "天", 6_700_000),
            ("ti", "提", 1_000_000),
            ("an", "按", 3_800_000),
            ("xi", "洗", 2_200_000),
            ("xian", "先", 1_600_000),
            ("fang", "放", 7_700_000),
            ("fan", "翻", 1_300_000),
            ("gan", "感", 2_500_000),
        ],
        &[
            (&["ba", "ba"], "爸爸", 2_000_000_000),
            (&["ba", "ba", "ba"], "爸爸爸", 2_000_000_000),
            (&["ba", "ba", "ba", "ba"], "爸爸爸爸", 1_500_000_000),
            (&["zhong", "guo"], "中国", 500_000),
            (&["zhong", "gu"], "中古", 5_000),
            (&["jin", "tian"], "今天", 500_000),
            (&["ti", "an"], "提案", 180_000),
            (&["xi", "an"], "西安", 60_000),
            (&["fang", "an"], "方案", 500_000),
            (&["fan", "gan"], "反感", 75_000),
        ],
    );
    let engine = PinyinEngine::build(
        &lex,
        load_custom_double_pinyin(Path::new("/nonexistent-custom-keymap.json")),
    );
    let lq = LexiconQueryEngine::from_lexicon(&lex);

    // 高频词防过度拆分：zhongguo 与 jintian 仅输出常规切分，过滤低先验伪拆
    let (zg, _) = engine.parse_paths_with_query("full_pinyin", "zhongguo", 0, 3, lq);
    assert_eq!(zg.len(), 1);
    assert_eq!(path_signature(&zg[0]), "zhong'guo");

    let (jt, _) = engine.parse_paths_with_query("full_pinyin", "jintian", 0, 3, lq);
    assert_eq!(jt.len(), 1);
    assert_eq!(path_signature(&jt[0]), "jin'tian");

    // 真实歧义词自然竞争并保留备选
    let (fa, fa_deltas) = engine.parse_paths_with_query("full_pinyin", "fangan", 0, 3, lq);
    assert_eq!(path_signature(&fa[0]), "fang'an");
    assert!(fa.iter().any(|p| path_signature(p) == "fan'gan"));
    assert!(fa_deltas[1] < 0.0);

    // 显式隔音符严格约束边界
    let (xa, _) = engine.parse_paths_with_query("full_pinyin", "xi'an", 0, 3, lq);
    assert_eq!(xa.len(), 1);
    assert_eq!(path_signature(&xa[0]), "xi'an");
    assert_eq!(xa[0][0].start, 0);
    assert_eq!(xa[0][0].end, 2);
    assert_eq!(xa[0][1].start, 3);
    assert_eq!(xa[0][1].end, 5);
}

#[test]
fn lexicon_query_engine_multi_olp_stacking_long_phrases_relative_boost_and_tombstones() {
    use crate::engine::lexicon::{
        olex_v2::{BuilderPhraseEntry, BuilderSingleEntry, BuilderTombstoneEntry, OlexV2Builder},
        stack::LexiconStack,
    };
    use crate::package::olp::OlpLoadMode;
    use sha2::{Digest, Sha256};

    let tmp = std::env::temp_dir().join(format!(
        "otoha-lq-engine-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 基础 OLEX v1：只有单字与旧词 `fan'gan`（反感），尚无 `fang'an` 与 5 字领域长词
    let base_lex = build_test_olex_v1(
        &[
            ("fang", "方", 300_000),
            ("fan", "反", 300_000),
            ("gan", "感", 300_000),
            ("an", "安", 300_000),
            ("wo", "我", 500_000),
            ("xi", "西", 300_000),
            ("xian", "先", 300_000),
            ("gong", "工", 300_000),
            ("cheng", "程", 300_000),
            ("shi", "师", 300_000),
        ],
        &[
            (&["fan", "gan"], "反感", 500_000),
            (&["xi", "an"], "西安", 40_000),
        ],
    );
    let engine = PinyinEngine::build(
        &base_lex,
        load_custom_double_pinyin(Path::new("/nonexistent-custom-keymap.json")),
    );

    let write_pack = |dir: &Path, id: &str, role: &str, prio: i32, norm: &str, boost: f64, caps: &[&str], bytes: &[u8], secs: &[u32]| {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("lexicon.olex"), bytes).unwrap();
        let sha = format!("{:x}", Sha256::digest(bytes));
        let manifest = serde_json::json!({
            "spec_version": "olp/1.0",
            "lexicon_id": id,
            "version": "1.0.0",
            "role": role,
            "required_capabilities": caps,
            "compatibility": { "min_runtime_version": "0.4.2-rc.1", "syllable_normalization": "otoha_pinyin_v1" },
            "storage": {
                "file": "lexicon.olex", "olex_version": 2, "size_bytes": bytes.len(),
                "sha256": sha, "page_align": 4096, "recommended_load_mode": "resident",
                "present_sections": secs
            },
            "weight_scale": {
                "norm_mode": norm, "default_priority": prio, "log_bias": 0.0,
                "max_boost": boost, "domain_tags": ["test"]
            },
            "policy": null,
            "metadata": { "name": id, "license": "MIT" }
        });
        let m_bytes = serde_json::to_vec_pretty(&manifest).unwrap();
        let m_sha = format!("{:x}", Sha256::digest(&m_bytes));
        std::fs::write(dir.join("manifest.json"), &m_bytes).unwrap();
        std::fs::write(dir.join("COMPLETE"), format!("spec=olp/1.0\nmanifest_sha256={m_sha}\n")).unwrap();
    };

    // 外部领域包 1（LogProb）：注入 5 字长词 `xi'an'gong'cheng'shi`（西安工程师）
    let mut dom = OlexV2Builder::new();
    dom.singles.push(BuilderSingleEntry {
        syllable: "xi".into(),
        text: "西".into(),
        weight: 100,
        entry_flags: 0,
        tags: vec![],
    });
    dom.long_phrases.push(BuilderPhraseEntry {
        syllables: vec!["xi".into(), "an".into(), "gong".into(), "cheng".into(), "shi".into()],
        text: "西安工程师".into(),
        weight: 900_000,
        entry_flags: 0,
        tags: vec!["tech".into()],
    });
    let dom_bytes = dom.build_bytes().unwrap();
    let dom_dir = tmp.join("dom");
    write_pack(
        &dom_dir,
        "dom-long",
        "domain",
        200,
        "log_prob",
        0.0,
        &["olex_v2", "long_phrases", "entry_tags"],
        &dom_bytes,
        &[1, 2, 3, 4, 7, 10, 12],
    );

    // 外部补丁包 2（RelativeBoost + 墓碑）：提权 `fang'an`（方案）并墓碑屏蔽旧词 `fan'gan`（反感）
    let mut patch = OlexV2Builder::new();
    patch.phrases_2_4.push(BuilderPhraseEntry {
        syllables: vec!["fang".into(), "an".into()],
        text: "方案".into(),
        weight: 800_000,
        entry_flags: 0,
        tags: vec!["patch".into()],
    });
    patch.tombstones.push(BuilderTombstoneEntry {
        text: "反感".into(),
        syllables: Some(vec!["fan".into(), "gan".into()]),
    });
    let patch_bytes = patch.build_bytes().unwrap();
    let patch_dir = tmp.join("patch");
    write_pack(
        &patch_dir,
        "patch-boost",
        "patch",
        300,
        "relative_boost",
        3.0,
        &["olex_v2", "tombstones", "entry_tags"],
        &patch_bytes,
        &[1, 4, 7, 11, 12],
    );

    let base_arc = std::sync::Arc::new(base_lex);
    let mut stack = LexiconStack::from_embedded_v1(base_arc.clone());
    stack
        .mount_olp_dir(&dom_dir, Some(OlpLoadMode::Resident), None, 0.0, false, true)
        .unwrap();
    stack
        .mount_olp_dir(&patch_dir, Some(OlpLoadMode::Resident), None, 0.0, false, true)
        .unwrap();
    let lq = LexiconQueryEngine::new(&base_arc, Some(&stack));

    // 1. 验证 RelativeBoost 锚定在负对数概率空间，不出现正值量纲爆炸
    let fang = base_arc.syllable_id("fang").unwrap();
    let an = base_arc.syllable_id("an").unwrap();
    let fan = base_arc.syllable_id("fan").unwrap();
    let gan = base_arc.syllable_id("gan").unwrap();
    let fang_an_lp = lq.top_phrase_log_prob(&[fang, an]).expect("补丁包方案应可查");
    assert!(
        fang_an_lp < 0.0,
        "RelativeBoost 必须锚定在负对数概率空间，实际：{fang_an_lp}"
    );

    // 2. 验证高优墓碑在查询与词图切分两端同时屏蔽 `fan'gan`
    assert!(!lq.has_phrase(&[fan, gan], "反感"));
    assert!(lq.top_phrase_log_prob(&[fan, gan]).is_none());
    let (fa_paths, _) = engine.parse_paths_with_query("full_pinyin", "fangan", 0, 3, lq);
    assert_eq!(path_signature(&fa_paths[0]), "fang'an");

    // 3. 验证 5 字 OLEX v2 长词引导加权词图切分 `xiangongchengshi -> xi'an'gong'cheng'shi`
    let (long_paths, _) =
        engine.parse_paths_with_query("full_pinyin", "xiangongchengshi", 0, 3, lq);
    assert_eq!(
        path_signature(&long_paths[0]),
        "xi'an'gong'cheng'shi",
        "外部 OLP 5 字长词应直接引导切分为 xi'an'gong'cheng'shi，实际：{:?}",
        long_paths.iter().map(|p| path_signature(p)).collect::<Vec<_>>()
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn full_lattice_adversarial_vowel_chain_stays_within_budget() {
    let lex = build_test_olex_v1(
        &[
            ("a", "啊", 200_000),
            ("e", "额", 200_000),
            ("o", "哦", 200_000),
            ("ai", "爱", 500_000),
            ("ao", "奥", 300_000),
            ("ou", "欧", 200_000),
            ("an", "安", 400_000),
        ],
        &[
            (&["a", "a"], "啊啊", 50_000),
            (&["e", "e"], "额额", 50_000),
            (&["o", "o"], "哦哦", 50_000),
            (&["ai", "a"], "爱啊", 60_000),
        ],
    );
    let engine = PinyinEngine::build(
        &lex,
        load_custom_double_pinyin(Path::new("/nonexistent-custom-keymap.json")),
    );
    let lq = LexiconQueryEngine::from_lexicon(&lex);

    for raw in [
        "a".repeat(64),
        "e".repeat(64),
        "o".repeat(64),
        "aoe".repeat(21),
    ] {
        let t0 = std::time::Instant::now();
        let (paths, deltas) = engine.parse_paths_with_query("full_pinyin", &raw, 0, 3, lq);
        let elapsed = t0.elapsed();
        assert!(!paths.is_empty(), "病态输入 {raw} 不应返回空路径");
        assert_eq!(paths.len(), deltas.len());
        assert!(paths.len() <= 3);
        assert!(
            elapsed < std::time::Duration::from_millis(50),
            "病态输入切分耗时超预算：{elapsed:?}"
        );
    }
}
