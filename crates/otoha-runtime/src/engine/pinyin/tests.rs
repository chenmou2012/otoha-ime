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
