//! 归一化、激活、深度卷积、RoPE、残差混合与 Engram 查表/门控算子。
//!
//! 许可证：GPL-3.0-or-later

use super::{f16_lut, sigmoid, sigmoid_f32s, silu, silu_f32s};
use crate::engine::neural::backend::native::onnx_loader::EngramTable;
use pulp::{Arch, Simd, WithSimd};

/// 向量化读取 `EngramTable`（`Fp16` / `Int8Row` / `Int4Row`）单行并反量化至 `dst`。
#[inline]
pub(in crate::engine::neural::backend::native) fn gather_engram_row_into(table: &EngramTable, row_idx: usize, dst: &mut [f32]) {
    let lut = f16_lut();
    match table {
        EngramTable::Fp16 { data, head_dim, .. } => {
            let src = &data[row_idx * head_dim..(row_idx + 1) * head_dim];
            for (d, &bits) in dst.iter_mut().zip(src.iter()) {
                *d = lut[bits as usize];
            }
        }
        EngramTable::Int8Row {
            data,
            scales_f16,
            head_dim,
            ..
        } => {
            let sc = lut[scales_f16[row_idx] as usize];
            let src = &data[row_idx * head_dim..(row_idx + 1) * head_dim];
            for (d, &q) in dst.iter_mut().zip(src.iter()) {
                *d = (q as f32) * sc;
            }
        }
        EngramTable::Int4Row {
            packed,
            scales_f16,
            head_dim,
            ..
        } => {
            let sc = lut[scales_f16[row_idx] as usize];
            let half = head_dim / 2;
            let src = &packed[row_idx * half..(row_idx + 1) * half];
            for (j, &b) in src.iter().enumerate() {
                let lo = ((b & 0x0F) as i32 - 8) as f32;
                let hi = ((b >> 4) as i32 - 8) as f32;
                dst[2 * j] = lo * sc;
                dst[2 * j + 1] = hi * sc;
            }
        }
    }
}

/// 逐行 LayerNorm（`eps = 1e-5`）。
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn layer_norm_rows(
    arch: Arch,
    x: &[f32],
    weight: &[f32],
    bias: &[f32],
    rows: usize,
    dim: usize,
    eps: f32,
    out: &mut [f32],
) {
    struct Kernel<'a> {
        x: &'a [f32],
        weight: &'a [f32],
        bias: &'a [f32],
        rows: usize,
        dim: usize,
        eps: f32,
        out: &'a mut [f32],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let inv_d = 1.0 / (self.dim as f32);
            let (wv, wt) = S::as_simd_f32s(self.weight);
            let (bv, bt) = S::as_simd_f32s(self.bias);
            for r in 0..self.rows {
                let row = &self.x[r * self.dim..(r + 1) * self.dim];
                let dst = &mut self.out[r * self.dim..(r + 1) * self.dim];
                let (rv, rt) = S::as_simd_f32s(row);
                let mut sum_v = simd.splat_f32s(0.0);
                for &v in rv {
                    sum_v = simd.add_f32s(sum_v, v);
                }
                let mut sum = simd.reduce_sum_f32s(sum_v);
                for &v in rt {
                    sum += v;
                }
                let mean = sum * inv_d;
                let mean_v = simd.splat_f32s(mean);
                let mut var_v = simd.splat_f32s(0.0);
                for &v in rv {
                    let d = simd.sub_f32s(v, mean_v);
                    var_v = simd.mul_add_e_f32s(d, d, var_v);
                }
                let mut var = simd.reduce_sum_f32s(var_v);
                for &v in rt {
                    let d = v - mean;
                    var += d * d;
                }
                let inv_std = 1.0 / (var * inv_d + self.eps).sqrt();
                let inv_std_v = simd.splat_f32s(inv_std);
                let (ov, ot) = S::as_mut_simd_f32s(dst);
                for (((o, &v), &w), &b) in ov.iter_mut().zip(rv.iter()).zip(wv.iter()).zip(bv.iter()) {
                    let norm = simd.mul_f32s(simd.sub_f32s(v, mean_v), inv_std_v);
                    *o = simd.mul_add_e_f32s(norm, w, b);
                }
                for (((o, &v), &w), &b) in ot.iter_mut().zip(rt.iter()).zip(wt.iter()).zip(bt.iter()) {
                    *o = (v - mean) * inv_std * w + b;
                }
            }
        }
    }
    arch.dispatch(Kernel {
        x,
        weight,
        bias,
        rows,
        dim,
        eps,
        out,
    });
}

