//! OLEX v1 词库索引编解码、查询与畸形文件安全拒绝单元测试。
//!
//! 许可证：GPL-3.0-or-later

use super::*;
use crate::storage::config::FuzzyPinyinConfig;

fn test_lexicon_path() -> PathBuf {
    if let Some(p) = std::env::var_os("OTOHA_TEST_LEXICON").filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    crate::storage::config::default_data_dir().join("otoha-lexicon.bin")
}

#[test]
fn pack_phrase_key_separates_lengths() {
    let k2 = pack_phrase_key(&[10, 20]).unwrap();
    let k3 = pack_phrase_key(&[10, 20, 30]).unwrap();
    let k4 = pack_phrase_key(&[10, 20, 30, 40]).unwrap();
    assert!(k2 < k3 && k3 < k4);
    assert!(pack_phrase_key(&[10]).is_none());
    let (ids, len) = unpack_phrase_syllables(k3);
    assert_eq!(len, 3);
    assert_eq!(&ids[..3], &[10, 20, 30]);
}

#[test]
fn pack_abbr_key_separates_lengths_and_rejects_invalid() {
    let k2 = pack_abbr_key(b"wm").unwrap();
    let k3 = pack_abbr_key(b"wsm").unwrap();
    let k4 = pack_abbr_key(b"bhys").unwrap();
    assert!(k2 < k3 && k3 < k4);
    assert!(pack_abbr_key(b"w").is_none());
    assert!(pack_abbr_key(b"abcde").is_none());
    assert!(pack_abbr_key(b"W1").is_none());
}

#[test]
fn lexicon_queries_and_conversion_work() {
    let path = test_lexicon_path();
    if !path.is_file() {
        return;
    }
    let lex = Lexicon::open(&path).expect("应能成功读取并解析本地词库");
    let info = lex.info();
    assert!(info.syllables >= 400);
    assert!(info.single_chars >= 8000);
    assert!(info.phrases_2_4 >= 50_000);
    assert_eq!(lex.olex_version(), 1);
    assert!(lex.present_sections().contains(&SEC_SYLLABLE_STRINGS));

    let jin = lex.syllable_id("jin").unwrap();
    let tian = lex.syllable_id("tian").unwrap();
    assert!(lex.has_phrase(&[jin, tian], "今天"));
    assert!(lex.has_any_phrase_2(jin, tian));

    // 简繁转换测试：区分「后天 -> 後天」与「皇后 -> 皇后」
    assert_eq!(lex.convert_s2t("后天"), "後天");
    assert_eq!(lex.convert_s2t("皇后"), "皇后");
    assert_eq!(lex.convert_s2t("头发"), "頭髮");

    // 连续查询稳定性校验
    let mut hits = 0usize;
    for _ in 0..1000 {
        if lex.has_phrase(&[jin, tian], "今天") {
            hits += 1;
        }
    }
    assert_eq!(hits, 1000);
}

#[test]
fn abbr_queries_respect_exact_segment_and_fuzzy_rules() {
    let path = test_lexicon_path();
    if !path.is_file() {
        return;
    }
    let lex = Lexicon::open(&path).expect("应能成功读取本地词库");
    assert!(lex.log_z_single() > 0.0 && lex.log_z_phrase() > 0.0);

    // 纯声母与混拼短词直查
    let wm = lex.query_abbr_phrases(&["w", "m"], None, 8);
    assert!(wm.iter().any(|m| m.text == "我们"));
    let wsm = lex.query_abbr_phrases(&["w", "s", "m"], None, 8);
    assert_eq!(wsm.first().map(|m| m.text), Some("为什么"));
    let bhys = lex.query_abbr_phrases(&["b", "h", "y", "s"], None, 8);
    assert_eq!(bhys.first().map(|m| m.text), Some("不好意思"));
    let buhaoyis = lex.query_abbr_phrases(&["bu", "hao", "yi", "s"], None, 8);
    assert_eq!(buhaoyis.first().map(|m| m.text), Some("不好意思"));
    let shj = lex.query_abbr_phrases(&["sh", "j"], None, 10);
    let shj_texts: Vec<&str> = shj.iter().map(|m| m.text).collect();
    assert!(shj_texts.contains(&"时间") && shj_texts.contains(&"世界"));

    // 非末尾完整全拼段禁止越界扩展：jin 不应扩成 jing
    let jt_groups =
        lex.query_abbr_syllable_groups(&[("jin", true), ("tian", true)], false, None, 8);
    assert!(jt_groups.iter().all(|g| {
        lex.syllable_str(g.syl_ids[0]) == "jin" && lex.syllable_str(g.syl_ids[1]) == "tian"
    }));

    // 模糊音前缀互认：开启 z/zh 时 `zh` 应能匹配 `z` 声母词条（如 `zai`）
    let fuzzy = FuzzyPinyinConfig {
        enabled: true,
        z_zh: true,
        ..Default::default()
    };
    let zh_groups = lex.query_abbr_syllable_groups(
        &[("xian", true), ("zh", false)],
        false,
        Some(&fuzzy),
        8,
    );
    assert!(
        zh_groups
            .iter()
            .any(|g| lex.syllable_str(g.syl_ids[1]) == "zai"),
        "开启 z/zh 模糊音时 xian+zh 应能匹配 xian+zai"
    );

    // 段 8 倒排索引与无段 8 内存回退路径结果应完全一致
    let mut fallback_lex = Lexicon::open(&path).expect("二次加载词库失败");
    if fallback_lex.sec_abbr_idx.item_count > 0 {
        let mut tmp = Vec::with_capacity(fallback_lex.sec_phrases.item_count);
        for pidx in 0..fallback_lex.sec_phrases.item_count {
            let (pkey, entry) = fallback_lex.phrase_entry_at(pidx);
            let (sids, slen) = unpack_phrase_syllables(pkey);
            let mut firsts = [0u8; 4];
            for k in 0..slen {
                firsts[k] = fallback_lex.syllable_str(sids[k]).as_bytes()[0];
            }
            if let Some(akey) = pack_abbr_key(&firsts[..slen]) {
                tmp.push((akey, entry.weight, pidx as u32));
            }
        }
        tmp.sort_unstable_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        fallback_lex.sec_abbr_idx = SectionSlice::default();
        fallback_lex.fallback_abbr_idx = tmp.into_iter().map(|(k, _, idx)| (k, idx)).collect();
        for query in [
            &["w", "m"][..],
            &["w", "s", "m"][..],
            &["b", "h", "y", "s"][..],
            &["sh", "j"][..],
            &["bu", "hao", "yi", "s"][..],
        ] {
            let a: Vec<&str> = lex
                .query_abbr_phrases(query, None, 8)
                .into_iter()
                .map(|m| m.text)
                .collect();
            let b: Vec<&str> = fallback_lex
                .query_abbr_phrases(query, None, 8)
                .into_iter()
                .map(|m| m.text)
                .collect();
            assert_eq!(a, b, "段 8 与回退索引在 {query:?} 上应完全一致");
        }
    }
}

