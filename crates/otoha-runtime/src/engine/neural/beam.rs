//! 自回归 Decoder KV-Cache 束搜索（含动态剪枝、模糊音音节约束与前缀强制解码）。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    LoadedPack, Manifest, PredictOutput,
    engram::{dot_f32, dual_modal_hashes_into, encoder_hashes_into, gather_rows, hashes_into},
    scratch::{LmHead, Scratch},
};
use crate::{
    protocol::Hypothesis,
    storage::learning::{BeamBiasPlan, LearningIndex},
};
use anyhow::{Context, Result, ensure};
use ort::{
    session::{Session, SessionInputValue},
    value::{Tensor, TensorRef},
};
use std::{
    borrow::Cow,
    collections::HashMap,
    path::Path,
    time::Instant,
};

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
    pub(super) encoder: Session,
    pub(super) decoder: Session,
    pub manifest: Manifest,
    pub(super) beam_width: usize,
    pub(super) beam_prune_gap: f32,
    pub(super) syllables: HashMap<String, i64>,
    pub(super) token_ids: HashMap<String, usize>,
    pub(super) legal_by_id: Vec<Vec<usize>>,
    pub(super) cross_names: Vec<String>,
    pub(super) past_names: Vec<String>,
    pub(super) present_names: Vec<String>,
    pub(super) lm_head: LmHead,
    pub(super) scratch: Scratch,
}