/// 向量化原地无参单位 RMSNorm（对应 `UnitRMSNorm(eps=1e-6)`，用于可选 `qk_norm`）。
#[inline(always)]
pub(in crate::engine::neural::backend::native) fn unit_rms_norm_simd<S: Simd>(simd: S, x: &mut [f32], eps: f32) {
    let (xv, xt) = S::as_simd_f32s(x);
    let mut sq_v = simd.splat_f32s(0.0);
    for &v in xv {
        sq_v = simd.mul_add_e_f32s(v, v, sq_v);
    }
    let mut sq = simd.reduce_sum_f32s(sq_v);
    for &v in xt {
        sq += v * v;
    }
    let inv = 1.0 / (sq / (x.len() as f32) + eps).sqrt();
    let inv_v = simd.splat_f32s(inv);
    let (xvm, xtm) = S::as_mut_simd_f32s(x);
    for v in xvm {
        *v = simd.mul_f32s(*v, inv_v);
    }
    for v in xtm {
        *v *= inv;
    }
}

/// 原地无参单位 RMSNorm（供编码器 KV 拆分等单次调用复用）。
pub(in crate::engine::neural::backend::native) fn unit_rms_norm_inplace(x: &mut [f32], eps: f32) {
    let mut sq = 0.0f32;
    for &v in x.iter() {
        sq += v * v;
    }
    let inv = 1.0 / (sq / (x.len() as f32) + eps).sqrt();
    for v in x.iter_mut() {
        *v *= inv;
    }
}

/// 单遍计算 `dot(RMSNorm(x, q_w), RMSNorm(k, k_w)) * scale` 并返回签名平方根门控值。
#[inline(always)]
fn engram_gate_one_pass_simd<S: Simd>(
    simd: S,
    x: &[f32],
    k: &[f32],
    q_w: &[f32],
    k_w: &[f32],
    eps: f32,
    scale: f32,
) -> f32 {
    let (xv, xt) = S::as_simd_f32s(x);
    let (kv, kt) = S::as_simd_f32s(k);
    let (qwv, qwt) = S::as_simd_f32s(q_w);
    let (kwv, kwt) = S::as_simd_f32s(k_w);
    let mut sq_x_v = simd.splat_f32s(0.0);
    let mut sq_k_v = simd.splat_f32s(0.0);
    let mut dot_v = simd.splat_f32s(0.0);
    for (((&xi, &ki), &qwi), &kwi) in xv.iter().zip(kv.iter()).zip(qwv.iter()).zip(kwv.iter()) {
        sq_x_v = simd.mul_add_e_f32s(xi, xi, sq_x_v);
        sq_k_v = simd.mul_add_e_f32s(ki, ki, sq_k_v);
        let xq = simd.mul_f32s(xi, qwi);
        let kk = simd.mul_f32s(ki, kwi);
        dot_v = simd.mul_add_e_f32s(xq, kk, dot_v);
    }
    let mut sq_x = simd.reduce_sum_f32s(sq_x_v);
    let mut sq_k = simd.reduce_sum_f32s(sq_k_v);
    let mut dot_raw = simd.reduce_sum_f32s(dot_v);
    for (((&xi, &ki), &qwi), &kwi) in xt.iter().zip(kt.iter()).zip(qwt.iter()).zip(kwt.iter()) {
        sq_x += xi * xi;
        sq_k += ki * ki;
        dot_raw += (xi * qwi) * (ki * kwi);
    }
    let inv_d = 1.0 / (x.len() as f32);
    let inv_x = 1.0 / (sq_x * inv_d + eps).sqrt();
    let inv_k = 1.0 / (sq_k * inv_d + eps).sqrt();
    let dot = dot_raw * inv_x * inv_k * scale;
    let sign = if dot > 0.0 {
        1.0
    } else if dot < 0.0 {
        -1.0
    } else {
        0.0
    };
    sigmoid(sign * dot.abs().max(1e-6).sqrt())
}

