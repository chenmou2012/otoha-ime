//! 原生拼音编码器（`NativeEncoder`）与原地 KV 缓存增量解码器（`NativeDecoder`）。
//!
//! 许可证：GPL-3.0-or-later

use super::{CtxInjector, LN_EPS, LayerNormParams, RMS_EPS, idx_suffix};
use crate::{
    engine::neural::{
        backend::native::{
            onnx_loader::{EngramTable, QLinear, RawQLinear, parse_onnx_model},
            ops::{
                GemmScratch, apply_rope_vec, blend_v_residual_heads, depthwise_conv1d_silu,
                fused_dual_engram_gate_add_rows, fused_engram_gate_add_rows, gather_engram_row_into,
                glu_rows, layer_norm_rows, mul_sigmoid_strided_inplace, sdpa_decoder_ca_all_heads,
                sdpa_decoder_self_all_heads, sdpa_multihead_shared_kv, sigmoid,
                unit_rms_norm_inplace, weighted_sum_layers_simd, with_int8_gemm_executor,
            },
            pool::HybridSpinPool,
            safetensors::{SafeTensorsFile, build_rope_tables},
        },
        profile::{self, ProfileBucket},
    },
    package::manifest::{ContextSpec, EncoderEngramSpec, EngramSpec, ModelConfig},
};
use anyhow::{Context, Result, ensure};
use pulp::Arch;
use std::collections::HashMap;
use zeroize::Zeroize;

struct EncoderConv {
    norm: LayerNormParams,
    up: QLinear,
    depthwise_w: Vec<f32>,
    depthwise_b: Vec<f32>,
    down: QLinear,
    kernel: usize,
}

struct EncoderBlock {
    norm1: LayerNormParams,
    /// 若含门控则为纵向融合的 `qkv+gate (4H)`，否则为 `qkv (3H)`。
    qkv_gate: QLinear,
    has_gate: bool,
    v_res_alpha: Option<Vec<f32>>,
    out: QLinear,
    conv: Option<EncoderConv>,
    norm2: LayerNormParams,
    ffn_gate_up: QLinear,
    ffn_down: QLinear,
    ffn_dim: usize,
    ctx_inj: Option<(usize, CtxInjector)>,
}

struct NativeEncoderEngram {
    inject_layer: usize,
    embedding: EngramTable,
    table_rows: usize,
    head_dim: usize,
    heads: usize,
    num_windows: usize,
    branch_dim: usize,
    /// 纵向融合的各窗口 `key + value` 投影（输出宽度 `2H`）。
    kv: Vec<QLinear>,
    query_norms: Vec<Vec<f32>>,
    key_norms: Vec<Vec<f32>>,
}

struct EncoderLayerMix {
    aligned_weights: Vec<f32>,
    decoder_weights: Vec<Vec<f32>>,
}

/// 编码器复用输出缓冲区（`aligned_proj` + 各解码器层跨注意力 `cross_k/v`）。
pub(crate) struct NativeEncoderOutput {
    pub(crate) aligned_proj: Vec<f32>,
    pub(crate) cross_k: Vec<Vec<f32>>,
    pub(crate) cross_v: Vec<Vec<f32>>,
}

impl NativeEncoderOutput {
    pub(crate) fn new(n_dec: usize, max_len: usize, hidden: usize) -> Self {
        Self {
            aligned_proj: Vec::with_capacity((max_len + 1) * hidden),
            cross_k: (0..n_dec)
                .map(|_| Vec::with_capacity((max_len + 1) * hidden))
                .collect(),
            cross_v: (0..n_dec)
                .map(|_| Vec::with_capacity((max_len + 1) * hidden))
                .collect(),
        }
    }
}

/// 纯 Rust 拼音编码器（对应 `encoder.onnx`）。
pub(crate) struct NativeEncoder {
    hidden: usize,
    heads: usize,
    hd: usize,
    qk_norm: bool,
    norm_eps: f32,
    rms_eps: f32,
    n_enc: usize,
    n_dec: usize,
    rope_cos: Vec<f32>,
    rope_sin: Vec<f32>,
    rope_max_pos: usize,
    syllable_embedding: Vec<f32>,
    syllables: usize,
    /// 已离线折叠 `sigmoid(source_gate)` 的源端对齐投影。
    source_in: QLinear,
    encoder_norm: LayerNormParams,
    engram: Option<NativeEncoderEngram>,
    blocks: Vec<EncoderBlock>,
    layer_mix: Option<EncoderLayerMix>,
    cross_kv_projs: Vec<QLinear>,
    // 复用的工作缓冲，避免推理路径堆分配。
    x_buf: Vec<f32>,
    h_buf: Vec<f32>,
    qkv_gate_buf: Vec<f32>,
    q_heads: Vec<f32>,
    k_heads: Vec<f32>,
    v_heads: Vec<f32>,
    v0_heads: Vec<f32>,
    attn_out: Vec<f32>,
    proj_buf: Vec<f32>,
    conv_up_buf: Vec<f32>,
    conv_glu_buf: Vec<f32>,
    conv_dw_buf: Vec<f32>,
    ffn_gu_buf: Vec<f32>,
    ffn_act_buf: Vec<f32>,
    layer_outs: Vec<Vec<f32>>,
    mix_buf: Vec<f32>,
    kv_buf: Vec<f32>,
    scores_buf: Vec<f32>,
    engram_mem: Vec<f32>,
    engram_kv: Vec<f32>,
    engram_x_orig: Vec<f32>,
    gemm: GemmScratch,
}

