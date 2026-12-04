//! 神经假说重排、前缀拆词提取、差异摘要、词库与提权候选拼装及简繁转换。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    engine::{
        lexicon::Lexicon,
        pinyin::{ParsedSyllable, expand_fuzzy_syllables, find_single_split_index},
    },
    package::{manifest::LexiconPolicy, rules::LexiconRulesOverlay},
    protocol::{ComposedCandidate, Hypothesis},
    storage::{
        config::{FuzzyPinyinConfig, RuntimeConfig},
        learning::{
            LearningIndex, find_active_spans_in_text,
            types::{normalize_pinyin_syllables, unix_now_secs},
        },
    },
};
use std::collections::{HashMap, HashSet};


pub(super) fn slice_suffix_hypotheses(
    full_hyps: &[Hypothesis],
    confirmed: &str,
    expected_rem_by_path: &[usize],
) -> Vec<Hypothesis> {
    if full_hyps.is_empty() || confirmed.is_empty() || expected_rem_by_path.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for h in full_hyps {
        let Some(tail) = h.text.strip_prefix(confirmed) else {
            continue;
        };
        if tail.is_empty() {
            continue;
        }
        let pi = h.path_index;
        let expected_rem = expected_rem_by_path
            .get(pi)
            .copied()
            .unwrap_or(expected_rem_by_path[0]);
        if expected_rem == 0 || tail.chars().count() != expected_rem || !seen.insert(tail.to_owned()) {
            continue;
        }
        out.push(Hypothesis {
            text: tail.to_owned(),
            score: h.score,
            path_index: pi,
        });
    }
    out
}

fn format_sentence_diff_summary(
    base_text: &str,
    alt_text: &str,
    base_path: Option<&[ParsedSyllable]>,
    alt_path: Option<&[ParsedSyllable]>,
    lex: &Lexicon,
) -> String {
    if base_text.is_empty() || alt_text.is_empty() || base_text == alt_text {
        return String::new();
    }
    let bc: Vec<char> = base_text.chars().collect();
    let ac: Vec<char> = alt_text.chars().collect();
    if bc.is_empty() || ac.is_empty() {
        return String::new();
    }

    let join_range = |v: &[char], l: usize, r: usize, max_chars: usize| -> String {
        let limit = r.min(l + max_chars);
        let mut s: String = v[l..limit].iter().collect();
        if r > limit {
            s.push('…');
        }
        s
    };

    if bc.len() == ac.len() {
        let n = bc.len();
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut i = 0;
        while i < n {
            if bc[i] == ac[i] {
                i += 1;
                continue;
            }
            let mut j = i + 1;
            while j < n && bc[j] != ac[j] {
                j += 1;
            }
            runs.push((i, j));
            i = j;
        }
        if runs.is_empty() {
            return String::new();
        }
        let is_dict_pair = |path: Option<&[ParsedSyllable]>, chars: &[char], pos: usize| -> bool {
            let Some(p) = path else {
                return false;
            };
            if p.len() != n || pos + 1 >= n {
                return false;
            }
            let mut word = String::with_capacity(8);
            word.push(chars[pos]);
            word.push(chars[pos + 1]);
            lex.has_phrase(&[p[pos].lex_id, p[pos + 1].lex_id], &word)
        };
        let mut expanded: Vec<(usize, usize)> = Vec::with_capacity(runs.len());
        for (ri, &(mut l, mut r)) in runs.iter().enumerate() {
            if r - l == 1 {
                let can_left = l > 0 && expanded.last().is_none_or(|b| l > b.1);
                let can_right = r < n && runs.get(ri + 1).is_none_or(|nxt| r < nxt.0);
                if can_left && is_dict_pair(alt_path, &ac, l - 1) {
                    l -= 1;
                } else if can_right && is_dict_pair(alt_path, &ac, l) {
                    r += 1;
                } else if can_left && is_dict_pair(base_path, &bc, l - 1) {
                    l -= 1;
                } else if can_right && is_dict_pair(base_path, &bc, l) {
                    r += 1;
                }
            }
            if let Some(last) = expanded.last_mut()
                && l <= last.1
            {
                last.1 = last.1.max(r);
            } else {
                expanded.push((l, r));
            }
        }
        let shown = expanded.len().min(2);
        let mut summary = String::new();
        for (si, &(l, r)) in expanded.iter().take(shown).enumerate() {
            if si > 0 {
                summary.push_str(", ");
            }
            summary.push_str(&join_range(&bc, l, r, 5));
            summary.push('→');
            summary.push_str(&join_range(&ac, l, r, 5));
        }
        if expanded.len() > shown {
            summary.push_str(&format!(" 等{}处", expanded.len()));
        }
        return summary;
    }

    // 不同切分长度的备选（如「先」→「西安」）：裁去公共前后缀提取核心差异。
    let min_n = bc.len().min(ac.len());
    let mut pref = 0;
    while pref < min_n && bc[pref] == ac[pref] {
        pref += 1;
    }
    let mut suf = 0;
    while pref + suf < min_n && bc[bc.len() - 1 - suf] == ac[ac.len() - 1 - suf] {
        suf += 1;
    }
    let old_seg = join_range(&bc, pref, bc.len() - suf, 5);
    let new_seg = join_range(&ac, pref, ac.len() - suf, 5);
    if old_seg.is_empty() && new_seg.is_empty() {
        return String::new();
    }
    format!("{old_seg}→{new_seg}")
}

