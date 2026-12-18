//! 原生增量因果前文编码器（`NativeContextEncoder`）。
//!
//! 许可证：GPL-3.0-or-later

use super::{LN_EPS, LayerNormParams, append_heads_inplace, split_kv_heads};
use crate::{
    engine::neural::backend::native::{
        ops::{
            GemmScratch, apply_rope_vec, layer_norm_rows, mul_sigmoid_strided_inplace,
            sdpa_causal_multihead, with_int8_gemm_executor,
        },
        pool::HybridSpinPool,
        sae_patch::SaePatchSet,
        safetensors::{SafeTensorsFile, build_rope_tables},
        weights::{QLinear, RawQLinear},
    },
    package::manifest::ContextSpec,
};
use anyhow::{Context, Result, ensure};
use pulp::Arch;
use std::sync::Arc;
use zeroize::Zeroize;

struct CtxBlock {
    norm1: LayerNormParams,
    /// 纵向融合的 `qkv (3H) + gate (H)` 线性投影（输出宽度 `4H`）。
    qkv_gate: QLinear,
    out: QLinear,
    norm2: LayerNormParams,
    ffn_gate_up: QLinear,
    ffn_down: QLinear,
    ffn_dim: usize,
}

/// 纯 Rust 增量因果前文编码器（对应 `context_encoder.onnx`）。
pub(crate) struct NativeContextEncoder {
    ctx_layers: usize,
    ctx_hidden: usize,
    ctx_heads: usize,
    ctx_hd: usize,
    base_hidden: usize,
    base_heads: usize,
    base_hd: usize,
    norm_eps: f32,
    base_vocab_size: i64,
    extra_vocab: usize,
    rope_cos: Vec<f32>,
    rope_sin: Vec<f32>,
    rope_max_pos: usize,
    extra_embedding: Vec<f32>,
    in_proj: Option<QLinear>,
    blocks: Vec<CtxBlock>,
    final_norm: LayerNormParams,
    enc_kv_projs: Vec<QLinear>,
    dec_kv_projs: Vec<QLinear>,
    sae_patch: Option<Arc<SaePatchSet>>,
    // 复用的临时工作缓冲，避免增量编码时堆分配。
    x_buf: Vec<f32>,
    h_buf: Vec<f32>,
    qkv_gate_buf: Vec<f32>,
    q_heads_buf: Vec<f32>,
    attn_out_buf: Vec<f32>,
    ffn_gu_buf: Vec<f32>,
    ffn_act_buf: Vec<f32>,
    kv_tmp_k: Vec<f32>,
    kv_tmp_v: Vec<f32>,
    scores_buf: Vec<f32>,
    kv_proj_out: Vec<f32>,
    gemm: GemmScratch,
}

