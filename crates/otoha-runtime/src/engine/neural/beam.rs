//! 自回归 Decoder KV-Cache 束搜索（含动态剪枝、模糊音音节约束与前缀强制解码）。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    LoadedPack, Manifest, PredictOutput,
    backend::{BackendMode, Seq2SeqBackend},
    context::ContextRuntime,
    engram::{
        add_slices_into, dual_modal_hashes_into, encoder_hashes_into, hashes_into,
        project_lm_head_multi_beam,
    },
    profile::{self, ProfileBucket},
    scratch::{LmHead, Scratch},
};
use crate::{
    engine::rules::OrpDecodeBiasPlan,
    protocol::Hypothesis,
    storage::{
        learning::{BeamBiasPlan, LearningIndex},
        trace::ContextEncoderTrace,
    },
};
use anyhow::{Context, Result, ensure};
use pulp::Arch;
use std::{collections::HashMap, path::Path, time::Instant};

const DEFAULT_BEAM_WIDTH: usize = 5;

/// 解码端选用非原始音节合法汉字（模糊音替换字）时的常规信道对数先验惩罚（nats）。
pub const BEAM_FUZZY_SUBST_PENALTY: f32 = 1.5;

/// 位置覆盖了「用户精确键入的已毕业自学习词条」时，解码端模糊音替换的软先验惩罚（nats）：
/// 既保护精确已学专名不被高频模糊词轻易劫持，又不硬封死强语境下的模糊音纠错通路。
pub const BEAM_FUZZY_LEARNED_SPAN_PENALTY: f32 = 3.2;

pub(super) fn configured_beam_width() -> usize {
    std::env::var("OTOHA_BEAM_WIDTH")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .map(|w| w.clamp(1, 16))
        .unwrap_or(DEFAULT_BEAM_WIDTH)
}


pub struct Model {
    pub(super) backend: Box<dyn Seq2SeqBackend>,
    pub(super) context_runtime: Option<ContextRuntime>,
    pub manifest: Manifest,
    pub(super) beam_width: usize,
    pub(super) beam_prune_gap: f32,
    pub(super) step0_fast_margin: f32,
    pub(super) syllables: HashMap<String, i64>,
    pub(super) token_ids: HashMap<String, usize>,
    pub(super) legal_by_id: Vec<Vec<usize>>,
    pub(super) lm_head: LmHead,
    pub(super) simd_arch: Arch,
    pub(super) scratch: Scratch,
}

impl Model {
    /// 加载 OMP（v1.0 / v2.0）模型包并返回神经推理句柄（内部执行完整 OMP 与词库校验）。
    pub fn load(dir: &Path) -> Result<Self> {
        Ok(LoadedPack::load(dir)?.model)
    }

    /// 按显式后端策略加载 OMP（v1.0 / v2.0）模型包并返回神经推理句柄。
    pub fn load_with_backend(dir: &Path, mode: BackendMode) -> Result<Self> {
        Ok(LoadedPack::load_with_backend(dir, mode)?.model)
    }

