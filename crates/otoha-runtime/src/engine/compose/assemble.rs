//! 候选列表组装与展示预编辑计算：合并自定义短语、规则提权、神经整句、简拼词库、短词直出与 Emoji。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    ComposeOutcome,
    decode::DecodeResult,
    preedit::format_preedit_display,
    ranker::{
        annotate_neural_learned_candidates, append_classic_candidates,
        append_rule_boost_candidates, apply_s2t_if_enabled, rank_neural_candidates,
    },
};
use crate::{
    engine::{
        lexicon::Lexicon,
        pinyin::ParsedSyllable,
        tools::{ToolCandidate, lookup_builtin_symbols},
    },
    package::{manifest::LexiconPolicy, rules::LexiconRulesOverlay},
    protocol::{ComposeRequest, ComposedCandidate, Hypothesis},
    storage::{
        config::{FuzzyPinyinConfig, RuntimeConfig},
        learning::LearningIndex,
    },
};
use std::collections::HashSet;

#[allow(clippy::too_many_arguments)]
fn append_abbr_phrase_candidates(
    candidates: &mut Vec<ComposedCandidate>,
    seen: &mut HashSet<String>,
    parsed_raw_tokens: &[String],
    seg_start: usize,
    target_end: usize,
    fuzzy_opt: Option<&FuzzyPinyinConfig>,
    lex: &Lexicon,
    rules: &LexiconRulesOverlay,
    learning: Option<&LearningIndex>,
) {
    let tok_refs: Vec<&str> = parsed_raw_tokens.iter().map(String::as_str).collect();
    // 严格先输出内置 OLEX 高频简拼，再追加已毕业学习词的简拼，绝不顶掉 wm→我们、js→就是 等基础简拼
    for m in lex.query_abbr_phrases(&tok_refs, fuzzy_opt, 10) {
        let m_syls: Vec<String> = m.syl_ids[..m.syl_len]
            .iter()
            .map(|&sid| lex.syllable_str(sid).to_owned())
            .collect();
        if rules.is_blocked(&m_syls, m.text) {
            continue;
        }
        if seen.insert(m.text.to_owned()) {
            let mut pre = String::new();
            for (i, &sid) in m.syl_ids[..m.syl_len].iter().enumerate() {
                if i > 0 {
                    pre.push(' ');
                }
                pre.push_str(lex.syllable_str(sid));
            }
            candidates.push(ComposedCandidate {
                text: m.text.to_owned(),
                comment: String::new(),
                preedit: pre,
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
    if let Some(idx) = learning {
        let now_ts = crate::storage::learning::types::unix_now_secs();
        for rec in idx.lookup_abbr_or_prefix(&tok_refs, 3, now_ts) {
            let m_syls: Vec<String> = rec.pinyin_key.split(' ').map(ToOwned::to_owned).collect();
            if rules.is_blocked(&m_syls, &rec.word) {
                continue;
            }
            if seen.insert(rec.word.clone()) {
                let learned_py = rec.pinyin_key.clone();
                let learned_w = rec.word.clone();
                candidates.push(ComposedCandidate {
                    text: rec.word,
                    comment: String::new(),
                    preedit: rec.pinyin_key,
                    start: seg_start,
                    end: target_end,
                    source: "otoha_lex".into(),
                    underline_bytes: 0,
                    canonical_text: None,
                    learned_pinyin_key: Some(learned_py),
                    learned_word: Some(learned_w),
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn append_multi_path_short_lexicon(
    candidates: &mut Vec<ComposedCandidate>,
    seen: &mut HashSet<String>,
    final_paths: &[Vec<ParsedSyllable>],
    seg_start: usize,
    target_end: usize,
    fuzzy_opt: Option<&FuzzyPinyinConfig>,
    lex: &Lexicon,
    rules: &LexiconRulesOverlay,
    learning: Option<&LearningIndex>,
) {
    // 多路径切分直出传统词库时，合并各路径精确词条（含小预算模糊音展开），仅已毕业词条可参与排序提升
    let now_ts = crate::storage::learning::types::unix_now_secs();
    type MultiHit = (f64, String, String, usize, Option<(String, String)>);
    type ObsHit = (String, String, usize, (String, String));
    let mut multi_hits: Vec<MultiHit> = Vec::new();
    let mut hit_seen: HashSet<(String, String)> = HashSet::new();
    let mut observing_hits: Vec<ObsHit> = Vec::new();
    for path in final_paths {
        if !(2..=4).contains(&path.len()) {
            continue;
        }
        let ids: Vec<u16> = path.iter().map(|s| s.lex_id).collect();
        let syls: Vec<String> = path.iter().map(|s| s.pinyin.clone()).collect();
        let preedit = syls.join(" ");
        let end_pos = path.last().map(|s| s.end).unwrap_or(target_end);
        let static_list = lex.query_phrases(&ids, 20);
        let max_log = static_list
            .iter()
            .map(|e| (e.weight.max(1) as f64).ln())
            .fold(0.0f64, f64::max);
        let oov_base = (max_log - 1.0).max(1.0);
        let active_list = learning
            .map(|idx| idx.lookup_exact_active_fuzzy(&syls, fuzzy_opt, Some(lex), now_ts))
            .unwrap_or_default();
        for (orig_rank, e) in static_list.into_iter().enumerate() {
            if rules.is_blocked(&syls, e.text) {
                continue;
            }
            let mut score = (e.weight.max(1) as f64).ln();
            let mut learned_meta: Option<(String, String)> = None;
            if orig_rank >= crate::storage::learning::types::OLEX_COMMON_TOP_RANK
                && let Some(rec) = active_list.iter().find(|r| r.word == e.text)
            {
                score = oov_base + (2.0 * rec.lexicon_score(now_ts)).min(5.5);
                learned_meta = Some((rec.pinyin_key.clone(), rec.word.clone()));
            }
            hit_seen.insert((preedit.clone(), e.text.to_owned()));
            multi_hits.push((
                score,
                e.text.to_owned(),
                preedit.clone(),
                end_pos,
                learned_meta,
            ));
        }
        for rec in active_list {
            if rules.is_blocked(&syls, &rec.word)
                || hit_seen.contains(&(preedit.clone(), rec.word.clone()))
            {
                continue;
            }
            let score = oov_base + (2.2 * rec.lexicon_score(now_ts)).min(6.0);
            hit_seen.insert((preedit.clone(), rec.word.clone()));
            multi_hits.push((
                score,
                rec.word.clone(),
                preedit.clone(),
                end_pos,
                Some((rec.pinyin_key.clone(), rec.word.clone())),
            ));
        }
        if let Some(idx) = learning {
            for rec in idx
                .lookup_exact_observing_fuzzy(&syls, fuzzy_opt, Some(lex), now_ts)
                .into_iter()
                .take(2)
            {
                if !rules.is_blocked(&syls, &rec.word)
                    && !hit_seen.contains(&(preedit.clone(), rec.word.clone()))
                {
                    observing_hits.push((
                        rec.word.clone(),
                        preedit.clone(),
                        end_pos,
                        (rec.pinyin_key.clone(), rec.word.clone()),
                    ));
                }
            }
        }
    }
    multi_hits.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut emitted = 0usize;
    for (_, text, preedit, end_pos, learned_meta) in multi_hits {
        if seen.insert(text.clone()) {
            let (lpy, lword) = match learned_meta {
                Some((pk, lw)) => (Some(pk), Some(lw)),
                None => (None, None),
            };
            candidates.push(ComposedCandidate {
                text,
                comment: String::new(),
                preedit,
                start: seg_start,
                end: end_pos,
                source: "otoha_lex".into(),
                underline_bytes: 0,
                canonical_text: None,
                learned_pinyin_key: lpy,
                learned_word: lword,
            });
            emitted += 1;
            if emitted == 1 {
                for (obs_text, obs_pre, obs_end, (obs_py, obs_w)) in observing_hits.drain(..) {
                    if seen.insert(obs_text.clone()) {
                        candidates.push(ComposedCandidate {
                            text: obs_text,
                            comment: String::new(),
                            preedit: obs_pre,
                            start: seg_start,
                            end: obs_end,
                            source: "otoha_lex".into(),
                            underline_bytes: 0,
                            canonical_text: None,
                            learned_pinyin_key: Some(obs_py),
                            learned_word: Some(obs_w),
                        });
                    }
                }
            }
        }
    }
    for (obs_text, obs_pre, obs_end, (obs_py, obs_w)) in observing_hits {
        if seen.insert(obs_text.clone()) {
            candidates.push(ComposedCandidate {
                text: obs_text,
                comment: String::new(),
                preedit: obs_pre,
                start: seg_start,
                end: obs_end,
                source: "otoha_lex".into(),
                underline_bytes: 0,
                canonical_text: None,
                learned_pinyin_key: Some(obs_py),
                learned_word: Some(obs_w),
            });
        }
    }
}

fn resolve_active_display_path_index(
    apply_hyps: &[Hypothesis],
    final_paths: &[Vec<ParsedSyllable>],
    cycle_index: usize,
) -> usize {
    if apply_hyps.is_empty() {
        return 0;
    }
    let mut seen_texts: HashSet<&str> = HashSet::new();
    let mut unique_paths: Vec<usize> = Vec::new();
    for h in apply_hyps {
        if !h.text.is_empty() && seen_texts.insert(h.text.as_str()) {
            let pi = if h.path_index < final_paths.len() {
                h.path_index
            } else {
                0
            };
            unique_paths.push(pi);
        }
    }
    if unique_paths.is_empty() {
        0
    } else {
        unique_paths[cycle_index % unique_paths.len()]
    }
}

/// 汇总排序全部候选、格式化主预编辑并按需执行简繁转换。
#[allow(clippy::too_many_arguments)]
pub(super) fn finalize_composed_outcome(
    req: &ComposeRequest,
    cfg: &RuntimeConfig,
    is_double_pinyin: bool,
    parsed_restored: bool,
    parsed_raw_tokens: &[String],
    active_paths_count: usize,
    bypass_neural_for_short: bool,
    target_end: usize,
    fuzzy_opt: Option<&FuzzyPinyinConfig>,
    decode: &DecodeResult,
    user_head: Vec<ComposedCandidate>,
    mut tool_cands: Vec<ToolCandidate>,
    lex: &Lexicon,
    rules: &LexiconRulesOverlay,
    policy: &LexiconPolicy,
    learning: Option<&LearningIndex>,
    out: &mut ComposeOutcome,
) {
    let mut seen = HashSet::new();
    for c in user_head {
        if seen.insert(c.text.clone()) {
            out.candidates.push(c);
        }
    }
    if !decode.fallback_partial {
        append_rule_boost_candidates(
            &mut out.candidates,
            &mut seen,
            &decode.final_paths[0],
            req.seg_start,
            decode.final_end,
            rules,
        );
    }

    let can_inject_abbr =
        parsed_restored && (2..=4).contains(&parsed_raw_tokens.len()) && !decode.fallback_partial;

    if !decode.hypotheses.is_empty() {
        let (neural_items, scount, hint_ok, margin) = rank_neural_candidates(
            &decode.hypotheses,
            &decode.final_paths,
            lex,
            req.seg_start,
            decode.final_end,
            decode.fallback_partial,
            cfg,
            req.cycle_index,
            req.allow_hint,
        );
        out.sentence_count = scount;
        out.hint_eligible = hint_ok;
        out.top1_margin = margin;
        out.is_partial = decode.fallback_partial;

        // 对常规完整输入的短词（<= 4 字）若开启 Emoji 且命中映射，紧随首选整句附带轻量 Emoji/符号候选
        let mut emoji_cands = Vec::new();
        if cfg.tools_enabled.emoji
            && !decode.fallback_partial
            && !parsed_restored
            && req.cycle_index == 0
            && let Some(first) = neural_items.first()
            && first.text.chars().count() <= 4
        {
            let mut em_seen: HashSet<&str> = HashSet::new();
            for em in lex
                .lookup_emoji(&first.text)
                .into_iter()
                .chain(lookup_builtin_symbols(&first.text).iter().copied())
            {
                if em_seen.insert(em) {
                    emoji_cands.push(ComposedCandidate {
                        text: em.to_owned(),
                        comment: first.text.clone(),
                        preedit: first.preedit.clone(),
                        start: first.start,
                        end: first.end,
                        source: "otoha_emoji".into(),
                        underline_bytes: 0,
                        canonical_text: None,
                        learned_pinyin_key: None,
                        learned_word: None,
                    });
                    if emoji_cands.len() >= 3 {
                        break;
                    }
                }
            }
        }

        let mut deferred_words: Vec<ComposedCandidate> = Vec::new();
        // 精确输入 2..=6 字完整拼音时（含模糊音展开），若命中处于观察态的新词，温和排在神经首选之后（第 2 位）供用户确认毕业
        let mut exact_observing: Vec<ComposedCandidate> = Vec::new();
        if !decode.fallback_partial
            && !parsed_restored
            && req.cycle_index == 0
            && (2..=6).contains(&decode.final_paths[0].len())
            && let Some(idx) = learning
        {
            let now_ts = crate::storage::learning::types::unix_now_secs();
            let syls: Vec<String> = decode.final_paths[0]
                .iter()
                .map(|s| s.pinyin.clone())
                .collect();
            let full_key = syls.join(" ");
            for rec in idx
                .lookup_exact_observing_fuzzy(&syls, fuzzy_opt, Some(lex), now_ts)
                .into_iter()
                .take(2)
            {
                if !rules.is_blocked(&syls, &rec.word) {
                    exact_observing.push(ComposedCandidate {
                        text: rec.word.clone(),
                        comment: String::new(),
                        preedit: full_key.clone(),
                        start: req.seg_start,
                        end: decode.final_end,
                        source: "otoha_lex".into(),
                        underline_bytes: 0,
                        canonical_text: None,
                        learned_pinyin_key: Some(rec.pinyin_key.clone()),
                        learned_word: Some(rec.word.clone()),
                    });
                }
            }
        }
        for (idx, item) in neural_items.into_iter().enumerate() {
            if can_inject_abbr && item.source == "otoha_word" {
                deferred_words.push(item);
                continue;
            }
            if seen.insert(item.text.clone()) {
                out.candidates.push(item);
            }
            if idx == 0 {
                for obs in exact_observing.drain(..) {
                    if seen.insert(obs.text.clone()) {
                        out.candidates.push(obs);
                    }
                }
                for ec in emoji_cands.drain(..) {
                    if seen.insert(ec.text.clone()) {
                        out.candidates.push(ec);
                    }
                }
            }
        }

        if can_inject_abbr {
            append_abbr_phrase_candidates(
                &mut out.candidates,
                &mut seen,
                parsed_raw_tokens,
                req.seg_start,
                target_end,
                fuzzy_opt,
                lex,
                rules,
                learning,
            );
            for item in deferred_words {
                if seen.insert(item.text.clone()) {
                    out.candidates.push(item);
                }
            }
        }
    } else if can_inject_abbr {
        // 神经暂停或隐私态下，2–4 段简拼仍可通过 OLEX 倒排表直接产出高频短词
        append_abbr_phrase_candidates(
            &mut out.candidates,
            &mut seen,
            parsed_raw_tokens,
            req.seg_start,
            target_end,
            fuzzy_opt,
            lex,
            rules,
            learning,
        );
    } else if bypass_neural_for_short
        && !parsed_restored
        && active_paths_count > 1
        && !decode.fallback_partial
    {
        append_multi_path_short_lexicon(
            &mut out.candidates,
            &mut seen,
            &decode.final_paths,
            req.seg_start,
            target_end,
            fuzzy_opt,
            lex,
            rules,
            learning,
        );
    }

    // 补充工具触发候选（如 date/time/rq/sj/uuid）
    for tc in tool_cands.drain(..) {
        if seen.insert(tc.text.clone()) {
            out.candidates.push(ComposedCandidate {
                text: tc.text,
                comment: tc.comment,
                preedit: tc.preedit,
                start: 0,
                end: req.raw.len(),
                source: "otoha_tool".into(),
                underline_bytes: 0,
                canonical_text: None,
                learned_pinyin_key: None,
                learned_word: None,
            });
        }
    }

    // 追加经典词库词条与单字（供翻页与局部选字）
    append_classic_candidates(
        &mut out.candidates,
        &mut seen,
        &decode.final_paths[0],
        req.seg_start,
        cfg,
        lex,
        rules,
        policy,
        learning,
    );

    // 短词直出传统词库时保留轻量 Emoji 候选体验（插在首选词之后）
    if bypass_neural_for_short
        && cfg.tools_enabled.emoji
        && !parsed_restored
        && !decode.fallback_partial
        && let Some(first) = out.candidates.first().cloned()
        && first.source == "otoha_lex"
        && first.text.chars().count() <= 4
    {
        let mut insert_at = 1usize;
        let mut added = 0usize;
        for em in lex
            .lookup_emoji(&first.text)
            .into_iter()
            .chain(lookup_builtin_symbols(&first.text).iter().copied())
        {
            if seen.insert(em.to_owned()) {
                out.candidates.insert(
                    insert_at,
                    ComposedCandidate {
                        text: em.to_owned(),
                        comment: first.text.clone(),
                        preedit: first.preedit.clone(),
                        start: first.start,
                        end: first.end,
                        source: "otoha_emoji".into(),
                        underline_bytes: 0,
                        canonical_text: None,
                        learned_pinyin_key: None,
                        learned_word: None,
                    },
                );
                insert_at += 1;
                added += 1;
                if added >= 3 {
                    break;
                }
            }
        }
    }

    if out.candidates.is_empty() {
        out.candidates.push(ComposedCandidate {
            text: req.raw.clone(),
            comment: String::new(),
            preedit: req.raw.clone(),
            start: req.seg_start,
            end: target_end,
            source: "otoha_lex".into(),
            underline_bytes: 0,
            canonical_text: None,
            learned_pinyin_key: None,
            learned_word: None,
        });
    }

    // 按当前活跃路径格式化编码行主预编辑与双拼全拼对照（整句轮换时跟随活跃整句所在路径）
    let active_display_path_idx = resolve_active_display_path_index(
        &decode.hypotheses,
        &decode.final_paths,
        req.cycle_index,
    );
    let tail_slice = if decode.fallback_partial && decode.final_end < target_end {
        let mut rel = decode
            .final_end
            .saturating_sub(req.seg_start)
            .min(req.raw.len());
        while rel > 0 && !req.raw.is_char_boundary(rel) {
            rel -= 1;
        }
        &req.raw[rel..]
    } else {
        ""
    };
    let (dp, prev_cut) = format_preedit_display(
        &req.raw,
        req.seg_start,
        is_double_pinyin,
        &decode.final_paths[active_display_path_idx],
        tail_slice,
    );
    out.display_preedit = Some(dp);
    out.prev_syllable_cut = Some(prev_cut);

    // 在简繁转换前为包含已生效学习词的神经候选标注可遗忘元信息，确保繁体模式下仍携带规范简体词条键
    annotate_neural_learned_candidates(&mut out.candidates, learning, lex, fuzzy_opt);
    apply_s2t_if_enabled(&mut out.candidates, cfg, lex);
}
