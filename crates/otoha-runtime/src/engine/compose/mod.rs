//! 统一端到端组句、候选组装、会话缓存、未完音节续写与整句轮换引擎。
//!
//! 许可证：GPL-3.0-or-later
//! 将全部切分、排序、前缀词提取、差异摘要、简繁转换、短语与工具候选下沉到 Rust 后端，
//! 使跨平台前端（Fcitx5 / Rime / Weasel）保持极薄。

mod cache;
mod partial;
mod preedit;
mod ranker;

pub use cache::{ComposeLruCache, SessionComposeState, fuzzy_config_mask};
use preedit::format_preedit_display;

use crate::{
    engine::{
        lexicon::Lexicon,
        neural::{MULTIPATH_PRIMARY_SCORE_THRESHOLD, Model, merge_multi_path_hypotheses},
        pinyin::{
            ParsedSyllable, PinyinEngine, canonicalize_fuzzy_path, expand_fuzzy_syllables,
        },
        tools::evaluate_tools,
    },
    package::{manifest::LexiconPolicy, rules::LexiconRulesOverlay},
    protocol::{ComposeRequest, ComposedCandidate, Hypothesis},
    storage::{
        config::{RuntimeConfig, normalize_input_scheme},
        user_phrases::UserPhraseStore,
    },
};
use partial::{compose_empty_paths, compose_partial_tail, compose_single_syllable_classic};
use ranker::{
    append_classic_candidates, append_rule_boost_candidates, apply_s2t_if_enabled,
    rank_neural_candidates, slice_suffix_hypotheses,
};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

/// 组句执行输出及伴随的神经遥测信息。
pub struct ComposeOutcome {
    pub candidates: Vec<ComposedCandidate>,
    pub display_preedit: Option<String>,
    pub prev_syllable_cut: Option<usize>,
    pub sentence_count: usize,
    pub hint_eligible: bool,
    pub hint_delay_ms: u32,
    pub is_partial: bool,
    pub top1_margin: Option<f32>,
    pub ran_neural: bool,
    pub all_cache_hit: bool,
    pub ran_multipath: bool,
    pub compute_ms: f64,
    pub beam_steps_total: u64,
    pub beam_steps_pruned: u64,
}