    pub fn predict(
        &mut self,
        py: &[String],
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<Hypothesis>> {
        self.predict_with_prefix(py, None, cancelled)
    }

    pub fn predict_with_prefix(
        &mut self,
        py: &[String],
        prefix: Option<&str>,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<Hypothesis>> {
        Ok(self
            .predict_with_options(py, None, prefix, cancelled)?
            .hypotheses)
    }

    /// 基于当前加载的模型词表与音节合法字集，构建针对指定音节串的势能浅融合计划。
    pub fn build_beam_bias_plan(
        &self,
        index: &LearningIndex,
        py: &[String],
        fuzzy_alts: Option<&[Vec<String>]>,
    ) -> Option<BeamBiasPlan> {
        BeamBiasPlan::build(
            index,
            py,
            fuzzy_alts,
            &self.token_ids,
            &self.syllables,
            &self.legal_by_id,
        )
    }

    /// 完整推理入口：支持模糊音并集汉字掩码、前缀条件解码与自适应 Beam 剪枝。
    pub fn predict_with_options(
        &mut self,
        py: &[String],
        fuzzy_alts: Option<&[Vec<String>]>,
        prefix: Option<&str>,
        cancelled: impl FnMut() -> bool,
    ) -> Result<PredictOutput> {
        self.predict_with_bias(py, fuzzy_alts, None, prefix, None, cancelled)
    }

    /// 当前加载的模型包是否启用了 `context_v2` 上下文消歧能力。
    pub fn supports_context(&self) -> bool {
        self.context_runtime.is_some()
    }

    /// 计算给定前文文本对应的 64 位规范指纹（V1 模型或空前文恒返回 `0`）。
    pub fn context_hash(&self, context_text: Option<&str>) -> u64 {
        self.context_runtime
            .as_ref()
            .map(|rt| rt.context_hash(context_text))
            .unwrap_or(0)
    }

    /// 清除并清零指定会话的前文增量 KV 缓存（失焦、提交重置或冷基准测试使用）。
    pub fn clear_context_session(&mut self, session_id: u64) {
        if let Some(rt) = self.context_runtime.as_mut() {
            rt.clear_session(session_id);
        }
    }

    /// 当前生效的神经推理后端名称（`"native"` 或 `"ort"`）。
    pub fn backend_name(&self) -> &'static str {
        self.backend.name()
    }

    /// 隐私模式激活或模型热切换时，立即擦除全部会话的前文缓存与后端内部解码缓存。
    pub fn clear_all_context_caches(&mut self) {
        if let Some(rt) = self.context_runtime.as_mut() {
            rt.clear_all_zeroize();
        }
        self.backend.clear_caches_zeroize();
    }

    /// 焦点切入时的异步前文预热：提前将目标前文编入热 KV 槽，不影响非上下文模型。
    pub fn warmup_context(&mut self, session_id: u64, context_text: &str) -> Result<()> {
        if let Some(rt) = self.context_runtime.as_mut() {
            rt.warmup_session_context(session_id, context_text, &self.lm_head)?;
        }
        Ok(())
    }

    /// 完整推理入口（支持可选按位置模糊音软先验惩罚与用户习惯势能浅融合；`bias` 为 `None` 时零额外开销）。
    pub fn predict_with_bias(
        &mut self,
        py: &[String],
        fuzzy_alts: Option<&[Vec<String>]>,
        fuzzy_penalties: Option<&[f32]>,
        prefix: Option<&str>,
        bias: Option<&BeamBiasPlan>,
        cancelled: impl FnMut() -> bool,
    ) -> Result<PredictOutput> {
        self.predict_with_context(
            0,
            None,
            py,
            fuzzy_alts,
            fuzzy_penalties,
            prefix,
            bias,
            cancelled,
        )
    }

    /// 合并外部 OLP v1.0 词库栈声明的 `SEC_EXTRA_LEGAL` 合法读音增补映射（按 `otoha_pinyin_v1` 字符串对齐）。
    pub fn merge_extra_legal(&mut self, pairs: &[(String, String)]) {
        for (syl, ch) in pairs {
            if let Some(&sid) = self.syllables.get(syl)
                && let Some(&tid) = self.token_ids.get(ch)
                && tid >= 4
            {
                let slot = &mut self.legal_by_id[sid as usize];
                if !slot.contains(&tid) {
                    slot.push(tid);
                }
            }
        }
    }

    /// 完整上下文推理入口：对 `context_v2` 模型自动复用会话级增量 LCP 前文 KV，对 V1 模型零额外开销。
    #[allow(clippy::too_many_arguments)]
    pub fn predict_with_context(
        &mut self,
        session_id: u64,
        context_text: Option<&str>,
        py: &[String],
        fuzzy_alts: Option<&[Vec<String>]>,
        fuzzy_penalties: Option<&[f32]>,
        prefix: Option<&str>,
        bias: Option<&BeamBiasPlan>,
        cancelled: impl FnMut() -> bool,
    ) -> Result<PredictOutput> {
        self.predict_with_context_and_orp(
            session_id,
            context_text,
            py,
            fuzzy_alts,
            fuzzy_penalties,
            prefix,
            bias,
            None,
            cancelled,
        )
    }

    /// 完整上下文推理入口（叠加一次性 ORP v1.0 `on_decode_bias` 偏置计划；`orp_bias` 为空时零开销）。
    #[allow(clippy::too_many_arguments)]
    pub fn predict_with_context_and_orp(
        &mut self,
        session_id: u64,
        context_text: Option<&str>,
        py: &[String],
        fuzzy_alts: Option<&[Vec<String>]>,
        fuzzy_penalties: Option<&[f32]>,
        prefix: Option<&str>,
        bias: Option<&BeamBiasPlan>,
        orp_bias: Option<&OrpDecodeBiasPlan>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<PredictOutput> {
        let c = &self.manifest.config;
        let seq_len = py.len();
        ensure!(
            seq_len > 0 && seq_len <= c.max_length,
            "不支持的音节序列长度"
        );
        let mut prefix_tokens: Vec<usize> = Vec::new();
        if let Some(pref) = prefix {
            let mut buf = [0u8; 4];
            for ch in pref.chars() {
                let s = ch.encode_utf8(&mut buf);
                let tid = self
                    .token_ids
                    .get(s)
                    .copied()
                    .context("前缀汉字不在模型词表中")?;
                prefix_tokens.push(tid);
            }
            ensure!(
                !prefix_tokens.is_empty() && prefix_tokens.len() < seq_len,
                "前缀长度非法"
            );
        }
        self.scratch.ids.clear();
        for s in py {
            let id = self
                .syllables
                .get(s)
                .copied()
                .context("存在模型未知的拼音音节")?;
            let uid = id as usize;
            ensure!(
                uid < self.legal_by_id.len() && !self.legal_by_id[uid].is_empty(),
                "音节无对应合法汉字"
            );
            self.scratch.ids.push(id);
        }

        // 若启用模糊音且部分位置存在等价音节，提前构造该位置的 `(汉字ID, 是否为模糊替换字)` 并集表。
        type FuzzyUnionTable = Vec<Option<Vec<(usize, bool)>>>;
        let fuzzy_unions: Option<FuzzyUnionTable> = fuzzy_alts.map(|alts| {
            (0..seq_len)
                .map(|step| {
                    let group = alts.get(step)?;
                    if group.len() <= 1 {
                        return None;
                    }
                    let exact_legals = &self.legal_by_id[self.scratch.ids[step] as usize];
                    let mut union: Vec<usize> = Vec::new();
                    for alt_syl in group {
                        if let Some(&sid) = self.syllables.get(alt_syl) {
                            let uid = sid as usize;
                            if uid < self.legal_by_id.len() {
                                union.extend_from_slice(&self.legal_by_id[uid]);
                            }
                        }
                    }
                    if union.is_empty() {
                        return None;
                    }
                    union.sort_unstable();
                    union.dedup();
                    let tagged: Vec<(usize, bool)> = union
                        .into_iter()
                        .map(|tid| (tid, !exact_legals.contains(&tid)))
                        .collect();
                    Some(tagged)
                })
                .collect()
        });

        // 若 ORP v1.0 规则层下发了非空偏置计划，在进入束搜索前一次性解析为按步表（绝不在内循环跑脚本）。
        struct ResolvedOrpStep {
            biases: Vec<(usize, f32)>,
            extra_legal: Vec<usize>,
            ban_tokens: Vec<usize>,
        }
        let orp_steps: Option<Vec<ResolvedOrpStep>> = orp_bias.filter(|p| !p.is_empty()).map(|p| {
            let mut steps: Vec<ResolvedOrpStep> = (0..seq_len)
                .map(|_| ResolvedOrpStep {
                    biases: Vec::new(),
                    extra_legal: Vec::new(),
                    ban_tokens: Vec::new(),
                })
                .collect();
            for ((pos, ch), &delta) in &p.token_biases {
                if *pos < seq_len
                    && delta.is_finite()
                    && let Some(&tid) = self.token_ids.get(ch)
                    && tid >= 4
                {
                    steps[*pos].biases.push((tid, delta.clamp(-8.0, 8.0)));
                }
            }
            for (pos, ch) in &p.extra_legal {
                if *pos < seq_len
                    && let Some(&tid) = self.token_ids.get(ch)
                    && tid >= 4
                    && !steps[*pos].extra_legal.contains(&tid)
                {
                    steps[*pos].extra_legal.push(tid);
                }
            }
            for (pos_opt, ch) in &p.ban_chars {
                if let Some(&tid) = self.token_ids.get(ch)
                    && tid >= 4
                {
                    match *pos_opt {
                        None => {
                            for st in &mut steps {
                                if !st.ban_tokens.contains(&tid) {
                                    st.ban_tokens.push(tid);
                                }
                            }
                        }
                        Some(pos) if pos < seq_len && !steps[pos].ban_tokens.contains(&tid) => {
                            steps[pos].ban_tokens.push(tid);
                        }
                        _ => {}
                    }
                }
            }
            steps
        });

        let hidden = c.hidden;

        // 若当前为 context_v2 模型，按会话 LCP 状态机更新/复用前文 KV（0 号槽固化 Null-KV）
        let t_ctx = profile::start_timer();
        let prepared_ctx = if let Some(ref mut ctx_rt) = self.context_runtime {
            Some(ctx_rt.prepare_session_context(session_id, context_text, &self.lm_head)?)
        } else {
            None
        };
        profile::record(ProfileBucket::ContextEnc, t_ctx);

        if let Some(ee) = self.manifest.encoder_engram.as_ref() {
            encoder_hashes_into(&self.scratch.ids, ee, &mut self.scratch.enc_hash_ids);
        }

        // RAII 突发窗守卫：确保无论正常完成、被新击键抢占还是报错退出，后端多核池都立即结束突发自旋。
        struct BurstGuard<'a>(&'a mut dyn Seq2SeqBackend);
        impl<'a> BurstGuard<'a> {
            fn enter(b: &'a mut dyn Seq2SeqBackend) -> Self {
                b.begin_inference_burst();
                Self(b)
            }
        }
        impl Drop for BurstGuard<'_> {
            fn drop(&mut self) {
                self.0.end_inference_burst();
            }
        }
        let backend_guard = BurstGuard::enter(&mut *self.backend);

        // 编码器前向：通过统一后端抽象执行，内部缓存对齐投影与编码端跨注意力 KV。
        let t_enc = profile::start_timer();
        let enc_ctx_arg = prepared_ctx.as_ref().map(|p| (p.enc_kvs, p.ctx_slots));
        backend_guard.0.encode(
            self.simd_arch,
            &self.scratch.ids,
            &self.scratch.enc_hash_ids,
            enc_ctx_arg,
        )?;
        profile::record(ProfileBucket::EncTotal, t_enc);

        let beam_width = self.beam_width;
        let prune_gap = self.beam_prune_gap;
        let step0_fast_margin = self.step0_fast_margin;
        let is_dual_modal =
            self.manifest.engram.mode == "dual_modal" || c.engram_mode == "dual_modal";
        let mut beam_steps_total = 0u64;
        let mut beam_steps_pruned = 0u64;
        // 扁平化束历史：每条束占 seq_len 槽位，解码循环内零堆分配。
        self.scratch.histories.resize(beam_width * seq_len, 0);
        self.scratch.next_histories.resize(beam_width * seq_len, 0);
        let mut scores = Vec::with_capacity(beam_width);
        scores.push(0f32);
        let mut tokens = Vec::with_capacity(beam_width);
        tokens.push(1usize);
        let mut parents = Vec::with_capacity(beam_width);
        let mut shared_kv_len = 0usize;

        // 末尾 <eos> 步仅有一个合法目标，受限 log-softmax 恒为 0，可直接省略。
        for step in 0..seq_len {
            ensure!(!cancelled(), "cancelled or timed out");
            let width = tokens.len();

            let curr_syl = self.scratch.ids[step];
            self.scratch.hash_ids.clear();
            if c.engram_layer >= 0 {
                for (b, &t) in tokens.iter().enumerate() {
                    let h = &self.scratch.histories[b * seq_len..b * seq_len + step];
                    if is_dual_modal {
                        dual_modal_hashes_into(
                            h,
                            step,
                            t,
                            curr_syl,
                            &self.manifest.engram,
                            c.engram_heads,
                            &mut self.scratch.hash_ids,
                        );
                    } else {
                        hashes_into(
                            h,
                            step,
                            t,
                            &self.manifest.engram,
                            c.engram_max_ngram,
                            c.engram_heads,
                            &mut self.scratch.hash_ids,
                        );
                    }
                }
            }

            {
                let aligned_src = backend_guard.0.aligned_step(step, hidden);
                self.scratch.x_buf.resize(width * hidden, 0.0);
                for (b, &t) in tokens.iter().enumerate() {
                    let tok_emb = &self.lm_head.weights[t * hidden..(t + 1) * hidden];
                    let dst = &mut self.scratch.x_buf[b * hidden..(b + 1) * hidden];
                    add_slices_into(self.simd_arch, tok_emb, aligned_src, dst);
                }
            }

            // 解码单步执行：在单一 match 分支内完成张量输出投影与非末步 KV 重排，满足借用分离。
            let mut run_beam_select = |hidden_out: &[f32]| -> Result<()> {
                if step < prefix_tokens.len() {
                    let forced = prefix_tokens[step];
                    parents.clear();
                    parents.push(0);
                    scores.clear();
                    scores.push(0f32);
                    tokens.clear();
                    tokens.push(forced);
                    self.scratch.histories[step] = forced;
                    return Ok(());
                }
                let fuzzy_step = fuzzy_unions.as_ref().and_then(|u| u[step].as_deref());
                let exact_candidates = &self.legal_by_id[self.scratch.ids[step] as usize];
                let orp_step = orp_steps.as_ref().map(|v| &v[step]);
                let has_orp_mask = orp_step
                    .is_some_and(|os| !os.extra_legal.is_empty() || !os.ban_tokens.is_empty());

                let mut adjusted_fuzzy_flags: Vec<bool> = Vec::new();
                let cands_slice: &[usize] = if has_orp_mask {
                    let os = orp_step.unwrap();
                    self.scratch.cand_tokens.clear();
                    if let Some(fcands) = fuzzy_step {
                        for &(t, is_fz) in fcands {
                            self.scratch.cand_tokens.push(t);
                            adjusted_fuzzy_flags.push(is_fz);
                        }
                    } else {
                        self.scratch.cand_tokens.extend_from_slice(exact_candidates);
                    }
                    for &tid in &os.extra_legal {
                        if !self.scratch.cand_tokens.contains(&tid) {
                            self.scratch.cand_tokens.push(tid);
                            if fuzzy_step.is_some() {
                                adjusted_fuzzy_flags.push(false);
                            }
                        }
                    }
                    // ban_chars 优先于 extra_legal；若屏蔽会导致合法集为空则忽略屏蔽以防无解
                    if !os.ban_tokens.is_empty() {
                        let kept_count = self
                            .scratch
                            .cand_tokens
                            .iter()
                            .filter(|t| !os.ban_tokens.contains(t))
                            .count();
                        if kept_count > 0 {
                            let mut w_idx = 0usize;
                            for r_idx in 0..self.scratch.cand_tokens.len() {
                                let t = self.scratch.cand_tokens[r_idx];
                                if !os.ban_tokens.contains(&t) {
                                    self.scratch.cand_tokens[w_idx] = t;
                                    if fuzzy_step.is_some() {
                                        adjusted_fuzzy_flags[w_idx] = adjusted_fuzzy_flags[r_idx];
                                    }
                                    w_idx += 1;
                                }
                            }
                            self.scratch.cand_tokens.truncate(w_idx);
                            if fuzzy_step.is_some() {
                                adjusted_fuzzy_flags.truncate(w_idx);
                            }
                        }
                    }
                    &self.scratch.cand_tokens[..]
                } else if let Some(fcands) = fuzzy_step {
                    self.scratch.cand_tokens.clear();
                    self.scratch
                        .cand_tokens
                        .extend(fcands.iter().map(|&(t, _)| t));
                    &self.scratch.cand_tokens[..]
                } else {
                    exact_candidates
                };
                let cand_count = cands_slice.len();
                ensure!(cand_count > 0, "当前音节无合法汉字候选");

                self.scratch.next_cands.clear();
                self.scratch.next_cands.reserve(width * cand_count);
                let t_lm = profile::start_timer();
                project_lm_head_multi_beam(
                    self.simd_arch,
                    hidden_out,
                    width,
                    hidden,
                    &self.lm_head.weights,
                    &self.lm_head.bias,
                    cands_slice,
                    &mut self.scratch.cand_logits,
                    &mut self.scratch.beam_max_logits,
                );
                profile::record(ProfileBucket::LmHead, t_lm);
                let t_bs = profile::start_timer();

                let orp_step_biases: &[(usize, f32)] =
                    orp_step.map(|os| os.biases.as_slice()).unwrap_or(&[]);
                let orp_delta_for = |tok: usize| -> f32 {
                    if orp_step_biases.is_empty() {
                        return 0.0;
                    }
                    orp_step_biases
                        .iter()
                        .find(|&&(bt, _)| bt == tok)
                        .map(|&(_, d)| d)
                        .unwrap_or(0.0)
                };

                let step_fuzzy_pen = fuzzy_penalties
                    .and_then(|p| p.get(step).copied())
                    .unwrap_or(BEAM_FUZZY_SUBST_PENALTY);
                for (parent, &parent_score) in scores.iter().enumerate() {
                    let row_logits =
                        &self.scratch.cand_logits[parent * cand_count..(parent + 1) * cand_count];
                    let z = self.scratch.beam_max_logits[parent];
                    let base = parent_score - z;
                    if let Some(fcands) = fuzzy_step {
                        if let Some(plan) = bias {
                            let parent_hist =
                                &self.scratch.histories[parent * seq_len..parent * seq_len + step];
                            let parent_pot = plan.potential(parent_hist);
                            for (ci, (&t, &v)) in cands_slice.iter().zip(row_logits).enumerate() {
                                let is_fuzzy_subst = if has_orp_mask {
                                    adjusted_fuzzy_flags[ci]
                                } else {
                                    fcands[ci].1
                                };
                                let delta = plan.potential_with_next(parent_hist, t) - parent_pot;
                                let pen = if is_fuzzy_subst { step_fuzzy_pen } else { 0.0 };
                                self.scratch.next_cands.push((
                                    base + v + delta + orp_delta_for(t) - pen,
                                    parent,
                                    t,
                                ));
                            }
                        } else {
                            for (ci, (&t, &v)) in cands_slice.iter().zip(row_logits).enumerate() {
                                let is_fuzzy_subst = if has_orp_mask {
                                    adjusted_fuzzy_flags[ci]
                                } else {
                                    fcands[ci].1
                                };
                                let pen = if is_fuzzy_subst { step_fuzzy_pen } else { 0.0 };
                                self.scratch.next_cands.push((
                                    base + v + orp_delta_for(t) - pen,
                                    parent,
                                    t,
                                ));
                            }
                        }
                    } else if let Some(plan) = bias {
                        let parent_hist =
                            &self.scratch.histories[parent * seq_len..parent * seq_len + step];
                        let parent_pot = plan.potential(parent_hist);
                        for (&t, &v) in cands_slice.iter().zip(row_logits) {
                            let delta = plan.potential_with_next(parent_hist, t) - parent_pot;
                            self.scratch.next_cands.push((
                                base + v + delta + orp_delta_for(t),
                                parent,
                                t,
                            ));
                        }
                    } else if !orp_step_biases.is_empty() {
                        for (&t, &v) in cands_slice.iter().zip(row_logits) {
                            self.scratch
                                .next_cands
                                .push((base + v + orp_delta_for(t), parent, t));
                        }
                    } else {
                        for (&t, &v) in cands_slice.iter().zip(row_logits) {
                            self.scratch.next_cands.push((base + v, parent, t));
                        }
                    }
                }

                let cmp = |a: &(f32, usize, usize), b: &(f32, usize, usize)| {
                    b.0.total_cmp(&a.0)
                        .then_with(|| a.1.cmp(&b.1))
                        .then_with(|| a.2.cmp(&b.2))
                };
                let keep = self.scratch.next_cands.len().min(beam_width);
                if self.scratch.next_cands.len() > keep {
                    self.scratch.next_cands.select_nth_unstable_by(keep - 1, cmp);
                    self.scratch.next_cands.truncate(keep);
                }
                self.scratch.next_cands.sort_unstable_by(cmp);

                // 自适应 Beam 剪枝：非末步时裁剪落后最优路径超过阈值的低概率分支，减少后续步的计算开销。
                if step + 1 < seq_len {
                    let unpruned = self.scratch.next_cands.len();
                    beam_steps_total += unpruned as u64;
                    if unpruned > 1 {
                        let best_score = self.scratch.next_cands[0].0;
                        let mut kept_n = unpruned;
                        if step == 0
                            && step0_fast_margin > 0.0
                            && best_score - self.scratch.next_cands[1].0 >= step0_fast_margin
                        {
                            kept_n = 1;
                        } else if prune_gap > 0.0 {
                            let floor = best_score - prune_gap;
                            kept_n = 1;
                            while kept_n < unpruned && self.scratch.next_cands[kept_n].0 >= floor {
                                kept_n += 1;
                            }
                        }
                        if kept_n < unpruned {
                            beam_steps_pruned += (unpruned - kept_n) as u64;
                            self.scratch.next_cands.truncate(kept_n);
                        }
                    }
                }

                parents.clear();
                scores.clear();
                tokens.clear();
                for (new_idx, &(score, p, t)) in self.scratch.next_cands.iter().enumerate() {
                    parents.push(p);
                    scores.push(score);
                    tokens.push(t);
                    let src_off = p * seq_len;
                    let dst_off = new_idx * seq_len;
                    if step > 0 {
                        self.scratch.next_histories[dst_off..dst_off + step]
                            .copy_from_slice(&self.scratch.histories[src_off..src_off + step]);
                    }
                    self.scratch.next_histories[dst_off + step] = t;
                }
                std::mem::swap(&mut self.scratch.histories, &mut self.scratch.next_histories);
                profile::record(ProfileBucket::BeamSelect, t_bs);
                Ok(())
            };

            let dec_ctx_arg = prepared_ctx.as_ref().map(|p| (p.dec_kvs, p.ctx_slots));
            let t_dec = profile::start_timer();
            let hidden_out = backend_guard.0.decode_step(
                self.simd_arch,
                &self.scratch.x_buf,
                width,
                step,
                shared_kv_len,
                &self.scratch.hash_ids,
                seq_len,
                dec_ctx_arg,
                step < prefix_tokens.len(),
            )?;
            profile::record(ProfileBucket::DecTotal, t_dec);
            run_beam_select(hidden_out)?;
            if step + 1 < seq_len {
                // 计算下步全部存活束共享的权威 KV 前缀长度（第 0 步输入恒为 <bos>，加历史公共前缀 lcp_hist）。
                let filled_len = step + 1;
                let next_width = tokens.len();
                let next_shared_kv_len = if next_width <= 1 {
                    filled_len
                } else {
                    let mut lcp_hist = filled_len;
                    let b0 = &self.scratch.histories[0..filled_len];
                    for b in 1..next_width {
                        let bh = &self.scratch.histories[b * seq_len..b * seq_len + filled_len];
                        let mut k = 0usize;
                        while k < lcp_hist && b0[k] == bh[k] {
                            k += 1;
                        }
                        lcp_hist = k;
                        if lcp_hist == 0 {
                            break;
                        }
                    }
                    (lcp_hist + 1).min(filled_len)
                };
                let t_re = profile::start_timer();
                backend_guard.0.reorder_decode_cache(
                    &parents,
                    width,
                    filled_len,
                    next_shared_kv_len,
                )?;
                profile::record(ProfileBucket::DecReorder, t_re);
                shared_kv_len = next_shared_kv_len;
            }
        }
        drop(backend_guard);

        let hypotheses = (0..scores.len())
            .map(|b| {
                let h = &self.scratch.histories[b * seq_len..(b + 1) * seq_len];
                Hypothesis {
                    text: h
                        .iter()
                        .filter(|&&t| t >= 4)
                        .map(|&t| self.manifest.tokens[t].as_str())
                        .collect(),
                    score: scores[b],
                    path_index: 0,
                }
            })
            .collect();

        Ok(PredictOutput {
            hypotheses,
            beam_steps_total,
            beam_steps_pruned,
        })
    }