fn build_path_preedits(paths: &[Vec<ParsedSyllable>]) -> Vec<Vec<String>> {
    paths
        .iter()
        .map(|path| {
            let mut accum = String::new();
            let mut out = Vec::with_capacity(path.len());
            for p in path {
                if !accum.is_empty() {
                    accum.push(' ');
                }
                accum.push_str(&p.pinyin);
                out.push(accum.clone());
            }
            out
        })
        .collect()
}

/// 将神经候选排序并提取词库验证前缀词、整句轮换视图与低分差 `⇥` 提示状态。
#[allow(clippy::too_many_arguments)]
pub(super) fn rank_neural_candidates(
    raw_hyps: &[Hypothesis],
    paths: &[Vec<ParsedSyllable>],
    lex: &Lexicon,
    seg_start: usize,
    target_end: usize,
    is_partial: bool,
    cfg: &RuntimeConfig,
    second_sentence_margin: f32,
    active_sentence_idx: usize,
    allow_hint_display: bool,
) -> (Vec<ComposedCandidate>, usize, bool, Option<f32>) {
    let split_indices: Vec<Option<usize>> = (0..paths.len())
        .map(|pi| {
            if pi == 0 {
                None
            } else {
                find_single_split_index(&paths[0], &paths[pi])
            }
        })
        .collect();

    let mut hyps: Vec<Hypothesis> = Vec::with_capacity(raw_hyps.len());
    for h in raw_hyps {
        if h.text.is_empty() || h.text.len() > 256 {
            continue;
        }
        let pi = if h.path_index < paths.len() {
            h.path_index
        } else {
            0
        };
        if pi > 0
            && let Some(k) = split_indices[pi]
        {
            let word: String = h.text.chars().skip(k).take(2).collect();
            if word.chars().count() < 2
                || !lex.has_phrase(&[paths[pi][k].lex_id, paths[pi][k + 1].lex_id], &word)
            {
                continue;
            }
        }
        hyps.push(Hypothesis {
            text: h.text.clone(),
            score: h.score,
            path_index: pi,
        });
    }
    if hyps.is_empty() {
        return (Vec::new(), 0, false, None);
    }

    let path_preedits = build_path_preedits(paths);
    let full_preedit_for = |pi: usize| -> String {
        path_preedits
            .get(pi)
            .and_then(|v| v.last())
            .cloned()
            .unwrap_or_default()
    };

    struct SentCand {
        text: String,
        score: f32,
        path_index: usize,
        preedit: String,
    }
    let mut sentences: Vec<SentCand> = Vec::new();
    let mut seen_sent: HashSet<String> = HashSet::new();
    let p0 = hyps[0].path_index;
    let top_score = hyps[0].score;
    let p0_len = paths[p0].len();
    for (hi, h) in hyps.iter().enumerate() {
        let pi = h.path_index;
        if hi > 0 && paths[pi].len() > p0_len && top_score >= -0.15 {
            continue;
        }
        let pre = full_preedit_for(pi);
        if pre.is_empty() || !seen_sent.insert(h.text.clone()) {
            continue;
        }
        sentences.push(SentCand {
            text: h.text.clone(),
            score: h.score,
            path_index: pi,
            preedit: pre,
        });
    }
    if sentences.is_empty() {
        return (Vec::new(), 0, false, None);
    }

    let sentence_count = sentences.len();
    let top1_margin = if sentence_count >= 2 {
        Some((sentences[0].score - sentences[1].score).max(0.0))
    } else {
        None
    };

    let active_idx = if active_sentence_idx < sentence_count {
        active_sentence_idx
    } else {
        0
    };
    let primary = &sentences[active_idx];

    let mut items: Vec<ComposedCandidate> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut primary_comment = String::new();
    if active_idx > 0 {
        let mut counter = format!("{}/{}", active_idx + 1, sentence_count);
        if cfg.sentence_cycle_diff_badge {
            let base_p = paths.get(sentences[0].path_index).map(Vec::as_slice);
            let alt_p = paths.get(primary.path_index).map(Vec::as_slice);
            let diff = format_sentence_diff_summary(&sentences[0].text, &primary.text, base_p, alt_p, lex);
            if !diff.is_empty() {
                counter.push_str(" · ");
                counter.push_str(&diff);
            }
        }
        primary_comment = counter;
    }

    let primary_source = if active_idx > 0 {
        "otoha_alt"
    } else if is_partial {
        "otoha_partial"
    } else {
        "otoha"
    };

    items.push(ComposedCandidate {
        text: primary.text.clone(),
        comment: primary_comment,
        preedit: primary.preedit.clone(),
        start: seg_start,
        end: target_end,
        source: primary_source.into(),
        underline_bytes: primary.text.len(),
        canonical_text: None,
        learned_pinyin_key: None,
        learned_word: None,
    });
    seen.insert(primary.text.clone());

    // 仅对 <= 3 音节短语在未轮换时直接展示第 2 条同分近邻整句
    if active_idx == 0
        && !is_partial
        && p0_len <= 3
        && second_sentence_margin > 0.0
        && sentences.len() >= 2
    {
        for s in sentences.iter().skip(1) {
            if s.score < top_score - second_sentence_margin {
                break;
            }
            if !seen.insert(s.text.clone()) {
                continue;
            }
            items.push(ComposedCandidate {
                text: s.text.clone(),
                comment: String::new(),
                preedit: s.preedit.clone(),
                start: seg_start,
                end: target_end,
                source: "otoha_alt".into(),
                underline_bytes: s.text.len(),
                canonical_text: None,
                learned_pinyin_key: None,
                learned_word: None,
            });
            if items.len() >= 2 {
                break;
            }
        }
    }
    let sentence_items = items.len();

    // 极窄单字符低分差轻提示（`⇥` 或 `` ` ``），仅停手防抖放行后才点亮
    let hint_eligible = active_idx == 0
        && !is_partial
        && sentence_items == 1
        && sentence_count >= 2
        && cfg.sentence_cycle_key != "off"
        && cfg.sentence_cycle_hint_margin > 0.0
        && top1_margin.is_some_and(|m| m <= cfg.sentence_cycle_hint_margin);
    if hint_eligible && allow_hint_display {
        let glyph = if cfg.sentence_cycle_key == "grave" {
            "`"
        } else {
            "⇥"
        };
        if !items[0].comment.is_empty() {
            items[0].comment.push(' ');
        }
        items[0].comment.push_str(glyph);
    }

    // 从 Beam 候选中提取词库验证的前缀短词（#2..#K）
    let max_words = cfg.max_word_candidates.clamp(0, 8);
    if max_words > 0 {
        let score_margin = 3.0f32;
        let global_max_len = paths
            .iter()
            .filter(|p| p.len() >= 2)
            .map(|p| (p.len() - 1).min(4))
            .max()
            .unwrap_or(0);
        let mut top1_had_multi_word = false;
        for len in (2..=global_max_len).rev() {
            if items.len() - sentence_items >= max_words {
                break;
            }
            for (hi, h) in hyps.iter().enumerate() {
                if items.len() - sentence_items >= max_words {
                    break;
                }
                if hi > 0 && h.score < top_score - score_margin {
                    continue;
                }
                let pi = h.path_index;
                if paths[pi].len() <= len || h.text.chars().count() < len {
                    continue;
                }
                let pref: String = h.text.chars().take(len).collect();
                if pref.is_empty() || seen.contains(&pref) {
                    continue;
                }
                let sub_ids: Vec<u16> = paths[pi][..len].iter().map(|s| s.lex_id).collect();
                if lex.has_phrase(&sub_ids, &pref) {
                    let end_byte = paths[pi][len - 1].end;
                    let pref_bytes = pref.len();
                    seen.insert(pref.clone());
                    items.push(ComposedCandidate {
                        text: pref,
                        comment: String::new(),
                        preedit: path_preedits[pi][len - 1].clone(),
                        start: seg_start,
                        end: end_byte,
                        source: "otoha_word".into(),
                        underline_bytes: pref_bytes,
                        canonical_text: None,
                        learned_pinyin_key: None,
                        learned_word: None,
                    });
                    if hi == 0 {
                        top1_had_multi_word = true;
                    }
                }
            }
        }
        if !top1_had_multi_word
            && paths[p0].len() >= 2
            && (items.len() - sentence_items) < max_words
            && let Some(ch1) = hyps[0].text.chars().next()
        {
            let s1 = ch1.to_string();
            if seen.insert(s1.clone()) {
                let bytes = s1.len();
                items.push(ComposedCandidate {
                    text: s1,
                    comment: String::new(),
                    preedit: path_preedits[p0][0].clone(),
                    start: seg_start,
                    end: paths[p0][0].end,
                    source: "otoha_word".into(),
                    underline_bytes: bytes,
                    canonical_text: None,
                    learned_pinyin_key: None,
                    learned_word: None,
                });
            }
        }
    }

    (items, sentence_count, hint_eligible, top1_margin)
}

