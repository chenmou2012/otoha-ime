//! 统一端到端组句、候选组装、会话缓存、未完音节续写与整句轮换引擎。
//!
//! 许可证：GPL-3.0-or-later
//! 将全部切分、排序、前缀词提取、差异摘要、简繁转换、短语与工具候选下沉到 Rust 后端，
//! 使跨平台前端（Fcitx5 / Weasel / macOS）保持极薄。

mod assemble;
mod cache;
mod decode;
pub mod extensions;
mod mixed;
mod partial;
mod preedit;
mod ranker;

pub use cache::{ComposeLruCache, SessionComposeState, fuzzy_config_mask};

use assemble::finalize_composed_outcome;
use decode::{prepare_decode_plan, run_neural_decoding};
use extensions::{
    apply_olp_emoji_and_s2t, apply_orp_candidates_hook, apply_orp_decode_bias_to_hypotheses,
    build_orp_runtime_env, overlay_olp_lexicon_candidates,
};
use partial::{compose_empty_paths, compose_partial_tail, compose_single_syllable_classic};
use preedit::format_preedit_display;

use crate::{
    engine::{
        lexicon::{Lexicon, stack::LexiconStack},
        neural::Model,
        pinyin::PinyinEngine,
        rules::{OrpRuleStack, OrpSegmentInput, OrpSegmentOutput},
        tools::{evaluate_tools, expand_phrase_template},
    },
    package::{manifest::LexiconPolicy, rules::LexiconRulesOverlay},
    protocol::{ComposeRequest, ComposedCandidate, Hypothesis},
    storage::{
        config::{RuntimeConfig, normalize_input_scheme},
        learning::LearningIndex,
        trace::ContextEncoderTrace,
        user_phrases::UserPhraseStore,
    },
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Instant,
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
    /// 加密诊断语料采集激活时附带的因果上下文编码器输入快照（默认 `None`）。
    pub context_trace: Option<ContextEncoderTrace>,
    /// 加密诊断语料采集激活时附带的原始神经候选分数列表（默认 `None`）。
    pub neural_hypotheses: Option<Vec<Hypothesis>>,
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
    learning: Option<&LearningIndex>,
    lru: &mut ComposeLruCache,
    sessions: &mut HashMap<u64, SessionComposeState>,
    received_at: Instant,
    is_cancelled: &impl Fn() -> bool,
) -> ComposeOutcome {
    run_compose_with_extensions(
        req,
        cfg,
        private,
        model,
        lex,
        pinyin,
        rules,
        policy,
        user_phrases,
        learning,
        None,
        None,
        lru,
        sessions,
        received_at,
        is_cancelled,
    )
}