impl NativeEncoder {
    /// 从 OMP v2.0 单文件 `weights.safetensors` 直接构造原生拼音编码器（零 ONNX 依赖）。
    pub(crate) fn from_safetensors(
        st: &SafeTensorsFile<'_>,
        cfg: &ModelConfig,
        enc_engram: Option<&EncoderEngramSpec>,
        ctx_spec: Option<&ContextSpec>,
        num_shards: usize,
    ) -> Result<Self> {
        with_int8_gemm_executor(|exec| {
            let gemm = GemmScratch::new();
            let hidden = cfg.hidden;
            let heads = cfg.heads;
            ensure!(heads > 0 && hidden.is_multiple_of(heads), "encoder hidden/heads 维度非法");
            let hd = hidden / heads;
            ensure!(
                hd >= 2 && hd.is_multiple_of(2) && hd <= 128,
                "原生编码器单头维度必须为 2..=128 的偶数（实际 {hd}）"
            );
            let n_enc = cfg.encoder_layers;
            let n_dec = cfg.decoder_layers;
            ensure!(n_enc <= 32, "原生编码器当前最多支持 32 层（实际 {n_enc} 层）");
            let norm_eps = if cfg.norm_eps.is_finite() && cfg.norm_eps > 0.0 {
                cfg.norm_eps
            } else {
                LN_EPS
            };
            let rms_eps = if cfg.rms_eps.is_finite() && cfg.rms_eps > 0.0 {
                cfg.rms_eps
            } else {
                RMS_EPS
            };

            let rope_max_pos = cfg.max_length + 1;
            let (rope_cos, rope_sin) = build_rope_tables(hd, cfg.rope_base, rope_max_pos);

            let syllable_embedding = st.get_f32("enc.embed.weight", &[cfg.syllables, hidden])?;
            let mut source_in = st.get_qlinear("enc.source_in", hidden, hidden, exec, num_shards)?;
            if let Some(gate_raw) = st.get_opt_f32("enc.source_gate", &[hidden])? {
                let sig: Vec<f32> = gate_raw.into_iter().map(sigmoid).collect();
                source_in.fold_output_gate(&sig)?;
            }
            let encoder_norm = LayerNormParams::load_st(st, "enc.final_norm", hidden)?;

            let engram = if let Some(ee) = enc_engram {
                ensure!(cfg.encoder_engram_layer >= 0, "encoder_engram_layer 非法");
                let embedding = st.get_engram_table("enc.engram.table")?;
                let table_rows = embedding.rows();
                let head_dim = embedding.head_dim();
                let num_windows = ee.windows.len();
                let branch_dim = ee.heads * head_dim;
                let mut kv = Vec::with_capacity(num_windows);
                let mut query_norms = Vec::with_capacity(num_windows);
                let mut key_norms = Vec::with_capacity(num_windows);
                for w in 0..num_windows {
                    let k_raw =
                        st.get_raw_qlinear(&format!("enc.engram.keys.{w}"), branch_dim, hidden)?;
                    let v_raw =
                        st.get_raw_qlinear(&format!("enc.engram.values.{w}"), branch_dim, hidden)?;
                    kv.push(
                        RawQLinear::fuse_vertical(k_raw, v_raw)?.into_packed(exec, num_shards)?,
                    );
                    query_norms.push(
                        st.get_f32(&format!("enc.engram.query_norms.{w}.weight"), &[hidden])?,
                    );
                    key_norms
                        .push(st.get_f32(&format!("enc.engram.key_norms.{w}.weight"), &[hidden])?);
                }
                Some(NativeEncoderEngram {
                    inject_layer: cfg.encoder_engram_layer as usize,
                    embedding,
                    table_rows,
                    head_dim,
                    heads: ee.heads,
                    num_windows,
                    branch_dim,
                    kv,
                    query_norms,
                    key_norms,
                })
            } else {
                None
            };

            let mut enc_ctx_idx_map: HashMap<usize, usize> = HashMap::new();
            if let Some(cs) = ctx_spec {
                for (idx, &l) in cs.enc_ctx_layers.iter().enumerate() {
                    enc_ctx_idx_map.insert(l, idx);
                }
            }

            let mut blocks = Vec::with_capacity(n_enc);
            let mut max_ffn = 0usize;
            for i in 0..n_enc {
                let pfx = format!("enc.layers.{i}");
                let v_res_alpha = st.get_opt_f32(&format!("{pfx}.attn.v_res_alpha"), &[heads])?;
                let has_gate = st.has_linear(&format!("{pfx}.attn.gate"));
                let qkv_raw = st.get_raw_qlinear(&format!("{pfx}.attn.qkv"), hidden, 3 * hidden)?;
                let qkv_gate = if has_gate {
                    let gate_raw =
                        st.get_raw_qlinear(&format!("{pfx}.attn.gate"), hidden, hidden)?;
                    RawQLinear::fuse_vertical(qkv_raw, gate_raw)?.into_packed(exec, num_shards)?
                } else {
                    qkv_raw.into_packed(exec, num_shards)?
                };
                let conv = if cfg.encoder_conv_kernel > 0 {
                    let k = cfg.encoder_conv_kernel;
                    let cpfx = format!("{pfx}.conv");
                    let dw_kh = st.get_f32(&format!("{cpfx}.dw.weight"), &[k, hidden])?;
                    let db = st.get_f32(&format!("{cpfx}.dw.bias"), &[hidden])?;
                    Some(EncoderConv {
                        norm: LayerNormParams::load_st(st, &format!("{cpfx}.norm"), hidden)?,
                        up: st.get_qlinear(
                            &format!("{cpfx}.up"),
                            hidden,
                            2 * hidden,
                            exec,
                            num_shards,
                        )?,
                        depthwise_w: dw_kh,
                        depthwise_b: db,
                        down: st.get_qlinear(
                            &format!("{cpfx}.down"),
                            hidden,
                            hidden,
                            exec,
                            num_shards,
                        )?,
                        kernel: k,
                    })
                } else {
                    None
                };

                let gu_out = st.linear_out_dim(&format!("{pfx}.ffn.gate_up"))?;
                ensure!(gu_out.is_multiple_of(2), "{pfx}.ffn.gate_up 输出维度必须为偶数");
                let ffn_dim = gu_out / 2;
                max_ffn = max_ffn.max(ffn_dim);

                let ctx_inj = if let Some(&ctx_idx) = enc_ctx_idx_map.get(&i) {
                    let ipfx = format!("enc.ctx_inj.{i}");
                    let mut out_proj = st.get_qlinear(
                        &format!("{ipfx}.out_proj"),
                        hidden,
                        hidden,
                        exec,
                        num_shards,
                    )?;
                    if let Some(gv) = st.get_opt_f32(&format!("{ipfx}.ctx_gate"), &[hidden])? {
                        out_proj.fold_output_gate(&gv)?;
                    }
                    Some((
                        ctx_idx,
                        CtxInjector {
                            norm_q: LayerNormParams::load_st(st, &format!("{ipfx}.norm_q"), hidden)?,
                            q_proj: st.get_qlinear(
                                &format!("{ipfx}.q_proj"),
                                hidden,
                                hidden,
                                exec,
                                num_shards,
                            )?,
                            out_proj,
                        },
                    ))
                } else {
                    None
                };

                blocks.push(EncoderBlock {
                    norm1: LayerNormParams::load_st(st, &format!("{pfx}.norm1"), hidden)?,
                    qkv_gate,
                    has_gate,
                    v_res_alpha,
                    out: st.get_qlinear(&format!("{pfx}.attn.out"), hidden, hidden, exec, num_shards)?,
                    conv,
                    norm2: LayerNormParams::load_st(st, &format!("{pfx}.norm2"), hidden)?,
                    ffn_gate_up: st.get_qlinear(
                        &format!("{pfx}.ffn.gate_up"),
                        hidden,
                        2 * ffn_dim,
                        exec,
                        num_shards,
                    )?,
                    ffn_down: st.get_qlinear(
                        &format!("{pfx}.ffn.down"),
                        ffn_dim,
                        hidden,
                        exec,
                        num_shards,
                    )?,
                    ffn_dim,
                    ctx_inj,
                });
            }

            let layer_mix = if cfg.encoder_layer_mix {
                let aligned_weights = st.get_f32("enc.layer_mix.aligned", &[n_enc])?;
                let mut decoder_weights = Vec::with_capacity(n_dec);
                for j in 0..n_dec {
                    decoder_weights.push(st.get_f32(&format!("enc.layer_mix.dec.{j}"), &[n_enc])?);
                }
                Some(EncoderLayerMix {
                    aligned_weights,
                    decoder_weights,
                })
            } else {
                None
            };

            let mut cross_kv_projs = Vec::with_capacity(n_dec);
            for j in 0..n_dec {
                cross_kv_projs.push(st.get_qlinear(
                    &format!("enc.cross_kv.{j}"),
                    hidden,
                    2 * hidden,
                    exec,
                    num_shards,
                )?);
            }

            let max_len = cfg.max_length + 1;
            let engram_branch = engram.as_ref().map_or(0, |e| e.branch_dim);
            Ok(Self {
                hidden,
                heads,
                hd,
                qk_norm: cfg.qk_norm,
                norm_eps,
                rms_eps,
                n_enc,
                n_dec,
                rope_cos,
                rope_sin,
                rope_max_pos,
                syllable_embedding,
                syllables: cfg.syllables,
                source_in,
                encoder_norm,
                engram,
                blocks,
                layer_mix,
                cross_kv_projs,
                x_buf: Vec::with_capacity(max_len * hidden),
                h_buf: Vec::with_capacity(max_len * hidden),
                qkv_gate_buf: Vec::with_capacity(max_len * 4 * hidden),
                q_heads: Vec::with_capacity(max_len * hidden),
                k_heads: Vec::with_capacity(max_len * hidden),
                v_heads: Vec::with_capacity(max_len * hidden),
                v0_heads: Vec::with_capacity(max_len * hidden),
                attn_out: Vec::with_capacity(max_len * hidden),
                proj_buf: Vec::with_capacity(max_len * hidden),
                conv_up_buf: Vec::with_capacity(max_len * 2 * hidden),
                conv_glu_buf: Vec::with_capacity(max_len * hidden),
                conv_dw_buf: Vec::with_capacity(max_len * hidden),
                ffn_gu_buf: Vec::with_capacity(max_len * 2 * max_ffn),
                ffn_act_buf: Vec::with_capacity(max_len * max_ffn),
                layer_outs: (0..n_enc)
                    .map(|_| Vec::with_capacity(max_len * hidden))
                    .collect(),
                mix_buf: Vec::with_capacity(max_len * hidden),
                kv_buf: Vec::with_capacity(max_len * 2 * hidden),
                scores_buf: vec![0.0f32; 4 * max_len.max(80)],
                engram_mem: Vec::with_capacity(max_len * engram_branch),
                engram_kv: Vec::with_capacity(max_len * 2 * hidden),
                engram_x_orig: Vec::with_capacity(max_len * hidden),
                gemm,
            })
        })
    }