type RankedHomophone = (String, Option<(String, String)>);

/// 合并词库与自动学习同音多字词候选（支持小预算模糊音展开，并透传原存储学习键供原地遗忘）：
/// - 仅已毕业（`active`）词条参与排序提升，未毕业观察态绝不抢占首位，仅在精确查词时温和插入第 2 位；
/// - 内置 OLEX 前 10 名常见词不受额外静态加分干扰；无任何命中时严格原序返回。
#[allow(clippy::too_many_arguments)]
fn merge_and_rerank_homophones(
    static_rows: Vec<(String, u32)>,
    learning: Option<&LearningIndex>,
    rules: &LexiconRulesOverlay,
    syls: &[String],
    fuzzy_opt: Option<&FuzzyPinyinConfig>,
    lex: &Lexicon,
    include_observing: bool,
) -> Vec<RankedHomophone> {
    let Some(idx) = learning else {
        return static_rows.into_iter().map(|(w, _)| (w, None)).collect();
    };
    let now_ts = unix_now_secs();
    let active = idx.lookup_exact_active_fuzzy(syls, fuzzy_opt, Some(lex), now_ts);
    let observing = if include_observing {
        idx.lookup_exact_observing_fuzzy(syls, fuzzy_opt, Some(lex), now_ts)
    } else {
        Vec::new()
    };
    if active.is_empty() && observing.is_empty() {
        return static_rows.into_iter().map(|(w, _)| (w, None)).collect();
    }

    let active_map: HashMap<&str, &crate::storage::learning::LearnedPhraseRecord> =
        active.iter().map(|r| (r.word.as_str(), *r)).collect();

    let max_static_log = static_rows
        .iter()
        .map(|(_, w)| ((*w).max(1) as f64).ln())
        .fold(0.0f64, f64::max);
    let oov_base_log = (max_static_log - 1.0).max(1.0);

    type CombinedHomophone = (String, f64, usize, Option<(String, String)>);
    let mut combined: Vec<CombinedHomophone> =
        Vec::with_capacity(static_rows.len() + active.len());
    let mut existing: HashSet<String> = HashSet::with_capacity(static_rows.len() + active.len());
    for (orig_rank, (word, weight)) in static_rows.into_iter().enumerate() {
        let mut score = (weight.max(1) as f64).ln();
        let mut learned_meta: Option<(String, String)> = None;
        // 仅对词库第 11 位及以后的冷门专名（或不在前 10 的已生效词）应用有界习惯加分
        if orig_rank >= crate::storage::learning::types::OLEX_COMMON_TOP_RANK
            && let Some(rec) = active_map.get(word.as_str())
        {
            score = oov_base_log + (2.0 * rec.lexicon_score(now_ts)).min(5.5);
            learned_meta = Some((rec.pinyin_key.clone(), rec.word.clone()));
        }
        existing.insert(word.clone());
        combined.push((word, score, orig_rank, learned_meta));
    }

    let base_rank = combined.len();
    for (li, rec) in active.iter().enumerate() {
        if existing.contains(&rec.word) || rules.is_blocked(syls, &rec.word) {
            continue;
        }
        let score = oov_base_log + (2.2 * rec.lexicon_score(now_ts)).min(6.0);
        existing.insert(rec.word.clone());
        combined.push((
            rec.word.clone(),
            score,
            base_rank + li,
            Some((rec.pinyin_key.clone(), rec.word.clone())),
        ));
    }

    combined.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
    let mut ordered: Vec<RankedHomophone> =
        combined.into_iter().map(|(w, _, _, m)| (w, m)).collect();

    // 观察态词条绝不覆盖首位：温和插入在第 2 位（若已有静态词则排在首位之后）
    if !observing.is_empty() {
        let mut insert_at = ordered.len().min(1);
        for rec in observing.into_iter().take(2) {
            if rules.is_blocked(syls, &rec.word) {
                continue;
            }
            let meta = Some((rec.pinyin_key.clone(), rec.word.clone()));
            if let Some(pos) = ordered.iter().position(|(w, _)| w == &rec.word) {
                if pos > insert_at {
                    let (w, _) = ordered.remove(pos);
                    ordered.insert(insert_at, (w, meta));
                    insert_at += 1;
                } else {
                    ordered[pos].1 = meta;
                }
            } else {
                ordered.insert(insert_at, (rec.word.clone(), meta));
                insert_at += 1;
            }
        }
    }

    ordered
}