/// 单派发融合编码器 Engram 门控与残差累加：
/// 一次 `arch.dispatch` 内逐行融合 `RMSNorm(x_query)` + `RMSNorm(k)` + 签名平方根门控 + `x_dst += g * v`。
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn fused_engram_gate_add_rows(
    arch: Arch,
    x_query: &[f32],
    kv: &[f32],
    q_w: &[f32],
    k_w: &[f32],
    rows: usize,
    dim: usize,
    eps: f32,
    scale: f32,
    x_dst: &mut [f32],
) {
    struct Kernel<'a> {
        x_query: &'a [f32],
        kv: &'a [f32],
        q_w: &'a [f32],
        k_w: &'a [f32],
        rows: usize,
        dim: usize,
        eps: f32,
        scale: f32,
        x_dst: &'a mut [f32],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let d = self.dim;
            for r in 0..self.rows {
                let xq = &self.x_query[r * d..(r + 1) * d];
                let kv_row = &self.kv[r * 2 * d..(r + 1) * 2 * d];
                let g = engram_gate_one_pass_simd(
                    simd,
                    xq,
                    &kv_row[..d],
                    self.q_w,
                    self.k_w,
                    self.eps,
                    self.scale,
                );
                let gv = simd.splat_f32s(g);
                let dst = &mut self.x_dst[r * d..(r + 1) * d];
                let (dv, dt) = S::as_mut_simd_f32s(dst);
                let (vv, vt) = S::as_simd_f32s(&kv_row[d..]);
                for (di, &vi) in dv.iter_mut().zip(vv.iter()) {
                    *di = simd.mul_add_e_f32s(gv, vi, *di);
                }
                for (di, &vi) in dt.iter_mut().zip(vt.iter()) {
                    *di += g * vi;
                }
            }
        }
    }
    arch.dispatch(Kernel {
        x_query,
        kv,
        q_w,
        k_w,
        rows,
        dim,
        eps,
        scale,
        x_dst,
    });
}

/// 单派发融合解码器双模态（汉字 + 跨模态）Engram 门控与残差累加。
///
/// 保持两分支均以修改前的原始 `x_buf` 计算门控，再单遍写回 `x_buf += g_hz * hz_v + g_cm * cm_v`。
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn fused_dual_engram_gate_add_rows(
    arch: Arch,
    x_buf: &mut [f32],
    hz_kv: Option<&[f32]>,
    hz_qw: &[f32],
    hz_kw: &[f32],
    cm_kv: &[f32],
    cm_qw: &[f32],
    cm_kw: &[f32],
    rows: usize,
    dim: usize,
    eps: f32,
    scale: f32,
) {
    struct Kernel<'a> {
        x_buf: &'a mut [f32],
        hz_kv: Option<&'a [f32]>,
        hz_qw: &'a [f32],
        hz_kw: &'a [f32],
        cm_kv: &'a [f32],
        cm_qw: &'a [f32],
        cm_kw: &'a [f32],
        rows: usize,
        dim: usize,
        eps: f32,
        scale: f32,
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let d = self.dim;
            for r in 0..self.rows {
                let x_row = &mut self.x_buf[r * d..(r + 1) * d];
                let cm_row = &self.cm_kv[r * 2 * d..(r + 1) * 2 * d];
                let cm_g = engram_gate_one_pass_simd(
                    simd,
                    x_row,
                    &cm_row[..d],
                    self.cm_qw,
                    self.cm_kw,
                    self.eps,
                    self.scale,
                );
                if let Some(hz_all) = self.hz_kv {
                    let hz_row = &hz_all[r * 2 * d..(r + 1) * 2 * d];
                    let hz_g = engram_gate_one_pass_simd(
                        simd,
                        x_row,
                        &hz_row[..d],
                        self.hz_qw,
                        self.hz_kw,
                        self.eps,
                        self.scale,
                    );
                    let hz_gv = simd.splat_f32s(hz_g);
                    let cm_gv = simd.splat_f32s(cm_g);
                    let (dv, dt) = S::as_mut_simd_f32s(x_row);
                    let (hv, ht) = S::as_simd_f32s(&hz_row[d..]);
                    let (cv, ct) = S::as_simd_f32s(&cm_row[d..]);
                    for ((di, &hi), &ci) in dv.iter_mut().zip(hv.iter()).zip(cv.iter()) {
                        let tmp = simd.mul_add_e_f32s(hz_gv, hi, *di);
                        *di = simd.mul_add_e_f32s(cm_gv, ci, tmp);
                    }
                    for ((di, &hi), &ci) in dt.iter_mut().zip(ht.iter()).zip(ct.iter()) {
                        *di += hz_g * hi + cm_g * ci;
                    }
                } else {
                    let cm_gv = simd.splat_f32s(cm_g);
                    let (dv, dt) = S::as_mut_simd_f32s(x_row);
                    let (cv, ct) = S::as_simd_f32s(&cm_row[d..]);
                    for (di, &ci) in dv.iter_mut().zip(cv.iter()) {
                        *di = simd.mul_add_e_f32s(cm_gv, ci, *di);
                    }
                    for (di, &ci) in dt.iter_mut().zip(ct.iter()) {
                        *di += cm_g * ci;
                    }
                }
            }
        }
    }
    arch.dispatch(Kernel {
        x_buf,
        hz_kv,
        hz_qw,
        hz_kw,
        cm_kv,
        cm_qw,
        cm_kw,
        rows,
        dim,
        eps,
        scale,
    });
}

