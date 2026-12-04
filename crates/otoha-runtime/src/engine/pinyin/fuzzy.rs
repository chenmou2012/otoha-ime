//! 11 组常用汉语模糊音合法音节扩展器。
//!
//! 许可证：GPL-3.0-or-later

use super::{ParsedSyllable, split_initial_final};
use crate::{
    engine::lexicon::Lexicon,
    storage::{
        config::FuzzyPinyinConfig,
        learning::{
            LearningIndex,
            types::{MAX_LEARNED_WORD_CHARS, MIN_LEARNED_WORD_CHARS, unix_now_secs},
        },
    },
};

/// 单个音节发生模糊音替换时的对数先验惩罚（优先保留与用户原始键入一致的同频词条，
/// 仅当模糊等价词组在词库中显著更常见时才纠偏至规范音节路径）。
const FUZZY_SUBST_PENALTY: f64 = 1.5;

/// 每个位置最多参与词库 Viterbi 组合的等价音节数，控制多组模糊音同时开启时的枚举规模。
const MAX_FUZZY_ALTS_PER_POS: usize = 4;

/// 单个 2–4 音节词组跨度内最多枚举的等价组合数。
const MAX_SPAN_COMBOS: usize = 16;

/// 根据开启的 11 组模糊音规则，将单个合法音节扩展为所有等价合法音节列表（首项恒为原音节）。
pub fn expand_fuzzy_syllables(
    syl: &str,
    fuzzy: &FuzzyPinyinConfig,
    lex: &Lexicon,
) -> Vec<String> {
    let mut out = vec![syl.to_owned()];
    if !fuzzy.is_active() {
        return out;
    }
    let (init, fin) = split_initial_final(syl);

    let mut init_alts = vec![init];
    if fuzzy.z_zh {
        if init == "z" {
            init_alts.push("zh");
        } else if init == "zh" {
            init_alts.push("z");
        }
    }
    if fuzzy.c_ch {
        if init == "c" {
            init_alts.push("ch");
        } else if init == "ch" {
            init_alts.push("c");
        }
    }
    if fuzzy.s_sh {
        if init == "s" {
            init_alts.push("sh");
        } else if init == "sh" {
            init_alts.push("s");
        }
    }
    if fuzzy.n_l {
        if init == "n" {
            init_alts.push("l");
        } else if init == "l" {
            init_alts.push("n");
        }
    }
    if fuzzy.r_l {
        if init == "r" {
            init_alts.push("l");
        } else if init == "l" {
            init_alts.push("r");
        }
    }
    if fuzzy.f_h {
        if init == "f" {
            init_alts.push("h");
        } else if init == "h" {
            init_alts.push("f");
        }
    }

    let mut fin_alts = vec![fin];
    if fuzzy.an_ang {
        if fin == "an" {
            fin_alts.push("ang");
        } else if fin == "ang" {
            fin_alts.push("an");
        }
    }
    if fuzzy.en_eng {
        if fin == "en" {
            fin_alts.push("eng");
        } else if fin == "eng" {
            fin_alts.push("en");
        }
    }
    if fuzzy.in_ing {
        if fin == "in" {
            fin_alts.push("ing");
        } else if fin == "ing" {
            fin_alts.push("in");
        }
    }
    if fuzzy.ian_iang {
        if fin == "ian" {
            fin_alts.push("iang");
        } else if fin == "iang" {
            fin_alts.push("ian");
        }
    }
    if fuzzy.uan_uang {
        if fin == "uan" {
            fin_alts.push("uang");
        } else if fin == "uang" {
            fin_alts.push("uan");
        }
    }

    for &ia in &init_alts {
        for &fa in &fin_alts {
            let cand = format!("{ia}{fa}");
            if cand != syl && lex.syllable_id(&cand).is_some() && !out.contains(&cand) {
                out.push(cand);
            }
        }
    }
    out
}