#[test]
fn malformed_olex_with_oob_single_index_is_rejected() {
    // 构造合法校验和但单字索引越界的畸形 OLEX 文件，确认加载期安全拒绝而非查询期越界 panic。
    let mut body = Vec::new();
    let dir_size = 6 * DIR_ENTRY_SIZE;
    body.resize(dir_size, 0u8);
    let push_sec = |body: &mut Vec<u8>, payload: &[u8]| -> (u64, u64) {
        let off = (HEADER_SIZE + body.len()) as u64;
        body.extend_from_slice(payload);
        (off, payload.len() as u64)
    };
    let pool_bytes = b"ni";
    let (pool_off, pool_len) = push_sec(&mut body, pool_bytes);
    // 段 1：2 项（0 为哨兵，1 指向 "ni"）
    let mut sec1 = Vec::new();
    sec1.extend_from_slice(&0u32.to_le_bytes());
    sec1.extend_from_slice(&0u32.to_le_bytes());
    sec1.extend_from_slice(&0u32.to_le_bytes());
    sec1.extend_from_slice(&2u32.to_le_bytes());
    let (s1_off, s1_len) = push_sec(&mut body, &sec1);
    // 段 2：音节 1 声明 start=0, count=99（远超段 3 实际 0 条）
    let mut sec2 = Vec::new();
    sec2.extend_from_slice(&0u32.to_le_bytes());
    sec2.extend_from_slice(&0u32.to_le_bytes());
    sec2.extend_from_slice(&0u32.to_le_bytes());
    sec2.extend_from_slice(&99u32.to_le_bytes());
    let (s2_off, s2_len) = push_sec(&mut body, &sec2);
    let (s3_off, s3_len) = push_sec(&mut body, &[]);
    let (s4_off, s4_len) = push_sec(&mut body, &[]);
    let (s8_off, s8_len) = push_sec(&mut body, &[]);

    let entries: [(u32, u64, u64, u32); 6] = [
        (SEC_SYLLABLE_STRINGS, s1_off, s1_len, 2),
        (SEC_SINGLE_CHAR_INDEX, s2_off, s2_len, 2),
        (SEC_SINGLE_CHARS, s3_off, s3_len, 0),
        (SEC_PHRASES_2_4, s4_off, s4_len, 0),
        (SEC_STRING_POOL, pool_off, pool_len, pool_bytes.len() as u32),
        (SEC_PHRASE_ABBR_INDEX, s8_off, s8_len, 0),
    ];
    for (i, (k, off, len, cnt)) in entries.into_iter().enumerate() {
        let b = i * DIR_ENTRY_SIZE;
        body[b..b + 4].copy_from_slice(&k.to_le_bytes());
        body[b + 4..b + 12].copy_from_slice(&off.to_le_bytes());
        body[b + 12..b + 20].copy_from_slice(&len.to_le_bytes());
        body[b + 20..b + 24].copy_from_slice(&cnt.to_le_bytes());
    }
    let digest = Sha256::digest(&body);
    let mut raw = Vec::with_capacity(HEADER_SIZE + body.len());
    raw.extend_from_slice(MAGIC);
    raw.extend_from_slice(&VERSION.to_le_bytes());
    raw.extend_from_slice(&0u32.to_le_bytes());
    raw.extend_from_slice(&1u32.to_le_bytes());
    raw.extend_from_slice(&6u32.to_le_bytes());
    raw.extend_from_slice(&[0u8; 12]);
    raw.extend_from_slice(digest.as_slice());
    raw.extend_from_slice(&body);

    let err = Lexicon::open_from_bytes(PathBuf::from("malformed.olex"), raw)
        .err()
        .expect("越界单字索引应被拒绝");
    assert!(err.to_string().contains("单字索引"), "实际错误：{err}");
}