impl Model {
    /// 加载 OMP v1.0 模型包并返回神经推理句柄（内部执行完整 OMP 与词库校验）。
    pub fn load(dir: &Path) -> Result<Self> {
        Ok(LoadedPack::load(dir)?.model)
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

    /// 完整推理入口（支持可选按位置模糊音软先验惩罚与用户习惯势能浅融合；`bias` 为 `None` 时零额外开销）。
    pub fn predict_with_bias(
        &mut self,
        py: &[String],
        fuzzy_alts: Option<&[Vec<String>]>,
        fuzzy_penalties: Option<&[f32]>,
        prefix: Option<&str>,
        bias: Option<&BeamBiasPlan>,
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

        let kv_count = 2 * c.decoder_layers;
        let head_dim = c.hidden / c.heads;
        let hidden = c.hidden;
        let engram_cols = self.manifest.engram.bucket_sizes.len();

        let cross_len = {
            let src_view = TensorRef::from_array_view(([1usize, seq_len], &self.scratch.ids[..]))?;
            let result = if let Some(ee) = self.manifest.encoder_engram.as_ref() {
                encoder_hashes_into(&self.scratch.ids, ee, &mut self.scratch.enc_hash_ids);
                let enc_cols = ee.bucket_sizes.len();
                let hash_view = TensorRef::from_array_view((
                    [1usize, seq_len, enc_cols],
                    &self.scratch.enc_hash_ids[..],
                ))?;
                self.encoder.run(ort::inputs![
                    "source" => src_view,
                    "encoder_hashes" => hash_view,
                ])?
            } else {
                self.encoder.run(ort::inputs![src_view])?
            };
            let (_, aligned_data) = result["aligned_proj"].try_extract_tensor::<f32>()?;
            self.scratch.aligned_b1.clear();
            self.scratch.aligned_b1.extend_from_slice(aligned_data);
            let mut cross_len = seq_len;
            for (i, cname) in self.cross_names.iter().enumerate() {
                let (cs, cd) = result[cname.as_str()].try_extract_tensor::<f32>()?;
                cross_len = cs[2] as usize;
                self.scratch.cross_b1[i].clear();
                self.scratch.cross_b1[i].extend_from_slice(cd);
            }
            cross_len
        };

        for buf in &mut self.scratch.cache {
            buf.clear();
        }
        let beam_width = self.beam_width;
        let prune_gap = self.beam_prune_gap;
        let mut beam_steps_total = 0u64;
        let mut beam_steps_pruned = 0u64;
        let mut histories: Vec<Vec<usize>> = vec![Vec::with_capacity(seq_len)];
        let mut next_histories: Vec<Vec<usize>> = Vec::with_capacity(beam_width);
        let mut scores = vec![0f32];
        let mut tokens = vec![1usize];
        let mut parents = Vec::with_capacity(beam_width);

        // 末尾 <eos> 步仅有一个合法目标，受限 log-softmax 恒为 0，可直接省略。
        for step in 0..seq_len {
            ensure!(!cancelled(), "cancelled or timed out");
            let width = tokens.len();

            let is_dual_modal =
                self.manifest.engram.mode == "dual_modal" || c.engram_mode == "dual_modal";
            let curr_syl = self.scratch.ids[step];
            self.scratch.hash_ids.clear();
            for (h, &t) in histories.iter().zip(&tokens) {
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

            let pointer_scalar = [step as i64];
            let mut inputs: Vec<(Cow<'_, str>, SessionInputValue<'_>)> =
                Vec::with_capacity(3 + 2 * kv_count);

            let aligned_step = &self.scratch.aligned_b1[step * hidden..(step + 1) * hidden];
            self.scratch.x_buf.clear();
            self.scratch.x_buf.reserve(width * hidden);
            for &t in &tokens {
                let tok_emb = &self.lm_head.weights[t * hidden..(t + 1) * hidden];
                for k in 0..hidden {
                    self.scratch.x_buf.push(tok_emb[k] + aligned_step[k]);
                }
            }
            inputs.push((
                Cow::Borrowed("x"),
                TensorRef::from_array_view(([width, 1, hidden], &self.scratch.x_buf[..]))?.into(),
            ));
            inputs.push((
                Cow::Borrowed("pointer"),
                TensorRef::from_array_view(([1usize, 1], &pointer_scalar[..]))?.into(),
            ));
            inputs.push((
                Cow::Borrowed("hashes"),
                TensorRef::from_array_view((
                    [width, 1, engram_cols],
                    &self.scratch.hash_ids[..],
                ))?
                .into(),
            ));
            for i in 0..kv_count {
                inputs.push((
                    Cow::Borrowed(self.cross_names[i].as_str()),
                    TensorRef::from_array_view((
                        [1usize, c.heads, cross_len, head_dim],
                        &self.scratch.cross_b1[i][..],
                    ))?
                    .into(),
                ));
                let past_val: SessionInputValue<'_> = if step == 0 {
                    Tensor::<f32>::new(
                        &ort::memory::Allocator::default(),
                        [width as i64, c.heads as i64, 0, head_dim as i64],
                    )?
                    .into()
                } else {
                    TensorRef::from_array_view((
                        [width, c.heads, step, head_dim],
                        &self.scratch.cache[i][..],
                    ))?
                    .into()
                };
                inputs.push((Cow::Borrowed(self.past_names[i].as_str()), past_val));
            }

            let result = self.decoder.run(inputs)?;
            if step < prefix_tokens.len() {
                let forced = prefix_tokens[step];
                parents.clear();
                parents.push(0);
                scores.clear();
                scores.push(0f32);
                tokens.clear();
                tokens.push(forced);
                histories[0].push(forced);
            } else {
                let fuzzy_step = fuzzy_unions
                    .as_ref()
                    .and_then(|u| u[step].as_deref());
                let exact_candidates = &self.legal_by_id[self.scratch.ids[step] as usize];
                let cand_count = fuzzy_step.map_or(exact_candidates.len(), |f| f.len());
                ensure!(cand_count > 0, "当前音节无合法汉字候选");

                self.scratch.next_cands.clear();
                self.scratch.next_cands.reserve(width * cand_count);
                let (_, hidden_out) = result["hidden"].try_extract_tensor::<f32>()?;
                for (parent, &parent_score) in scores.iter().enumerate() {
                    let h_row = &hidden_out[parent * hidden..(parent + 1) * hidden];
                    self.scratch.cand_logits.clear();
                    self.scratch.cand_logits.reserve(cand_count);
                    let mut max_v = f32::NEG_INFINITY;
                    if let Some(fcands) = fuzzy_step {
                        for &(t, _) in fcands {
                            let w_row = &self.lm_head.weights[t * hidden..(t + 1) * hidden];
                            let v = dot_f32(h_row, w_row) + self.lm_head.bias[t];
                            if v > max_v {
                                max_v = v;
                            }
                            self.scratch.cand_logits.push(v);
                        }
                    } else {
                        for &t in exact_candidates {
                            let w_row = &self.lm_head.weights[t * hidden..(t + 1) * hidden];
                            let v = dot_f32(h_row, w_row) + self.lm_head.bias[t];
                            if v > max_v {
                                max_v = v;
                            }
                            self.scratch.cand_logits.push(v);
                        }
                    }
                    let mut sum_exp = 0f32;
                    for &v in &self.scratch.cand_logits {
                        sum_exp += (v - max_v).exp();
                    }
                    let z = sum_exp.ln() + max_v;
                    let base = parent_score - z;
                    let step_fuzzy_pen = fuzzy_penalties
                        .and_then(|p| p.get(step).copied())
                        .unwrap_or(BEAM_FUZZY_SUBST_PENALTY);
                    if let Some(fcands) = fuzzy_step {
                        if let Some(plan) = bias {
                            let parent_hist = &histories[parent];
                            let parent_pot = plan.potential(parent_hist);
                            for (&(t, is_fuzzy_subst), &v) in
                                fcands.iter().zip(&self.scratch.cand_logits)
                            {
                                let delta = plan.potential_with_next(parent_hist, t) - parent_pot;
                                let pen = if is_fuzzy_subst { step_fuzzy_pen } else { 0.0 };
                                self.scratch
                                    .next_cands
                                    .push((base + v + delta - pen, parent, t));
                            }
                        } else {
                            for (&(t, is_fuzzy_subst), &v) in
                                fcands.iter().zip(&self.scratch.cand_logits)
                            {
                                let pen = if is_fuzzy_subst { step_fuzzy_pen } else { 0.0 };
                                self.scratch.next_cands.push((base + v - pen, parent, t));
                            }
                        }
                    } else if let Some(plan) = bias {
                        let parent_hist = &histories[parent];
                        let parent_pot = plan.potential(parent_hist);
                        for (&t, &v) in exact_candidates.iter().zip(&self.scratch.cand_logits) {
                            let delta = plan.potential_with_next(parent_hist, t) - parent_pot;
                            self.scratch.next_cands.push((base + v + delta, parent, t));
                        }
                    } else {
                        for (&t, &v) in exact_candidates.iter().zip(&self.scratch.cand_logits) {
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
                    if prune_gap > 0.0 && unpruned > 1 {
                        let best_score = self.scratch.next_cands[0].0;
                        let floor = best_score - prune_gap;
                        let mut kept_n = 1usize;
                        while kept_n < unpruned && self.scratch.next_cands[kept_n].0 >= floor {
                            kept_n += 1;
                        }
                        beam_steps_pruned += (unpruned - kept_n) as u64;
                        self.scratch.next_cands.truncate(kept_n);
                    }
                }

                parents.clear();
                scores.clear();
                tokens.clear();
                next_histories.clear();
                for &(score, p, t) in &self.scratch.next_cands {
                    parents.push(p);
                    scores.push(score);
                    tokens.push(t);
                    let mut h = Vec::with_capacity(seq_len);
                    h.extend_from_slice(&histories[p]);
                    h.push(t);
                    next_histories.push(h);
                }
                std::mem::swap(&mut histories, &mut next_histories);
            }

            if step + 1 < seq_len {
                let row_stride = c.heads * (step + 1) * head_dim;
                for (i, pname) in self.present_names.iter().enumerate() {
                    let (_, pdata) = result[pname.as_str()].try_extract_tensor::<f32>()?;
                    gather_rows(pdata, row_stride, &parents, &mut self.scratch.cache[i]);
                }
            }
        }

        let hypotheses = histories
            .iter()
            .zip(scores)
            .map(|(h, score)| Hypothesis {
                text: h
                    .iter()
                    .filter(|&&t| t >= 4)
                    .map(|&t| self.manifest.tokens[t].as_str())
                    .collect(),
                score,
                path_index: 0,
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

    pub fn beam_prune_gap(&self) -> f32 {
        self.beam_prune_gap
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
        self.scratch = Scratch::new(
            clamped,
            c.decoder_layers,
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