/// 基于 OLEX v1 词库对数概率执行模糊音路径 Viterbi 规范化。
///
/// 当模型包含编码端或跨模态拼音记忆表时，仅放宽输出汉字掩码会导致记忆表仍按原始模糊音节查表；
/// 本函数为开启模糊音的完整切分路径寻找词库联合概率更优的规范音节序列，供神经编码器作为主路径推理。
/// 若原始路径已最优或无任意位置命中模糊规则，返回 `None`。
pub fn canonicalize_fuzzy_path(
    path: &[ParsedSyllable],
    fuzzy: &FuzzyPinyinConfig,
    lex: &Lexicon,
) -> Option<(Vec<ParsedSyllable>, f32)> {
    canonicalize_fuzzy_path_with_learning(path, fuzzy, lex, None)
}

/// 标记完整音节序列中哪些位置被「原样精确命中的已毕业自学习词条」覆盖，
/// 供前端 Viterbi 规范化与解码端模糊音并集表共用，防止高频模糊词劫持用户显式精确敲出的已学专名。
pub fn exact_active_learned_mask(
    syls: &[String],
    learning: Option<&LearningIndex>,
) -> Vec<bool> {
    let n = syls.len();
    let mut locked = vec![false; n];
    let Some(idx) = learning else {
        return locked;
    };
    if idx.is_empty() || n < MIN_LEARNED_WORD_CHARS {
        return locked;
    }
    let now_ts = unix_now_secs();
    let max_span = n.min(MAX_LEARNED_WORD_CHARS);
    let mut key_buf = String::with_capacity(48);
    for start in 0..n {
        let limit = (n - start).min(max_span);
        for len in MIN_LEARNED_WORD_CHARS..=limit {
            key_buf.clear();
            for (off, s) in syls[start..start + len].iter().enumerate() {
                if off > 0 {
                    key_buf.push(' ');
                }
                key_buf.push_str(s);
            }
            if idx
                .lookup_exact_active(&key_buf, now_ts)
                .iter()
                .any(|rec| rec.effective_strength(now_ts) > 0.0)
            {
                for slot in &mut locked[start..start + len] {
                    *slot = true;
                }
            }
        }
    }
    locked
}

/// 带已生效自学习词条保护的模糊音路径 Viterbi 规范化：
/// 当用户原样键入的跨度精确命中已毕业的自学习词条（如 `yin yu → 音羽`）时，锁定该跨度原音节，
/// 防止静态词库高频模糊词（如 `ying yu → 英语`）在编码器前端劫持用户已学专名。
pub fn canonicalize_fuzzy_path_with_learning(
    path: &[ParsedSyllable],
    fuzzy: &FuzzyPinyinConfig,
    lex: &Lexicon,
    learning: Option<&LearningIndex>,
) -> Option<(Vec<ParsedSyllable>, f32)> {
    let n = path.len();
    if !fuzzy.is_active() || !(2..=64).contains(&n) {
        return None;
    }

    let raw_syls: Vec<String> = path.iter().map(|s| s.pinyin.clone()).collect();
    let locked = exact_active_learned_mask(&raw_syls, learning);

    let mut alts: Vec<Vec<(u16, bool)>> = Vec::with_capacity(n);
    let mut has_any_alt = false;
    for (pos, syl) in path.iter().enumerate() {
        if locked[pos] {
            alts.push(vec![(syl.lex_id, true)]);
            continue;
        }
        let expanded = expand_fuzzy_syllables(&syl.pinyin, fuzzy, lex);
        let mut group: Vec<(u16, bool)> = Vec::with_capacity(expanded.len().min(MAX_FUZZY_ALTS_PER_POS));
        group.push((syl.lex_id, true));
        for cand in expanded.into_iter().skip(1) {
            if group.len() >= MAX_FUZZY_ALTS_PER_POS {
                break;
            }
            if let Some(id) = lex.syllable_id(&cand)
                && id != syl.lex_id
                && !group.iter().any(|&(eid, _)| eid == id)
            {
                group.push((id, false));
            }
        }
        if group.len() > 1 {
            has_any_alt = true;
        }
        alts.push(group);
    }
    if !has_any_alt {
        return None;
    }

    let log_z_single = lex.log_z_single();
    let log_z_phrase = lex.log_z_phrase();

    // 运行两遍同构 Viterbi：一遍放开模糊等价音节，一遍锁定原始音节作为对照基线。
    let (best_score, best_ids) = run_fuzzy_viterbi(&alts, false, log_z_single, log_z_phrase, lex)?;
    let (orig_score, _) = run_fuzzy_viterbi(&alts, true, log_z_single, log_z_phrase, lex)?;

    let changed = best_ids
        .iter()
        .zip(path.iter())
        .any(|(&bid, orig)| bid != orig.lex_id);
    if !changed || best_score <= orig_score {
        return None;
    }

    let canon: Vec<ParsedSyllable> = best_ids
        .into_iter()
        .zip(path.iter())
        .map(|(lex_id, orig)| ParsedSyllable {
            pinyin: lex.syllable_str(lex_id).to_owned(),
            lex_id,
            start: orig.start,
            end: orig.end,
        })
        .collect();
    Some((canon, (best_score - orig_score) as f32))
}