    pub(crate) fn from_onnx_bytes(
        bytes: &[u8],
        cfg: &ModelConfig,
        enc_engram: Option<&EncoderEngramSpec>,
        ctx_spec: Option<&ContextSpec>,
        num_shards: usize,
    ) -> Result<Self> {
        with_int8_gemm_executor(|exec| {
            let gemm = GemmScratch::new();
            let g = parse_onnx_model(bytes).context("解析 encoder.onnx 失败")?;
        let hidden = cfg.hidden;
        let heads = cfg.heads;
        ensure!(heads > 0 && hidden.is_multiple_of(heads), "encoder hidden/heads 维度非法");
        let hd = hidden / heads;
        ensure!(
            hd >= 2 && hd.is_multiple_of(2) && hd <= 128,
            "原生编码器单头维度必须为 2..=128 的偶数（实际 {hd}）"
        );
        let n_enc = cfg.encoder_layers;
        let n_dec = cfg.decoder_layers;
        ensure!(n_enc <= 32, "原生编码器当前最多支持 32 层（实际 {n_enc} 层）");
        let norm_eps = if cfg.norm_eps.is_finite() && cfg.norm_eps > 0.0 {
            cfg.norm_eps
        } else {
            LN_EPS
        };
        let rms_eps = if cfg.rms_eps.is_finite() && cfg.rms_eps > 0.0 {
            cfg.rms_eps
        } else {
            RMS_EPS
        };

        let cos_t = g
            .initializers
            .get("rope_cos")
            .context("encoder.onnx 缺少 rope_cos")?;
        ensure!(cos_t.dims.len() == 2 && cos_t.dims[1] == hd / 2);
        let rope_max_pos = cos_t.dims[0];
        let rope_cos = cos_t.to_f32_vec()?;
        let rope_sin = g.get_f32("rope_sin", &[rope_max_pos, hd / 2])?;

        let syllable_embedding =
            g.get_f32("base.syllable_embedding.weight", &[cfg.syllables, hidden])?;
        let source_gate_raw = g.get_f32("base.source_gate", &[hidden])?;
        let source_gate_sig: Vec<f32> = source_gate_raw.into_iter().map(sigmoid).collect();
        let source_in_bias = g
            .initializers
            .contains_key("base.source_in.bias")
            .then_some("base.source_in.bias");
        let mut source_in = g.get_qlinear(
            "/source_in/MatMul_quant",
            hidden,
            hidden,
            source_in_bias,
            exec,
            num_shards,
        )?;
        source_in.fold_output_gate(&source_gate_sig)?;
        let encoder_norm = LayerNormParams::load(&g, "base.encoder_norm", hidden)?;

        let engram = if let Some(ee) = enc_engram {
            ensure!(cfg.encoder_engram_layer >= 0, "encoder_engram_layer 非法");
            let embedding = g.get_engram_table("base.encoder_engram.embedding.weight")?;
            let table_rows = embedding.rows();
            let head_dim = embedding.head_dim();
            let num_windows = ee.windows.len();
            let branch_dim = ee.heads * head_dim;
            let mut kv = Vec::with_capacity(num_windows);
            let mut query_norms = Vec::with_capacity(num_windows);
            let mut key_norms = Vec::with_capacity(num_windows);
            for w in 0..num_windows {
                let k_raw = g.get_raw_qlinear(
                    &format!("/keys.{w}/MatMul_quant"),
                    branch_dim,
                    hidden,
                    None,
                )?;
                let v_raw = g.get_raw_qlinear(
                    &format!("/values.{w}/MatMul_quant"),
                    branch_dim,
                    hidden,
                    None,
                )?;
                kv.push(RawQLinear::fuse_vertical(k_raw, v_raw)?.into_packed(exec, num_shards)?);
                query_norms.push(g.get_f32(
                    &format!("base.encoder_engram.query_norms.{w}.weight"),
                    &[hidden],
                )?);
                key_norms.push(g.get_f32(
                    &format!("base.encoder_engram.key_norms.{w}.weight"),
                    &[hidden],
                )?);
            }
            Some(NativeEncoderEngram {
                inject_layer: cfg.encoder_engram_layer as usize,
                embedding,
                table_rows,
                head_dim,
                heads: ee.heads,
                num_windows,
                branch_dim,
                kv,
                query_norms,
                key_norms,
            })
        } else {
            None
        };

        let mut enc_ctx_idx_map: HashMap<usize, usize> = HashMap::new();
        if let Some(cs) = ctx_spec {
            for (idx, &l) in cs.enc_ctx_layers.iter().enumerate() {
                enc_ctx_idx_map.insert(l, idx);
            }
        }

        let mut blocks = Vec::with_capacity(n_enc);
        let mut max_ffn = 0usize;
        for i in 0..n_enc {
            let s = idx_suffix(i);
            let pfx = format!("base.encoder.{i}");
            let v_res_alpha = g
                .get_f32_opt(&format!("{pfx}.self_attention.v_res_logit"), &[1, heads, 1, 1])?
                .map(|v| v.into_iter().map(sigmoid).collect());
            let has_gate = g.has_linear_node(&format!("/gate{s}/MatMul_quant"));
            let qkv_raw = g.get_raw_qlinear(
                &format!("/qkv{s}/MatMul_quant"),
                hidden,
                3 * hidden,
                Some(&format!("{pfx}.self_attention.qkv.bias")),
            )?;
            let qkv_gate = if has_gate {
                let gate_raw = g.get_raw_qlinear(
                    &format!("/gate{s}/MatMul_quant"),
                    hidden,
                    hidden,
                    None,
                )?;
                RawQLinear::fuse_vertical(qkv_raw, gate_raw)?.into_packed(exec, num_shards)?
            } else {
                qkv_raw.into_packed(exec, num_shards)?
            };
            let conv = if cfg.encoder_conv_kernel > 0 {
                let k = cfg.encoder_conv_kernel;
                let cpfx = format!("{pfx}.convolution");
                let dw_raw = g.get_f32(&format!("{cpfx}.depthwise.weight"), &[hidden, 1, k])?;
                // 加载期将深度卷积核从 [hidden, kernel] 转置为 [kernel, hidden]，便于按通道连续 SIMD FMA。
                let mut dw_kh = vec![0.0f32; k * hidden];
                for c in 0..hidden {
                    for ki in 0..k {
                        dw_kh[ki * hidden + c] = dw_raw[c * k + ki];
                    }
                }
                let db = g.get_f32(&format!("{cpfx}.depthwise.bias"), &[hidden])?;
                Some(EncoderConv {
                    norm: LayerNormParams::load(&g, &format!("{cpfx}.norm"), hidden)?,
                    up: g.get_qlinear(
                        &format!("/convolution/up{s}/MatMul_quant"),
                        hidden,
                        2 * hidden,
                        Some(&format!("{cpfx}.up.bias")),
                        exec,
                        num_shards,
                    )?,
                    depthwise_w: dw_kh,
                    depthwise_b: db,
                    down: g.get_qlinear(
                        &format!("/convolution/down{s}/MatMul_quant"),
                        hidden,
                        hidden,
                        Some(&format!("{cpfx}.down.bias")),
                        exec,
                        num_shards,
                    )?,
                    kernel: k,
                })
            } else {
                None
            };

            let gu_bias_name = format!("{pfx}.ffn.gate_up.bias");
            let gu_t = g
                .initializers
                .get(&gu_bias_name)
                .with_context(|| format!("encoder.onnx 缺少 {gu_bias_name}"))?;
            ensure!(gu_t.dims.len() == 1 && gu_t.dims[0] % 2 == 0);
            let ffn_dim = gu_t.dims[0] / 2;
            max_ffn = max_ffn.max(ffn_dim);

            let ctx_inj = if let Some(&ctx_idx) = enc_ctx_idx_map.get(&i) {
                let gate_vec =
                    g.get_f32_opt(&format!("enc_ctx_out_proj.{i}.gate_vec"), &[hidden])?;
                let mut out_proj = g.get_qlinear(
                    &format!("/enc_ctx_out_proj.{i}/proj/MatMul_quant"),
                    hidden,
                    hidden,
                    None,
                    exec,
                    num_shards,
                )?;
                if let Some(ref gv) = gate_vec {
                    out_proj.fold_output_gate(gv)?;
                }
                Some((
                    ctx_idx,
                    CtxInjector {
                        norm_q: LayerNormParams::load(&g, &format!("enc_ctx_norm_q.{i}"), hidden)?,
                        q_proj: g.get_qlinear(
                            &format!("/enc_ctx_q_proj.{i}/MatMul_quant"),
                            hidden,
                            hidden,
                            Some(&format!("enc_ctx_q_proj.{i}.bias")),
                            exec,
                            num_shards,
                        )?,
                        out_proj,
                    },
                ))
            } else {
                None
            };

            blocks.push(EncoderBlock {
                norm1: LayerNormParams::load(&g, &format!("{pfx}.norm1"), hidden)?,
                qkv_gate,
                has_gate,
                v_res_alpha,
                out: g.get_qlinear(
                    &format!("/out{s}/MatMul_quant"),
                    hidden,
                    hidden,
                    Some(&format!("{pfx}.self_attention.out.bias")),
                    exec,
                    num_shards,
                )?,
                conv,
                norm2: LayerNormParams::load(&g, &format!("{pfx}.norm2"), hidden)?,
                ffn_gate_up: g.get_qlinear(
                    &format!("/ffn/gate_up{s}/MatMul_quant"),
                    hidden,
                    2 * ffn_dim,
                    Some(&gu_bias_name),
                    exec,
                    num_shards,
                )?,
                ffn_down: g.get_qlinear(
                    &format!("/ffn/down{s}/MatMul_quant"),
                    ffn_dim,
                    hidden,
                    Some(&format!("{pfx}.ffn.down.bias")),
                    exec,
                    num_shards,
                )?,
                ffn_dim,
                ctx_inj,
            });
        }

        let layer_mix = if cfg.encoder_layer_mix {
            let mut weights = g.get_encoder_mix_weights(n_enc, 1 + n_dec)?;
            let aligned_weights = weights.remove(0);
            Some(EncoderLayerMix {
                aligned_weights,
                decoder_weights: weights,
            })
        } else {
            None
        };

        let mut cross_kv_projs = Vec::with_capacity(n_dec);
        for j in 0..n_dec {
            let s = idx_suffix(j);
            cross_kv_projs.push(g.get_qlinear(
                &format!("/kv{s}/MatMul_quant"),
                hidden,
                2 * hidden,
                Some(&format!("base.decoder.{j}.cross_attention.kv.bias")),
                exec,
                num_shards,
            )?);
        }

        let max_len = cfg.max_length + 1;
        Ok(Self {
            hidden,
            heads,
            hd,
            qk_norm: cfg.qk_norm,
            norm_eps,
            rms_eps,
            n_enc,
            n_dec,
            rope_cos,
            rope_sin,
            rope_max_pos,
            syllable_embedding,
            syllables: cfg.syllables,
            source_in,
            encoder_norm,
            engram,
            blocks,
            layer_mix,
            cross_kv_projs,
            x_buf: Vec::with_capacity(max_len * hidden),
            h_buf: Vec::with_capacity(max_len * hidden),
            qkv_gate_buf: Vec::with_capacity(max_len * 4 * hidden),
            q_heads: Vec::with_capacity(max_len * hidden),
            k_heads: Vec::with_capacity(max_len * hidden),
            v_heads: Vec::with_capacity(max_len * hidden),
            v0_heads: Vec::with_capacity(max_len * hidden),
            attn_out: Vec::with_capacity(max_len * hidden),
            proj_buf: Vec::with_capacity(max_len * hidden),
            conv_up_buf: Vec::with_capacity(max_len * 2 * hidden),
            conv_glu_buf: Vec::with_capacity(max_len * hidden),
            conv_dw_buf: Vec::with_capacity(max_len * hidden),
            ffn_gu_buf: Vec::with_capacity(max_len * 2 * max_ffn),
            ffn_act_buf: Vec::with_capacity(max_len * max_ffn),
            layer_outs: (0..n_enc)
                .map(|_| Vec::with_capacity(max_len * hidden))
                .collect(),
            mix_buf: Vec::with_capacity(max_len * hidden),
            kv_buf: Vec::with_capacity(max_len * 2 * hidden),
            scores_buf: vec![0.0f32; 4 * max_len.max(80)],
            engram_mem: Vec::with_capacity(max_len * 64),
            engram_kv: Vec::with_capacity(max_len * 2 * hidden),
            engram_x_orig: Vec::with_capacity(max_len * hidden),
            gemm,
        })
        })
    }

    pub(crate) fn clear_scratch_zeroize(&mut self) {
        self.x_buf.zeroize();
        self.h_buf.zeroize();
        self.qkv_gate_buf.zeroize();
        self.q_heads.zeroize();
        self.k_heads.zeroize();
        self.v_heads.zeroize();
        self.v0_heads.zeroize();
        self.attn_out.zeroize();
        self.proj_buf.zeroize();
        self.conv_up_buf.zeroize();
        self.conv_glu_buf.zeroize();
        self.conv_dw_buf.zeroize();
        self.ffn_gu_buf.zeroize();
        self.ffn_act_buf.zeroize();
        for l in &mut self.layer_outs {
            l.zeroize();
        }
        self.mix_buf.zeroize();
        self.kv_buf.zeroize();
        self.scores_buf.zeroize();
        self.engram_mem.zeroize();
        self.engram_kv.zeroize();
        self.engram_x_orig.zeroize();
        self.gemm.zeroize_buffers();
    }

