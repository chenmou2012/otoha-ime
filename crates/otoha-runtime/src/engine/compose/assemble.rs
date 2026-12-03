//! 候选列表组装与展示预编辑计算：合并自定义短语、规则提权、神经整句、简拼词库、短词直出与 Emoji。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    ComposeOutcome,
    decode::DecodeResult,
    preedit::format_preedit_display,
    ranker::{
        append_classic_candidates, append_rule_boost_candidates, apply_s2t_if_enabled,
        rank_neural_candidates,
    },
};
use crate::{
    engine::{lexicon::Lexicon, pinyin::ParsedSyllable, tools::ToolCandidate},
    package::{manifest::LexiconPolicy, rules::LexiconRulesOverlay},
    protocol::{ComposeRequest, ComposedCandidate, Hypothesis},
    storage::config::{FuzzyPinyinConfig, RuntimeConfig},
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
) {
    let tok_refs: Vec<&str> = parsed_raw_tokens.iter().map(String::as_str).collect();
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
            });
        }
    }
}

fn append_multi_path_short_lexicon(
    candidates: &mut Vec<ComposedCandidate>,
    seen: &mut HashSet<String>,
    final_paths: &[Vec<ParsedSyllable>],
    seg_start: usize,
    target_end: usize,
    lex: &Lexicon,
    rules: &LexiconRulesOverlay,
) {
    // 多路径切分（如 fangan -> fang'an / fan'gan 或模糊音规范化路径）直出传统词库时，合并各路径精确词条并按词频排序
    let mut multi_hits: Vec<(u32, String, String, usize)> = Vec::new();
    for path in final_paths {
        if !(2..=4).contains(&path.len()) {
            continue;
        }
        let ids: Vec<u16> = path.iter().map(|s| s.lex_id).collect();
        let syls: Vec<String> = path.iter().map(|s| s.pinyin.clone()).collect();
        let preedit = syls.join(" ");
        let end_pos = path.last().map(|s| s.end).unwrap_or(target_end);
        for e in lex.query_phrases(&ids, 20) {
            if rules.is_blocked(&syls, e.text) {
                continue;
            }
            multi_hits.push((e.weight, e.text.to_owned(), preedit.clone(), end_pos));
        }
    }
    multi_hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    for (_, text, preedit, end_pos) in multi_hits {
        if seen.insert(text.clone()) {
            candidates.push(ComposedCandidate {
                text,
                comment: String::new(),
                preedit,
                start: seg_start,
                end: end_pos,
                source: "otoha_lex".into(),
                underline_bytes: 0,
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

        // 对常规完整输入的短词（<= 4 字）若开启 Emoji 且命中映射，紧随首选整句附带轻量 Emoji 候选
        let mut emoji_cands = Vec::new();
        if cfg.tools_enabled.emoji
            && !decode.fallback_partial
            && !parsed_restored
            && req.cycle_index == 0
            && let Some(first) = neural_items.first()
            && first.text.chars().count() <= 4
        {
            for em in lex.lookup_emoji(&first.text).into_iter().take(2) {
                emoji_cands.push(ComposedCandidate {
                    text: em.to_owned(),
                    comment: first.text.clone(),
                    preedit: first.preedit.clone(),
                    start: first.start,
                    end: first.end,
                    source: "otoha_emoji".into(),
                    underline_bytes: 0,
                });
            }
        }

        let mut deferred_words: Vec<ComposedCandidate> = Vec::new();
        for (idx, item) in neural_items.into_iter().enumerate() {
            if can_inject_abbr && item.source == "otoha_word" {
                deferred_words.push(item);
                continue;
            }
            if seen.insert(item.text.clone()) {
                out.candidates.push(item);
            }
            if idx == 0 {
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
            lex,
            rules,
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
        for em in lex.lookup_emoji(&first.text).into_iter().take(2) {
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
                    },
                );
                insert_at += 1;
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

    apply_s2t_if_enabled(&mut out.candidates, cfg, lex);
}
