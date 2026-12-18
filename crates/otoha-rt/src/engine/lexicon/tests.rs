//! OLEX v1 词库索引编解码、查询与畸形文件安全拒绝单元测试。
//!
//! 许可证：GPL-3.0-or-later

use super::*;

fn test_lexicon_path() -> PathBuf {
    if let Some(p) = std::env::var_os("OTOHA_TEST_LEXICON").filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    crate::paths::default_data_dir().join("otoha-lexicon.bin")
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
fn abbr_queries_respect_exact_segment_rules() {
    let path = test_lexicon_path();
    if !path.is_file() {
        return;
    }
    let lex = Lexicon::open(&path).expect("应能成功读取本地词库");
    assert!(lex.log_z_single() > 0.0 && lex.log_z_phrase() > 0.0);

    // 纯声母与混拼短词直查
    let wm = lex.query_abbr_phrases(&["w", "m"], 8);
    assert!(wm.iter().any(|m| m.text == "我们"));
    let wsm = lex.query_abbr_phrases(&["w", "s", "m"], 8);
    assert_eq!(wsm.first().map(|m| m.text), Some("为什么"));
    let bhys = lex.query_abbr_phrases(&["b", "h", "y", "s"], 8);
    assert_eq!(bhys.first().map(|m| m.text), Some("不好意思"));
    let buhaoyis = lex.query_abbr_phrases(&["bu", "hao", "yi", "s"], 8);
    assert_eq!(buhaoyis.first().map(|m| m.text), Some("不好意思"));
    let shj = lex.query_abbr_phrases(&["sh", "j"], 10);
    let shj_texts: Vec<&str> = shj.iter().map(|m| m.text).collect();
    assert!(shj_texts.contains(&"时间") && shj_texts.contains(&"世界"));

    // 非末尾完整全拼段禁止越界扩展：jin 不应扩成 jing
    let jt_groups =
        lex.query_abbr_syllable_groups(&[("jin", true), ("tian", true)], false, 8);
    assert!(jt_groups.iter().all(|g| {
        lex.syllable_str(g.syl_ids[0]) == "jin" && lex.syllable_str(g.syl_ids[1]) == "tian"
    }));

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
                .query_abbr_phrases(query, 8)
                .into_iter()
                .map(|m| m.text)
                .collect();
            let b: Vec<&str> = fallback_lex
                .query_abbr_phrases(query, 8)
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

#[test]
fn convert_t2s_chars_maps_single_and_equal_length_phrase_chars() {
    // 构造包含单字项（软->軟）与等长多字项（干燥->乾燥）的最小合法 OLEX v1，验证懒加载繁转简归一生效。
    let mut body = Vec::new();
    let dir_size = 7 * DIR_ENTRY_SIZE;
    body.resize(dir_size, 0u8);
    let push_sec = |body: &mut Vec<u8>, payload: &[u8]| -> (u64, u64) {
        let off = (HEADER_SIZE + body.len()) as u64;
        body.extend_from_slice(payload);
        (off, payload.len() as u64)
    };
    let mut pool = Vec::new();
    let mut add_str = |s: &str| -> (u32, u16) {
        let off = pool.len() as u32;
        pool.extend_from_slice(s.as_bytes());
        (off, s.len() as u16)
    };
    let (ni_off, ni_len) = add_str("ni");
    // S2T_MAP 必须按 UTF-8 键字典序排列："干燥" (e5 b9 b2...) < "软" (e8 bd af)
    let mut kv_pairs = vec![("干燥", "乾燥"), ("软", "軟")];
    kv_pairs.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut sec5 = Vec::new();
    for (k, v) in kv_pairs {
        let (ko, kl) = add_str(k);
        let (vo, vl) = add_str(v);
        sec5.extend_from_slice(&ko.to_le_bytes());
        sec5.extend_from_slice(&vo.to_le_bytes());
        sec5.extend_from_slice(&kl.to_le_bytes());
        sec5.extend_from_slice(&vl.to_le_bytes());
    }
    let (pool_off, pool_len) = push_sec(&mut body, &pool);
    let mut sec1 = Vec::new();
    sec1.extend_from_slice(&0u32.to_le_bytes());
    sec1.extend_from_slice(&0u32.to_le_bytes());
    sec1.extend_from_slice(&ni_off.to_le_bytes());
    sec1.extend_from_slice(&(ni_len as u32).to_le_bytes());
    let (s1_off, s1_len) = push_sec(&mut body, &sec1);
    let sec2 = vec![0u8; 16];
    let (s2_off, s2_len) = push_sec(&mut body, &sec2);
    let (s3_off, s3_len) = push_sec(&mut body, &[]);
    let (s4_off, s4_len) = push_sec(&mut body, &[]);
    let (s5_off, s5_len) = push_sec(&mut body, &sec5);
    let (s8_off, s8_len) = push_sec(&mut body, &[]);

    let entries: [(u32, u64, u64, u32); 7] = [
        (SEC_SYLLABLE_STRINGS, s1_off, s1_len, 2),
        (SEC_SINGLE_CHAR_INDEX, s2_off, s2_len, 2),
        (SEC_SINGLE_CHARS, s3_off, s3_len, 0),
        (SEC_PHRASES_2_4, s4_off, s4_len, 0),
        (SEC_S2T_MAP, s5_off, s5_len, 2),
        (SEC_STRING_POOL, pool_off, pool_len, pool.len() as u32),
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
    raw.extend_from_slice(&7u32.to_le_bytes());
    raw.extend_from_slice(&[0u8; 12]);
    raw.extend_from_slice(digest.as_slice());
    raw.extend_from_slice(&body);

    let lex = Lexicon::open_from_bytes(PathBuf::from("t2s-test.olex"), raw).unwrap();
    assert_eq!(lex.convert_t2s_chars("軟乾燥"), "软干燥");
    assert_eq!(lex.convert_t2s_chars("纯简体"), "纯简体");
}

#[test]
fn malformed_and_mutated_olex_v1_and_v2_never_panic() {
    use super::olex_v2::{BuilderPhraseEntry, BuilderSingleEntry, OlexV2, OlexV2Builder};
    use crate::package::olp::OlpLoadMode;

    // 构造一份合法 OLEX v2 样本作为变异种子
    let mut builder = OlexV2Builder::new();
    builder.page_align = 8;
    builder.singles.push(BuilderSingleEntry {
        syllable: "ni".into(),
        text: "你".into(),
        weight: 1000,
        entry_flags: 0,
        tags: vec![],
    });
    builder.singles.push(BuilderSingleEntry {
        syllable: "hao".into(),
        text: "好".into(),
        weight: 900,
        entry_flags: 0,
        tags: vec![],
    });
    builder.phrases_2_4.push(BuilderPhraseEntry {
        syllables: vec!["ni".into(), "hao".into()],
        text: "你好".into(),
        weight: 5000,
        entry_flags: 0,
        tags: vec!["chat".into()],
    });
    builder.s2t_map.push(("软件".into(), "軟體".into()));
    let valid_v2 = builder.build_bytes().unwrap();

    let tmp = std::env::temp_dir().join(format!("otoha-olex-fuzz-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let fpath = tmp.join("sample.olex");
    std::fs::write(&fpath, &valid_v2).unwrap();
    let reader = OlexV2::open(&fpath, OlpLoadMode::Paged, None, true).unwrap();
    assert_eq!(
        reader
            .query_phrases_2_4(
                &[
                    reader.syllable_id("ni").unwrap(),
                    reader.syllable_id("hao").unwrap()
                ],
                4
            )
            .unwrap()[0]
            .text,
        "你好"
    );

    // 1. 截断边界扫描：任意前缀截断均须返回 Err 且不得 panic
    for cut in [
        0usize,
        1,
        4,
        8,
        32,
        64,
        128,
        255,
        256,
        valid_v2.len() / 2,
        valid_v2.len() - 1,
    ] {
        let p = tmp.join(format!("trunc_{cut}.olex"));
        std::fs::write(&p, &valid_v2[..cut]).unwrap();
        assert!(OlexV2::open(&p, OlpLoadMode::Paged, None, true).is_err());
        assert!(OlexV2::open(&p, OlpLoadMode::Paged, None, false).is_err());
        assert!(Lexicon::open_from_bytes(PathBuf::from("trunc.olex"), valid_v2[..cut].to_vec()).is_err());
    }

    // 2. 确定性字节翻转变异（含文件头、段目录与段体），零 panic 且全部拒绝
    let mut rng: u64 = 0x517C_C1B7_2722_0A95;
    for case in 0..80usize {
        let mut mutated = valid_v2.clone();
        for _ in 0..3 {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let idx = (rng as usize) % mutated.len();
            mutated[idx] ^= ((rng >> 32) as u8).max(1);
        }
        let p = tmp.join(format!("mut_{case}.olex"));
        std::fs::write(&p, &mutated).unwrap();
        let _ = OlexV2::open(&p, OlpLoadMode::Paged, None, false);
        let _ = Lexicon::open_from_bytes(PathBuf::from("mut.olex"), mutated);
    }

    // 3. 目录等非普通文件路径必须在 Resident 与 Paged 模式下均被拒绝
    assert!(OlexV2::open(&tmp, OlpLoadMode::Resident, None, false).is_err());
    assert!(OlexV2::open(&tmp, OlpLoadMode::Paged, None, false).is_err());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn abbr_syllable_groups_preserve_2_3_char_spans_with_tombstone_olp() {
    use super::olex_v2::{BuilderTombstoneEntry, OlexV2Builder};
    use super::{LexiconQueryEngine, LexiconStack};
    use crate::engine::pinyin::{PinyinEngine, builtin_double_pinyin_defs};
    use crate::package::olp::OlpLoadMode;
    use sha2::{Digest, Sha256};

    // 构造含 2 音节（ni hao -> 你好）与 3 音节（ni hao ma -> 你好吗）词条的合成 OLEX v1 基础词库
    let mut pool = Vec::<u8>::new();
    let mut add_str = |s: &str| -> (u32, u16) {
        let off = pool.len() as u32;
        pool.extend_from_slice(s.as_bytes());
        (off, s.len() as u16)
    };
    let syls = ["ni", "hao", "ma", "wo", "men"];
    let mut syl_spans = Vec::new();
    for s in syls {
        syl_spans.push(add_str(s));
    }
    let s_ni = add_str("你");
    let s_hao = add_str("好");
    let s_ma = add_str("吗");
    let s_wo = add_str("我");
    let s_men = add_str("们");
    let p_nh = add_str("你好");
    let p_nhm = add_str("你好吗");
    let p_wm = add_str("我们");

    let mut body = vec![0u8; 7 * DIR_ENTRY_SIZE];
    let push_sec = |buf: &mut Vec<u8>, bytes: &[u8]| -> (u64, u64) {
        while !buf.len().is_multiple_of(8) {
            buf.push(0);
        }
        let off = (HEADER_SIZE + buf.len()) as u64;
        buf.extend_from_slice(bytes);
        (off, bytes.len() as u64)
    };
    let (pool_off, pool_len) = push_sec(&mut body, &pool);

    // 段 1: 音节表（索引 0 为占位，1..=5 对应 ni/hao/ma/wo/men）
    let mut sec1 = Vec::new();
    sec1.extend_from_slice(&0u32.to_le_bytes());
    sec1.extend_from_slice(&0u32.to_le_bytes());
    for &(off, len) in &syl_spans {
        sec1.extend_from_slice(&off.to_le_bytes());
        sec1.extend_from_slice(&(len as u32).to_le_bytes());
    }
    let (s1_off, s1_len) = push_sec(&mut body, &sec1);

    // 段 2/3: 每音节 1 条单字
    let mut sec2 = Vec::new();
    sec2.extend_from_slice(&0u32.to_le_bytes());
    sec2.extend_from_slice(&0u32.to_le_bytes());
    let singles = [s_ni, s_hao, s_ma, s_wo, s_men];
    let mut sec3 = Vec::new();
    for (idx, &(off, len)) in singles.iter().enumerate() {
        sec2.extend_from_slice(&(idx as u32).to_le_bytes());
        sec2.extend_from_slice(&1u32.to_le_bytes());
        sec3.extend_from_slice(&off.to_le_bytes());
        sec3.extend_from_slice(&len.to_le_bytes());
        sec3.extend_from_slice(&0u16.to_le_bytes());
        sec3.extend_from_slice(&1000u32.to_le_bytes());
    }
    let (s2_off, s2_len) = push_sec(&mut body, &sec2);
    let (s3_off, s3_len) = push_sec(&mut body, &sec3);

    // 段 4: 2-4 字词（按 packed key 升序排列）
    let mut phrases = vec![
        (pack_phrase_key(&[1, 2]).unwrap(), p_nh, 5000u32),
        (pack_phrase_key(&[4, 5]).unwrap(), p_wm, 4000u32),
        (pack_phrase_key(&[1, 2, 3]).unwrap(), p_nhm, 3000u32),
    ];
    phrases.sort_by_key(|p| p.0);
    let mut sec4 = Vec::new();
    for (key, (off, len), weight) in &phrases {
        sec4.extend_from_slice(&key.to_le_bytes());
        sec4.extend_from_slice(&off.to_le_bytes());
        sec4.extend_from_slice(&len.to_le_bytes());
        sec4.extend_from_slice(&0u16.to_le_bytes());
        sec4.extend_from_slice(&weight.to_le_bytes());
    }
    let (s4_off, s4_len) = push_sec(&mut body, &sec4);
    let (s5_off, s5_len) = push_sec(&mut body, &[]);
    let (s8_off, s8_len) = push_sec(&mut body, &[]);

    let entries: [(u32, u64, u64, u32); 7] = [
        (SEC_SYLLABLE_STRINGS, s1_off, s1_len, (syls.len() + 1) as u32),
        (SEC_SINGLE_CHAR_INDEX, s2_off, s2_len, (syls.len() + 1) as u32),
        (SEC_SINGLE_CHARS, s3_off, s3_len, singles.len() as u32),
        (SEC_PHRASES_2_4, s4_off, s4_len, phrases.len() as u32),
        (SEC_S2T_MAP, s5_off, s5_len, 0),
        (SEC_STRING_POOL, pool_off, pool_len, pool.len() as u32),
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
    raw.extend_from_slice(&(syls.len() as u32).to_le_bytes());
    raw.extend_from_slice(&7u32.to_le_bytes());
    raw.extend_from_slice(&[0u8; 12]);
    raw.extend_from_slice(digest.as_slice());
    raw.extend_from_slice(&body);
    let base = std::sync::Arc::new(
        Lexicon::open_from_bytes(PathBuf::from("abbr-tombstone-base.olex"), raw).unwrap(),
    );

    // 挂载一个仅墓碑屏蔽「我们」(wo men) 的 OLP 覆盖层：2 字组「你好」与 3 字组「你好吗」不得被误杀
    let tmp = std::env::temp_dir().join(format!("otoha-abbr-tombstone-{}", uuid::Uuid::new_v4()));
    let olp_dir = tmp.join("tombstone-pack");
    std::fs::create_dir_all(&olp_dir).unwrap();
    let mut builder = OlexV2Builder::new();
    builder.page_align = 8;
    builder.tombstones.push(BuilderTombstoneEntry {
        syllables: Some(vec!["wo".into(), "men".into()]),
        text: "我们".into(),
    });
    let olex_bytes = builder.build_bytes().unwrap();
    std::fs::write(olp_dir.join("lexicon.olex"), &olex_bytes).unwrap();
    let olex_sha = format!("{:x}", Sha256::digest(&olex_bytes));
    let manifest = serde_json::json!({
        "spec_version": "olp/1.0",
        "lexicon_id": "tombstone-pack",
        "version": "1.0.0",
        "role": "patch",
        "required_capabilities": ["olex_v2", "tombstones"],
        "compatibility": {
            "min_runtime_version": "0.4.2-rc.1",
            "syllable_normalization": "otoha_pinyin_v1"
        },
        "storage": {
            "file": "lexicon.olex",
            "olex_version": 2,
            "size_bytes": olex_bytes.len(),
            "sha256": olex_sha,
            "page_align": 4096,
            "recommended_load_mode": "resident",
            "present_sections": [1, 7, 13]
        },
        "weight_scale": {
            "norm_mode": "relative_boost",
            "default_priority": 300,
            "log_bias": 0.0,
            "max_boost": 2.0,
            "domain_tags": ["test"]
        },
        "policy": null,
        "metadata": {
            "name": "墓碑测试层",
            "license": "GPL-3.0-or-later"
        }
    });
    let m_bytes = serde_json::to_vec_pretty(&manifest).unwrap();
    std::fs::write(olp_dir.join("manifest.json"), &m_bytes).unwrap();
    let m_sha = format!("{:x}", Sha256::digest(&m_bytes));
    std::fs::write(
        olp_dir.join("COMPLETE"),
        format!("spec=olp/1.0\nmanifest_sha256={m_sha}\n"),
    )
    .unwrap();

    let mut stack = LexiconStack::from_embedded_v1(base.clone());
    stack
        .mount_olp_dir(&olp_dir, Some(OlpLoadMode::Resident), None, 0.0, true, false)
        .unwrap();
    let q = LexiconQueryEngine::new(&base, Some(&stack));

    // 2 字与 3 字简拼音节组均须完整保留（此前误传零填充 &[u16; 4] 会导致全部被误删）
    let g2 = q.query_abbr_syllable_groups(&[("n", false), ("h", false)], true, 8);
    assert_eq!(g2.len(), 1);
    assert_eq!(&g2[0].syl_ids[..g2[0].syl_len], &[1, 2]);

    let g3 = q.query_abbr_syllable_groups(&[("n", false), ("h", false), ("m", false)], true, 8);
    assert_eq!(g3.len(), 1);
    assert_eq!(&g3[0].syl_ids[..g3[0].syl_len], &[1, 2, 3]);

    // 真正被墓碑屏蔽的「我们」对应分组应被过滤掉
    let g_wm = q.query_abbr_syllable_groups(&[("w", false), ("m", false)], true, 8);
    assert!(g_wm.is_empty());

    // 端到端简拼词图还音（lattice.rs）亦应正确还原 `nh` -> `ni hao`
    let pe = PinyinEngine::build(&base, builtin_double_pinyin_defs().remove(0));
    let parsed = pe.parse_with_tail_with_query("full_pinyin", "nh", 0, 2, 1, true, q);
    assert!(parsed.restored);
    assert_eq!(
        parsed.paths[0]
            .iter()
            .map(|s| s.pinyin.as_str())
            .collect::<Vec<_>>(),
        vec!["ni", "hao"]
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