fn run_fuzzy_viterbi(
    alts: &[Vec<(u16, bool)>],
    exact_only: bool,
    log_z_single: f64,
    log_z_phrase: f64,
    lex: &Lexicon,
) -> Option<(f64, Vec<u16>)> {
    let n = alts.len();
    #[derive(Clone, Copy)]
    struct Node {
        score: f64,
        prev: usize,
        ids: [u16; 4],
        span: usize,
    }
    let mut dp: Vec<Option<Node>> = vec![None; n + 1];
    dp[0] = Some(Node {
        score: 0.0,
        prev: 0,
        ids: [0; 4],
        span: 0,
    });

    for i in 0..n {
        let Some(cur) = dp[i] else {
            continue;
        };

        // 1. 单音节转移边
        let single_iter_len = if exact_only { 1 } else { alts[i].len() };
        for &(sid, is_exact) in &alts[i][..single_iter_len] {
            let w = lex.top_single_weight(sid).max(1) as f64;
            let penalty = if is_exact { 0.0 } else { FUZZY_SUBST_PENALTY };
            let cand_score = cur.score + w.ln() - log_z_single - 2.0 - penalty;
            if dp[i + 1].is_none_or(|old| cand_score > old.score) {
                dp[i + 1] = Some(Node {
                    score: cand_score,
                    prev: i,
                    ids: [sid, 0, 0, 0],
                    span: 1,
                });
            }
        }

        // 2. 2–4 音节词组转移边
        let max_span = 4.min(n - i);
        for span in 2..=max_span {
            let mut combos: Vec<([u16; 4], usize)> = vec![([0; 4], 0)];
            for k in 0..span {
                let lim = if exact_only { 1 } else { alts[i + k].len() };
                let mut next_combos = Vec::new();
                'outer: for (ids, subst) in &combos {
                    for &(sid, is_exact) in &alts[i + k][..lim] {
                        let mut nids = *ids;
                        nids[k] = sid;
                        let nsubst = *subst + usize::from(!is_exact);
                        next_combos.push((nids, nsubst));
                        if next_combos.len() >= MAX_SPAN_COMBOS {
                            break 'outer;
                        }
                    }
                }
                combos = next_combos;
            }
            for (ids, subst) in combos {
                let hits = lex.query_phrases(&ids[..span], 1);
                let Some(top) = hits.first() else {
                    continue;
                };
                if top.weight == 0 {
                    continue;
                }
                let cand_score = cur.score
                    + (top.weight as f64).ln()
                    - log_z_phrase
                    - FUZZY_SUBST_PENALTY * (subst as f64);
                if dp[i + span].is_none_or(|old| cand_score > old.score) {
                    dp[i + span] = Some(Node {
                        score: cand_score,
                        prev: i,
                        ids,
                        span,
                    });
                }
            }
        }
    }

    let end = dp[n]?;
    let mut rev: Vec<u16> = Vec::with_capacity(n);
    let mut pos = n;
    while pos > 0 {
        let node = dp[pos]?;
        for k in (0..node.span).rev() {
            rev.push(node.ids[k]);
        }
        pos = node.prev;
    }
    rev.reverse();
    Some((end.score, rev))
}

