//! 完整多音节神经解码编排：LRU 缓存查表、续写后缀切片与多路径贝叶斯融合。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    ComposeOutcome,
    cache::{ComposeLruCache, SessionComposeState},
    ranker::slice_suffix_hypotheses,
};
use crate::{
    engine::{
        lexicon::LexiconQueryEngine,
        neural::{Model, merge_multi_path_hypotheses_with_penalty},
        pinyin::{ParsedSyllable, PinyinEngine},
    },
    protocol::{ComposeRequest, Hypothesis},
    storage::{config::RuntimeConfig, learning::LearningIndex},
};
use std::time::{Duration, Instant};

pub(super) struct DecodePlan {
    pub active_paths: Vec<Vec<ParsedSyllable>>,
    pub prior_deltas: Vec<f32>,
    pub use_prior_fusion: bool,
}

pub(super) struct DecodeResult {
    pub hypotheses: Vec<Hypothesis>,
    pub final_paths: Vec<Vec<ParsedSyllable>>,
    pub final_end: usize,
    pub fallback_partial: bool,
}

/// 组装多路径解码计划（简拼还音路径开启词图先验融合）。
pub(super) fn prepare_decode_plan(
    active_paths: Vec<Vec<ParsedSyllable>>,
    prior_deltas: Vec<f32>,
    parsed_restored: bool,
) -> DecodePlan {
    DecodePlan {
        active_paths,
        prior_deltas,
        use_prior_fusion: parsed_restored,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn predict_cached_path(
    session_id: u64,
    effective_ctx: Option<&str>,
    ctx_hash: u64,
    syls: &[ParsedSyllable],
    prefix: Option<&str>,
    budget: Duration,
    no_cache: bool,
    model: &mut Model,
    learning: Option<&LearningIndex>,
    lru: &mut ComposeLruCache,
    received_at: Instant,
    is_cancelled: &impl Fn() -> bool,
    out: &mut ComposeOutcome,
) -> anyhow::Result<Vec<Hypothesis>> {
    let py_vec: Vec<String> = syls.iter().map(|s| s.pinyin.clone()).collect();
    out.ran_neural = true;
    let bias_plan = learning.and_then(|idx| model.build_beam_bias_plan(idx, &py_vec));
    let bias_fp = bias_plan.as_ref().map(|p| p.fingerprint).unwrap_or(0);
    if !no_cache
        && let Some(hit) = lru.get(bias_fp, ctx_hash, &py_vec, prefix)
    {
        return Ok(hit);
    }
    out.all_cache_hit = false;
    let res = model.predict_with_context(
        session_id,
        effective_ctx,
        &py_vec,
        prefix,
        bias_plan.as_ref(),
        || is_cancelled() || received_at.elapsed() > budget,
    )?;
    out.beam_steps_total += res.beam_steps_total;
    out.beam_steps_pruned += res.beam_steps_pruned;
    if !no_cache && !is_cancelled() {
        lru.insert(
            (bias_fp, ctx_hash, py_vec, prefix.map(ToOwned::to_owned)),
            res.hypotheses.clone(),
        );
    }
    Ok(res.hypotheses)
}

#[allow(clippy::too_many_arguments)]
fn decode_continuing_suffix(
    req: &ComposeRequest,
    effective_ctx: Option<&str>,
    ctx_hash: u64,
    active_scheme: &str,
    active_paths: &[Vec<ParsedSyllable>],
    abbr_enabled: bool,
    cfg: &RuntimeConfig,
    no_cache: bool,
    model: &mut Model,
    lex: LexiconQueryEngine<'_>,
    pinyin: &PinyinEngine,
    learning: Option<&LearningIndex>,
    session: &mut SessionComposeState,
    lru: &mut ComposeLruCache,
    received_at: Instant,
    is_cancelled: &impl Fn() -> bool,
    out: &mut ComposeOutcome,
) -> Vec<Hypothesis> {
    let max_model_len = model.manifest.config.max_length;
    let rem_lens: Vec<usize> = active_paths.iter().map(Vec::len).collect();
    // 繁体模式下前端锁定的 `req.confirmed` 为繁体字，但神经假说与模型词表均为简体，
    // 需先归一化为简体后再执行前缀切片与强制前缀重解码。
    let confirmed_norm: std::borrow::Cow<'_, str> = if cfg.traditional_chinese {
        std::borrow::Cow::Owned(lex.convert_t2s_chars(&req.confirmed))
    } else {
        std::borrow::Cow::Borrowed(&req.confirmed)
    };
    let mut rem = slice_suffix_hypotheses(&session.full_hypotheses, &confirmed_norm, &rem_lens);
    if rem.len() >= 2 {
        return rem;
    }

    let all_parsed = pinyin.parse_with_tail_with_query(
        active_scheme,
        &req.full_raw,
        0,
        cfg.max_segmentation_paths,
        1,
        abbr_enabled,
        lex,
    );
    let all_paths = if !all_parsed.partial {
        all_parsed.paths
    } else {
        Vec::new()
    };
    let conf_chars = confirmed_norm.chars().count();
    if let Some(ap0) = all_paths.first()
        && conf_chars + active_paths[0].len() == ap0.len()
    {
        let valid_all: Vec<&Vec<ParsedSyllable>> = all_paths
            .iter()
            .filter(|ap| ap.len() > conf_chars && ap.len() <= max_model_len)
            .collect();
        if let Some(first_all) = valid_all.first()
            && let Ok(full_h) = predict_cached_path(
                req.session,
                effective_ctx,
                ctx_hash,
                first_all,
                Some(confirmed_norm.as_ref()),
                Duration::from_millis(120),
                no_cache,
                model,
                learning,
                lru,
                received_at,
                is_cancelled,
                out,
            )
        {
            let expected_rem: Vec<usize> =
                valid_all.iter().map(|ap| ap.len() - conf_chars).collect();
            let sliced = slice_suffix_hypotheses(&full_h, &confirmed_norm, &expected_rem);
            if !sliced.is_empty() {
                session.full_hypotheses = full_h;
                rem = sliced;
            }
        }
    }

    if rem.is_empty()
        && let Ok(fresh) = predict_cached_path(
            req.session,
            effective_ctx,
            ctx_hash,
            &active_paths[0],
            None,
            Duration::from_millis(120),
            no_cache,
            model,
            learning,
            lru,
            received_at,
            is_cancelled,
            out,
        )
    {
        rem = fresh;
    }
    rem
}

#[allow(clippy::too_many_arguments)]
fn decode_full_multipath(
    session_id: u64,
    effective_ctx: Option<&str>,
    ctx_hash: u64,
    plan: &DecodePlan,
    cfg: &RuntimeConfig,
    no_cache: bool,
    model: &mut Model,
    learning: Option<&LearningIndex>,
    lru: &mut ComposeLruCache,
    received_at: Instant,
    is_cancelled: &impl Fn() -> bool,
    out: &mut ComposeOutcome,
) -> Vec<Hypothesis> {
    let p0_t0 = Instant::now();
    let Ok(primary) = predict_cached_path(
        session_id,
        effective_ctx,
        ctx_hash,
        &plan.active_paths[0],
        None,
        Duration::from_millis(120),
        no_cache,
        model,
        learning,
        lru,
        received_at,
        is_cancelled,
        out,
    ) else {
        return Vec::new();
    };

    let primary_ms = p0_t0.elapsed();
    let max_extra = cfg.max_segmentation_paths.saturating_sub(1);
    if plan.active_paths.len() <= 1 || max_extra == 0 {
        return primary;
    }

    let primary_len = plan.active_paths[0].len();
    let primary_score = primary.first().map(|h| h.score).unwrap_or(-100.0);
    let mp_threshold = model.recommended_multipath_threshold();
    let extra_penalty = model.recommended_extra_syllable_penalty();
    let mut merged_paths = vec![(0usize, primary_len, primary)];
    // 为第 1 条最强备选切分预留 65 ms 完整预算以保长句精度，第 2 条及以后备选路径收紧至 35 ms 避免 3× 尾延迟尖峰；
    // 快速连续击键时由 is_cancelled() 立即抢占退出。
    let primary_alt_budget = if cfg!(debug_assertions) {
        Duration::from_millis(300)
    } else {
        Duration::from_millis(65)
    };
    let secondary_alt_budget = if cfg!(debug_assertions) {
        Duration::from_millis(300)
    } else {
        Duration::from_millis(35)
    };

    /// 标准全拼中，当备选切分相对主路径的词图对数先验差达到该阈值及以上时，
    /// 认为两条切分势均力敌，放行旧版 `mp_threshold` 早停剪枝，交由 V2 神经主模型结合上下文定音。
    const NEAR_TIE_PRIOR_DELTA: f32 = -1.5;

    for (idx, alt) in plan.active_paths.iter().skip(1).take(max_extra).enumerate() {
        let alt_prior_delta = plan
            .prior_deltas
            .get(idx + 1)
            .copied()
            .unwrap_or(f32::NEG_INFINITY);
        let near_tie_split = !plan.use_prior_fusion && alt_prior_delta >= NEAR_TIE_PRIOR_DELTA;
        if alt.len() > primary_len && primary_score >= mp_threshold && !near_tie_split {
            continue;
        }
        let alt_budget = if idx == 0 {
            primary_alt_budget
        } else {
            secondary_alt_budget
        };
        let elapsed = received_at.elapsed();
        if is_cancelled()
            || elapsed >= alt_budget
            || elapsed.saturating_add(primary_ms) > alt_budget
        {
            break;
        }
        out.ran_multipath = true;
        if let Ok(mut ah) = predict_cached_path(
            session_id,
            effective_ctx,
            ctx_hash,
            alt,
            None,
            alt_budget,
            no_cache,
            model,
            learning,
            lru,
            received_at,
            is_cancelled,
            out,
        ) {
            // 多路径合并引入词图对数先验差（贝叶斯联合打分）：
            // 2–3 字短词采用较高先验权重，4 字及以上长句保留更温和先验权重。
            if plan.use_prior_fusion {
                let (prior_w, alt_margin) = if primary_len <= 3 {
                    (0.7f32, 0.5f32)
                } else {
                    (0.45f32, 0.15f32)
                };
                let delta = plan.prior_deltas.get(idx + 1).copied().unwrap_or(0.0).min(0.0);
                let prior_adj = prior_w * delta - alt_margin;
                for h in &mut ah {
                    h.score += prior_adj;
                }
            }
            merged_paths.push((idx + 1, alt.len(), ah));
        }
    }

    if merged_paths.len() == 1 {
        merged_paths.pop().unwrap().2
    } else {
        let keep = model.beam_width() + plan.active_paths.len() - 1;
        merge_multi_path_hypotheses_with_penalty(merged_paths, keep, extra_penalty)
    }
}

/// 执行完整多音节解码并处理会话精确复用、超时前缀回退与会话状态落录。
#[allow(clippy::too_many_arguments)]
pub(super) fn run_neural_decoding(
    req: &ComposeRequest,
    active_scheme: &str,
    plan: &DecodePlan,
    target_end: usize,
    abbr_enabled: bool,
    cfg: &RuntimeConfig,
    private: bool,
    model: &mut Model,
    lex: LexiconQueryEngine<'_>,
    pinyin: &PinyinEngine,
    learning: Option<&LearningIndex>,
    session: &mut SessionComposeState,
    lru: &mut ComposeLruCache,
    received_at: Instant,
    is_cancelled: &impl Fn() -> bool,
    out: &mut ComposeOutcome,
) -> DecodeResult {
    // 开启全局隐私模式或关闭上下文消歧总开关时彻底禁用上下文注入（本句内会话状态在提交/清空时立刻 zeroize）
    let no_cache = private || cfg.privacy_mode;
    let effective_ctx = if no_cache || !cfg.context_disambiguation_active() {
        None
    } else {
        req.context_before_cursor.as_deref()
    };
    let ctx_hash = model.context_hash(effective_ctx);
    // 仅在启用神经引擎且非隐私直通上下文时复用会话精确缓存（覆盖 Tab 轮换、低分差提示及退格回退）。
    let cached_exact_hyps: Option<Vec<Hypothesis>> = if !private && cfg.enabled {
        session
            .find_complete_exact(
                req.seg_start,
                &req.raw,
                active_scheme,
                &req.confirmed,
                ctx_hash,
            )
            .map(|e| e.hypotheses.clone())
    } else {
        None
    };

    let continuing = req.seg_start > 0
        && !req.confirmed.is_empty()
        && !session.full_raw.is_empty()
        && req.full_raw == session.full_raw
        && session.full_scheme == active_scheme
        && session.full_ctx_hash == ctx_hash;

    let was_session_hit = cached_exact_hyps.is_some();
    let mut hypotheses = if let Some(hit) = cached_exact_hyps {
        hit
    } else if !cfg.enabled || private {
        Vec::new()
    } else if continuing {
        decode_continuing_suffix(
            req,
            effective_ctx,
            ctx_hash,
            active_scheme,
            &plan.active_paths,
            abbr_enabled,
            cfg,
            no_cache,
            model,
            lex,
            pinyin,
            learning,
            session,
            lru,
            received_at,
            is_cancelled,
            out,
        )
    } else {
        decode_full_multipath(
            req.session,
            effective_ctx,
            ctx_hash,
            plan,
            cfg,
            no_cache,
            model,
            learning,
            lru,
            received_at,
            is_cancelled,
            out,
        )
    };

    // 若偶发超时无结果，回退到本句最长已缓存前缀，避免候选栏闪烁消失
    let mut final_paths = plan.active_paths.clone();
    let mut final_end = target_end;
    let mut fallback_partial = false;
    if hypotheses.is_empty() && cfg.enabled && !private && !continuing {
        if let Some(fb) = session.find_complete_longest_prefix(
            req.seg_start,
            &req.raw,
            active_scheme,
            &req.confirmed,
            ctx_hash,
        ) {
            hypotheses = fb.hypotheses.clone();
            final_paths = fb.paths.clone();
            final_end = req.seg_start + fb.seg_raw.len();
            fallback_partial = true;
        }
    } else if !hypotheses.is_empty() && !private && !was_session_hit {
        session.record_complete(
            req.seg_start,
            &req.raw,
            active_scheme,
            &req.confirmed,
            ctx_hash,
            plan.active_paths.clone(),
            hypotheses.clone(),
        );
        if req.seg_start == 0 {
            session.full_raw = req.raw.clone();
            session.full_scheme = active_scheme.to_owned();
            session.full_ctx_hash = ctx_hash;
            session.full_hypotheses = hypotheses.clone();
        }
    }

    if cfg.trace_capture_active() && !private {
        out.context_trace = Some(model.snapshot_context_trace(req.session, effective_ctx));
    }

    DecodeResult {
        hypotheses,
        final_paths,
        final_end,
        fallback_partial,
    }
}