impl NativeContextEncoder {
    /// 从 OMP v2.0 单文件 `weights.safetensors` 直接构造原生增量因果前文编码器（零 ONNX 依赖）。
    pub(crate) fn from_safetensors(
        st: &SafeTensorsFile<'_>,
        spec: &ContextSpec,
        base_hidden: usize,
        base_heads: usize,
        rope_base: f32,
        norm_eps: f32,
        num_shards: usize,
    ) -> Result<Self> {
        with_int8_gemm_executor(|exec| {
            let gemm = GemmScratch::new();
            let norm_eps = if norm_eps.is_finite() && norm_eps > 0.0 {
                norm_eps
            } else {
                LN_EPS
            };
            let ctx_hidden = spec.ctx_hidden;
            let ctx_heads = spec.ctx_heads;
            ensure!(
                ctx_heads > 0 && ctx_hidden.is_multiple_of(ctx_heads),
                "前文编码器维度非法"
            );
            let ctx_hd = ctx_hidden / ctx_heads;
            ensure!(
                ctx_hd >= 2 && ctx_hd.is_multiple_of(2) && ctx_hd <= 128,
                "前文编码器单头维度必须为 2..=128 的偶数（实际 {ctx_hd}）"
            );
            ensure!(
                base_heads > 0 && base_hidden.is_multiple_of(base_heads),
                "基座注意力头维度非法"
            );
            let base_hd = base_hidden / base_heads;
            ensure!(
                base_hd > 0 && base_hd <= 128,
                "基座注意力单头维度超出范围（实际 {base_hd}）"
            );

            let rope_max_pos = spec.max_ctx_len + 1;
            let (rope_cos, rope_sin) = build_rope_tables(ctx_hd, rope_base, rope_max_pos);

            let extra_t = st
                .get("ctx_cenc.extra_embed")
                .context("SafeTensors 缺少 ctx_cenc.extra_embed")?;
            ensure!(
                extra_t.shape.len() == 2 && extra_t.shape[1] == ctx_hidden,
                "ctx_cenc.extra_embed 形状非法：{:?}",
                extra_t.shape
            );
            let extra_vocab = extra_t.shape[0];
            ensure!(extra_vocab > 0, "ctx_cenc.extra_embed 词表不能为空");
            let extra_embedding = st.get_f32("ctx_cenc.extra_embed", &[extra_vocab, ctx_hidden])?;

            let in_proj = if base_hidden != ctx_hidden || st.has_linear("ctx_cenc.in_proj") {
                Some(st.get_qlinear("ctx_cenc.in_proj", base_hidden, ctx_hidden, exec, num_shards)?)
            } else {
                None
            };

            let mut blocks = Vec::with_capacity(spec.ctx_layers);
            let mut max_ffn = 0usize;
            for i in 0..spec.ctx_layers {
                let pfx = format!("ctx_cenc.layers.{i}");
                let gu_out = st.linear_out_dim(&format!("{pfx}.ffn.gate_up"))?;
                ensure!(
                    gu_out > 0 && gu_out.is_multiple_of(2),
                    "{pfx}.ffn.gate_up 输出维度必须为正偶数"
                );
                let ffn_dim = gu_out / 2;
                max_ffn = max_ffn.max(ffn_dim);

                let qkv_raw = st.get_raw_qlinear(
                    &format!("{pfx}.attn.qkv"),
                    ctx_hidden,
                    3 * ctx_hidden,
                )?;
                let gate_raw = st.get_raw_qlinear(
                    &format!("{pfx}.attn.gate"),
                    ctx_hidden,
                    ctx_hidden,
                )?;
                let qkv_gate =
                    RawQLinear::fuse_vertical(qkv_raw, gate_raw)?.into_packed(exec, num_shards)?;

                blocks.push(CtxBlock {
                    norm1: LayerNormParams::load_st(st, &format!("{pfx}.norm1"), ctx_hidden)?,
                    qkv_gate,
                    out: st.get_qlinear(
                        &format!("{pfx}.attn.out"),
                        ctx_hidden,
                        ctx_hidden,
                        exec,
                        num_shards,
                    )?,
                    norm2: LayerNormParams::load_st(st, &format!("{pfx}.norm2"), ctx_hidden)?,
                    ffn_gate_up: st.get_qlinear(
                        &format!("{pfx}.ffn.gate_up"),
                        ctx_hidden,
                        2 * ffn_dim,
                        exec,
                        num_shards,
                    )?,
                    ffn_down: st.get_qlinear(
                        &format!("{pfx}.ffn.down"),
                        ffn_dim,
                        ctx_hidden,
                        exec,
                        num_shards,
                    )?,
                    ffn_dim,
                });
            }
            let final_norm = LayerNormParams::load_st(st, "ctx_cenc.final_norm", ctx_hidden)?;

            let mut enc_kv_projs = Vec::with_capacity(spec.enc_ctx_layers.len());
            for &l in &spec.enc_ctx_layers {
                enc_kv_projs.push(st.get_qlinear(
                    &format!("ctx_cenc.enc_kv_projs.{l}"),
                    ctx_hidden,
                    2 * base_hidden,
                    exec,
                    num_shards,
                )?);
            }
            let mut dec_kv_projs = Vec::with_capacity(spec.dec_ctx_layers.len());
            let has_shared_dec_kv = st.has_linear("ctx_cenc.shared_dec_kv_proj");
            for &l in &spec.dec_ctx_layers {
                let pfx = if has_shared_dec_kv && !st.has_linear(&format!("ctx_cenc.dec_kv_projs.{l}")) {
                    "ctx_cenc.shared_dec_kv_proj".to_owned()
                } else {
                    format!("ctx_cenc.dec_kv_projs.{l}")
                };
                dec_kv_projs.push(st.get_qlinear(
                    &pfx,
                    ctx_hidden,
                    2 * base_hidden,
                    exec,
                    num_shards,
                )?);
            }

            let max_len = spec.max_ctx_len;
            Ok(Self {
                ctx_layers: spec.ctx_layers,
                ctx_hidden,
                ctx_heads,
                ctx_hd,
                base_hidden,
                base_heads,
                base_hd,
                norm_eps,
                base_vocab_size: spec.base_vocab_size as i64,
                extra_vocab,
                rope_cos,
                rope_sin,
                rope_max_pos,
                extra_embedding,
                in_proj,
                blocks,
                final_norm,
                enc_kv_projs,
                dec_kv_projs,
                sae_patch: None,
                x_buf: Vec::with_capacity(max_len * ctx_hidden),
                h_buf: Vec::with_capacity(max_len * ctx_hidden),
                qkv_gate_buf: Vec::with_capacity(max_len * 4 * ctx_hidden),
                q_heads_buf: Vec::with_capacity(max_len * ctx_hidden),
                attn_out_buf: Vec::with_capacity(max_len * ctx_hidden),
                ffn_gu_buf: Vec::with_capacity(max_len * 2 * max_ffn),
                ffn_act_buf: Vec::with_capacity(max_len * max_ffn),
                kv_tmp_k: Vec::with_capacity(max_len * ctx_hidden),
                kv_tmp_v: Vec::with_capacity(max_len * ctx_hidden),
                scores_buf: vec![0.0f32; max_len + 1],
                kv_proj_out: Vec::with_capacity(max_len * 2 * base_hidden),
                gemm,
            })
        })
    }