    pub fn beam_width(&self) -> usize {
        self.beam_width
    }

    /// 供加密诊断语料采集导出最近一次因果上下文编码器的输入快照（非 `context_v2` 模型仅回传原文）。
    pub fn snapshot_context_trace(
        &self,
        session_id: u64,
        context_text: Option<&str>,
    ) -> ContextEncoderTrace {
        if let Some(ctx_rt) = &self.context_runtime {
            ctx_rt.snapshot_trace(session_id, context_text, &self.manifest.tokens)
        } else {
            let mut tr = ContextEncoderTrace::default();
            tr.context_before_cursor = context_text.unwrap_or("").to_owned();
            tr
        }
    }

    pub fn beam_prune_gap(&self) -> f32 {
        self.beam_prune_gap
    }

    /// 返回当前模型清单声明的推荐束宽（缺失时回落 `5`）。
    pub fn recommended_beam_width(&self) -> usize {
        self.manifest
            .recommended_decoding
            .as_ref()
            .and_then(|r| r.beam_width)
            .map(|w| w.clamp(1, 16))
            .unwrap_or(5)
    }

    /// 返回当前模型清单声明的推荐剪枝阈值（缺失时回落 `5.5`）。
    pub fn recommended_beam_prune_gap(&self) -> f32 {
        self.manifest
            .recommended_decoding
            .as_ref()
            .and_then(|r| r.beam_prune_gap)
            .filter(|g| g.is_finite())
            .map(|g| g.clamp(0.0, 12.0))
            .unwrap_or(5.5)
    }

