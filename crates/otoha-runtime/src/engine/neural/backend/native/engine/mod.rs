//! Otoha v2 纯 Rust SIMD 原生推理引擎（按前文编码器与编解码器拆分子模块）。
//!
//! 许可证：GPL-3.0-or-later

mod ctx_encoder;
mod seq2seq;

pub(crate) use ctx_encoder::NativeContextEncoder;
pub(crate) use seq2seq::{NativeDecoder, NativeDecoderCache, NativeEncoder, NativeEncoderOutput};

use super::{
    onnx_loader::{OnnxGraph, QLinear},
    safetensors::SafeTensorsFile,
};
use anyhow::Result;
use zeroize::Zeroize;

const LN_EPS: f32 = 1e-5;
const RMS_EPS: f32 = 1e-6;

/// 辅助函数：生成 PyTorch ONNX 导出时的节点序号后缀（0 -> `""`，k -> `"_k"`）。
fn idx_suffix(i: usize) -> String {
    if i == 0 {
        String::new()
    } else {
        format!("_{i}")
    }
}

/// LayerNorm 权重对。
struct LayerNormParams {
    weight: Vec<f32>,
    bias: Vec<f32>,
}

impl LayerNormParams {
    fn load(g: &OnnxGraph<'_>, prefix: &str, dim: usize) -> Result<Self> {
        Ok(Self {
            weight: g.get_f32(&format!("{prefix}.weight"), &[dim])?,
            bias: g.get_f32(&format!("{prefix}.bias"), &[dim])?,
        })
    }

    fn load_st(st: &SafeTensorsFile<'_>, prefix: &str, dim: usize) -> Result<Self> {
        Ok(Self {
            weight: st.get_f32(&format!("{prefix}.weight"), &[dim])?,
            bias: st.get_f32(&format!("{prefix}.bias"), &[dim])?,
        })
    }
}

/// 前文跨注意力注入层（`norm_q` + `q_proj` + 已将 `gate_vec` 离线折叠进权重的 `out_proj`）。
struct CtxInjector {
    norm_q: LayerNormParams,
    q_proj: QLinear,
    out_proj: QLinear,
}


fn append_heads_inplace(
    dst: &mut Vec<f32>,
    old_len: usize,
    delta: &[f32],
    delta_len: usize,
    heads: usize,
    hd: usize,
    scratch: &mut Vec<f32>,
) {
    let old_stride = old_len * hd;
    let delta_stride = delta_len * hd;
    let needed = heads * (old_len + delta_len) * hd;
    scratch.clear();
    if scratch.capacity() < needed {
        scratch.reserve(needed - scratch.capacity());
    }
    for h in 0..heads {
        if old_stride > 0 {
            scratch.extend_from_slice(&dst[h * old_stride..(h + 1) * old_stride]);
        }
        scratch.extend_from_slice(&delta[h * delta_stride..(h + 1) * delta_stride]);
    }
    dst.clear();
    dst.extend_from_slice(scratch);
    scratch.zeroize();
    scratch.clear();
}

fn split_kv_heads(
    kv_flat: &[f32],
    seq_len: usize,
    heads: usize,
    hd: usize,
    k_out: &mut Vec<f32>,
    v_out: &mut Vec<f32>,
) {
    let hidden = heads * hd;
    k_out.resize(heads * seq_len * hd, 0.0);
    v_out.resize(heads * seq_len * hd, 0.0);
    for t in 0..seq_len {
        let row = &kv_flat[t * 2 * hidden..(t + 1) * 2 * hidden];
        for h in 0..heads {
            let k_dst = &mut k_out[(h * seq_len + t) * hd..(h * seq_len + t + 1) * hd];
            k_dst.copy_from_slice(&row[h * hd..(h + 1) * hd]);
            let v_dst = &mut v_out[(h * seq_len + t) * hd..(h * seq_len + t + 1) * hd];
            v_dst.copy_from_slice(&row[hidden + h * hd..hidden + (h + 1) * hd]);
        }
    }
}

// ============================================================================
// 拼音编码器（NativeEncoder）
// ============================================================================

