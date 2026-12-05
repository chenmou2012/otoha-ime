//! 零推理快路径：未成音节兜底、单音节经典词库优先与未完尾段续写。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    ComposeLruCache, ComposeOutcome, SessionComposeState, decode::predict_cached_path,
    fuzzy_config_mask,
    ranker::{
        annotate_neural_learned_candidates, append_classic_candidates,
        append_rule_boost_candidates, apply_s2t_if_enabled, rank_neural_candidates,
    },
};
use crate::{
    engine::{
        lexicon::Lexicon,
        neural::Model,
        pinyin::{
            ParseResult, ParsedSyllable, PinyinEngine, exact_active_learned_mask,
            expand_fuzzy_syllables,
        },
        tools::ToolCandidate,
    },
    package::{manifest::LexiconPolicy, rules::LexiconRulesOverlay},
    protocol::{ComposeRequest, ComposedCandidate, Hypothesis},
    storage::{
        config::{FuzzyPinyinConfig, RuntimeConfig},
        learning::{LearnedPhraseRecord, LearningIndex, types::unix_now_secs},
    },
};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

/// 按完整前缀音节与未完尾音节候选 ID 集合查询已毕业自学习词条（支持模糊音展开，按偏好分降序去重）。
fn collect_double_pinyin_learned_tail(
    prefix_syls: &[String],
    tail_ids: &[u16],
    fuzzy_opt: Option<&FuzzyPinyinConfig>,
    lex: &Lexicon,
    rules: &LexiconRulesOverlay,
    idx: &LearningIndex,
    limit: usize,
) -> Vec<LearnedPhraseRecord> {
    if idx.is_empty() || tail_ids.is_empty() || limit == 0 {
        return Vec::new();
    }
    let now_ts = unix_now_secs();
    let mut hits: Vec<LearnedPhraseRecord> = Vec::new();
    let mut seen_words: HashSet<String> = HashSet::new();
    let mut probe = Vec::with_capacity(prefix_syls.len() + 1);
    probe.extend(prefix_syls.iter().cloned());
    probe.push(String::new());
    for &tid in tail_ids.iter().take(24) {
        let tail_syl = lex.syllable_str(tid);
        if tail_syl.is_empty() {
            continue;
        }
        probe[prefix_syls.len()].clear();
        probe[prefix_syls.len()].push_str(tail_syl);
        for rec in idx.lookup_exact_active_fuzzy(&probe, fuzzy_opt, Some(lex), now_ts) {
            if !seen_words.insert(rec.word.clone()) {
                continue;
            }
            let m_syls: Vec<String> = rec.pinyin_key.split(' ').map(ToOwned::to_owned).collect();
            if rules.is_blocked(&m_syls, &rec.word) {
                continue;
            }
            hits.push(rec.clone());
        }
    }
    hits.sort_by(|a, b| {
        b.lexicon_score(now_ts)
            .total_cmp(&a.lexicon_score(now_ts))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.word.cmp(&b.word))
    });
    hits.truncate(limit);
    hits
}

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
                    canonical_text: None,
                    learned_pinyin_key: None,
                    learned_word: None,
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
                            end: req.seg_start.saturating_add(req.raw.len()),
                            source: "otoha_lex".into(),
                            underline_bytes: 0,
                            canonical_text: None,
                            learned_pinyin_key: None,
                            learned_word: None,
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
                                end: req.seg_start.saturating_add(pref_len),
                                source: "otoha_lex".into(),
                                underline_bytes: 0,
                                canonical_text: None,
                                learned_pinyin_key: None,
                                learned_word: None,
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
                            canonical_text: None,
                            learned_pinyin_key: None,
                            learned_word: None,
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
                canonical_text: None,
                learned_pinyin_key: None,
                learned_word: None,
            });
        }
        apply_s2t_if_enabled(&mut out.candidates, cfg, lex);
        out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
}