    /// 返回当前模型清单声明的第二整句展示分差上限（缺失时回落 `1.1`）。
    pub fn recommended_second_sentence_margin(&self) -> f32 {
        self.manifest
            .recommended_decoding
            .as_ref()
            .and_then(|r| r.second_sentence_margin)
            .filter(|m| m.is_finite())
            .map(|m| m.clamp(0.0, 3.0))
            .unwrap_or(1.1)
    }

    /// 返回当前模型清单声明的多路径主路径触发门限（缺失时回落 `-0.20`）。
    pub fn recommended_multipath_threshold(&self) -> f32 {
        self.manifest
            .recommended_decoding
            .as_ref()
            .and_then(|r| r.multipath_primary_score_threshold)
            .filter(|v| v.is_finite())
            .unwrap_or(super::engram::MULTIPATH_PRIMARY_SCORE_THRESHOLD)
    }

    /// 返回当前模型清单声明的多路径额外音节惩罚（缺失时回落 `0.15`）。
    pub fn recommended_extra_syllable_penalty(&self) -> f32 {
        self.manifest
            .recommended_decoding
            .as_ref()
            .and_then(|r| r.extra_syllable_penalty)
            .filter(|v| v.is_finite())
            .unwrap_or(super::engram::EXTRA_SYLLABLE_PENALTY)
    }