/// 端到端组句主入口（可选挂载已启用的 OLP 词库栈与 ORP 规则栈；无扩展包时零额外开销）。
#[allow(clippy::too_many_arguments)]
pub fn run_compose_with_extensions(
    req: &ComposeRequest,
    cfg: &RuntimeConfig,
    private: bool,
    model: &mut Model,
    lex: &Lexicon,
    pinyin: &PinyinEngine,
    rules: &LexiconRulesOverlay,
    policy: &LexiconPolicy,
    user_phrases: &UserPhraseStore,
    learning: Option<&LearningIndex>,
    lexicon_stack: Option<&Arc<LexiconStack>>,
    rule_stack: Option<&OrpRuleStack>,
    lru: &mut ComposeLruCache,
    sessions: &mut HashMap<u64, SessionComposeState>,
    received_at: Instant,
    is_cancelled: &impl Fn() -> bool,
) -> ComposeOutcome {
    let start = Instant::now();
    // 严格门控：隐私模式、密码框或停用学习时彻底屏蔽习惯索引
    let learning = if private || !cfg.learning_active() {
        None
    } else {
        learning
    };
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
        context_trace: None,
        neural_hypotheses: None,
    };

    if req.raw.is_empty() || req.raw.len() > 512 {
        return out;
    }

    // 1. 优先检查非拼音前缀工具（`=` 计算器 / `u+` Unicode）
    let tool_cands = if req.seg_start == 0 {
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
                canonical_text: None,
                learned_pinyin_key: None,
                learned_word: None,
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
                text: expand_phrase_template(&up.text),
                comment: String::new(),
                preedit: req.raw.clone(),
                start: 0,
                end: req.raw.len(),
                source: "otoha_user".into(),
                underline_bytes: 0,
                canonical_text: None,
                learned_pinyin_key: None,
                learned_word: None,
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

    // 3.2 ORP 规则栈前置切分钩子（无启用规则包时零分配短路）
    let active_rules = rule_stack.filter(|rs| !rs.is_empty());
    let orp_env = active_rules.map(|_| build_orp_runtime_env(req, cfg, &active_scheme, private));
    let orp_seg_syllables: Vec<String> = parsed
        .paths
        .first()
        .map(|p| p.iter().map(|s| s.pinyin.clone()).collect())
        .unwrap_or_default();
    let orp_seg_out = if let (Some(rs), Some(env)) = (active_rules, orp_env.as_ref()) {
        let partial_tail = if parsed.partial {
            let mut prefix_len = parsed
                .partial_end
                .saturating_sub(req.seg_start)
                .min(req.raw.len());
            while prefix_len > 0 && !req.raw.is_char_boundary(prefix_len) {
                prefix_len -= 1;
            }
            req.raw[prefix_len..].to_owned()
        } else {
            String::new()
        };
        rs.run_on_segment(
            env,
            &OrpSegmentInput {
                raw: req.raw.clone(),
                syllables: orp_seg_syllables.clone(),
                partial_tail,
                is_shuangpin: is_double_pinyin,
            },
            lexicon_stack.cloned(),
        )
    } else {
        OrpSegmentOutput::default()
    };
    let orp_direct_cands: Vec<ComposedCandidate> = orp_seg_out
        .direct_candidates
        .iter()
        .map(|dc| ComposedCandidate {
            text: dc.text.clone(),
            comment: dc.comment.clone(),
            preedit: if orp_seg_syllables.is_empty() {
                req.raw.clone()
            } else {
                orp_seg_syllables.join(" ")
            },
            start: req.seg_start,
            end: req.seg_start.saturating_add(req.raw.len()),
            source: "otoha_rule".into(),
            underline_bytes: 0,
            canonical_text: None,
            learned_pinyin_key: None,
            learned_word: None,
        })
        .collect();

    // 3.5 句中中英混输自动直通：仅在标准完整全拼切分未直接命中时尝试（零纯中文路径开销）
    if (parsed.paths.is_empty() || parsed.partial || parsed.restored)
        && mixed::try_compose_mixed_zh_en(
            req,
            cfg,
            is_double_pinyin,
            private,
            model,
            lex,
            pinyin,
            rules,
            learning,
            lru,
            &user_head,
            &tool_cands,
            received_at,
            is_cancelled,
            &mut out,
        )
    {
        out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
        return out;
    }

    // 尚未构成完整音节且未命中还音时，返回前缀单字、工具/短语及原串候选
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
    let target_end = req.seg_start.saturating_add(req.raw.len());

    // 4. 单音节完整输入：V2 上下文模型且有有效前文时启用神经 Top-K 置顶并由词库补全；无前文或 V1 保持原快路径。
    if !parsed.partial && parsed.paths[0].len() < 2 {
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
            private,
            &parsed,
            target_end,
            model,
            lex,
            rules,
            policy,
            lru,
            user_head,
            tool_cands,
            received_at,
            is_cancelled,
            start,
            &mut out,
        );
        if let Some(ls) = lexicon_stack {
            let mut seen: HashSet<String> =
                out.candidates.iter().map(|c| c.text.clone()).collect();
            let syl_refs: Vec<&str> = orp_seg_syllables.iter().map(String::as_str).collect();
            let preedit = orp_seg_syllables.join(" ");
            overlay_olp_lexicon_candidates(
                &mut out.candidates,
                &mut seen,
                &syl_refs,
                &preedit,
                req.seg_start,
                target_end,
                ls,
            );
            apply_olp_emoji_and_s2t(&mut out.candidates, cfg, ls);
        }
        if !orp_direct_cands.is_empty() {
            let mut seen: HashSet<String> =
                out.candidates.iter().map(|c| c.text.clone()).collect();
            let user_prefix = out
                .candidates
                .iter()
                .take_while(|c| c.source == "otoha_user")
                .count();
            let mut idx = user_prefix;
            for dc in orp_direct_cands {
                if seen.insert(dc.text.clone()) {
                    out.candidates.insert(idx, dc);
                    idx += 1;
                }
            }
        }
        if let (Some(rs), Some(env)) = (active_rules, orp_env.as_ref()) {
            out.candidates = apply_orp_candidates_hook(
                std::mem::take(&mut out.candidates),
                rs,
                env,
                &req.raw,
                &orp_seg_syllables,
                "",
                &orp_seg_out.request_tags,
                lexicon_stack.cloned(),
                req.seg_start,
                target_end,
            );
        }
        out.display_preedit = Some(dp);
        out.prev_syllable_cut = Some(prev_cut);
        out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
        return out;
    }

    // 5. 未完音节尾段路径：不触发 ONNX 推理，复用会话/LRU 缓存与词库补全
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
            model,
            lex,
            pinyin,
            rules,
            policy,
            learning,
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

    // 6. 完整多音节解码与候选组装
    let parsed_restored = parsed.restored;
    let parsed_raw_tokens = parsed.raw_tokens;
    let plan = prepare_decode_plan(
        parsed.paths,
        parsed.path_prior_deltas,
        parsed_restored,
        cfg,
        lex,
        learning,
    );
    let mut decode = run_neural_decoding(
        req,
        &active_scheme,
        &plan,
        target_end,
        abbr_enabled,
        fuzzy_opt,
        cfg,
        private,
        model,
        lex,
        pinyin,
        learning,
        session,
        lru,
        received_at,
        is_cancelled,
        &mut out,
    );
    if let (Some(rs), Some(env)) = (active_rules, orp_env.as_ref())
        && !decode.final_paths.is_empty()
    {
        let dec_syls: Vec<String> = decode.final_paths[0]
            .iter()
            .map(|s| s.pinyin.clone())
            .collect();
        let bias_plan = rs.run_on_decode_bias(
            env,
            &req.raw,
            &dec_syls,
            "",
            &orp_seg_out.request_tags,
            cfg.effective_beam_width.max(1),
            lexicon_stack.cloned(),
        );
        apply_orp_decode_bias_to_hypotheses(&mut decode.hypotheses, &bias_plan);
    }
    let second_sentence_margin = model.resolve_second_sentence_margin(cfg);
    if cfg.trace_capture_active() && !private {
        out.neural_hypotheses = Some(decode.hypotheses.clone());
    }
    finalize_composed_outcome(
        req,
        cfg,
        second_sentence_margin,
        is_double_pinyin,
        parsed_restored,
        &parsed_raw_tokens,
        target_end,
        fuzzy_opt,
        &decode,
        user_head,
        tool_cands,
        lex,
        rules,
        policy,
        learning,
        &mut out,
    );
    if let Some(ls) = lexicon_stack
        && !decode.final_paths.is_empty()
    {
        let mut seen: HashSet<String> = out.candidates.iter().map(|c| c.text.clone()).collect();
        let syl_strs: Vec<&str> = decode.final_paths[0]
            .iter()
            .map(|s| s.pinyin.as_str())
            .collect();
        let preedit = syl_strs.join(" ");
        overlay_olp_lexicon_candidates(
            &mut out.candidates,
            &mut seen,
            &syl_strs,
            &preedit,
            req.seg_start,
            decode.final_end,
            ls,
        );
        apply_olp_emoji_and_s2t(&mut out.candidates, cfg, ls);
    }
    if !orp_direct_cands.is_empty() {
        let mut seen: HashSet<String> = out.candidates.iter().map(|c| c.text.clone()).collect();
        let user_prefix = out
            .candidates
            .iter()
            .take_while(|c| c.source == "otoha_user")
            .count();
        let mut idx = user_prefix;
        for dc in orp_direct_cands {
            if seen.insert(dc.text.clone()) {
                out.candidates.insert(idx, dc);
                idx += 1;
            }
        }
    }
    if let (Some(rs), Some(env)) = (active_rules, orp_env.as_ref()) {
        let fin_syls: Vec<String> = decode
            .final_paths
            .first()
            .map(|p| p.iter().map(|s| s.pinyin.clone()).collect())
            .unwrap_or_default();
        out.candidates = apply_orp_candidates_hook(
            std::mem::take(&mut out.candidates),
            rs,
            env,
            &req.raw,
            &fin_syls,
            "",
            &orp_seg_out.request_tags,
            lexicon_stack.cloned(),
            req.seg_start,
            decode.final_end,
        );
    }
    out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
    out
}