#[allow(clippy::too_many_arguments)]
pub fn run_compose(
    req: &ComposeRequest,
    cfg: &RuntimeConfig,
    private: bool,
    model: &mut Model,
    lex: &Lexicon,
    pinyin: &PinyinEngine,
    rules: &LexiconRulesOverlay,
    policy: &LexiconPolicy,
    user_phrases: &UserPhraseStore,
    lru: &mut ComposeLruCache,
    sessions: &mut HashMap<u64, SessionComposeState>,
    received_at: Instant,
    is_cancelled: &impl Fn() -> bool,
) -> ComposeOutcome {
    let start = Instant::now();
    let abbr_enabled = cfg.abbr_pinyin_enabled && policy.enable_abbr_lattice;
    let partial_tail_enabled = cfg.partial_completion_enabled && policy.enable_partial_tail;
    let active_scheme = req
        .scheme
        .as_deref()
        .filter(|s| !s.is_empty() && *s != "otoha")
        .unwrap_or(&cfg.input_scheme);
    let active_scheme = normalize_input_scheme(active_scheme);

    let mut out = ComposeOutcome {
        candidates: Vec::new(),
        display_preedit: None,
        prev_syllable_cut: None,
        sentence_count: 0,
        hint_eligible: false,
        hint_delay_ms: cfg.sentence_cycle_hint_delay_ms,
        is_partial: false,
        top1_margin: None,
        ran_neural: false,
        all_cache_hit: true,
        ran_multipath: false,
        compute_ms: 0.0,
        beam_steps_total: 0,
        beam_steps_pruned: 0,
    };

    if req.raw.is_empty() || req.raw.len() > 512 {
        return out;
    }

    // 1. 优先检查非拼音前缀工具（`=` 计算器 / `u+` Unicode）
    let mut tool_cands = if req.seg_start == 0 {
        evaluate_tools(&req.raw, &cfg.tools_enabled)
    } else {
        Vec::new()
    };
    if req.seg_start == 0
        && (req.raw.starts_with('=') || req.raw.starts_with("u+") || req.raw.starts_with("U+"))
    {
        for tc in tool_cands {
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
        out.display_preedit = Some(req.raw.clone());
        out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
        return out;
    }

    // 2. 用户自定义短语精确匹配（从头组句时生效）
    let mut user_head: Vec<ComposedCandidate> = Vec::new();
    if req.seg_start == 0 {
        for up in user_phrases.lookup(&req.raw, &active_scheme) {
            user_head.push(ComposedCandidate {
                text: up.text,
                comment: String::new(),
                preedit: req.raw.clone(),
                start: 0,
                end: req.raw.len(),
                source: "otoha_user".into(),
                underline_bytes: 0,
            });
        }
    }

    // 3. 拼音/双拼切分（含未完尾段识别、全拼简码/混拼词图还音与最长前缀恢复）
    let fuzzy_opt = cfg.fuzzy_pinyin.is_active().then_some(&cfg.fuzzy_pinyin);
    let parsed = pinyin.parse_with_tail(
        &active_scheme,
        &req.raw,
        req.seg_start,
        cfg.max_segmentation_paths,
        1,
        abbr_enabled,
        fuzzy_opt,
        lex,
    );

    let is_double_pinyin = pinyin.is_double_pinyin(&active_scheme);

    // 若连 1 个完整音节都尚未构成且未命中还音（如刚敲单声母 `n`/`zh`/双拼首键、关闭简码后的连续声母或误敲首双键），
    // 提供前缀单字、工具/短语及兜底原串候选，确保候选栏始终稳定呈现
    if parsed.paths.is_empty() {
        compose_empty_paths(
            req,
            cfg,
            &active_scheme,
            lex,
            pinyin,
            user_head,
            tool_cands,
            start,
            &mut out,
        );
        out.display_preedit = Some(req.raw.clone());
        out.prev_syllable_cut = Some(0);
        return out;
    }

    let session = sessions.entry(req.session).or_default();
    let target_end = req.seg_start + req.raw.len();

    // 4. 单音节完整输入：按模型策略或短词传统词库直出开关走常驻词库单字表 + 提权规则 + 短语/工具，不触发神经解码
    if !parsed.partial
        && parsed.paths[0].len() < 2
        && (policy.single_syllable_classic_first
            || cfg.should_use_classic_short_lexicon(parsed.paths[0].len()))
    {
        let (dp, prev_cut) = format_preedit_display(
            &req.raw,
            req.seg_start,
            is_double_pinyin,
            &parsed.paths[0],
            "",
        );
        compose_single_syllable_classic(
            req,
            cfg,
            &parsed,
            target_end,
            lex,
            rules,
            policy,
            user_head,
            tool_cands,
            start,
            &mut out,
        );
        out.display_preedit = Some(dp);
        out.prev_syllable_cut = Some(prev_cut);
        return out;
    }

    // 未完音节尾段路径：不触发 ONNX 推理，复用会话/LRU 缓存与词库补全
    if parsed.partial {
        let mut prefix_len = parsed
            .partial_end
            .saturating_sub(req.seg_start)
            .min(req.raw.len());
        while prefix_len > 0 && !req.raw.is_char_boundary(prefix_len) {
            prefix_len -= 1;
        }
        let tail_raw = &req.raw[prefix_len..];
        let (dp, prev_cut) = format_preedit_display(
            &req.raw,
            req.seg_start,
            is_double_pinyin,
            &parsed.paths[0],
            tail_raw,
        );
        compose_partial_tail(
            req,
            cfg,
            private,
            &active_scheme,
            &parsed,
            target_end,
            partial_tail_enabled,
            fuzzy_opt,
            lex,
            pinyin,
            rules,
            policy,
            session,
            lru,
            user_head,
            tool_cands,
            start,
            &mut out,
        );
        out.display_preedit = Some(dp);
        out.prev_syllable_cut = Some(prev_cut);
        return out;
    }

    // 6. 完整多音节神经推理路径（含 Tab 轮换零推理快路径、前缀续写切片、多路径合并与模糊音掩码）
    let parsed_restored = parsed.restored;
    let parsed_raw_tokens = parsed.raw_tokens;
    let mut parsed_prior_deltas = parsed.path_prior_deltas;
    let mut active_paths = parsed.paths;
    let mut use_prior_fusion = parsed_restored;
    if !parsed_restored
        && cfg.fuzzy_pinyin.is_active()
        && let Some(primary) = active_paths.first()
        && let Some((canon_path, prior_gain)) =
            canonicalize_fuzzy_path(primary, &cfg.fuzzy_pinyin, lex)
    {
        // 将词库 Viterbi 规范化后的模糊音路径置为主路径，原路径保留为备选参与贝叶斯融合，
        // 使编码端与跨模态记忆表也能按目标规范音节命中，同时保留原拼写候选。
        active_paths.insert(0, canon_path);
        parsed_prior_deltas = vec![0.0; active_paths.len()];
        if parsed_prior_deltas.len() > 1 {
            parsed_prior_deltas[1] = -prior_gain;
        }
        use_prior_fusion = true;
    }
    let fuzzy_mask = fuzzy_config_mask(cfg);
    let max_model_len = model.manifest.config.max_length;
    let bypass_neural_for_short = cfg.should_use_classic_short_lexicon(active_paths[0].len());

    // 仅在启用神经引擎、未命中短词直出开关且非隐私上下文时复用会话缓存（用于 Tab 轮换与低分差提示刷新），避免残留旧神经结果。
    let cached_exact_hyps: Option<Vec<Hypothesis>> =
        if !private && cfg.enabled && !bypass_neural_for_short && (req.cycle_index > 0 || req.allow_hint) {
            session
                .find_complete_exact(req.seg_start, &req.raw, &active_scheme)
                .map(|e| e.hypotheses.clone())
        } else {
            None
        };

    let mut predict_path = |syls: &[ParsedSyllable],
                            prefix: Option<&str>,
                            budget: Duration,
                            ran_neural: &mut bool,
                            all_hit: &mut bool,
                            steps_total: &mut u64,
                            steps_pruned: &mut u64|
     -> anyhow::Result<Vec<Hypothesis>> {
        let py_vec: Vec<String> = syls.iter().map(|s| s.pinyin.clone()).collect();
        *ran_neural = true;
        if !private
            && let Some(hit) = lru.get(fuzzy_mask, &py_vec, prefix)
        {
            return Ok(hit);
        }
        *all_hit = false;
        let fuzzy_alts: Option<Vec<Vec<String>>> = if cfg.fuzzy_pinyin.is_active() {
            Some(
                py_vec
                    .iter()
                    .map(|s| expand_fuzzy_syllables(s, &cfg.fuzzy_pinyin, lex))
                    .collect(),
            )
        } else {
            None
        };
        let res = model.predict_with_options(
            &py_vec,
            fuzzy_alts.as_deref(),
            prefix,
            || is_cancelled() || received_at.elapsed() > budget,
        )?;
        *steps_total += res.beam_steps_total;
        *steps_pruned += res.beam_steps_pruned;
        if !private && !is_cancelled() {
            lru.insert((fuzzy_mask, py_vec, prefix.map(ToOwned::to_owned)), res.hypotheses.clone());
        }
        Ok(res.hypotheses)
    };

    let mut apply_hyps: Vec<Hypothesis> = Vec::new();
    let continuing = req.seg_start > 0
        && !req.confirmed.is_empty()
        && !session.full_raw.is_empty()
        && req.full_raw == session.full_raw
        && session.full_scheme == active_scheme;

    if let Some(hit) = cached_exact_hyps {
        apply_hyps = hit;
    } else if !cfg.enabled || private || bypass_neural_for_short {
        // 神经暂停、隐私态或命中短词传统词库直出开关：跳过神经推理，仅使用传统词库候选
    } else if continuing {
        let rem_lens: Vec<usize> = active_paths.iter().map(Vec::len).collect();
        let mut rem = slice_suffix_hypotheses(&session.full_hypotheses, &req.confirmed, &rem_lens);
        if rem.len() < 2 {
            let all_parsed = pinyin.parse_with_tail(
                &active_scheme,
                &req.full_raw,
                0,
                cfg.max_segmentation_paths,
                1,
                abbr_enabled,
                fuzzy_opt,
                lex,
            );
            let all_paths = if !all_parsed.partial {
                all_parsed.paths
            } else {
                Vec::new()
            };
            let conf_chars = req.confirmed.chars().count();
            if let Some(ap0) = all_paths.first()
                && conf_chars + active_paths[0].len() == ap0.len()
            {
                let valid_all: Vec<&Vec<ParsedSyllable>> = all_paths
                    .iter()
                    .filter(|ap| ap.len() > conf_chars && ap.len() <= max_model_len)
                    .collect();
                if let Some(first_all) = valid_all.first()
                    && let Ok(full_h) = predict_path(
                        first_all,
                        Some(&req.confirmed),
                        Duration::from_millis(120),
                        &mut out.ran_neural,
                        &mut out.all_cache_hit,
                        &mut out.beam_steps_total,
                        &mut out.beam_steps_pruned,
                    )
                {
                    let expected_rem: Vec<usize> =
                        valid_all.iter().map(|ap| ap.len() - conf_chars).collect();
                    let sliced = slice_suffix_hypotheses(&full_h, &req.confirmed, &expected_rem);
                    if !sliced.is_empty() {
                        session.full_hypotheses = full_h;
                        rem = sliced;
                    }
                }
            }
            if rem.is_empty()
                && let Ok(fresh) = predict_path(
                    &active_paths[0],
                    None,
                    Duration::from_millis(120),
                    &mut out.ran_neural,
                    &mut out.all_cache_hit,
                    &mut out.beam_steps_total,
                    &mut out.beam_steps_pruned,
                )
            {
                rem = fresh;
            }
        }
        apply_hyps = rem;
    } else {
        // 标准整句多路径推理
        let p0_t0 = Instant::now();
        if let Ok(primary) = predict_path(
            &active_paths[0],
            None,
            Duration::from_millis(120),
            &mut out.ran_neural,
            &mut out.all_cache_hit,
            &mut out.beam_steps_total,
            &mut out.beam_steps_pruned,
        ) {
            let primary_ms = p0_t0.elapsed();
            let max_extra = cfg.max_segmentation_paths.saturating_sub(1);
            if active_paths.len() > 1 && max_extra > 0 {
                let primary_len = active_paths[0].len();
                let primary_score = primary.first().map(|h| h.score).unwrap_or(-100.0);
                let mut merged_paths = vec![(0usize, primary_len, primary)];
                // 为多路径简拼还音预留合理备选预算，避免单路径耗时轻微波动导致跳过后续候选路径；
                // 快速连续击键时仍由 is_cancelled() 即时抢占退出，不影响跟手性。
                let alt_budget = if cfg!(debug_assertions) {
                    Duration::from_millis(300)
                } else {
                    Duration::from_millis(65)
                };
                for (idx, alt) in active_paths.iter().skip(1).take(max_extra).enumerate() {
                    if alt.len() > primary_len && primary_score >= MULTIPATH_PRIMARY_SCORE_THRESHOLD {
                        continue;
                    }
                    let elapsed = received_at.elapsed();
                    if is_cancelled()
                        || elapsed >= alt_budget
                        || elapsed.saturating_add(primary_ms) > alt_budget
                    {
                        break;
                    }
                    out.ran_multipath = true;
                    if let Ok(mut ah) = predict_path(
                        alt,
                        None,
                        alt_budget,
                        &mut out.ran_neural,
                        &mut out.all_cache_hit,
                        &mut out.beam_steps_total,
                        &mut out.beam_steps_pruned,
                    ) {
                        // 多路径合并时引入词图对数先验差（贝叶斯联合打分）：
                        // - 2–3 字短词缺少句内语境，较高先验权重防止低熵罕见音节凭条件概率反超高频词（如 我们/文明）；
                        // - 4 字及以上长句保留更温和的先验权重，让神经整句语义优先纠正局部词图误切（如 我今天去 vs 为今天去）。
                        if use_prior_fusion {
                            let (prior_w, alt_margin) = if primary_len <= 3 {
                                (0.7f32, 0.5f32)
                            } else {
                                (0.45f32, 0.15f32)
                            };
                            let delta = parsed_prior_deltas.get(idx + 1).copied().unwrap_or(0.0).min(0.0);
                            let prior_adj = prior_w * delta - alt_margin;
                            for h in &mut ah {
                                h.score += prior_adj;
                            }
                        }
                        merged_paths.push((idx + 1, alt.len(), ah));
                    }
                }
                if merged_paths.len() == 1 {
                    apply_hyps = merged_paths.pop().unwrap().2;
                } else {
                    let keep = model.beam_width() + active_paths.len() - 1;
                    apply_hyps = merge_multi_path_hypotheses(merged_paths, keep);
                }
            } else {
                apply_hyps = primary;
            }
        }
    }

    // 若偶发超时无结果，温和回退到本句最长已缓存前缀，避免候选栏下划线突然闪烁消失
    let mut final_paths = active_paths.clone();
    let mut final_end = target_end;
    let mut fallback_partial = false;
    if apply_hyps.is_empty() && cfg.enabled && !private && !continuing && !bypass_neural_for_short {
        if let Some(fb) = session.find_complete_longest_prefix(req.seg_start, &req.raw, &active_scheme) {
            apply_hyps = fb.hypotheses.clone();
            final_paths = fb.paths.clone();
            final_end = req.seg_start + fb.seg_raw.len();
            fallback_partial = true;
        }
    } else if !apply_hyps.is_empty() && !private {
        session.record_complete(
            req.seg_start,
            &req.raw,
            &active_scheme,
            active_paths.clone(),
            apply_hyps.clone(),
        );
        if req.seg_start == 0 {
            session.full_raw = req.raw.clone();
            session.full_scheme = active_scheme.clone();
            session.full_hypotheses = apply_hyps.clone();
        }
    }

    let mut seen = HashSet::new();
    for c in user_head {
        if seen.insert(c.text.clone()) {
            out.candidates.push(c);
        }
    }
    if !fallback_partial {
        append_rule_boost_candidates(
            &mut out.candidates,
            &mut seen,
            &final_paths[0],
            req.seg_start,
            final_end,
            rules,
        );
    }

    if !apply_hyps.is_empty() {
        let (neural_items, scount, hint_ok, margin) = rank_neural_candidates(
            &apply_hyps,
            &final_paths,
            lex,
            req.seg_start,
            final_end,
            fallback_partial,
            cfg,
            req.cycle_index,
            req.allow_hint,
        );
        out.sentence_count = scount;
        out.hint_eligible = hint_ok;
        out.top1_margin = margin;
        out.is_partial = fallback_partial;

        // 对常规完整输入的短词（<= 4 字）若开启 Emoji 且命中映射，紧随首选整句附带轻量 Emoji 候选；
        // 简码/混拼多义还音短词优先把首屏位置留给高频词条，避免 Emoji 挤占候选槽
        let mut emoji_cands = Vec::new();
        if cfg.tools_enabled.emoji
            && !fallback_partial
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

        // 若为 2–4 段简码/混拼还音短词，先输出神经整句候选，紧随融合 OLEX 倒排直查高频词，
        // 再输出其余前缀词/单字，确保如 `shj`/`nh` 的高频词组集中在首屏
        let inject_abbr_phrases =
            parsed_restored && (2..=4).contains(&parsed_raw_tokens.len()) && !fallback_partial;
        let mut deferred_words: Vec<ComposedCandidate> = Vec::new();

        for (idx, item) in neural_items.into_iter().enumerate() {
            if inject_abbr_phrases && item.source == "otoha_word" {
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

        if inject_abbr_phrases {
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
                    out.candidates.push(ComposedCandidate {
                        text: m.text.to_owned(),
                        comment: String::new(),
                        preedit: pre,
                        start: req.seg_start,
                        end: target_end,
                        source: "otoha_lex".into(),
                        underline_bytes: 0,
                    });
                }
            }
            for item in deferred_words {
                if seen.insert(item.text.clone()) {
                    out.candidates.push(item);
                }
            }
        }
    } else if parsed_restored && (2..=4).contains(&parsed_raw_tokens.len()) && !fallback_partial {
        // 神经暂停或隐私态下，2–4 段简拼仍可通过 OLEX 倒排表直接产出高频短词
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
                out.candidates.push(ComposedCandidate {
                    text: m.text.to_owned(),
                    comment: String::new(),
                    preedit: pre,
                    start: req.seg_start,
                    end: target_end,
                    source: "otoha_lex".into(),
                    underline_bytes: 0,
                });
            }
        }
    } else if bypass_neural_for_short && !parsed_restored && active_paths.len() > 1 && !fallback_partial {
        // 多路径切分（如 fangan -> fang'an / fan'gan 或模糊音规范化路径）直出传统词库时，合并各路径精确词条并按词频排序
        let mut multi_hits: Vec<(u32, String, String, usize)> = Vec::new();
        for path in &final_paths {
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
                out.candidates.push(ComposedCandidate {
                    text,
                    comment: String::new(),
                    preedit,
                    start: req.seg_start,
                    end: end_pos,
                    source: "otoha_lex".into(),
                    underline_bytes: 0,
                });
            }
        }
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
        &final_paths[0],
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
        && !fallback_partial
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
    let active_display_path_idx = if !apply_hyps.is_empty() {
        let mut seen_texts: HashSet<&str> = HashSet::new();
        let mut unique_paths: Vec<usize> = Vec::new();
        for h in &apply_hyps {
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
            unique_paths[req.cycle_index % unique_paths.len()]
        }
    } else {
        0
    };
    let tail_slice = if fallback_partial && final_end < target_end {
        let mut rel = final_end.saturating_sub(req.seg_start).min(req.raw.len());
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
        &final_paths[active_display_path_idx],
        tail_slice,
    );
    out.display_preedit = Some(dp);
    out.prev_syllable_cut = Some(prev_cut);

    apply_s2t_if_enabled(&mut out.candidates, cfg, lex);
    out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
    out
}