/// 单遍多编码层加权求和：`out[i] = sum_l weights[l] * layers[l][i]`（仅一次写回内存）。
pub(in crate::engine::neural::backend::native) fn weighted_sum_layers_simd(
    arch: Arch,
    layers: &[Vec<f32>],
    weights: &[f32],
    out: &mut [f32],
) {
    struct Kernel<'a> {
        layers: &'a [Vec<f32>],
        weights: &'a [f32],
        out: &'a mut [f32],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let n = self.out.len();
            let mut active: [(&[f32], f32); 32] = [(&[], 0.0); 32];
            let mut count = 0usize;
            for (lv, &w) in self.layers.iter().zip(self.weights.iter()) {
                if w != 0.0 && count < active.len() {
                    active[count] = (&lv[..n], w);
                    count += 1;
                }
            }
            if count == 0 {
                self.out.fill(0.0);
                return;
            }
            let (ov, ot) = S::as_mut_simd_f32s(self.out);
            let n_vec = ov.len();
            let (l0, w0) = active[0];
            let (l0v, l0t) = S::as_simd_f32s(l0);
            let w0v = simd.splat_f32s(w0);
            for i in 0..n_vec {
                ov[i] = simd.mul_f32s(l0v[i], w0v);
            }
            for i in 0..ot.len() {
                ot[i] = l0t[i] * w0;
            }
            for &(li, wi) in &active[1..count] {
                let (liv, lit) = S::as_simd_f32s(li);
                let wiv = simd.splat_f32s(wi);
                for i in 0..n_vec {
                    ov[i] = simd.mul_add_e_f32s(liv[i], wiv, ov[i]);
                }
                for i in 0..ot.len() {
                    ot[i] += lit[i] * wi;
                }
            }
        }
    }
    arch.dispatch(Kernel {
        layers,
        weights,
        out,
    });
}