/// 为神经整句或前缀词候选补打已生效自学习词条标记（仅扫描未带直接标记的候选，且必须在简繁转换前调用）。
pub(super) fn annotate_neural_learned_candidates(
    candidates: &mut [ComposedCandidate],
    learning: Option<&LearningIndex>,
    lex: &Lexicon,
    fuzzy_opt: Option<&FuzzyPinyinConfig>,
) {
    let Some(idx) = learning else {
        return;
    };
    if idx.is_empty() {
        return;
    }
    let now_ts = unix_now_secs();
    for c in candidates.iter_mut() {
        if c.learned_pinyin_key.is_some()
            || !matches!(
                c.source.as_str(),
                "otoha" | "otoha_alt" | "otoha_partial" | "otoha_word"
            )
        {
            continue;
        }
        let Some(syls) = normalize_pinyin_syllables(&c.preedit) else {
            continue;
        };
        let chars: Vec<char> = c.text.chars().collect();
        if syls.len() != chars.len() {
            continue;
        }
        let spans = find_active_spans_in_text(idx, &syls, &chars, Some(lex), fuzzy_opt, now_ts);
        if let Some((_, _, py_key, word)) = spans
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        {
            c.learned_pinyin_key = Some(py_key);
            c.learned_word = Some(word);
        }
    }
}