    pub(crate) fn set_sae_patch(&mut self, patch: Option<Arc<SaePatchSet>>) {
        self.sae_patch = patch;
    }

    pub(crate) fn clear_scratch_zeroize(&mut self) {
        self.x_buf.zeroize();
        self.h_buf.zeroize();
        self.qkv_gate_buf.zeroize();
        self.q_heads_buf.zeroize();
        self.attn_out_buf.zeroize();
        self.ffn_gu_buf.zeroize();
        self.ffn_act_buf.zeroize();
        self.kv_tmp_k.zeroize();
        self.kv_tmp_v.zeroize();
        self.scores_buf.zeroize();
        self.kv_proj_out.zeroize();
        self.gemm.zeroize_buffers();
    }

    /// 执行增量因果前文编码：直接就地追加 `slot_self_kv` 并返回各注入层新增 KV。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_incremental(
        &mut self,
        arch: Arch,
        pool: Option<&HybridSpinPool>,
        new_ctx_base_emb: &[f32],
        new_ctx_ids: &[i64],
        past_len: usize,
        slot_self_kv: &mut [Vec<f32>],
        kv_scratch: &mut Vec<f32>,
        new_enc_kvs: &mut [Vec<f32>],
        new_dec_kvs: &mut [Vec<f32>],
    ) -> Result<()> {
        let delta_len = new_ctx_ids.len();
        let total_len = past_len + delta_len;
        ensure!(
            total_len <= self.rope_max_pos,
            "前文长度 {total_len} 超出 RoPE 表上限 {}",
            self.rope_max_pos
        );
        let h_dim = self.ctx_hidden;
        let heads = self.ctx_heads;
        let hd = self.ctx_hd;
        let half = hd / 2;
        let scale = (hd as f32).powf(-0.5);

        self.x_buf.resize(delta_len * h_dim, 0.0);
        if let Some(ref in_proj) = self.in_proj {
            in_proj.forward(
                arch,
                pool,
                &mut self.gemm,
                new_ctx_base_emb,
                delta_len,
                &mut self.x_buf,
            );
        } else {
            self.x_buf.copy_from_slice(new_ctx_base_emb);
        }
        for (pos, &tid) in new_ctx_ids.iter().enumerate() {
            if tid >= self.base_vocab_size {
                let extra_idx = ((tid - self.base_vocab_size) as usize).min(self.extra_vocab - 1);
                let src = &self.extra_embedding[extra_idx * h_dim..(extra_idx + 1) * h_dim];
                self.x_buf[pos * h_dim..(pos + 1) * h_dim].copy_from_slice(src);
            }
        }

        self.h_buf.resize(delta_len * h_dim, 0.0);
        self.qkv_gate_buf.resize(delta_len * 4 * h_dim, 0.0);
        self.attn_out_buf.resize(delta_len * h_dim, 0.0);
        self.kv_tmp_k.resize(heads * delta_len * hd, 0.0);
        self.kv_tmp_v.resize(heads * delta_len * hd, 0.0);
        if self.scores_buf.len() < total_len {
            self.scores_buf.resize(total_len, 0.0);
        }

        for i in 0..self.ctx_layers {
            let blk = &self.blocks[i];
            blk.qkv_gate.forward_after_layernorm(
                arch,
                pool,
                &mut self.gemm,
                &self.x_buf,
                &blk.norm1.weight,
                &blk.norm1.bias,
                self.norm_eps,
                delta_len,
                &mut self.qkv_gate_buf,
            );

            // 将 Q/K/V 拆分为按头布局并在新增位置施加 RoPE，随后拼接至会话自注意力 KV。
            self.q_heads_buf.resize(heads * delta_len * hd, 0.0);
            for t in 0..delta_len {
                let row = &self.qkv_gate_buf[t * 4 * h_dim..(t + 1) * 4 * h_dim];
                let cos_r = &self.rope_cos[(past_len + t) * half..(past_len + t + 1) * half];
                let sin_r = &self.rope_sin[(past_len + t) * half..(past_len + t + 1) * half];
                for head in 0..heads {
                    let q_dst = &mut self.q_heads_buf
                        [(head * delta_len + t) * hd..(head * delta_len + t + 1) * hd];
                    q_dst.copy_from_slice(&row[head * hd..(head + 1) * hd]);
                    apply_rope_vec(q_dst, cos_r, sin_r);

                    let k_dst = &mut self.kv_tmp_k
                        [(head * delta_len + t) * hd..(head * delta_len + t + 1) * hd];
                    k_dst.copy_from_slice(&row[h_dim + head * hd..h_dim + (head + 1) * hd]);
                    apply_rope_vec(k_dst, cos_r, sin_r);

                    let v_dst = &mut self.kv_tmp_v
                        [(head * delta_len + t) * hd..(head * delta_len + t + 1) * hd];
                    v_dst.copy_from_slice(&row[2 * h_dim + head * hd..2 * h_dim + (head + 1) * hd]);
                }
            }

            append_heads_inplace(
                &mut slot_self_kv[2 * i],
                past_len,
                &self.kv_tmp_k,
                delta_len,
                heads,
                hd,
                kv_scratch,
            );
            append_heads_inplace(
                &mut slot_self_kv[2 * i + 1],
                past_len,
                &self.kv_tmp_v,
                delta_len,
                heads,
                hd,
                kv_scratch,
            );

            let k_full = &slot_self_kv[2 * i];
            let v_full = &slot_self_kv[2 * i + 1];
            sdpa_causal_multihead(
                arch,
                &self.q_heads_buf,
                k_full,
                v_full,
                heads,
                past_len,
                delta_len,
                hd,
                scale,
                &mut self.scores_buf,
                &mut self.attn_out_buf,
            );

            mul_sigmoid_strided_inplace(
                arch,
                &mut self.attn_out_buf,
                &self.qkv_gate_buf,
                delta_len,
                h_dim,
                4 * h_dim,
                3 * h_dim,
            );
            blk.out.forward_add(
                arch,
                pool,
                &mut self.gemm,
                &self.attn_out_buf,
                delta_len,
                &mut self.x_buf,
            );

            self.ffn_gu_buf.resize(delta_len * 2 * blk.ffn_dim, 0.0);
            self.ffn_act_buf.resize(delta_len * blk.ffn_dim, 0.0);
            blk.ffn_gate_up.forward_swiglu_after_layernorm(
                arch,
                pool,
                &mut self.gemm,
                &self.x_buf,
                &blk.norm2.weight,
                &blk.norm2.bias,
                self.norm_eps,
                delta_len,
                blk.ffn_dim,
                &mut self.ffn_gu_buf,
                &mut self.ffn_act_buf,
            );
            blk.ffn_down.forward_add(
                arch,
                pool,
                &mut self.gemm,
                &self.ffn_act_buf,
                delta_len,
                &mut self.x_buf,
            );
        }

        // final_norm -> 可选 SAE ctx_enc_last 补丁 -> 各注入层 KV 投影
        layer_norm_rows(
            arch,
            &self.x_buf,
            &self.final_norm.weight,
            &self.final_norm.bias,
            delta_len,
            h_dim,
            self.norm_eps,
            &mut self.h_buf,
        );
        if let Some(patch) = self
            .sae_patch
            .as_deref()
            .and_then(|p| p.ctx_enc_last.as_ref())
        {
            patch.apply_rows_inplace(&mut self.h_buf, delta_len);
        }

        let bh = self.base_hidden;
        let b_heads = self.base_heads;
        let b_hd = self.base_hd;
        self.kv_proj_out.resize(delta_len * 2 * bh, 0.0);
        for (idx, proj) in self.enc_kv_projs.iter().enumerate() {
            proj.forward(
                arch,
                pool,
                &mut self.gemm,
                &self.h_buf,
                delta_len,
                &mut self.kv_proj_out,
            );
            let (k_part, v_part) = new_enc_kvs[2 * idx..2 * idx + 2].split_at_mut(1);
            split_kv_heads(
                &self.kv_proj_out,
                delta_len,
                b_heads,
                b_hd,
                &mut k_part[0],
                &mut v_part[0],
            );
        }
        for (idx, proj) in self.dec_kv_projs.iter().enumerate() {
            proj.forward(
                arch,
                pool,
                &mut self.gemm,
                &self.h_buf,
                delta_len,
                &mut self.kv_proj_out,
            );
            let (k_part, v_part) = new_dec_kvs[2 * idx..2 * idx + 2].split_at_mut(1);
            split_kv_heads(
                &self.kv_proj_out,
                delta_len,
                b_heads,
                b_hd,
                &mut k_part[0],
                &mut v_part[0],
            );
        }
        Ok(())
    }
}

impl Drop for NativeContextEncoder {
    fn drop(&mut self) {
        self.clear_scratch_zeroize();
    }
}