/// 编码器 Value Residual 向量化混合：`v[h, ..] = (1 - alpha[h]) * v[h, ..] + alpha[h] * v0[h, ..]`。
pub(in crate::engine::neural::backend::native) fn blend_v_residual_heads(
    arch: Arch,
    v_heads: &mut [f32],
    v0_heads: &[f32],
    alphas: &[f32],
    head_stride: usize,
) {
    struct Kernel<'a> {
        v: &'a mut [f32],
        v0: &'a [f32],
        alphas: &'a [f32],
        head_stride: usize,
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            for (head, &alpha) in self.alphas.iter().enumerate() {
                let one_minus = 1.0 - alpha;
                let a_v = simd.splat_f32s(alpha);
                let om_v = simd.splat_f32s(one_minus);
                let start = head * self.head_stride;
                let end = start + self.head_stride;
                let (vv, vt) = S::as_mut_simd_f32s(&mut self.v[start..end]);
                let (v0v, v0t) = S::as_simd_f32s(&self.v0[start..end]);
                for (vi, &v0i) in vv.iter_mut().zip(v0v.iter()) {
                    *vi = simd.mul_add_e_f32s(a_v, v0i, simd.mul_f32s(om_v, *vi));
                }
                for (vi, &v0i) in vt.iter_mut().zip(v0t.iter()) {
                    *vi = one_minus * (*vi) + alpha * v0i;
                }
            }
        }
    }
    arch.dispatch(Kernel {
        v: v_heads,
        v0: v0_heads,
        alphas,
        head_stride,
    });
}

/// 向量化原地逐行乘以跨步门控缓冲中的 `sigmoid(gate)`：
/// `y[r, i] *= sigmoid(src[r * src_stride + src_offset + i])`。
pub(in crate::engine::neural::backend::native) fn mul_sigmoid_strided_inplace(
    arch: Arch,
    y: &mut [f32],
    src: &[f32],
    rows: usize,
    dim: usize,
    src_stride: usize,
    src_offset: usize,
) {
    struct Kernel<'a> {
        y: &'a mut [f32],
        src: &'a [f32],
        rows: usize,
        dim: usize,
        src_stride: usize,
        src_offset: usize,
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            for r in 0..self.rows {
                let y_row = &mut self.y[r * self.dim..(r + 1) * self.dim];
                let g_start = r * self.src_stride + self.src_offset;
                let g_row = &self.src[g_start..g_start + self.dim];
                let (yv, yt) = S::as_mut_simd_f32s(y_row);
                let (gv, gt) = S::as_simd_f32s(g_row);
                for (y_i, &g_i) in yv.iter_mut().zip(gv.iter()) {
                    *y_i = simd.mul_f32s(*y_i, sigmoid_f32s(simd, g_i));
                }
                for (y_i, &g_i) in yt.iter_mut().zip(gt.iter()) {
                    *y_i *= sigmoid(g_i);
                }
            }
        }
    }
    arch.dispatch(Kernel {
        y,
        src,
        rows,
        dim,
        src_stride,
        src_offset,
    });
}

/// 向量化逐行 SwiGLU：`gate_up [rows, 2 * ffn_dim]` -> `out [rows, ffn_dim]`。
pub(in crate::engine::neural::backend::native) fn swiglu_rows(arch: Arch, gate_up: &[f32], rows: usize, ffn_dim: usize, out: &mut [f32]) {
    struct Kernel<'a> {
        gate_up: &'a [f32],
        rows: usize,
        ffn_dim: usize,
        out: &'a mut [f32],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let stride = 2 * self.ffn_dim;
            for r in 0..self.rows {
                let g = &self.gate_up[r * stride..r * stride + self.ffn_dim];
                let u = &self.gate_up[r * stride + self.ffn_dim..(r + 1) * stride];
                let dst = &mut self.out[r * self.ffn_dim..(r + 1) * self.ffn_dim];
                let (gv, gt) = S::as_simd_f32s(g);
                let (uv, ut) = S::as_simd_f32s(u);
                let (ov, ot) = S::as_mut_simd_f32s(dst);
                for ((o, &gi), &ui) in ov.iter_mut().zip(gv.iter()).zip(uv.iter()) {
                    *o = simd.mul_f32s(silu_f32s(simd, gi), ui);
                }
                for ((o, &gi), &ui) in ot.iter_mut().zip(gt.iter()).zip(ut.iter()) {
                    *o = silu(gi) * ui;
                }
            }
        }
    }
    arch.dispatch(Kernel {
        gate_up,
        rows,
        ffn_dim,
        out,
    });
}

