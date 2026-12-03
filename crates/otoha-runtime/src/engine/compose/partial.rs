//! 零推理快路径：未成音节兜底、单音节经典词库优先与未完尾段续写。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    ComposeLruCache, ComposeOutcome, SessionComposeState, fuzzy_config_mask,
    ranker::{
        append_classic_candidates, append_rule_boost_candidates, apply_s2t_if_enabled,
        rank_neural_candidates,
    },
};
use crate::{
    engine::{
        lexicon::Lexicon,
        pinyin::{ParseResult, ParsedSyllable, PinyinEngine},
        tools::ToolCandidate,
    },
    package::{manifest::LexiconPolicy, rules::LexiconRulesOverlay},
    protocol::{ComposeRequest, ComposedCandidate, Hypothesis},
    storage::config::{FuzzyPinyinConfig, RuntimeConfig},
};
use std::{collections::HashSet, time::Instant};

/// 尚未构成完整音节时的候选组装（用户短语、工具、前缀单字与防空窗原串兜底）。
#[allow(clippy::too_many_arguments)]
pub(super) fn compose_empty_paths(
    req: &ComposeRequest,
    cfg: &RuntimeConfig,
    active_scheme: &str,
    lex: &Lexicon,
    pinyin: &PinyinEngine,
    user_head: Vec<ComposedCandidate>,
    mut tool_cands: Vec<ToolCandidate>,
    start: Instant,
    out: &mut ComposeOutcome,
) {
        let mut seen = HashSet::new();
        for c in user_head {
            if seen.insert(c.text.clone()) {
                out.candidates.push(c);
            }
        }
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
        let tail_ids = pinyin.collect_tail_syllable_ids(active_scheme, &req.raw);
        if !tail_ids.is_empty() {
            for sid in tail_ids.into_iter().take(12) {
                for e in lex.single_chars(sid, 4) {
                    if seen.insert(e.text.to_owned()) {
                        out.candidates.push(ComposedCandidate {
                            text: e.text.to_owned(),
                            comment: String::new(),
                            preedit: req.raw.clone(),
                            start: req.seg_start,
                            end: req.seg_start + req.raw.len(),
                            source: "otoha_lex".into(),
                            underline_bytes: 0,
                        });
                    }
                    if out.candidates.len() >= 30 {
                        break;
                    }
                }
                if out.candidates.len() >= 30 {
                    break;
                }
            }
        } else if !pinyin.is_double_pinyin(active_scheme) {
            // 补充最长有效首声母/前缀单字候选（覆盖单键残缺、关闭简码或无词匹配时的防空窗兜底）
            let pref_len = pinyin.longest_full_prefix_len(&req.raw);
            if pref_len > 0 && req.raw.is_char_boundary(pref_len) {
                let pref_str = &req.raw[..pref_len];
                let pref_ids = pinyin.collect_tail_syllable_ids(active_scheme, pref_str);
                for sid in pref_ids.into_iter().take(10) {
                    for e in lex.single_chars(sid, 4) {
                        if seen.insert(e.text.to_owned()) {
                            out.candidates.push(ComposedCandidate {
                                text: e.text.to_owned(),
                                comment: String::new(),
                                preedit: pref_str.to_owned(),
                                start: req.seg_start,
                                end: req.seg_start + pref_len,
                                source: "otoha_lex".into(),
                                underline_bytes: 0,
                            });
                        }
                        if out.candidates.len() >= 30 {
                            break;
                        }
                    }
                    if out.candidates.len() >= 30 {
                        break;
                    }
                }
            }
        } else if req.raw.len() >= 2 && req.raw.is_char_boundary(1) {
            // 双拼首个双键误敲非法组合时，保留首键声母单字候选避免弹窗消失
            let first_key = &req.raw[..1];
            let first_ids = pinyin.collect_tail_syllable_ids(active_scheme, first_key);
            for sid in first_ids.into_iter().take(10) {
                for e in lex.single_chars(sid, 4) {
                    if seen.insert(e.text.to_owned()) {
                        out.candidates.push(ComposedCandidate {
                            text: e.text.to_owned(),
                            comment: String::new(),
                            preedit: first_key.to_owned(),
                            start: req.seg_start,
                            end: req.seg_start + 1,
                            source: "otoha_lex".into(),
                            underline_bytes: 0,
                        });
                    }
                    if out.candidates.len() >= 24 {
                        break;
                    }
                }
                if out.candidates.len() >= 24 {
                    break;
                }
            }
        }
        // 终极防空窗兜底（如全拼单键 `i`/`u`/`v` 或紫光单键 `e`/`v`），保证候选栏始终稳定呈现
        if out.candidates.is_empty() {
            out.candidates.push(ComposedCandidate {
                text: req.raw.clone(),
                comment: String::new(),
                preedit: req.raw.clone(),
                start: req.seg_start,
                end: req.seg_start + req.raw.len(),
                source: "otoha_lex".into(),
                underline_bytes: 0,
            });
        }
        apply_s2t_if_enabled(&mut out.candidates, cfg, lex);
        out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
}

