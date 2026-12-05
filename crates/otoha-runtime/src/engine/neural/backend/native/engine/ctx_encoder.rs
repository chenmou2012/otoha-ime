//! 原生增量因果前文编码器（`NativeContextEncoder`）。
//!
//! 许可证：GPL-3.0-or-later

use super::{LN_EPS, LayerNormParams, append_heads_inplace, idx_suffix, split_kv_heads};
use crate::{
    engine::neural::backend::native::{
        onnx_loader::{QLinear, RawQLinear, parse_onnx_model},
        ops::{
            GemmScratch, apply_rope_vec, layer_norm_rows, mul_sigmoid_strided_inplace,
            sdpa_causal_multihead, with_int8_gemm_executor,
        },
        pool::HybridSpinPool,
        safetensors::{SafeTensorsFile, build_rope_tables},
    },
    package::manifest::ContextSpec,
};
use anyhow::{Context, Result, ensure};
use pulp::Arch;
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
                ensure!(gu_out.is_multiple_of(2), "{pfx}.ffn.gate_up 输出维度必须为偶数");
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

    pub(crate) fn from_onnx_bytes(
        bytes: &[u8],
        spec: &ContextSpec,
        base_hidden: usize,
        base_heads: usize,
        num_shards: usize,
    ) -> Result<Self> {
        with_int8_gemm_executor(|exec| {
            let gemm = GemmScratch::new();
            let g = parse_onnx_model(bytes).context("解析 context_encoder.onnx 失败")?;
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

        let cos_t = g
            .initializers
            .get("rope_cos")
            .context("context_encoder.onnx 缺少 rope_cos")?;
        ensure!(
            cos_t.dims.len() == 2 && cos_t.dims[1] == ctx_hd / 2,
            "context_encoder rope_cos 形状非法"
        );
        let rope_max_pos = cos_t.dims[0];
        let rope_cos = cos_t.to_f32_vec()?;
        let rope_sin = g.get_f32("rope_sin", &[rope_max_pos, ctx_hd / 2])?;

        let extra_t = g
            .initializers
            .get("ctx_enc.extra_embedding.weight")
            .context("context_encoder.onnx 缺少 ctx_enc.extra_embedding.weight")?;
        ensure!(
            extra_t.dims.len() == 2 && extra_t.dims[1] == ctx_hidden,
            "extra_embedding 形状非法"
        );
        let extra_vocab = extra_t.dims[0];
        ensure!(extra_vocab > 0, "context_encoder extra_embedding 词表不能为空");
        let extra_embedding = extra_t.to_f32_vec()?;

        let in_proj = if base_hidden != ctx_hidden {
            Some(g.get_qlinear(
                "/in_proj/MatMul_quant",
                base_hidden,
                ctx_hidden,
                None,
                exec,
                num_shards,
            )?)
        } else {
            None
        };

        let mut blocks = Vec::with_capacity(spec.ctx_layers);
        let mut max_ffn = 0usize;
        for i in 0..spec.ctx_layers {
            let s = idx_suffix(i);
            let pfx = format!("ctx_enc.blocks.{i}");
            let gu_bias_name = format!("{pfx}.ffn.gate_up.bias");
            let gu_bias_t = g
                .initializers
                .get(&gu_bias_name)
                .with_context(|| format!("缺少 {gu_bias_name}"))?;
            ensure!(gu_bias_t.dims.len() == 1 && gu_bias_t.dims[0] % 2 == 0);
            let ffn_dim = gu_bias_t.dims[0] / 2;
            max_ffn = max_ffn.max(ffn_dim);

            let qkv_raw = g.get_raw_qlinear(
                &format!("/qkv{s}/MatMul_quant"),
                ctx_hidden,
                3 * ctx_hidden,
                Some(&format!("{pfx}.qkv.bias")),
            )?;
            let gate_raw = g.get_raw_qlinear(
                &format!("/gate{s}/MatMul_quant"),
                ctx_hidden,
                ctx_hidden,
                None,
            )?;
            let qkv_gate =
                RawQLinear::fuse_vertical(qkv_raw, gate_raw)?.into_packed(exec, num_shards)?;

            blocks.push(CtxBlock {
                norm1: LayerNormParams::load(&g, &format!("{pfx}.norm1"), ctx_hidden)?,
                qkv_gate,
                out: g.get_qlinear(
                    &format!("/out{s}/MatMul_quant"),
                    ctx_hidden,
                    ctx_hidden,
                    Some(&format!("{pfx}.out.bias")),
                    exec,
                    num_shards,
                )?,
                norm2: LayerNormParams::load(&g, &format!("{pfx}.norm2"), ctx_hidden)?,
                ffn_gate_up: g.get_qlinear(
                    &format!("/ffn/gate_up{s}/MatMul_quant"),
                    ctx_hidden,
                    2 * ffn_dim,
                    Some(&gu_bias_name),
                    exec,
                    num_shards,
                )?,
                ffn_down: g.get_qlinear(
                    &format!("/ffn/down{s}/MatMul_quant"),
                    ffn_dim,
                    ctx_hidden,
                    Some(&format!("{pfx}.ffn.down.bias")),
                    exec,
                    num_shards,
                )?,
                ffn_dim,
            });
        }
        let final_norm = LayerNormParams::load(&g, "ctx_enc.final_norm", ctx_hidden)?;

        let mut enc_kv_projs = Vec::with_capacity(spec.enc_ctx_layers.len());
        for &l in &spec.enc_ctx_layers {
            enc_kv_projs.push(g.get_qlinear(
                &format!("/enc_kv_projs.{l}/MatMul_quant"),
                ctx_hidden,
                2 * base_hidden,
                Some(&format!("enc_kv_projs.{l}.bias")),
                exec,
                num_shards,
            )?);
        }
        let mut dec_kv_projs = Vec::with_capacity(spec.dec_ctx_layers.len());
        for &l in &spec.dec_ctx_layers {
            dec_kv_projs.push(g.get_qlinear(
                &format!("/dec_kv_projs.{l}/MatMul_quant"),
                ctx_hidden,
                2 * base_hidden,
                Some(&format!("dec_kv_projs.{l}.bias")),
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
            norm_eps: LN_EPS,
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
            x_buf: Vec::with_capacity(max_len * ctx_hidden),
            h_buf: Vec::with_capacity(max_len * ctx_hidden),
            qkv_gate_buf: Vec::with_capacity(max_len * 4 * ctx_hidden),
            q_heads_buf: Vec::with_capacity(max_len * ctx_hidden),
            attn_out_buf: Vec::with_capacity(max_len * ctx_hidden),
            ffn_gu_buf: Vec::with_capacity(max_len * 2 * max_ffn),
            ffn_act_buf: Vec::with_capacity(max_len * max_ffn),
            kv_tmp_k: Vec::with_capacity(max_len * ctx_hidden),
            kv_tmp_v: Vec::with_capacity(max_len * ctx_hidden),
            scores_buf: vec![0.0f32; max_len + 16],
            kv_proj_out: Vec::with_capacity(max_len * 2 * base_hidden),
            gemm,
        })
        })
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

        // final_norm -> 各注入层 KV 投影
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