/// 追加经典词库候选（多字词 + 首音节单字），单字表保持纯 OLEX 标准字频零干扰。
#[allow(clippy::too_many_arguments)]
pub(super) fn append_classic_candidates(
    out: &mut Vec<ComposedCandidate>,
    seen: &mut HashSet<String>,
    path: &[ParsedSyllable],
    seg_start: usize,
    cfg: &RuntimeConfig,
    lex: &Lexicon,
    rules: &LexiconRulesOverlay,
    policy: &LexiconPolicy,
    learning: Option<&LearningIndex>,
) {
    if path.is_empty() {
        return;
    }
    let preedits = build_path_preedits(&[path.to_vec()]);
    let pre = &preedits[0];
    let full_syls: Vec<String> = path.iter().map(|s| s.pinyin.clone()).collect();
    let fuzzy_opt = cfg.fuzzy_pinyin.is_active().then_some(&cfg.fuzzy_pinyin);
    let now_ts = unix_now_secs();

    // 1. 精确匹配词条：2..=4 音节融合 OLEX 与已学词条（含模糊音展开）；5..=6 音节补充已学与观察态新词
    if (2..=4).contains(&path.len()) {
        let ids: Vec<u16> = path.iter().map(|s| s.lex_id).collect();
        let static_rows: Vec<(String, u32)> = lex
            .query_phrases(&ids, 20)
            .into_iter()
            .filter(|e| !rules.is_blocked(&full_syls, e.text))
            .map(|e| (e.text.to_owned(), e.weight))
            .collect();
        let ordered = merge_and_rerank_homophones(
            static_rows,
            learning,
            rules,
            &full_syls,
            fuzzy_opt,
            lex,
            true,
        );
        let pre_full = pre.last().cloned().unwrap_or_default();
        let end_full = path.last().unwrap().end;
        for (text, learned_meta) in ordered {
            if seen.insert(text.clone()) {
                let (lpy, lword) = match learned_meta {
                    Some((pk, lw)) => (Some(pk), Some(lw)),
                    None => (None, None),
                };
                out.push(ComposedCandidate {
                    text,
                    comment: String::new(),
                    preedit: pre_full.clone(),
                    start: seg_start,
                    end: end_full,
                    source: "otoha_lex".into(),
                    underline_bytes: 0,
                    canonical_text: None,
                    learned_pinyin_key: lpy,
                    learned_word: lword,
                });
            }
        }
    } else if (5..=6).contains(&path.len())
        && let Some(idx) = learning
    {
        let pre_full = pre.last().cloned().unwrap_or_default();
        let end_full = path.last().unwrap().end;
        for rec in idx
            .lookup_exact_active_fuzzy(&full_syls, fuzzy_opt, Some(lex), now_ts)
            .into_iter()
            .chain(idx.lookup_exact_observing_fuzzy(&full_syls, fuzzy_opt, Some(lex), now_ts))
        {
            if rules.is_blocked(&full_syls, &rec.word) {
                continue;
            }
            if seen.insert(rec.word.clone()) {
                out.push(ComposedCandidate {
                    text: rec.word.clone(),
                    comment: String::new(),
                    preedit: pre_full.clone(),
                    start: seg_start,
                    end: end_full,
                    source: "otoha_lex".into(),
                    underline_bytes: 0,
                    canonical_text: None,
                    learned_pinyin_key: Some(rec.pinyin_key.clone()),
                    learned_word: Some(rec.word.clone()),
                });
            }
        }
    }

    // 2. 前缀 2..=3 音节词补充（仅叠加已毕业词条，观察态不介入前缀列表）
    let prefix_limit = policy.max_classic_prefix_words.clamp(0, 16);
    if prefix_limit > 0 {
        for len in (2..=path.len().min(3)).rev() {
            if len == path.len() {
                continue;
            }
            let ids: Vec<u16> = path[..len].iter().map(|s| s.lex_id).collect();
            let sub_syls = &full_syls[..len];
            let static_rows: Vec<(String, u32)> = lex
                .query_phrases(&ids, prefix_limit)
                .into_iter()
                .filter(|e| !rules.is_blocked(sub_syls, e.text))
                .map(|e| (e.text.to_owned(), e.weight))
                .collect();
            let ordered = merge_and_rerank_homophones(
                static_rows,
                learning,
                rules,
                sub_syls,
                fuzzy_opt,
                lex,
                false,
            );
            for (text, learned_meta) in ordered.into_iter().take(prefix_limit + 4) {
                if seen.insert(text.clone()) {
                    let (lpy, lword) = match learned_meta {
                        Some((pk, lw)) => (Some(pk), Some(lw)),
                        None => (None, None),
                    };
                    out.push(ComposedCandidate {
                        text,
                        comment: String::new(),
                        preedit: pre[len - 1].clone(),
                        start: seg_start,
                        end: path[len - 1].end,
                        source: "otoha_lex".into(),
                        underline_bytes: 0,
                        canonical_text: None,
                        learned_pinyin_key: lpy,
                        learned_word: lword,
                    });
                }
            }
        }
    }

    // 3. 首音节全量单字表（单字完全不参与用户习惯重排，始终保持纯 OLEX 字频与模糊音顺序）
    let first_syl = &path[0];
    let first_syl_slice = &full_syls[..1];
    let mut syl_ids = vec![first_syl.lex_id];
    if cfg.fuzzy_pinyin.is_active() {
        for alt in expand_fuzzy_syllables(&first_syl.pinyin, &cfg.fuzzy_pinyin, lex) {
            if let Some(aid) = lex.syllable_id(&alt)
                && !syl_ids.contains(&aid)
            {
                syl_ids.push(aid);
            }
        }
    }
    let cap = if path.len() == 1 { 80 } else { 40 };
    for &sid in &syl_ids {
        for e in lex.single_chars(sid, cap) {
            if rules.is_blocked(first_syl_slice, e.text) {
                continue;
            }
            if seen.insert(e.text.to_owned()) {
                out.push(ComposedCandidate {
                    text: e.text.to_owned(),
                    comment: String::new(),
                    preedit: pre[0].clone(),
                    start: seg_start,
                    end: first_syl.end,
                    source: "otoha_lex".into(),
                    underline_bytes: 0,
                    canonical_text: None,
                    learned_pinyin_key: None,
                    learned_word: None,
                });
            }
        }
    }
}