    pub(crate) fn run(
        &mut self,
        arch: Arch,
        pool: Option<&HybridSpinPool>,
        source_ids: &[i64],
        enc_hashes: &[i64],
        enc_ctx_kvs: Option<(&[Vec<f32>], usize)>,
        out: &mut NativeEncoderOutput,
    ) -> Result<()> {
        let seq_len = source_ids.len();
        ensure!(
            seq_len > 0 && seq_len <= self.rope_max_pos,
            "编码器音节长度越界：{seq_len}"
        );
        let h_dim = self.hidden;
        let heads = self.heads;
        let hd = self.hd;
        let half = hd / 2;
        let scale = (hd as f32).powf(-0.5);
        let engram_scale = (h_dim as f32).powf(-0.5);

        // 1. 音节查表
        self.x_buf.resize(seq_len * h_dim, 0.0);
        for (t, &sid) in source_ids.iter().enumerate() {
            let uid = sid as usize;
            ensure!(uid < self.syllables, "音节 ID 越界：{sid}");
            self.x_buf[t * h_dim..(t + 1) * h_dim]
                .copy_from_slice(&self.syllable_embedding[uid * h_dim..(uid + 1) * h_dim]);
        }

        self.h_buf.resize(seq_len * h_dim, 0.0);
        self.q_heads.resize(heads * seq_len * hd, 0.0);
        self.k_heads.resize(heads * seq_len * hd, 0.0);
        self.v_heads.resize(heads * seq_len * hd, 0.0);
        self.attn_out.resize(seq_len * h_dim, 0.0);
        self.proj_buf.resize(seq_len * h_dim, 0.0);
        let max_keys = seq_len.max(enc_ctx_kvs.map_or(0, |(_, s)| s));
        if self.scores_buf.len() < 4 * max_keys {
            self.scores_buf.resize(4 * max_keys, 0.0);
        }

        for layer in 0..self.n_enc {
            // 可选编码器拼音 Engram 注入（原始 x 计算全部窗口的 query_norm）
            if let Some(ref eng) = self.engram
                && layer == eng.inject_layer
            {
                let t_eng = profile::start_timer();
                let cols = eng.num_windows * eng.heads;
                ensure!(enc_hashes.len() == seq_len * cols, "编码器 Engram 哈希列数不匹配");
                self.engram_x_orig.resize(seq_len * h_dim, 0.0);
                self.engram_x_orig.copy_from_slice(&self.x_buf);
                self.engram_mem.resize(seq_len * eng.branch_dim, 0.0);
                self.engram_kv.resize(seq_len * 2 * h_dim, 0.0);
                for w in 0..eng.num_windows {
                    for t in 0..seq_len {
                        let dst_t = &mut self.engram_mem[t * eng.branch_dim..(t + 1) * eng.branch_dim];
                        for eh in 0..eng.heads {
                            let idx = enc_hashes[t * cols + w * eng.heads + eh] as usize;
                            ensure!(idx < eng.table_rows, "编码器 Engram 哈希索引越界");
                            let d = &mut dst_t[eh * eng.head_dim..(eh + 1) * eng.head_dim];
                            gather_engram_row_into(&eng.embedding, idx, d);
                        }
                    }
                    eng.kv[w].forward(
                        arch,
                        pool,
                        &mut self.gemm,
                        &self.engram_mem,
                        seq_len,
                        &mut self.engram_kv,
                    );
                    fused_engram_gate_add_rows(
                        arch,
                        &self.engram_x_orig,
                        &self.engram_kv,
                        &eng.query_norms[w],
                        &eng.key_norms[w],
                        seq_len,
                        h_dim,
                        self.rms_eps,
                        engram_scale,
                        &mut self.x_buf,
                    );
                }
                profile::record(ProfileBucket::EncEngram, t_eng);
            }

            let blk = &self.blocks[layer];
            let qkv_stride = if blk.has_gate { 4 * h_dim } else { 3 * h_dim };
            self.qkv_gate_buf.resize(seq_len * qkv_stride, 0.0);
            let t_q = profile::start_timer();
            blk.qkv_gate.forward_after_layernorm(
                arch,
                pool,
                &mut self.gemm,
                &self.x_buf,
                &blk.norm1.weight,
                &blk.norm1.bias,
                self.norm_eps,
                seq_len,
                &mut self.qkv_gate_buf,
            );
            profile::record(ProfileBucket::EncQLinear, t_q);

            for t in 0..seq_len {
                let row = &self.qkv_gate_buf[t * qkv_stride..(t + 1) * qkv_stride];
                let cos_r = &self.rope_cos[t * half..(t + 1) * half];
                let sin_r = &self.rope_sin[t * half..(t + 1) * half];
                for head in 0..heads {
                    let off = (head * seq_len + t) * hd;
                    let q_dst = &mut self.q_heads[off..off + hd];
                    q_dst.copy_from_slice(&row[head * hd..(head + 1) * hd]);
                    let k_dst = &mut self.k_heads[off..off + hd];
                    k_dst.copy_from_slice(&row[h_dim + head * hd..h_dim + (head + 1) * hd]);
                    let v_dst = &mut self.v_heads[off..off + hd];
                    v_dst.copy_from_slice(&row[2 * h_dim + head * hd..2 * h_dim + (head + 1) * hd]);
                    if self.qk_norm {
                        unit_rms_norm_inplace(q_dst, self.rms_eps);
                        unit_rms_norm_inplace(k_dst, self.rms_eps);
                    }
                    apply_rope_vec(q_dst, cos_r, sin_r);
                    apply_rope_vec(k_dst, cos_r, sin_r);
                }
            }

            if layer == 0 {
                self.v0_heads.resize(heads * seq_len * hd, 0.0);
                self.v0_heads.copy_from_slice(&self.v_heads);
            } else if let Some(ref alphas) = blk.v_res_alpha {
                blend_v_residual_heads(arch, &mut self.v_heads, &self.v0_heads, alphas, seq_len * hd);
            }

            let t_sdpa = profile::start_timer();
            sdpa_multihead_shared_kv(
                arch,
                &self.q_heads,
                seq_len * hd,
                hd,
                seq_len,
                &self.k_heads,
                &self.v_heads,
                heads,
                seq_len,
                hd,
                scale,
                &mut self.scores_buf,
                &mut self.attn_out,
            );
            profile::record(ProfileBucket::EncSdpa, t_sdpa);
            if blk.has_gate {
                mul_sigmoid_strided_inplace(
                    arch,
                    &mut self.attn_out,
                    &self.qkv_gate_buf,
                    seq_len,
                    h_dim,
                    qkv_stride,
                    3 * h_dim,
                );
            }
            let t_q = profile::start_timer();
            blk.out.forward_add(
                arch,
                pool,
                &mut self.gemm,
                &self.attn_out,
                seq_len,
                &mut self.x_buf,
            );
            profile::record(ProfileBucket::EncQLinear, t_q);

            if let Some(ref conv) = blk.conv {
                self.conv_up_buf.resize(seq_len * 2 * h_dim, 0.0);
                self.conv_glu_buf.resize(seq_len * h_dim, 0.0);
                self.conv_dw_buf.resize(seq_len * h_dim, 0.0);
                let t_q = profile::start_timer();
                conv.up.forward_after_layernorm(
                    arch,
                    pool,
                    &mut self.gemm,
                    &self.x_buf,
                    &conv.norm.weight,
                    &conv.norm.bias,
                    self.norm_eps,
                    seq_len,
                    &mut self.conv_up_buf,
                );
                profile::record(ProfileBucket::EncQLinear, t_q);
                let t_conv = profile::start_timer();
                glu_rows(arch, &self.conv_up_buf, seq_len, h_dim, &mut self.conv_glu_buf);
                depthwise_conv1d_silu(
                    arch,
                    &self.conv_glu_buf,
                    &conv.depthwise_w,
                    &conv.depthwise_b,
                    seq_len,
                    h_dim,
                    conv.kernel,
                    &mut self.conv_dw_buf,
                );
                profile::record(ProfileBucket::EncConv, t_conv);
                let t_q = profile::start_timer();
                conv.down.forward_add(
                    arch,
                    pool,
                    &mut self.gemm,
                    &self.conv_dw_buf,
                    seq_len,
                    &mut self.x_buf,
                );
                profile::record(ProfileBucket::EncQLinear, t_q);
            }

            self.ffn_gu_buf.resize(seq_len * 2 * blk.ffn_dim, 0.0);
            self.ffn_act_buf.resize(seq_len * blk.ffn_dim, 0.0);
            let t_q = profile::start_timer();
            blk.ffn_gate_up.forward_swiglu_after_layernorm(
                arch,
                pool,
                &mut self.gemm,
                &self.x_buf,
                &blk.norm2.weight,
                &blk.norm2.bias,
                self.norm_eps,
                seq_len,
                blk.ffn_dim,
                &mut self.ffn_gu_buf,
                &mut self.ffn_act_buf,
            );
            blk.ffn_down.forward_add(
                arch,
                pool,
                &mut self.gemm,
                &self.ffn_act_buf,
                seq_len,
                &mut self.x_buf,
            );
            profile::record(ProfileBucket::EncQLinear, t_q);

            // 无前文（仅 0 号 Null-KV 全零槽）且输出无偏置时，数学上恒输出全零，直接跳过。
            if let (Some((ctx_idx, inj)), Some((kvs, ctx_slots))) = (&blk.ctx_inj, enc_ctx_kvs)
                && (ctx_slots > 1 || inj.out_proj.has_bias())
            {
                let t_ci = profile::start_timer();
                inj.q_proj.forward_after_layernorm(
                    arch,
                    pool,
                    &mut self.gemm,
                    &self.x_buf,
                    &inj.norm_q.weight,
                    &inj.norm_q.bias,
                    self.norm_eps,
                    seq_len,
                    &mut self.proj_buf,
                );
                let ck = &kvs[2 * ctx_idx];
                let cv = &kvs[2 * ctx_idx + 1];
                sdpa_multihead_shared_kv(
                    arch,
                    &self.proj_buf,
                    hd,
                    h_dim,
                    seq_len,
                    ck,
                    cv,
                    heads,
                    ctx_slots,
                    hd,
                    scale,
                    &mut self.scores_buf,
                    &mut self.attn_out,
                );
                inj.out_proj.forward_add(
                    arch,
                    pool,
                    &mut self.gemm,
                    &self.attn_out,
                    seq_len,
                    &mut self.x_buf,
                );
                profile::record(ProfileBucket::EncCtxInj, t_ci);
            }

            if self.layer_mix.is_some() {
                self.layer_outs[layer].resize(seq_len * h_dim, 0.0);
                self.layer_outs[layer].copy_from_slice(&self.x_buf);
            }
        }

        // 2. EncoderLayerMix + aligned_proj + 解码器各层 cross_k/v 投影
        out.aligned_proj.resize(seq_len * h_dim, 0.0);
        self.mix_buf.resize(seq_len * h_dim, 0.0);
        self.kv_buf.resize(seq_len * 2 * h_dim, 0.0);

        if let Some(ref mix) = self.layer_mix {
            weighted_sum_layers_simd(arch, &self.layer_outs, &mix.aligned_weights, &mut self.mix_buf);
            let t_q = profile::start_timer();
            self.source_in.forward_after_layernorm(
                arch,
                pool,
                &mut self.gemm,
                &self.mix_buf,
                &self.encoder_norm.weight,
                &self.encoder_norm.bias,
                self.norm_eps,
                seq_len,
                &mut out.aligned_proj,
            );
            profile::record(ProfileBucket::EncQLinear, t_q);

            for j in 0..self.n_dec {
                weighted_sum_layers_simd(
                    arch,
                    &self.layer_outs,
                    &mix.decoder_weights[j],
                    &mut self.mix_buf,
                );
                let t_q = profile::start_timer();
                self.cross_kv_projs[j].forward_after_layernorm(
                    arch,
                    pool,
                    &mut self.gemm,
                    &self.mix_buf,
                    &self.encoder_norm.weight,
                    &self.encoder_norm.bias,
                    self.norm_eps,
                    seq_len,
                    &mut self.kv_buf,
                );
                profile::record(ProfileBucket::EncQLinear, t_q);
                split_and_rope_cross_kv(
                    &self.kv_buf,
                    seq_len,
                    heads,
                    hd,
                    self.qk_norm,
                    self.rms_eps,
                    &self.rope_cos,
                    &self.rope_sin,
                    &mut out.cross_k[j],
                    &mut out.cross_v[j],
                );
            }
        } else {
            layer_norm_rows(
                arch,
                &self.x_buf,
                &self.encoder_norm.weight,
                &self.encoder_norm.bias,
                seq_len,
                h_dim,
                self.norm_eps,
                &mut self.h_buf,
            );
            let t_q = profile::start_timer();
            self.source_in.forward(
                arch,
                pool,
                &mut self.gemm,
                &self.h_buf,
                seq_len,
                &mut out.aligned_proj,
            );
            profile::record(ProfileBucket::EncQLinear, t_q);
            for j in 0..self.n_dec {
                let t_q = profile::start_timer();
                self.cross_kv_projs[j].forward(
                    arch,
                    pool,
                    &mut self.gemm,
                    &self.h_buf,
                    seq_len,
                    &mut self.kv_buf,
                );
                profile::record(ProfileBucket::EncQLinear, t_q);
                split_and_rope_cross_kv(
                    &self.kv_buf,
                    seq_len,
                    heads,
                    hd,
                    self.qk_norm,
                    self.rms_eps,
                    &self.rope_cos,
                    &self.rope_sin,
                    &mut out.cross_k[j],
                    &mut out.cross_v[j],
                );
            }
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn split_and_rope_cross_kv(
    kv_flat: &[f32],
    seq_len: usize,
    heads: usize,
    hd: usize,
    qk_norm: bool,
    rms_eps: f32,
    rope_cos: &[f32],
    rope_sin: &[f32],
    k_out: &mut Vec<f32>,
    v_out: &mut Vec<f32>,
) {
    let hidden = heads * hd;
    let half = hd / 2;
    k_out.resize(heads * seq_len * hd, 0.0);
    v_out.resize(heads * seq_len * hd, 0.0);
    for t in 0..seq_len {
        let row = &kv_flat[t * 2 * hidden..(t + 1) * 2 * hidden];
        let cos_r = &rope_cos[t * half..(t + 1) * half];
        let sin_r = &rope_sin[t * half..(t + 1) * half];
        for h in 0..heads {
            let k_dst = &mut k_out[(h * seq_len + t) * hd..(h * seq_len + t + 1) * hd];
            k_dst.copy_from_slice(&row[h * hd..(h + 1) * hd]);
            if qk_norm {
                unit_rms_norm_inplace(k_dst, rms_eps);
            }
            apply_rope_vec(k_dst, cos_r, sin_r);

            let v_dst = &mut v_out[(h * seq_len + t) * hd..(h * seq_len + t + 1) * hd];
            v_dst.copy_from_slice(&row[hidden + h * hd..hidden + (h + 1) * hd]);
        }
    }
}

// ============================================================================
// 解码器与预分配原地 KV 缓存（NativeDecoder）
// ============================================================================

struct DualModalEngramWeights {
    inject_layer: usize,
    embedding: EngramTable,
    table_rows: usize,
    head_dim: usize,
    heads: usize,
    branch_dim: usize,
    /// 纵向融合的 `hanzi_key + hanzi_value` 投影（输出宽度 `2H`）。
    hanzi_kv: QLinear,
    hanzi_query_norm: Vec<f32>,
    hanzi_key_norm: Vec<f32>,
    /// 纵向融合的 `cross_key + cross_value` 投影（输出宽度 `2H`）。
    cross_kv: QLinear,
    cross_query_norm: Vec<f32>,
    cross_key_norm: Vec<f32>,
}

struct DecoderBlock {
    norm1: LayerNormParams,
    /// 若含门控则为纵向融合的 `sa_qkv + sa_gate (4H)`，否则为 `sa_qkv (3H)`。
    sa_qkv_gate: QLinear,
    has_sa_gate: bool,
    v_res_alpha: Option<Vec<f32>>,
    sa_out: QLinear,
    norm_cross: LayerNormParams,
    /// 若含门控则为纵向融合的 `ca_q + ca_gate (2H)`，否则为 `ca_q (H)`。
    ca_q_gate: QLinear,
    has_ca_gate: bool,
    ca_out: QLinear,
    ca_align_bias: Option<(Vec<f32>, usize)>,
    norm2: LayerNormParams,
    ffn_gate_up: QLinear,
    ffn_down: QLinear,
    ffn_dim: usize,
    ctx_inj: Option<(usize, CtxInjector)>,
}

/// 预分配原地自注意力 KV 缓存（布局 `[max_beam, heads, max_len, hd]`，推理期间零 `Concat` 与零分配）。
pub(crate) struct NativeDecoderCache {
    n_dec: usize,
    max_beam: usize,
    heads: usize,
    max_len: usize,
    hd: usize,
    /// 当前由 `beam 0` 权威持有的共享前缀长度（其余束仅需维护 `[authoritative_shared_len..filled_len]`）。
    authoritative_shared_len: usize,
    k_layers: Vec<Vec<f32>>,
    v_layers: Vec<Vec<f32>>,
    k_tmp: Vec<f32>,
    v_tmp: Vec<f32>,
}

impl NativeDecoderCache {
    pub(crate) fn new(
        n_dec: usize,
        max_beam: usize,
        heads: usize,
        max_len: usize,
        hd: usize,
    ) -> Self {
        let per_layer = max_beam * heads * max_len * hd;
        Self {
            n_dec,
            max_beam,
            heads,
            max_len,
            hd,
            authoritative_shared_len: 0,
            k_layers: (0..n_dec).map(|_| vec![0.0f32; per_layer]).collect(),
            v_layers: (0..n_dec).map(|_| vec![0.0f32; per_layer]).collect(),
            k_tmp: vec![0.0f32; per_layer],
            v_tmp: vec![0.0f32; per_layer],
        }
    }

    pub(crate) fn reset_shared_prefix(&mut self) {
        self.authoritative_shared_len = 0;
    }

    pub(crate) fn ensure_beam_capacity(&mut self, max_beam: usize) {
        if max_beam > self.max_beam {
            self.max_beam = max_beam;
        }
        let per_layer = self.max_beam * self.heads * self.max_len * self.hd;
        for buf in &mut self.k_layers {
            if buf.len() < per_layer {
                buf.resize(per_layer, 0.0);
            }
        }
        for buf in &mut self.v_layers {
            if buf.len() < per_layer {
                buf.resize(per_layer, 0.0);
            }
        }
        if self.k_tmp.len() < per_layer {
            self.k_tmp.resize(per_layer, 0.0);
        }
        if self.v_tmp.len() < per_layer {
            self.v_tmp.resize(per_layer, 0.0);
        }
    }

    /// 束搜索选优后按 `parents` 重排各束自注意力 KV（若父索引恒等则零拷贝跳过；
    /// 否则仅 `beam 0` 维持完整权威前缀，其余束免拷贝 `[0..next_shared]`）。
    pub(crate) fn reorder(
        &mut self,
        parents: &[usize],
        _prev_width: usize,
        filled_len: usize,
        next_shared_prefix_len: usize,
    ) {
        let prev_shared = self.authoritative_shared_len.min(filled_len);
        let next_shared = next_shared_prefix_len.min(filled_len).max(prev_shared);
        let is_identity = parents.iter().enumerate().all(|(idx, &p)| idx == p);
        if is_identity {
            self.authoritative_shared_len = next_shared;
            return;
        }
        let heads = self.heads;
        let max_len = self.max_len;
        let hd = self.hd;
        for layer in 0..self.n_dec {
            for (new_b, &old_b) in parents.iter().enumerate() {
                for h in 0..heads {
                    let dst_base = ((new_b * heads + h) * max_len) * hd;
                    let src_base = ((old_b * heads + h) * max_len) * hd;
                    if new_b == 0 {
                        if prev_shared > 0 {
                            let b0_base = (h * max_len) * hd;
                            let n_pre = prev_shared * hd;
                            self.k_tmp[dst_base..dst_base + n_pre]
                                .copy_from_slice(&self.k_layers[layer][b0_base..b0_base + n_pre]);
                            self.v_tmp[dst_base..dst_base + n_pre]
                                .copy_from_slice(&self.v_layers[layer][b0_base..b0_base + n_pre]);
                        }
                        if filled_len > prev_shared {
                            let off = prev_shared * hd;
                            let len = (filled_len - prev_shared) * hd;
                            self.k_tmp[dst_base + off..dst_base + off + len].copy_from_slice(
                                &self.k_layers[layer][src_base + off..src_base + off + len],
                            );
                            self.v_tmp[dst_base + off..dst_base + off + len].copy_from_slice(
                                &self.v_layers[layer][src_base + off..src_base + off + len],
                            );
                        }
                    } else if filled_len > next_shared {
                        let off = next_shared * hd;
                        let len = (filled_len - next_shared) * hd;
                        self.k_tmp[dst_base + off..dst_base + off + len].copy_from_slice(
                            &self.k_layers[layer][src_base + off..src_base + off + len],
                        );
                        self.v_tmp[dst_base + off..dst_base + off + len].copy_from_slice(
                            &self.v_layers[layer][src_base + off..src_base + off + len],
                        );
                    }
                }
            }
            std::mem::swap(&mut self.k_layers[layer], &mut self.k_tmp);
            std::mem::swap(&mut self.v_layers[layer], &mut self.v_tmp);
        }
        self.authoritative_shared_len = next_shared;
    }

    pub(crate) fn zeroize_all(&mut self) {
        self.authoritative_shared_len = 0;
        // 对切片原地零化以保留预分配长度，避免 `Vec::zeroize()` 调用 `clear()` 导致后续解码切片越界。
        for buf in &mut self.k_layers {
            buf.as_mut_slice().zeroize();
        }
        for buf in &mut self.v_layers {
            buf.as_mut_slice().zeroize();
        }
        self.k_tmp.as_mut_slice().zeroize();
        self.v_tmp.as_mut_slice().zeroize();
    }
}

impl Drop for NativeDecoderCache {
    fn drop(&mut self) {
        self.zeroize_all();
    }
}

/// 纯 Rust 动态多束单步增量解码器（对应 `decoder.onnx`）。
pub(crate) struct NativeDecoder {
    hidden: usize,
    heads: usize,
    hd: usize,
    qk_norm: bool,
    norm_eps: f32,
    rms_eps: f32,
    n_dec: usize,
    rope_cos: Vec<f32>,
    rope_sin: Vec<f32>,
    rope_max_pos: usize,
    engram: Option<DualModalEngramWeights>,
    blocks: Vec<DecoderBlock>,
    decoder_norm: LayerNormParams,
    // 复用的工作缓冲，解码热循环内零堆分配。
    x_buf: Vec<f32>,
    h_buf: Vec<f32>,
    sa_qkv_gate_buf: Vec<f32>,
    ca_q_gate_buf: Vec<f32>,
    attn_out: Vec<f32>,
    proj_buf: Vec<f32>,
    v0_buf: Vec<f32>,
    ffn_gu_buf: Vec<f32>,
    ffn_act_buf: Vec<f32>,
    scores_buf: Vec<f32>,
    bias_buf: Vec<f32>,
    hz_mem: Vec<f32>,
    cm_mem: Vec<f32>,
    hz_kv: Vec<f32>,
    cm_kv: Vec<f32>,
    gemm: GemmScratch,
}

impl NativeDecoder {
    /// 从 OMP v2.0 单文件 `weights.safetensors` 直接构造原生原地 KV 缓存解码器（零 ONNX 依赖）。
    pub(crate) fn from_safetensors(
        st: &SafeTensorsFile<'_>,
        cfg: &ModelConfig,
        engram_spec: &EngramSpec,
        ctx_spec: Option<&ContextSpec>,
        max_beam: usize,
        num_shards: usize,
    ) -> Result<Self> {
        with_int8_gemm_executor(|exec| {
            let gemm = GemmScratch::new();
            let hidden = cfg.hidden;
            let heads = cfg.heads;
            ensure!(heads > 0 && hidden.is_multiple_of(heads), "decoder hidden/heads 维度非法");
            let hd = hidden / heads;
            ensure!(
                hd >= 2 && hd.is_multiple_of(2) && hd <= 128,
                "原生解码器单头维度必须为 2..=128 的偶数（实际 {hd}）"
            );
            let n_dec = cfg.decoder_layers;
            let norm_eps = if cfg.norm_eps.is_finite() && cfg.norm_eps > 0.0 {
                cfg.norm_eps
            } else {
                LN_EPS
            };
            let rms_eps = if cfg.rms_eps.is_finite() && cfg.rms_eps > 0.0 {
                cfg.rms_eps
            } else {
                RMS_EPS
            };

            let rope_max_pos = cfg.max_length + 1;
            let (rope_cos, rope_sin) = build_rope_tables(hd, cfg.rope_base, rope_max_pos);

            let engram = if cfg.engram_layer >= 0 {
                ensure!(
                    engram_spec.mode == "dual_modal" || cfg.engram_mode == "dual_modal",
                    "原生解码器当前仅支持 dual_modal Decoder Engram"
                );
                let embedding = st.get_engram_table("dec.engram.table")?;
                let table_rows = embedding.rows();
                let head_dim = embedding.head_dim();
                let branch_dim = cfg.engram_heads * head_dim;
                let hz_k_raw = st.get_raw_qlinear("dec.engram.hanzi_key", branch_dim, hidden)?;
                let hz_v_raw = st.get_raw_qlinear("dec.engram.hanzi_value", branch_dim, hidden)?;
                let cm_k_raw = st.get_raw_qlinear("dec.engram.cross_key", branch_dim, hidden)?;
                let cm_v_raw = st.get_raw_qlinear("dec.engram.cross_value", branch_dim, hidden)?;
                Some(DualModalEngramWeights {
                    inject_layer: cfg.engram_layer as usize,
                    embedding,
                    table_rows,
                    head_dim,
                    heads: cfg.engram_heads,
                    branch_dim,
                    hanzi_kv: RawQLinear::fuse_vertical(hz_k_raw, hz_v_raw)?
                        .into_packed(exec, num_shards)?,
                    hanzi_query_norm: st.get_f32("dec.engram.hanzi_query_norm.weight", &[hidden])?,
                    hanzi_key_norm: st.get_f32("dec.engram.hanzi_key_norm.weight", &[hidden])?,
                    cross_kv: RawQLinear::fuse_vertical(cm_k_raw, cm_v_raw)?
                        .into_packed(exec, num_shards)?,
                    cross_query_norm: st.get_f32("dec.engram.cross_query_norm.weight", &[hidden])?,
                    cross_key_norm: st.get_f32("dec.engram.cross_key_norm.weight", &[hidden])?,
                })
            } else {
                None
            };

            let mut dec_ctx_idx_map: HashMap<usize, usize> = HashMap::new();
            if let Some(cs) = ctx_spec {
                for (idx, &l) in cs.dec_ctx_layers.iter().enumerate() {
                    dec_ctx_idx_map.insert(l, idx);
                }
            }

            let mut blocks = Vec::with_capacity(n_dec);
            let mut max_ffn = 0usize;
            for j in 0..n_dec {
                let pfx = format!("dec.layers.{j}");
                let v_res_alpha =
                    st.get_opt_f32(&format!("{pfx}.self_attn.v_res_alpha"), &[heads])?;

                let has_sa_gate = st.has_linear(&format!("{pfx}.self_attn.gate"));
                let sa_qkv_raw =
                    st.get_raw_qlinear(&format!("{pfx}.self_attn.qkv"), hidden, 3 * hidden)?;
                let sa_qkv_gate = if has_sa_gate {
                    let gate_raw =
                        st.get_raw_qlinear(&format!("{pfx}.self_attn.gate"), hidden, hidden)?;
                    RawQLinear::fuse_vertical(sa_qkv_raw, gate_raw)?
                        .into_packed(exec, num_shards)?
                } else {
                    sa_qkv_raw.into_packed(exec, num_shards)?
                };

                let has_ca_gate = st.has_linear(&format!("{pfx}.cross_attn.gate"));
                let ca_q_raw =
                    st.get_raw_qlinear(&format!("{pfx}.cross_attn.q"), hidden, hidden)?;
                let ca_q_gate = if has_ca_gate {
                    let gate_raw =
                        st.get_raw_qlinear(&format!("{pfx}.cross_attn.gate"), hidden, hidden)?;
                    RawQLinear::fuse_vertical(ca_q_raw, gate_raw)?
                        .into_packed(exec, num_shards)?
                } else {
                    ca_q_raw.into_packed(exec, num_shards)?
                };

                let ca_align_bias = if cfg.cross_alignment_radius > 0 {
                    let r = cfg.cross_alignment_radius;
                    let b = st.get_f32(&format!("{pfx}.cross_attn.align_bias"), &[heads, 2 * r + 1])?;
                    Some((b, r))
                } else {
                    None
                };

                let gu_out = st.linear_out_dim(&format!("{pfx}.ffn.gate_up"))?;
                ensure!(gu_out.is_multiple_of(2), "{pfx}.ffn.gate_up 输出维度必须为偶数");
                let ffn_dim = gu_out / 2;
                max_ffn = max_ffn.max(ffn_dim);

                let ctx_inj = if let Some(&ctx_idx) = dec_ctx_idx_map.get(&j) {
                    let ipfx = format!("dec.ctx_inj.{j}");
                    let mut out_proj = st.get_qlinear(
                        &format!("{ipfx}.out_proj"),
                        hidden,
                        hidden,
                        exec,
                        num_shards,
                    )?;
                    if let Some(gv) = st.get_opt_f32(&format!("{ipfx}.ctx_gate"), &[hidden])? {
                        out_proj.fold_output_gate(&gv)?;
                    }
                    Some((
                        ctx_idx,
                        CtxInjector {
                            norm_q: LayerNormParams::load_st(st, &format!("{ipfx}.norm_q"), hidden)?,
                            q_proj: st.get_qlinear(
                                &format!("{ipfx}.q_proj"),
                                hidden,
                                hidden,
                                exec,
                                num_shards,
                            )?,
                            out_proj,
                        },
                    ))
                } else {
                    None
                };

                blocks.push(DecoderBlock {
                    norm1: LayerNormParams::load_st(st, &format!("{pfx}.norm1"), hidden)?,
                    sa_qkv_gate,
                    has_sa_gate,
                    v_res_alpha,
                    sa_out: st.get_qlinear(
                        &format!("{pfx}.self_attn.out"),
                        hidden,
                        hidden,
                        exec,
                        num_shards,
                    )?,
                    norm_cross: LayerNormParams::load_st(st, &format!("{pfx}.norm_ca"), hidden)?,
                    ca_q_gate,
                    has_ca_gate,
                    ca_out: st.get_qlinear(
                        &format!("{pfx}.cross_attn.out"),
                        hidden,
                        hidden,
                        exec,
                        num_shards,
                    )?,
                    ca_align_bias,
                    norm2: LayerNormParams::load_st(st, &format!("{pfx}.norm2"), hidden)?,
                    ffn_gate_up: st.get_qlinear(
                        &format!("{pfx}.ffn.gate_up"),
                        hidden,
                        2 * ffn_dim,
                        exec,
                        num_shards,
                    )?,
                    ffn_down: st.get_qlinear(
                        &format!("{pfx}.ffn.down"),
                        ffn_dim,
                        hidden,
                        exec,
                        num_shards,
                    )?,
                    ffn_dim,
                    ctx_inj,
                });
            }
            let decoder_norm = LayerNormParams::load_st(st, "dec.final_norm", hidden)?;

            let bcap = max_beam.max(5);
            let branch_cap = engram.as_ref().map_or(0, |e| e.branch_dim);
            Ok(Self {
                hidden,
                heads,
                hd,
                qk_norm: cfg.qk_norm,
                norm_eps,
                rms_eps,
                n_dec,
                rope_cos,
                rope_sin,
                rope_max_pos,
                engram,
                blocks,
                decoder_norm,
                x_buf: Vec::with_capacity(bcap * hidden),
                h_buf: Vec::with_capacity(bcap * hidden),
                sa_qkv_gate_buf: Vec::with_capacity(bcap * 4 * hidden),
                ca_q_gate_buf: Vec::with_capacity(bcap * 2 * hidden),
                attn_out: Vec::with_capacity(bcap * hidden),
                proj_buf: Vec::with_capacity(bcap * hidden),
                v0_buf: Vec::with_capacity(bcap * hidden),
                ffn_gu_buf: Vec::with_capacity(bcap * 2 * max_ffn),
                ffn_act_buf: Vec::with_capacity(bcap * max_ffn),
                scores_buf: vec![0.0f32; 4 * (cfg.max_length + 1).max(80)],
                bias_buf: vec![0.0f32; cfg.max_length + 1],
                hz_mem: Vec::with_capacity(bcap * branch_cap),
                cm_mem: Vec::with_capacity(bcap * branch_cap),
                hz_kv: Vec::with_capacity(bcap * 2 * hidden),
                cm_kv: Vec::with_capacity(bcap * 2 * hidden),
                gemm,
            })
        })
    }

    pub(crate) fn from_onnx_bytes(
        bytes: &[u8],
        cfg: &ModelConfig,
        engram_spec: &EngramSpec,
        ctx_spec: Option<&ContextSpec>,
        max_beam: usize,
        num_shards: usize,
    ) -> Result<Self> {
        with_int8_gemm_executor(|exec| {
            let gemm = GemmScratch::new();
            let g = parse_onnx_model(bytes).context("解析 decoder.onnx 失败")?;
        let hidden = cfg.hidden;
        let heads = cfg.heads;
        ensure!(heads > 0 && hidden.is_multiple_of(heads), "decoder hidden/heads 维度非法");
        let hd = hidden / heads;
        ensure!(
            hd >= 2 && hd.is_multiple_of(2) && hd <= 128,
            "原生解码器单头维度必须为 2..=128 的偶数（实际 {hd}）"
        );
        let n_dec = cfg.decoder_layers;
        let norm_eps = if cfg.norm_eps.is_finite() && cfg.norm_eps > 0.0 {
            cfg.norm_eps
        } else {
            LN_EPS
        };
        let rms_eps = if cfg.rms_eps.is_finite() && cfg.rms_eps > 0.0 {
            cfg.rms_eps
        } else {
            RMS_EPS
        };

        let cos_t = g
            .initializers
            .get("rope_cos")
            .context("decoder.onnx 缺少 rope_cos")?;
        ensure!(cos_t.dims.len() == 2 && cos_t.dims[1] == hd / 2);
        let rope_max_pos = cos_t.dims[0];
        let rope_cos = cos_t.to_f32_vec()?;
        let rope_sin = g.get_f32("rope_sin", &[rope_max_pos, hd / 2])?;

        let engram = if cfg.engram_layer >= 0 {
            ensure!(
                engram_spec.mode == "dual_modal" || cfg.engram_mode == "dual_modal",
                "原生解码器当前仅支持 dual_modal Decoder Engram"
            );
            let embedding = g.get_engram_table("base.decoder_engram.embedding.weight")?;
            let table_rows = embedding.rows();
            let head_dim = embedding.head_dim();
            let branch_dim = cfg.engram_heads * head_dim;
            let hz_k_raw = g.get_raw_qlinear("/hanzi_key/MatMul_quant", branch_dim, hidden, None)?;
            let hz_v_raw =
                g.get_raw_qlinear("/hanzi_value/MatMul_quant", branch_dim, hidden, None)?;
            let cm_k_raw = g.get_raw_qlinear("/cross_key/MatMul_quant", branch_dim, hidden, None)?;
            let cm_v_raw =
                g.get_raw_qlinear("/cross_value/MatMul_quant", branch_dim, hidden, None)?;
            Some(DualModalEngramWeights {
                inject_layer: cfg.engram_layer as usize,
                embedding,
                table_rows,
                head_dim,
                heads: cfg.engram_heads,
                branch_dim,
                hanzi_kv: RawQLinear::fuse_vertical(hz_k_raw, hz_v_raw)?
                    .into_packed(exec, num_shards)?,
                hanzi_query_norm: g
                    .get_f32("base.decoder_engram.hanzi_query_norm.weight", &[hidden])?,
                hanzi_key_norm: g
                    .get_f32("base.decoder_engram.hanzi_key_norm.weight", &[hidden])?,
                cross_kv: RawQLinear::fuse_vertical(cm_k_raw, cm_v_raw)?
                    .into_packed(exec, num_shards)?,
                cross_query_norm: g
                    .get_f32("base.decoder_engram.cross_query_norm.weight", &[hidden])?,
                cross_key_norm: g
                    .get_f32("base.decoder_engram.cross_key_norm.weight", &[hidden])?,
            })
        } else {
            None
        };

        let mut dec_ctx_idx_map: HashMap<usize, usize> = HashMap::new();
        if let Some(cs) = ctx_spec {
            for (idx, &l) in cs.dec_ctx_layers.iter().enumerate() {
                dec_ctx_idx_map.insert(l, idx);
            }
        }

        let mut blocks = Vec::with_capacity(n_dec);
        let mut max_ffn = 0usize;
        for j in 0..n_dec {
            let sj = idx_suffix(j);
            let s_sa = idx_suffix(2 * j);
            let s_ca = idx_suffix(2 * j + 1);
            let pfx = format!("base.decoder.{j}");

            let v_res_alpha = g
                .get_f32_opt(&format!("{pfx}.self_attention.v_res_logit"), &[1, heads, 1, 1])?
                .map(|v| v.into_iter().map(sigmoid).collect());

            let sa_gate_name = format!("/gate{s_sa}/MatMul_quant");
            let has_sa_gate = g.has_linear_node(&sa_gate_name);
            let sa_qkv_raw = g.get_raw_qlinear(
                &format!("/qkv{sj}/MatMul_quant"),
                hidden,
                3 * hidden,
                Some(&format!("{pfx}.self_attention.qkv.bias")),
            )?;
            let sa_qkv_gate = if has_sa_gate {
                let gate_raw = g.get_raw_qlinear(&sa_gate_name, hidden, hidden, None)?;
                RawQLinear::fuse_vertical(sa_qkv_raw, gate_raw)?.into_packed(exec, num_shards)?
            } else {
                sa_qkv_raw.into_packed(exec, num_shards)?
            };

            let ca_gate_name = format!("/gate{s_ca}/MatMul_quant");
            let has_ca_gate = g.has_linear_node(&ca_gate_name);
            let ca_q_raw = g.get_raw_qlinear(
                &format!("/q{sj}/MatMul_quant"),
                hidden,
                hidden,
                Some(&format!("{pfx}.cross_attention.q.bias")),
            )?;
            let ca_q_gate = if has_ca_gate {
                let gate_raw = g.get_raw_qlinear(&ca_gate_name, hidden, hidden, None)?;
                RawQLinear::fuse_vertical(ca_q_raw, gate_raw)?.into_packed(exec, num_shards)?
            } else {
                ca_q_raw.into_packed(exec, num_shards)?
            };

            let ca_align_bias = if cfg.cross_alignment_radius > 0 {
                let r = cfg.cross_alignment_radius;
                let b = g.get_f32(
                    &format!("{pfx}.cross_attention.alignment_bias"),
                    &[heads, 2 * r + 1],
                )?;
                Some((b, r))
            } else {
                None
            };

            let gu_bias_name = format!("{pfx}.ffn.gate_up.bias");
            let gu_t = g
                .initializers
                .get(&gu_bias_name)
                .with_context(|| format!("decoder.onnx 缺少 {gu_bias_name}"))?;
            ensure!(gu_t.dims.len() == 1 && gu_t.dims[0] % 2 == 0);
            let ffn_dim = gu_t.dims[0] / 2;
            max_ffn = max_ffn.max(ffn_dim);

            let ctx_inj = if let Some(&ctx_idx) = dec_ctx_idx_map.get(&j) {
                let gate_vec =
                    g.get_f32_opt(&format!("dec_ctx_out_proj.{j}.gate_vec"), &[hidden])?;
                let mut out_proj = g.get_qlinear(
                    &format!("/dec_ctx_out_proj.{j}/proj/MatMul_quant"),
                    hidden,
                    hidden,
                    None,
                    exec,
                    num_shards,
                )?;
                if let Some(ref gv) = gate_vec {
                    out_proj.fold_output_gate(gv)?;
                }
                Some((
                    ctx_idx,
                    CtxInjector {
                        norm_q: LayerNormParams::load(&g, &format!("dec_ctx_norm_q.{j}"), hidden)?,
                        q_proj: g.get_qlinear(
                            &format!("/dec_ctx_q_proj.{j}/MatMul_quant"),
                            hidden,
                            hidden,
                            Some(&format!("dec_ctx_q_proj.{j}.bias")),
                            exec,
                            num_shards,
                        )?,
                        out_proj,
                    },
                ))
            } else {
                None
            };

            blocks.push(DecoderBlock {
                norm1: LayerNormParams::load(&g, &format!("{pfx}.norm1"), hidden)?,
                sa_qkv_gate,
                has_sa_gate,
                v_res_alpha,
                sa_out: g.get_qlinear(
                    &format!("/out{s_sa}/MatMul_quant"),
                    hidden,
                    hidden,
                    Some(&format!("{pfx}.self_attention.out.bias")),
                    exec,
                    num_shards,
                )?,
                norm_cross: LayerNormParams::load(&g, &format!("{pfx}.norm_cross"), hidden)?,
                ca_q_gate,
                has_ca_gate,
                ca_out: g.get_qlinear(
                    &format!("/out{s_ca}/MatMul_quant"),
                    hidden,
                    hidden,
                    Some(&format!("{pfx}.cross_attention.out.bias")),
                    exec,
                    num_shards,
                )?,
                ca_align_bias,
                norm2: LayerNormParams::load(&g, &format!("{pfx}.norm2"), hidden)?,
                ffn_gate_up: g.get_qlinear(
                    &format!("/ffn/gate_up{sj}/MatMul_quant"),
                    hidden,
                    2 * ffn_dim,
                    Some(&gu_bias_name),
                    exec,
                    num_shards,
                )?,
                ffn_down: g.get_qlinear(
                    &format!("/ffn/down{sj}/MatMul_quant"),
                    ffn_dim,
                    hidden,
                    Some(&format!("{pfx}.ffn.down.bias")),
                    exec,
                    num_shards,
                )?,
                ffn_dim,
                ctx_inj,
            });
        }
        let decoder_norm = LayerNormParams::load(&g, "base.decoder_norm", hidden)?;

        let bcap = max_beam.max(5);
        let branch_cap = engram.as_ref().map_or(0, |e| e.branch_dim);
        Ok(Self {
            hidden,
            heads,
            hd,
            qk_norm: cfg.qk_norm,
            norm_eps,
            rms_eps,
            n_dec,
            rope_cos,
            rope_sin,
            rope_max_pos,
            engram,
            blocks,
            decoder_norm,
            x_buf: Vec::with_capacity(bcap * hidden),
            h_buf: Vec::with_capacity(bcap * hidden),
            sa_qkv_gate_buf: Vec::with_capacity(bcap * 4 * hidden),
            ca_q_gate_buf: Vec::with_capacity(bcap * 2 * hidden),
            attn_out: Vec::with_capacity(bcap * hidden),
            proj_buf: Vec::with_capacity(bcap * hidden),
            v0_buf: Vec::with_capacity(bcap * hidden),
            ffn_gu_buf: Vec::with_capacity(bcap * 2 * max_ffn),
            ffn_act_buf: Vec::with_capacity(bcap * max_ffn),
            scores_buf: vec![0.0f32; 4 * (cfg.max_length + 1).max(80)],
            bias_buf: vec![0.0f32; cfg.max_length + 1],
            hz_mem: Vec::with_capacity(bcap * branch_cap),
            cm_mem: Vec::with_capacity(bcap * branch_cap),
            hz_kv: Vec::with_capacity(bcap * 2 * hidden),
            cm_kv: Vec::with_capacity(bcap * 2 * hidden),
            gemm,
        })
        })
    }

    pub(crate) fn clear_scratch_zeroize(&mut self) {
        self.x_buf.zeroize();
        self.h_buf.zeroize();
        self.sa_qkv_gate_buf.zeroize();
        self.ca_q_gate_buf.zeroize();
        self.attn_out.zeroize();
        self.proj_buf.zeroize();
        self.v0_buf.zeroize();
        self.ffn_gu_buf.zeroize();
        self.ffn_act_buf.zeroize();
        self.scores_buf.zeroize();
        self.bias_buf.zeroize();
        self.hz_mem.zeroize();
        self.cm_mem.zeroize();
        self.hz_kv.zeroize();
        self.cm_kv.zeroize();
        self.gemm.zeroize_buffers();
    }

    /// 执行单步多束增量解码并输出最终隐藏态 `out_hidden [width, hidden]`。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_step(
        &mut self,
        arch: Arch,
        pool: Option<&HybridSpinPool>,
        x_in: &[f32],
        width: usize,
        pointer: usize,
        shared_prefix_len: usize,
        hashes: &[i64],
        enc_out: &NativeEncoderOutput,
        src_len: usize,
        dec_ctx_kvs: Option<(&[Vec<f32>], usize)>,
        skip_hidden: bool,
        cache: &mut NativeDecoderCache,
        out_hidden: &mut Vec<f32>,
    ) -> Result<()> {
        ensure!(
            pointer < self.rope_max_pos && pointer < cache.max_len,
            "解码步索引越界：{pointer}"
        );
        cache.ensure_beam_capacity(width);
        let h_dim = self.hidden;
        let heads = self.heads;
        let hd = self.hd;
        let half = hd / 2;
        let scale = (hd as f32).powf(-0.5);
        let engram_scale = (h_dim as f32).powf(-0.5);
        let cos_r = &self.rope_cos[pointer * half..(pointer + 1) * half];
        let sin_r = &self.rope_sin[pointer * half..(pointer + 1) * half];

        self.x_buf.resize(width * h_dim, 0.0);
        self.x_buf.copy_from_slice(&x_in[..width * h_dim]);
        self.h_buf.resize(width * h_dim, 0.0);
        self.attn_out.resize(width * h_dim, 0.0);
        self.proj_buf.resize(width * h_dim, 0.0);
        let max_keys = (pointer + 1)
            .max(src_len)
            .max(dec_ctx_kvs.map_or(0, |(_, s)| s));
        let score_need = width.max(4) * max_keys;
        if self.scores_buf.len() < score_need {
            self.scores_buf.resize(score_need, 0.0);
        }
        if self.bias_buf.len() < src_len {
            self.bias_buf.resize(src_len, 0.0);
        }

        let max_len = cache.max_len;

        for j in 0..self.n_dec {
            // 可选 DualModal Decoder Engram 注入（步 0 汉字分支门控恒为 0，跳过查表与投影）
            if let Some(ref eng) = self.engram
                && j == eng.inject_layer
            {
                let t_eng = profile::start_timer();
                let cols = 2 * eng.heads;
                ensure!(hashes.len() >= width * cols, "解码器 Engram 哈希列数不足");
                self.cm_mem.resize(width * eng.branch_dim, 0.0);
                if pointer > 0 {
                    self.hz_mem.resize(width * eng.branch_dim, 0.0);
                    for b in 0..width {
                        let hz_dst =
                            &mut self.hz_mem[b * eng.branch_dim..(b + 1) * eng.branch_dim];
                        let cm_dst =
                            &mut self.cm_mem[b * eng.branch_dim..(b + 1) * eng.branch_dim];
                        for eh in 0..eng.heads {
                            let hi = hashes[b * cols + eh] as usize;
                            let ci = hashes[b * cols + eng.heads + eh] as usize;
                            ensure!(
                                hi < eng.table_rows && ci < eng.table_rows,
                                "解码器 Engram 哈希索引越界"
                            );
                            let hd_off = eh * eng.head_dim;
                            gather_engram_row_into(
                                &eng.embedding,
                                hi,
                                &mut hz_dst[hd_off..hd_off + eng.head_dim],
                            );
                            gather_engram_row_into(
                                &eng.embedding,
                                ci,
                                &mut cm_dst[hd_off..hd_off + eng.head_dim],
                            );
                        }
                    }
                    self.hz_kv.resize(width * 2 * h_dim, 0.0);
                    eng.hanzi_kv.forward(
                        arch,
                        pool,
                        &mut self.gemm,
                        &self.hz_mem,
                        width,
                        &mut self.hz_kv,
                    );
                } else {
                    for b in 0..width {
                        let cm_dst =
                            &mut self.cm_mem[b * eng.branch_dim..(b + 1) * eng.branch_dim];
                        for eh in 0..eng.heads {
                            let ci = hashes[b * cols + eng.heads + eh] as usize;
                            ensure!(ci < eng.table_rows, "解码器 Engram 哈希索引越界");
                            let hd_off = eh * eng.head_dim;
                            gather_engram_row_into(
                                &eng.embedding,
                                ci,
                                &mut cm_dst[hd_off..hd_off + eng.head_dim],
                            );
                        }
                    }
                }
                self.cm_kv.resize(width * 2 * h_dim, 0.0);
                eng.cross_kv.forward(
                    arch,
                    pool,
                    &mut self.gemm,
                    &self.cm_mem,
                    width,
                    &mut self.cm_kv,
                );

                fused_dual_engram_gate_add_rows(
                    arch,
                    &mut self.x_buf,
                    (pointer > 0).then_some(self.hz_kv.as_slice()),
                    &eng.hanzi_query_norm,
                    &eng.hanzi_key_norm,
                    &self.cm_kv,
                    &eng.cross_query_norm,
                    &eng.cross_key_norm,
                    width,
                    h_dim,
                    self.rms_eps,
                    engram_scale,
                );
                profile::record(ProfileBucket::DecEngram, t_eng);
            }

            let blk = &self.blocks[j];

            // 1. 单步增量自注意力（融合 LayerNorm+量化，原地写入 KV Cache 并复用共享前缀）
            let sa_stride = if blk.has_sa_gate { 4 * h_dim } else { 3 * h_dim };
            self.sa_qkv_gate_buf.resize(width * sa_stride, 0.0);
            let t_q = profile::start_timer();
            blk.sa_qkv_gate.forward_after_layernorm(
                arch,
                pool,
                &mut self.gemm,
                &self.x_buf,
                &blk.norm1.weight,
                &blk.norm1.bias,
                self.norm_eps,
                width,
                &mut self.sa_qkv_gate_buf,
            );
            profile::record(ProfileBucket::DecQLinear, t_q);
            if j == 0 {
                self.v0_buf.resize(width * h_dim, 0.0);
                for b in 0..width {
                    let row = &self.sa_qkv_gate_buf[b * sa_stride..(b + 1) * sa_stride];
                    self.v0_buf[b * h_dim..(b + 1) * h_dim]
                        .copy_from_slice(&row[2 * h_dim..3 * h_dim]);
                }
            }

            let is_last_skip = skip_hidden && j + 1 == self.n_dec;
            let t_sdpa = profile::start_timer();
            sdpa_decoder_self_all_heads(
                arch,
                &self.sa_qkv_gate_buf,
                sa_stride,
                width,
                heads,
                hd,
                max_len,
                pointer,
                shared_prefix_len,
                scale,
                self.qk_norm,
                self.rms_eps,
                cos_r,
                sin_r,
                blk.v_res_alpha.as_deref(),
                &self.v0_buf,
                is_last_skip,
                &mut cache.k_layers[j],
                &mut cache.v_layers[j],
                &mut self.scores_buf,
                &mut self.attn_out,
            );
            profile::record(ProfileBucket::DecSdpa, t_sdpa);

            // 强制前缀步只需更新各层自注意力 KV 缓存；末层写入后可直接提前返回，省去末层 CA/FFN/Norm。
            if is_last_skip {
                out_hidden.resize(width * h_dim, 0.0);
                return Ok(());
            }

            if blk.has_sa_gate {
                mul_sigmoid_strided_inplace(
                    arch,
                    &mut self.attn_out,
                    &self.sa_qkv_gate_buf,
                    width,
                    h_dim,
                    sa_stride,
                    3 * h_dim,
                );
            }
            let t_q = profile::start_timer();
            blk.sa_out.forward_add(
                arch,
                pool,
                &mut self.gemm,
                &self.attn_out,
                width,
                &mut self.x_buf,
            );
            profile::record(ProfileBucket::DecQLinear, t_q);

            // 2. 拼音跨注意力（共享编码器输出 cross_k[j] / cross_v[j]）
            let ca_stride = if blk.has_ca_gate { 2 * h_dim } else { h_dim };
            self.ca_q_gate_buf.resize(width * ca_stride, 0.0);
            let t_q = profile::start_timer();
            blk.ca_q_gate.forward_after_layernorm(
                arch,
                pool,
                &mut self.gemm,
                &self.x_buf,
                &blk.norm_cross.weight,
                &blk.norm_cross.bias,
                self.norm_eps,
                width,
                &mut self.ca_q_gate_buf,
            );
            profile::record(ProfileBucket::DecQLinear, t_q);
            let mk = &enc_out.cross_k[j];
            let mv = &enc_out.cross_v[j];
            let t_sdpa = profile::start_timer();
            sdpa_decoder_ca_all_heads(
                arch,
                &self.ca_q_gate_buf,
                ca_stride,
                width,
                mk,
                mv,
                heads,
                src_len,
                hd,
                scale,
                self.qk_norm,
                self.rms_eps,
                cos_r,
                sin_r,
                pointer,
                blk.ca_align_bias.as_ref().map(|(t, r)| (t.as_slice(), *r)),
                &mut self.bias_buf,
                &mut self.scores_buf,
                &mut self.attn_out,
            );
            profile::record(ProfileBucket::DecSdpa, t_sdpa);
            if blk.has_ca_gate {
                mul_sigmoid_strided_inplace(
                    arch,
                    &mut self.attn_out,
                    &self.ca_q_gate_buf,
                    width,
                    h_dim,
                    ca_stride,
                    h_dim,
                );
            }
            let t_q = profile::start_timer();
            blk.ca_out.forward_add(
                arch,
                pool,
                &mut self.gemm,
                &self.attn_out,
                width,
                &mut self.x_buf,
            );
            profile::record(ProfileBucket::DecQLinear, t_q);

            // 3. FFN（融合 LayerNorm+量化+SwiGLU）
            self.ffn_gu_buf.resize(width * 2 * blk.ffn_dim, 0.0);
            self.ffn_act_buf.resize(width * blk.ffn_dim, 0.0);
            let t_q = profile::start_timer();
            blk.ffn_gate_up.forward_swiglu_after_layernorm(
                arch,
                pool,
                &mut self.gemm,
                &self.x_buf,
                &blk.norm2.weight,
                &blk.norm2.bias,
                self.norm_eps,
                width,
                blk.ffn_dim,
                &mut self.ffn_gu_buf,
                &mut self.ffn_act_buf,
            );
            blk.ffn_down.forward_add(
                arch,
                pool,
                &mut self.gemm,
                &self.ffn_act_buf,
                width,
                &mut self.x_buf,
            );
            profile::record(ProfileBucket::DecQLinear, t_q);

            // 4. 前文跨注意力注入（无前文且无偏置时严格输出 0，直接跳过）
            if let (Some((ctx_idx, inj)), Some((kvs, ctx_slots))) = (&blk.ctx_inj, dec_ctx_kvs)
                && (ctx_slots > 1 || inj.out_proj.has_bias())
            {
                let t_ci = profile::start_timer();
                inj.q_proj.forward_after_layernorm(
                    arch,
                    pool,
                    &mut self.gemm,
                    &self.x_buf,
                    &inj.norm_q.weight,
                    &inj.norm_q.bias,
                    self.norm_eps,
                    width,
                    &mut self.proj_buf,
                );
                let ck = &kvs[2 * ctx_idx];
                let cv = &kvs[2 * ctx_idx + 1];
                sdpa_multihead_shared_kv(
                    arch,
                    &self.proj_buf,
                    hd,
                    h_dim,
                    width,
                    ck,
                    cv,
                    heads,
                    ctx_slots,
                    hd,
                    scale,
                    &mut self.scores_buf,
                    &mut self.attn_out,
                );
                inj.out_proj.forward_add(
                    arch,
                    pool,
                    &mut self.gemm,
                    &self.attn_out,
                    width,
                    &mut self.x_buf,
                );
                profile::record(ProfileBucket::DecCtxInj, t_ci);
            }
        }

        out_hidden.resize(width * h_dim, 0.0);
        layer_norm_rows(
            arch,
            &self.x_buf,
            &self.decoder_norm.weight,
            &self.decoder_norm.bias,
            width,
            h_dim,
            self.norm_eps,
            out_hidden,
        );
        Ok(())
    }
}
