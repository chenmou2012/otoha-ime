//! 拼音/双拼切分、模糊音规范化与全拼简码还音单元测试。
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
fn all_8_schemes_and_fuzzy_work() {
    let path = test_lexicon_path();
    if !path.is_file() {
        return;
    }
    let lex = Lexicon::open(&path).unwrap();
    let custom = load_custom_double_pinyin(Path::new("/nonexistent-custom-keymap.json"));
    let engine = PinyinEngine::build(&lex, custom);

    // 全拼多路径：woquxianwan -> wo qu xian wan + wo qu xi an wan
    let fp = engine.parse_paths("full_pinyin", "woquxianwan", 0, 3, &lex);
    assert!(!fp.is_empty());
    assert_eq!(path_signature(&fp[0]), "wo'qu'xian'wan");
    assert!(fp.iter().any(|p| path_signature(p) == "wo'qu'xi'an'wan"));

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

    // 模糊音扩展：zong -> [zong, zhong]
    let fuzzy = FuzzyPinyinConfig {
        enabled: true,
        z_zh: true,
        an_ang: true,
        ..Default::default()
    };
    let exp = expand_fuzzy_syllables("zong", &fuzzy, &lex);
    assert!(exp.contains(&"zhong".to_owned()));
    let exp2 = expand_fuzzy_syllables("zan", &fuzzy, &lex);
    assert!(exp2.contains(&"zhan".to_owned()) && exp2.contains(&"zhang".to_owned()));

    // 模糊音 Viterbi 路径规范化：低频模糊拼写纠偏至高频词，同频真词保留原拼写
    let zongguo = engine.parse_paths("full_pinyin", "zongguo", 0, 3, &lex);
    let (canon_zg, gain_zg) = canonicalize_fuzzy_path(&zongguo[0], &fuzzy, &lex)
        .expect("zongguo 开启 z/zh 应规范化至 zhong'guo");
    assert_eq!(path_signature(&canon_zg), "zhong'guo");
    assert!(gain_zg > 0.0);

    let zongjie = engine.parse_paths("full_pinyin", "zongjie", 0, 3, &lex);
    assert!(
        canonicalize_fuzzy_path(&zongjie[0], &fuzzy, &lex).is_none(),
        "同频真词 zongjie（总结）应保留原拼写不被误改"
    );

    let fuzzy_sz = FuzzyPinyinConfig {
        enabled: true,
        z_zh: true,
        s_sh: true,
        ..Default::default()
    };
    let sjzg = engine.parse_paths("full_pinyin", "sijianzongguoren", 0, 3, &lex);
    let (canon_sjzg, _) = canonicalize_fuzzy_path(&sjzg[0], &fuzzy_sz, &lex)
        .expect("sijianzongguoren 开启 z/zh + s/sh 应规范化至 shi'jian'zhong'guo'ren");
    assert_eq!(path_signature(&canon_sjzg), "shi'jian'zhong'guo'ren");

    // 全拼单声母 `m`/`n` 不应被当作完整音节截断前缀；单音节 + 未完声母须正常产出 partial
    assert!(engine.parse_paths("full_pinyin", "n", 0, 3, &lex).is_empty());
    assert!(engine.parse_paths("full_pinyin", "m", 0, 3, &lex).is_empty());
    assert!(!engine.collect_tail_syllable_ids("full_pinyin", "n").is_empty());
    assert!(!engine.collect_tail_syllable_ids("full_pinyin", "m").is_empty());

    let nih = engine.parse_with_tail("full_pinyin", "nih", 0, 3, 1, true, None, &lex);
    assert!(
        nih.partial && !nih.restored && nih.paths.len() == 1 && path_signature(&nih.paths[0]) == "ni"
    );
    let wom = engine.parse_with_tail("full_pinyin", "wom", 0, 3, 1, true, None, &lex);
    assert!(wom.partial && !wom.restored && path_signature(&wom.paths[0]) == "wo");

    // 小鹤双拼第 3 键（1 完整音节 + 1 声母）及尾双键误敲恢复
    let jbt = engine.parse_with_tail("flypy", "jbt", 0, 3, 1, true, None, &lex);
    assert!(jbt.partial && !jbt.restored && path_signature(&jbt.paths[0]) == "jin");
    let typo = engine.parse_with_tail("flypy", "jbtmtmqivn", 0, 3, 1, true, None, &lex);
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
        let r = engine.parse_with_tail("full_pinyin", normal, 0, 3, 1, true, None, &lex);
        assert!(
            !r.partial && !r.restored && !r.paths.is_empty(),
            "正常全拼 {normal} 不应触发还音"
        );
    }

    // 2. 日常全拼打字中途单个未完尾段：走 partial 路径，不误触发还音
    for mid in ["nih", "wom", "xianz", "jintiant", "zhongguor", "buhaoyis"] {
        let r = engine.parse_with_tail("full_pinyin", mid, 0, 3, 1, true, None, &lex);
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
        let r = engine.parse_with_tail("full_pinyin", raw, 0, 3, 1, true, None, &lex);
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
    let ws = engine.parse_with_tail("full_pinyin", "wshizgr", 0, 3, 1, true, None, &lex);
    assert_eq!(ws.paths[0][0].start, 0);
    assert_eq!(ws.paths[0][0].end, 1);
    assert_eq!(ws.paths[0][1].start, 1);
    assert_eq!(ws.paths[0][1].end, 4);
    assert_eq!(ws.paths[0][2].start, 4);
    assert_eq!(ws.paths[0][4].end, 7);

    // 5. 末尾误敲非法字符回退防闪烁：nhaov -> partial=true, restored=true (prefix nhao)
    let typo = engine.parse_with_tail("full_pinyin", "nhaov", 0, 3, 1, true, None, &lex);
    assert!(typo.partial && typo.restored && typo.partial_end == 4);

    // 6. 关闭 abbr_pinyin_enabled 时彻底关闭还音
    let off = engine.parse_with_tail("full_pinyin", "wshizgr", 0, 3, 1, false, None, &lex);
    assert!(!off.restored);

    // 7. 非 ASCII 或空输入不得触发 UTF-8 字节边界切片 panic
    assert_eq!(split_initial_final(""), ("", ""));
    assert_eq!(split_initial_final("测试"), ("", "测试"));
    for bad in ["测试", "ni好", "好ni", "zh测", "中"] {
        let _ = engine.split_initial_tokens(bad);
        let _ = engine.longest_full_prefix_len(bad);
        let _ = engine.parse_with_tail("full_pinyin", bad, 0, 3, 1, true, None, &lex);
        let _ = engine.parse_with_tail("flypy", bad, 0, 3, 1, false, None, &lex);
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
fn pinyin_engine_all_9_schemes_adversarial_utf8_and_fuzzy_fuzz() {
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
    let fuzzy_all = FuzzyPinyinConfig {
        enabled: true,
        z_zh: true,
        c_ch: true,
        s_sh: true,
        n_l: true,
        f_h: true,
        r_l: true,
        an_ang: true,
        en_eng: true,
        in_ing: true,
        ian_iang: true,
        uan_uang: true,
    };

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
        let res = engine.parse_with_tail(scheme, &raw, 0, 3, 1, abbr, None, &lex);
        assert!(res.partial_end <= raw.len());
        assert!(raw.is_char_boundary(res.partial_end));
        for path in &res.paths {
            let mut prev_end = 0usize;
            for syl in path {
                assert!(syl.start <= syl.end && syl.end <= raw.len());
                assert!(raw.is_char_boundary(syl.start) && raw.is_char_boundary(syl.end));
                assert!(syl.start >= prev_end);
                prev_end = syl.end;
                let expanded = expand_fuzzy_syllables(&syl.pinyin, &fuzzy_all, &lex);
                assert!(!expanded.is_empty());
            }
        }
    }
}

#[test]
fn fuzzy_all_11_pairs_bidirectional_and_typo_1edit_guards_work() {
    let lex = build_test_olex_v1(
        &[
            ("za", "杂", 100), ("zha", "扎", 100),
            ("ca", "擦", 100), ("cha", "查", 100),
            ("sa", "撒", 100), ("sha", "沙", 100),
            ("na", "那", 100), ("la", "拉", 100),
            ("ru", "如", 100), ("lu", "路", 100),
            ("fa", "发", 100), ("ha", "哈", 100),
            ("ban", "班", 100), ("bang", "帮", 100),
            ("ben", "本", 100), ("beng", "崩", 100),
            ("bin", "宾", 100), ("bing", "兵", 100),
            ("jian", "见", 100), ("jiang", "将", 100),
            ("guan", "关", 100), ("guang", "光", 100),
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

    // 1. 全部 11 组模糊音双向扩展校验，且关闭或非目标音节不得误扩展
    type FuzzyRuleCase = (&'static str, &'static str, fn(&mut FuzzyPinyinConfig));
    let cases: [FuzzyRuleCase; 11] = [
        ("za", "zha", |f| f.z_zh = true),
        ("ca", "cha", |f| f.c_ch = true),
        ("sa", "sha", |f| f.s_sh = true),
        ("na", "la", |f| f.n_l = true),
        ("ru", "lu", |f| f.r_l = true),
        ("fa", "ha", |f| f.f_h = true),
        ("ban", "bang", |f| f.an_ang = true),
        ("ben", "beng", |f| f.en_eng = true),
        ("bin", "bing", |f| f.in_ing = true),
        ("jian", "jiang", |f| f.ian_iang = true),
        ("guan", "guang", |f| f.uan_uang = true),
    ];
    for (a, b_syl, enable) in cases {
        let mut cfg = FuzzyPinyinConfig { enabled: true, ..FuzzyPinyinConfig::default() };
        enable(&mut cfg);
        assert_eq!(expand_fuzzy_syllables(a, &cfg, &lex), vec![a, b_syl]);
        assert_eq!(expand_fuzzy_syllables(b_syl, &cfg, &lex), vec![b_syl, a]);
        assert_eq!(expand_fuzzy_syllables("ba", &cfg, &lex), vec!["ba"]);
    }

    // 2. Viterbi 模糊音规范化：zong'weng 在开启 z_zh + en_eng 时应纠偏至高频词 zhong'wen
    let engine = PinyinEngine::build(
        &lex,
        load_custom_double_pinyin(Path::new("/nonexistent-custom-keymap.json")),
    );
    let fuzzy_zw = FuzzyPinyinConfig {
        enabled: true,
        z_zh: true,
        en_eng: true,
        ..FuzzyPinyinConfig::default()
    };
    let raw_zw = engine.parse_paths("full_pinyin", "zongweng", 0, 3, &lex);
    assert_eq!(path_signature(&raw_zw[0]), "zong'weng");
    let (norm, _score) =
        canonicalize_fuzzy_path(&raw_zw[0], &fuzzy_zw, &lex).expect("应纠偏为 zhong'wen");
    assert_eq!(path_signature(&norm), "zhong'wen");
    // 关闭模糊音时不纠偏
    assert!(canonicalize_fuzzy_path(&raw_zw[0], &FuzzyPinyinConfig::default(), &lex).is_none());

    // 3. 1-edit 笔误容错：相邻换位（zhognwen -> zhong'wen）与重复键去重（zhonngwen / jintiann）
    let swap_paths = engine
        .try_typo_1edit_paths("zhognwen", 2, 3, &lex)
        .expect("相邻换位应命中 中文");
    assert_eq!(path_signature(&swap_paths[0]), "zhong'wen");
    assert_eq!(swap_paths[0][0].start, 2);
    assert_eq!(swap_paths[0][1].end, 10);

    let dedup_paths = engine
        .try_typo_1edit_paths("zhonngwen", 0, 3, &lex)
        .expect("误连击去重应命中 中文");
    assert_eq!(path_signature(&dedup_paths[0]), "zhong'wen");
    assert_eq!(dedup_paths[0][0].start, 0);
    assert_eq!(dedup_paths[0][0].end, 6);
    assert_eq!(dedup_paths[0][1].start, 6);
    assert_eq!(dedup_paths[0][1].end, 9);

    let dedup_tail = engine
        .try_typo_1edit_paths("jintiann", 0, 3, &lex)
        .expect("尾字母重击应命中 今天");
    assert_eq!(path_signature(&dedup_tail[0]), "jin'tian");
    assert_eq!(dedup_tail[0][1].end, 8);

    // 未命中词库词组的 1-edit（bmaa -> ba'ma 无二字词条）必须拒绝，避免误改
    assert!(engine.try_typo_1edit_paths("bmaa", 0, 3, &lex).is_none());
}