/// 单音节完整输入：无前文或 V1 模型走零推理常驻词库快路径；
/// V2 上下文模型且存在有效前文时，先执行 1 音节上下文神经预测置顶 Top-K 单字，再由词库去重补齐其余同音字。
#[allow(clippy::too_many_arguments)]
pub(super) fn compose_single_syllable_classic(
    req: &ComposeRequest,
    cfg: &RuntimeConfig,
    private: bool,
    parsed: &ParseResult,
    target_end: usize,
    model: &mut Model,
    lex: &Lexicon,
    rules: &LexiconRulesOverlay,
    policy: &LexiconPolicy,
    lru: &mut ComposeLruCache,
    user_head: Vec<ComposedCandidate>,
    mut tool_cands: Vec<ToolCandidate>,
    received_at: Instant,
    is_cancelled: &impl Fn() -> bool,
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

        let no_cache = private || cfg.privacy_mode;
        let effective_ctx = if no_cache || !cfg.context_disambiguation_active() {
            None
        } else {
            req.context_before_cursor.as_deref()
        };
        let ctx_hash = model.context_hash(effective_ctx);
        if cfg.enabled
            && !private
            && !parsed.paths[0].is_empty()
            && model.supports_context()
            && ctx_hash != 0
        {
            let fuzzy_mask = fuzzy_config_mask(cfg);
            let preedit = parsed.paths[0][0].pinyin.clone();
            if let Ok(hyps) = predict_cached_path(
                req.session,
                effective_ctx,
                ctx_hash,
                &parsed.paths[0],
                None,
                Duration::from_millis(80),
                cfg,
                no_cache,
                fuzzy_mask,
                model,
                lex,
                None,
                lru,
                received_at,
                is_cancelled,
                out,
            ) {
                if hyps.len() >= 2 {
                    out.top1_margin = Some((hyps[0].score - hyps[1].score).max(0.0));
                }
                for (idx, h) in hyps.iter().enumerate() {
                    if h.text.is_empty() || !seen.insert(h.text.clone()) {
                        continue;
                    }
                    out.candidates.push(ComposedCandidate {
                        text: h.text.clone(),
                        comment: String::new(),
                        preedit: preedit.clone(),
                        start: req.seg_start,
                        end: target_end,
                        source: if idx == 0 { "otoha" } else { "otoha_alt" }.into(),
                        underline_bytes: h.text.len(),
                        canonical_text: None,
                        learned_pinyin_key: None,
                        learned_word: None,
                    });
                }
                if cfg.trace_capture_active() && !private {
                    out.neural_hypotheses = Some(hyps);
                }
            }
            if cfg.trace_capture_active() && !private {
                out.context_trace = Some(model.snapshot_context_trace(req.session, effective_ctx));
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
            None,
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
                    canonical_text: None,
                    learned_pinyin_key: None,
                    learned_word: None,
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
                canonical_text: None,
                learned_pinyin_key: None,
                learned_word: None,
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
    model: &Model,
    lex: &Lexicon,
    pinyin: &PinyinEngine,
    rules: &LexiconRulesOverlay,
    policy: &LexiconPolicy,
    learning: Option<&LearningIndex>,
    session: &SessionComposeState,
    lru: &mut ComposeLruCache,
    user_head: Vec<ComposedCandidate>,
    mut tool_cands: Vec<ToolCandidate>,
    start: Instant,
    out: &mut ComposeOutcome,
) {
        out.is_partial = true;
        let no_cache = private || cfg.privacy_mode;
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
                                canonical_text: None,
                                learned_pinyin_key: None,
                                learned_word: None,
                            });
                        }
                    }
                    if let Some(idx) = learning {
                        let now_ts = unix_now_secs();
                        for rec in idx.lookup_abbr_or_prefix(&toks, 3, now_ts) {
                            let m_syls: Vec<String> =
                                rec.pinyin_key.split(' ').map(ToOwned::to_owned).collect();
                            if rules.is_blocked(&m_syls, &rec.word) {
                                continue;
                            }
                            if seen.insert(rec.word.clone()) {
                                let lpy = rec.pinyin_key.clone();
                                let lw = rec.word.clone();
                                out.candidates.push(ComposedCandidate {
                                    text: rec.word,
                                    comment: String::new(),
                                    preedit: rec.pinyin_key,
                                    start: req.seg_start,
                                    end: target_end,
                                    source: "otoha_lex".into(),
                                    underline_bytes: 0,
                                    canonical_text: None,
                                    learned_pinyin_key: Some(lpy),
                                    learned_word: Some(lw),
                                });
                            }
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
                                canonical_text: None,
                                learned_pinyin_key: None,
                                learned_word: None,
                            });
                            added += 1;
                            if added >= 6 {
                                break;
                            }
                        }
                    }
                    // 双拼 1 音节 + 未完声母尾段：在 OLEX 常见二字词之后补充已毕业自学习词条（支持模糊音）
                    if let Some(idx) = learning {
                        let prefix_syls = [syl0.pinyin.clone()];
                        for rec in collect_double_pinyin_learned_tail(
                            &prefix_syls,
                            &tail_ids,
                            fuzzy_opt,
                            lex,
                            rules,
                            idx,
                            3,
                        ) {
                            if seen.insert(rec.word.clone()) {
                                let lpy = rec.pinyin_key.clone();
                                let lw = rec.word.clone();
                                out.candidates.push(ComposedCandidate {
                                    text: rec.word,
                                    comment: String::new(),
                                    preedit: rec.pinyin_key,
                                    start: req.seg_start,
                                    end: target_end,
                                    source: "otoha_lex".into(),
                                    underline_bytes: 0,
                                    canonical_text: None,
                                    learned_pinyin_key: Some(lpy),
                                    learned_word: Some(lw),
                                });
                            }
                        }
                    }
                }
            }
        } else {
            // 多音节 + 未完尾段：仅在启用神经引擎、非隐私上下文且开启上下文消歧时注入前文。
            let effective_ctx = if no_cache || !cfg.context_disambiguation_active() {
                None
            } else {
                req.context_before_cursor.as_deref()
            };
            let ctx_hash = model.context_hash(effective_ctx);
            type CachedNeuralSlice = (Vec<Hypothesis>, Vec<Vec<ParsedSyllable>>, usize, bool);
            let neural_cached: Option<CachedNeuralSlice> = if !private && cfg.enabled {
                    if let Some(cached) = session.find_complete_exact(
                        req.seg_start,
                        seg_prefix_raw,
                        active_scheme,
                        &req.confirmed,
                        ctx_hash,
                    ) {
                        Some((
                            cached.hypotheses.clone(),
                            cached.paths.clone(),
                            parsed.partial_end,
                            true,
                        ))
                    } else if !no_cache {
                        let py_vec: Vec<String> =
                            parsed.paths[0].iter().map(|s| s.pinyin.clone()).collect();
                        let mut lock_fp = 0u64;
                        let fuzzy_alts: Option<Vec<Vec<String>>> = if cfg.fuzzy_pinyin.is_active() {
                            let locked = exact_active_learned_mask(&py_vec, learning);
                            for (i, &is_locked) in locked.iter().enumerate() {
                                if is_locked && i < 64 {
                                    lock_fp |= 1u64 << i;
                                }
                            }
                            Some(
                                py_vec
                                    .iter()
                                    .map(|s| expand_fuzzy_syllables(s, &cfg.fuzzy_pinyin, lex))
                                    .collect(),
                            )
                        } else {
                            None
                        };
                        let bias_fp = learning
                            .and_then(|idx| {
                                model.build_beam_bias_plan(idx, &py_vec, fuzzy_alts.as_deref())
                            })
                            .map(|p| p.fingerprint)
                            .unwrap_or(0)
                            ^ lock_fp.wrapping_mul(0x9E37_79B9_7F4A_7C15);
                        if let Some(hit) = lru.get(fuzzy_mask, bias_fp, ctx_hash, &py_vec, None) {
                            Some((hit, parsed.paths.clone(), parsed.partial_end, true))
                        } else if let Some(fb) = session.find_complete_longest_prefix(
                            req.seg_start,
                            seg_prefix_raw,
                            active_scheme,
                            &req.confirmed,
                            ctx_hash,
                        ) {
                            let fb_end = req.seg_start + fb.seg_raw.len();
                            Some((fb.hypotheses.clone(), fb.paths.clone(), fb_end, false))
                        } else {
                            None
                        }
                    } else if let Some(fb) = session.find_complete_longest_prefix(
                        req.seg_start,
                        seg_prefix_raw,
                        active_scheme,
                        &req.confirmed,
                        ctx_hash,
                    ) {
                        let fb_end = req.seg_start + fb.seg_raw.len();
                        Some((fb.hypotheses.clone(), fb.paths.clone(), fb_end, false))
                    } else {
                        None
                    }
                } else {
                    None
                };

            let mut cached_items: Vec<ComposedCandidate> = Vec::new();
            if let Some((hyps, paths, end_pos, exact_prefix)) = neural_cached {
                let second_margin = model.resolve_second_sentence_margin(cfg);
                let (mut items, _, _, _) = rank_neural_candidates(
                    &hyps,
                    &paths,
                    lex,
                    req.seg_start,
                    end_pos,
                    true,
                    cfg,
                    second_margin,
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
                        canonical_text: None,
                        learned_pinyin_key: None,
                        learned_word: None,
                    });
                }
                if let Some(idx) = learning {
                    let now_ts = unix_now_secs();
                    for rec in idx.lookup_abbr_or_prefix(&toks, 3, now_ts) {
                        let m_syls: Vec<String> =
                            rec.pinyin_key.split(' ').map(ToOwned::to_owned).collect();
                        if rules.is_blocked(&m_syls, &rec.word) {
                            continue;
                        }
                        let lpy = rec.pinyin_key.clone();
                        let lw = rec.word.clone();
                        partial_abbr_cands.push(ComposedCandidate {
                            text: rec.word,
                            comment: String::new(),
                            preedit: rec.pinyin_key,
                            start: req.seg_start,
                            end: target_end,
                            source: "otoha_lex".into(),
                            underline_bytes: 0,
                            canonical_text: None,
                            learned_pinyin_key: Some(lpy),
                            learned_word: Some(lw),
                        });
                    }
                }
            } else if pinyin.is_double_pinyin(active_scheme)
                && !parsed.restored
                && (2..=5).contains(&parsed.paths[0].len())
                && !tail_ids.is_empty()
                && partial_tail_enabled
                && let Some(idx) = learning
            {
                // 双拼 2..=5 完整音节 + 末字声母未完尾段：按声母展开查询已毕业 3..=6 字自学习词条
                let prefix_syls: Vec<String> =
                    parsed.paths[0].iter().map(|s| s.pinyin.clone()).collect();
                for rec in collect_double_pinyin_learned_tail(
                    &prefix_syls,
                    &tail_ids,
                    fuzzy_opt,
                    lex,
                    rules,
                    idx,
                    3,
                ) {
                    let lpy = rec.pinyin_key.clone();
                    let lw = rec.word.clone();
                    partial_abbr_cands.push(ComposedCandidate {
                        text: rec.word,
                        comment: String::new(),
                        preedit: rec.pinyin_key,
                        start: req.seg_start,
                        end: target_end,
                        source: "otoha_lex".into(),
                        underline_bytes: 0,
                        canonical_text: None,
                        learned_pinyin_key: Some(lpy),
                        learned_word: Some(lw),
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

        // 裸关键词工具候选排在首屏缓存/缩写词之后、数十个单字兜底之前，避免双拼奇长英文词（如 lunar/timestamp/hex）被埋到后页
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
        append_classic_candidates(
            &mut out.candidates,
            &mut seen,
            &parsed.paths[0],
            req.seg_start,
            cfg,
            lex,
            rules,
            policy,
            learning,
        );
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
        annotate_neural_learned_candidates(&mut out.candidates, learning, lex, fuzzy_opt);
        apply_s2t_if_enabled(&mut out.candidates, cfg, lex);
        out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
}