/// 向量化逐行 GLU（对应 PyTorch `F.glu(up, dim=-1)`）：`a * sigmoid(b)`。
pub(in crate::engine::neural::backend::native) fn glu_rows(arch: Arch, up: &[f32], rows: usize, hidden: usize, out: &mut [f32]) {
    struct Kernel<'a> {
        up: &'a [f32],
        rows: usize,
        hidden: usize,
        out: &'a mut [f32],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let stride = 2 * self.hidden;
            for r in 0..self.rows {
                let a = &self.up[r * stride..r * stride + self.hidden];
                let b = &self.up[r * stride + self.hidden..(r + 1) * stride];
                let dst = &mut self.out[r * self.hidden..(r + 1) * self.hidden];
                let (av, at) = S::as_simd_f32s(a);
                let (bv, bt) = S::as_simd_f32s(b);
                let (ov, ot) = S::as_mut_simd_f32s(dst);
                for ((o, &ai), &bi) in ov.iter_mut().zip(av.iter()).zip(bv.iter()) {
                    *o = simd.mul_f32s(ai, sigmoid_f32s(simd, bi));
                }
                for ((o, &ai), &bi) in ot.iter_mut().zip(at.iter()).zip(bt.iter()) {
                    *o = ai * sigmoid(bi);
                }
            }
        }
    }
    arch.dispatch(Kernel {
        up,
        rows,
        hidden,
        out,
    });
}

/// 编码器深度可分离 1D 卷积（零填充 `kernel / 2`，权重已转置为 `[kernel, hidden]`）+ 融合 `SiLU` 激活。
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn depthwise_conv1d_silu(
    arch: Arch,
    x: &[f32],
    weight_kh: &[f32],
    bias: &[f32],
    seq_len: usize,
    hidden: usize,
    kernel: usize,
    out: &mut [f32],
) {
    struct Kernel<'a> {
        x: &'a [f32],
        weight_kh: &'a [f32],
        bias: &'a [f32],
        seq_len: usize,
        hidden: usize,
        kernel: usize,
        out: &'a mut [f32],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let pad = (self.kernel / 2) as isize;
            let h = self.hidden;
            for t in 0..self.seq_len {
                let dst = &mut self.out[t * h..(t + 1) * h];
                dst.copy_from_slice(self.bias);
                let (dv, dt) = S::as_mut_simd_f32s(dst);
                for k in 0..self.kernel {
                    let src_t = (t as isize) + (k as isize) - pad;
                    if src_t < 0 || src_t >= self.seq_len as isize {
                        continue;
                    }
                    let src_row = &self.x[(src_t as usize) * h..((src_t as usize) + 1) * h];
                    let w_row = &self.weight_kh[k * h..(k + 1) * h];
                    let (sv, st) = S::as_simd_f32s(src_row);
                    let (wv, wt) = S::as_simd_f32s(w_row);
                    for ((d, &s), &w) in dv.iter_mut().zip(sv.iter()).zip(wv.iter()) {
                        *d = simd.mul_add_e_f32s(s, w, *d);
                    }
                    for ((d, &s), &w) in dt.iter_mut().zip(st.iter()).zip(wt.iter()) {
                        *d += s * w;
                    }
                }
                for d in dv.iter_mut() {
                    *d = silu_f32s(simd, *d);
                }
                for d in dt.iter_mut() {
                    *d = silu(*d);
                }
            }
        }
    }
    arch.dispatch(Kernel {
        x,
        weight_kh,
        bias,
        seq_len,
        hidden,
        kernel,
        out,
    });
}

/// 对单个头向量 `[hd]` 在指定位置应用偶奇交错 RoPE 旋转（LLVM 自动向量化优于显式栈拆偶奇）。
#[inline(always)]
pub(in crate::engine::neural::backend::native) fn apply_rope_vec(v: &mut [f32], cos_row: &[f32], sin_row: &[f32]) {
    let half = cos_row.len();
    for i in 0..half {
        let even = v[2 * i];
        let odd = v[2 * i + 1];
        let c = cos_row[i];
        let s = sin_row[i];
        v[2 * i] = even * c - odd * s;
        v[2 * i + 1] = even * s + odd * c;
    }
}