/// 将模型包随附的 `boost_phrases` 提权词条插入候选列表（位次紧随用户短语之后、常规候选之前）。
pub(super) fn append_rule_boost_candidates(
    out: &mut Vec<ComposedCandidate>,
    seen: &mut HashSet<String>,
    path: &[ParsedSyllable],
    seg_start: usize,
    target_end: usize,
    rules: &LexiconRulesOverlay,
) {
    if path.is_empty() {
        return;
    }
    let syls: Vec<String> = path.iter().map(|s| s.pinyin.clone()).collect();
    let boosted = rules.lookup_boost(&syls);
    if boosted.is_empty() {
        return;
    }
    let preedit = syls.join(" ");
    for (text, _weight) in boosted {
        if seen.insert(text.clone()) {
            out.push(ComposedCandidate {
                text: text.clone(),
                comment: String::new(),
                preedit: preedit.clone(),
                start: seg_start,
                end: target_end,
                source: "otoha_lex".into(),
                underline_bytes: 0,
                canonical_text: None,
                learned_pinyin_key: None,
                learned_word: None,
            });
        }
    }
}

/// 当开启繁体中文输出时，将候选文本与下划线字节数按字符长度安全映射为繁体，并保留简体原文供习惯学习归一。
pub(super) fn apply_s2t_if_enabled(
    candidates: &mut [ComposedCandidate],
    cfg: &RuntimeConfig,
    lex: &Lexicon,
) {
    if !cfg.traditional_chinese {
        return;
    }
    for c in candidates.iter_mut() {
        if c.source == "otoha_tool" || c.source == "otoha_emoji" {
            continue;
        }
        let ul_chars = if c.underline_bytes == 0 {
            0
        } else if c.underline_bytes >= c.text.len() {
            usize::MAX
        } else {
            let mut ul_end = c.underline_bytes;
            while ul_end > 0 && !c.text.is_char_boundary(ul_end) {
                ul_end -= 1;
            }
            c.text[..ul_end].chars().count()
        };
        let trad = lex.convert_s2t(&c.text);
        if trad != c.text {
            c.canonical_text = Some(c.text.clone());
        }
        c.underline_bytes = if ul_chars == 0 {
            0
        } else if ul_chars == usize::MAX {
            trad.len()
        } else {
            trad.char_indices()
                .nth(ul_chars)
                .map(|(i, _)| i)
                .unwrap_or(trad.len())
        };
        c.text = trad;
        if !c.comment.is_empty() && c.comment.contains('→') {
            c.comment = lex.convert_s2t(&c.comment);
        }
    }
}