/// 单音节完整输入走常驻词库单字表 + 提权规则 + 短语/工具快路径。
#[allow(clippy::too_many_arguments)]
pub(super) fn compose_single_syllable_classic(
    req: &ComposeRequest,
    cfg: &RuntimeConfig,
    parsed: &ParseResult,
    target_end: usize,
    lex: &Lexicon,
    rules: &LexiconRulesOverlay,
    policy: &LexiconPolicy,
    user_head: Vec<ComposedCandidate>,
    mut tool_cands: Vec<ToolCandidate>,
    start: Instant,
    out: &mut ComposeOutcome,
) {
        let mut seen = HashSet::new();
        for c in user_head {
            if seen.insert(c.text.clone()) {
                out.candidates.push(c);
            }
        }
        append_rule_boost_candidates(
            &mut out.candidates,
            &mut seen,
            &parsed.paths[0],
            req.seg_start,
            target_end,
            rules,
        );
        append_classic_candidates(
            &mut out.candidates,
            &mut seen,
            &parsed.paths[0],
            req.seg_start,
            cfg,
            lex,
            rules,
            policy,
        );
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
        apply_s2t_if_enabled(&mut out.candidates, cfg, lex);
        out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
}

/// 未完音节尾段续写快路径（不触发 ONNX 推理，复用会话/LRU 缓存与词库补全）。
#[allow(clippy::too_many_arguments)]
pub(super) fn compose_partial_tail(
    req: &ComposeRequest,
    cfg: &RuntimeConfig,
    private: bool,
    active_scheme: &str,
    parsed: &ParseResult,
    target_end: usize,
    partial_tail_enabled: bool,
    fuzzy_opt: Option<&FuzzyPinyinConfig>,
    lex: &Lexicon,
    pinyin: &PinyinEngine,
    rules: &LexiconRulesOverlay,
    policy: &LexiconPolicy,
    session: &SessionComposeState,
    lru: &mut ComposeLruCache,
    user_head: Vec<ComposedCandidate>,
    mut tool_cands: Vec<ToolCandidate>,
    start: Instant,
    out: &mut ComposeOutcome,
) {
        out.is_partial = true;
        let mut prefix_len = parsed
            .partial_end
            .saturating_sub(req.seg_start)
            .min(req.raw.len());
        while prefix_len > 0 && !req.raw.is_char_boundary(prefix_len) {
            prefix_len -= 1;
        }
        let seg_prefix_raw = &req.raw[..prefix_len];
        let tail_raw = &req.raw[prefix_len..];

        let mut seen = HashSet::new();
        for c in user_head {
            if seen.insert(c.text.clone()) {
                out.candidates.push(c);
            }
        }

        let fuzzy_mask = fuzzy_config_mask(cfg);
        let tail_ids = if partial_tail_enabled && !tail_raw.is_empty() {
            pinyin.collect_tail_syllable_ids(active_scheme, tail_raw)
        } else {
            Vec::new()
        };

        if parsed.paths[0].len() == 1 {
            // 单音节 + 未完声母：全拼走 OLEX 倒排索引补全（支持模糊音），双拼走按尾音节高频二字词补全
            if !tail_ids.is_empty() {
                let syl0 = &parsed.paths[0][0];
                let pair_preedit = format!("{} {}", syl0.pinyin, tail_raw);
                if !pinyin.is_double_pinyin(active_scheme) {
                    let toks = [syl0.pinyin.as_str(), tail_raw];
                    for m in lex.query_abbr_phrases(&toks, fuzzy_opt, 8) {
                        let m_syls: Vec<String> = m.syl_ids[..m.syl_len]
                            .iter()
                            .map(|&sid| lex.syllable_str(sid).to_owned())
                            .collect();
                        if rules.is_blocked(&m_syls, m.text) {
                            continue;
                        }
                        if seen.insert(m.text.to_owned()) {
                            out.candidates.push(ComposedCandidate {
                                text: m.text.to_owned(),
                                comment: String::new(),
                                preedit: pair_preedit.clone(),
                                start: req.seg_start,
                                end: target_end,
                                source: "otoha_lex".into(),
                                underline_bytes: 0,
                            });
                        }
                    }
                } else {
                    let mut pair_hits: Vec<(u32, String)> = Vec::new();
                    for &tid in tail_ids.iter().take(24) {
                        let syls_vec = [syl0.pinyin.clone(), lex.syllable_str(tid).to_owned()];
                        for pe in lex.query_phrases(&[syl0.lex_id, tid], 6) {
                            if rules.is_blocked(&syls_vec, pe.text) {
                                continue;
                            }
                            pair_hits.push((pe.weight, pe.text.to_owned()));
                        }
                    }
                    pair_hits.sort_by_key(|a| std::cmp::Reverse(a.0));
                    let mut added = 0usize;
                    for (_, text) in pair_hits {
                        if seen.insert(text.clone()) {
                            out.candidates.push(ComposedCandidate {
                                text,
                                comment: String::new(),
                                preedit: pair_preedit.clone(),
                                start: req.seg_start,
                                end: target_end,
                                source: "otoha_lex".into(),
                                underline_bytes: 0,
                            });
                            added += 1;
                            if added >= 6 {
                                break;
                            }
                        }
                    }
                }
            }
        } else {
            // 多音节 + 未完尾段：仅在启用神经引擎、未命中短词词库直出开关且非隐私上下文时复用神经缓存。
            type CachedNeuralSlice = (Vec<Hypothesis>, Vec<Vec<ParsedSyllable>>, usize, bool);
            let neural_cached: Option<CachedNeuralSlice> =
                if !private
                    && cfg.enabled
                    && !cfg.should_use_classic_short_lexicon(parsed.paths[0].len())
                {
                    if let Some(cached) =
                        session.find_complete_exact(req.seg_start, seg_prefix_raw, active_scheme)
                    {
                        Some((
                            cached.hypotheses.clone(),
                            cached.paths.clone(),
                            parsed.partial_end,
                            true,
                        ))
                    } else {
                        let py_vec: Vec<String> =
                            parsed.paths[0].iter().map(|s| s.pinyin.clone()).collect();
                        if let Some(hit) = lru.get(fuzzy_mask, &py_vec, None) {
                            Some((hit, parsed.paths.clone(), parsed.partial_end, true))
                        } else if let Some(fb) = session.find_complete_longest_prefix(
                            req.seg_start,
                            seg_prefix_raw,
                            active_scheme,
                        ) {
                            let fb_end = req.seg_start + fb.seg_raw.len();
                            Some((fb.hypotheses.clone(), fb.paths.clone(), fb_end, false))
                        } else {
                            None
                        }
                    }
                } else {
                    None
                };

            let mut cached_items: Vec<ComposedCandidate> = Vec::new();
            if let Some((hyps, paths, end_pos, exact_prefix)) = neural_cached {
                let (mut items, _, _, _) = rank_neural_candidates(
                    &hyps,
                    &paths,
                    lex,
                    req.seg_start,
                    end_pos,
                    true,
                    cfg,
                    0,
                    false,
                );
                if exact_prefix && !items.is_empty() && !tail_ids.is_empty() {
                    let prev_ids: Vec<u16> = paths[0].iter().map(|s| s.lex_id).collect();
                    if let Some(m) = lex.complete_tail_char(&prev_ids, &items[0].text, &tail_ids) {
                        let neural_bytes = items[0].text.len();
                        items[0].text.push_str(&m.ch);
                        items[0].end = target_end;
                        items[0].underline_bytes = neural_bytes;
                        if !items[0].preedit.is_empty() {
                            items[0].preedit.push(' ');
                        }
                        items[0].preedit.push_str(tail_raw);
                    }
                }
                cached_items = items;
            }

            // 全拼 2–3 音节 + 1 未完尾段（如 `buhaoyis`、`zhongguor`）：直接通过 OLEX 声母倒排表补全 3–4 字词，
            // 既覆盖无缓存冷启动，也在已命中神经续写时补充同前缀词条
            let mut partial_abbr_cands: Vec<ComposedCandidate> = Vec::new();
            if !pinyin.is_double_pinyin(active_scheme)
                && !parsed.restored
                && parsed.paths[0].len() <= 3
                && !tail_raw.is_empty()
                && partial_tail_enabled
            {
                let mut toks: Vec<&str> = parsed.paths[0].iter().map(|s| s.pinyin.as_str()).collect();
                toks.push(tail_raw);
                let mut base_pre = toks.join(" ");
                if base_pre.is_empty() {
                    base_pre = req.raw.clone();
                }
                for m in lex.query_abbr_phrases(&toks, fuzzy_opt, 8) {
                    let m_syls: Vec<String> = m.syl_ids[..m.syl_len]
                        .iter()
                        .map(|&sid| lex.syllable_str(sid).to_owned())
                        .collect();
                    if rules.is_blocked(&m_syls, m.text) {
                        continue;
                    }
                    partial_abbr_cands.push(ComposedCandidate {
                        text: m.text.to_owned(),
                        comment: String::new(),
                        preedit: base_pre.clone(),
                        start: req.seg_start,
                        end: target_end,
                        source: "otoha_lex".into(),
                        underline_bytes: 0,
                    });
                }
            }

            for item in cached_items {
                if seen.insert(item.text.clone()) {
                    out.candidates.push(item);
                }
            }
            for item in partial_abbr_cands {
                if seen.insert(item.text.clone()) {
                    out.candidates.push(item);
                }
            }
        }

        append_classic_candidates(
            &mut out.candidates,
            &mut seen,
            &parsed.paths[0],
            req.seg_start,
            cfg,
            lex,
            rules,
            policy,
        );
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
        apply_s2t_if_enabled(&mut out.candidates, cfg, lex);
        out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
}