    /// 结合运行时配置与模型清单计算实际生效的束宽、剪枝阈值与第二整句展示门限。
    pub fn resolve_beam_width(&self, cfg: &crate::config::RuntimeConfig) -> usize {
        if cfg.beam_width > 0 {
            cfg.beam_width.clamp(1, 16)
        } else {
            self.recommended_beam_width()
        }
    }

    pub fn resolve_beam_prune_gap(&self, cfg: &crate::config::RuntimeConfig) -> f32 {
        if cfg.beam_prune_gap_auto {
            self.recommended_beam_prune_gap()
        } else if cfg.beam_prune_gap.is_finite() {
            cfg.beam_prune_gap.clamp(0.0, 12.0)
        } else {
            self.recommended_beam_prune_gap()
        }
    }

    pub fn resolve_second_sentence_margin(&self, cfg: &crate::config::RuntimeConfig) -> f32 {
        if cfg.second_sentence_margin_auto {
            self.recommended_second_sentence_margin()
        } else if cfg.second_sentence_margin.is_finite() {
            cfg.second_sentence_margin.clamp(0.0, 3.0)
        } else {
            self.recommended_second_sentence_margin()
        }
    }

    /// 按「用户显式覆写 → 模型清单推荐 → 全局默认」优先级同步更新模型解码超参。
    pub fn apply_runtime_config(&mut self, cfg: &crate::config::RuntimeConfig) {
        let bw = self.resolve_beam_width(cfg);
        let gap = self.resolve_beam_prune_gap(cfg);
        self.set_beam_width(bw);
        self.set_beam_prune_gap(gap);
    }

    pub fn set_beam_prune_gap(&mut self, gap: f32) {
        self.beam_prune_gap = if gap.is_finite() {
            gap.clamp(0.0, 12.0)
        } else {
            5.5
        };
    }

    pub fn set_beam_width(&mut self, width: usize) {
        let clamped = width.clamp(1, 16);
        if clamped == self.beam_width {
            return;
        }
        self.beam_width = clamped;
        let c = &self.manifest.config;
        let enc_engram_cols = self
            .manifest
            .encoder_engram
            .as_ref()
            .map(|ee| ee.bucket_sizes.len())
            .unwrap_or(0);
        self.backend.ensure_beam_capacity(clamped);
        self.scratch = Scratch::new(
            clamped,
            c.max_length,
            c.hidden,
            self.manifest.engram.bucket_sizes.len(),
            enc_engram_cols,
        );
    }

    pub fn timed(&mut self, py: &[String]) -> Result<(Vec<Hypothesis>, f64)> {
        let start = Instant::now();
        let h = self.predict(py, || false)?;
        Ok((h, start.elapsed().as_secs_f64() * 1000.))
    }
}

