//! 单派发多头缩放点积注意力（4-Key 展开、3Q/4Q 共享 KV、束间公共前缀自注意力与因果增量注意力）。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    dot_f32_simd, exp_f32s,
    norm_act::{apply_rope_vec, unit_rms_norm_simd},
};
use pulp::{Arch, Simd, WithSimd};

/// 在 SIMD 上下文中原地完成 `scores` 的数值稳定 Softmax，返回 `1.0 / sum_exp`。
#[inline(always)]
pub(in crate::engine::neural::backend::native) fn softmax_scores_simd<S: Simd>(simd: S, scores: &mut [f32], max_s: f32) -> f32 {
    let max_v = simd.splat_f32s(max_s);
    let mut sum_v = simd.splat_f32s(0.0);
    let (sv, st) = S::as_mut_simd_f32s(scores);
    for s in sv.iter_mut() {
        let p = exp_f32s(simd, simd.sub_f32s(*s, max_v));
        *s = p;
        sum_v = simd.add_f32s(sum_v, p);
    }
    let mut sum_exp = simd.reduce_sum_f32s(sum_v);
    for s in st.iter_mut() {
        let p = (*s - max_s).exp();
        *s = p;
        sum_exp += p;
    }
    1.0 / sum_exp
}

/// 单查询 SDPA 内核（4-Key 循环展开消除逐键水平归约停顿，`hd <= 64` 时使用栈上局部累加器）。
#[inline(always)]
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn sdpa_1q_simd<S: Simd>(
    simd: S,
    q: &[f32],
    k_mat: &[f32],
    v_mat: &[f32],
    key_len: usize,
    hd: usize,
    scale: f32,
    bias: Option<&[f32]>,
    scores: &mut [f32],
    out_row: &mut [f32],
) {
    let (qv, qt) = S::as_simd_f32s(q);
    let zero = simd.splat_f32s(0.0);
    let mut max_s = f32::NEG_INFINITY;
    let mut t = 0usize;
    while t + 4 <= key_len {
        let (k0v, k0t) = S::as_simd_f32s(&k_mat[t * hd..(t + 1) * hd]);
        let (k1v, k1t) = S::as_simd_f32s(&k_mat[(t + 1) * hd..(t + 2) * hd]);
        let (k2v, k2t) = S::as_simd_f32s(&k_mat[(t + 2) * hd..(t + 3) * hd]);
        let (k3v, k3t) = S::as_simd_f32s(&k_mat[(t + 3) * hd..(t + 4) * hd]);
        let mut a0 = zero;
        let mut a1 = zero;
        let mut a2 = zero;
        let mut a3 = zero;
        for i in 0..qv.len() {
            let qi = qv[i];
            a0 = simd.mul_add_e_f32s(qi, k0v[i], a0);
            a1 = simd.mul_add_e_f32s(qi, k1v[i], a1);
            a2 = simd.mul_add_e_f32s(qi, k2v[i], a2);
            a3 = simd.mul_add_e_f32s(qi, k3v[i], a3);
        }
        let mut d0 = simd.reduce_sum_f32s(a0);
        let mut d1 = simd.reduce_sum_f32s(a1);
        let mut d2 = simd.reduce_sum_f32s(a2);
        let mut d3 = simd.reduce_sum_f32s(a3);
        for i in 0..qt.len() {
            let qi = qt[i];
            d0 += qi * k0t[i];
            d1 += qi * k1t[i];
            d2 += qi * k2t[i];
            d3 += qi * k3t[i];
        }
        let mut s0 = d0 * scale;
        let mut s1 = d1 * scale;
        let mut s2 = d2 * scale;
        let mut s3 = d3 * scale;
        if let Some(b) = bias {
            s0 += b[t];
            s1 += b[t + 1];
            s2 += b[t + 2];
            s3 += b[t + 3];
        }
        scores[t] = s0;
        scores[t + 1] = s1;
        scores[t + 2] = s2;
        scores[t + 3] = s3;
        max_s = max_s.max(s0).max(s1).max(s2).max(s3);
        t += 4;
    }
    while t < key_len {
        let k_row = &k_mat[t * hd..(t + 1) * hd];
        let mut s = dot_f32_simd(simd, q, k_row) * scale;
        if let Some(b) = bias {
            s += b[t];
        }
        if s > max_s {
            max_s = s;
        }
        scores[t] = s;
        t += 1;
    }
    let inv_sum = softmax_scores_simd(simd, &mut scores[..key_len], max_s);

    let accum_v = |dst: &mut [f32]| {
        let (ov, ot) = S::as_mut_simd_f32s(dst);
        let mut tt = 0usize;
        while tt + 4 <= key_len {
            let w0 = scores[tt] * inv_sum;
            let w1 = scores[tt + 1] * inv_sum;
            let w2 = scores[tt + 2] * inv_sum;
            let w3 = scores[tt + 3] * inv_sum;
            let w0v = simd.splat_f32s(w0);
            let w1v = simd.splat_f32s(w1);
            let w2v = simd.splat_f32s(w2);
            let w3v = simd.splat_f32s(w3);
            let (v0v, v0t) = S::as_simd_f32s(&v_mat[tt * hd..(tt + 1) * hd]);
            let (v1v, v1t) = S::as_simd_f32s(&v_mat[(tt + 1) * hd..(tt + 2) * hd]);
            let (v2v, v2t) = S::as_simd_f32s(&v_mat[(tt + 2) * hd..(tt + 3) * hd]);
            let (v3v, v3t) = S::as_simd_f32s(&v_mat[(tt + 3) * hd..(tt + 4) * hd]);
            for i in 0..ov.len() {
                let mut o = ov[i];
                o = simd.mul_add_e_f32s(w0v, v0v[i], o);
                o = simd.mul_add_e_f32s(w1v, v1v[i], o);
                o = simd.mul_add_e_f32s(w2v, v2v[i], o);
                o = simd.mul_add_e_f32s(w3v, v3v[i], o);
                ov[i] = o;
            }
            for i in 0..ot.len() {
                ot[i] += w0 * v0t[i] + w1 * v1t[i] + w2 * v2t[i] + w3 * v3t[i];
            }
            tt += 4;
        }
        while tt < key_len {
            let w = scores[tt] * inv_sum;
            let wv = simd.splat_f32s(w);
            let (vv, vt) = S::as_simd_f32s(&v_mat[tt * hd..(tt + 1) * hd]);
            for (o, &vr) in ov.iter_mut().zip(vv.iter()) {
                *o = simd.mul_add_e_f32s(wv, vr, *o);
            }
            for (o, &vr) in ot.iter_mut().zip(vt.iter()) {
                *o += w * vr;
            }
            tt += 1;
        }
    };

    if hd <= 64 {
        let mut acc = [0.0f32; 64];
        accum_v(&mut acc[..hd]);
        out_row.copy_from_slice(&acc[..hd]);
    } else {
        out_row.fill(0.0);
        accum_v(out_row);
    }
}

/// 3 查询共享 KV 的 SDPA 微内核（专为 Beam-3 解码器跨注意力与前文注入设计，K/V 读流量降为 1/3）。
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn sdpa_3q_shared_kv_simd<S: Simd>(
    simd: S,
    qs: [&[f32]; 3],
    k_mat: &[f32],
    v_mat: &[f32],
    key_len: usize,
    hd: usize,
    scale: f32,
    bias: Option<&[f32]>,
    scores3: &mut [f32],
    outs: [&mut [f32]; 3],
) {
    let (s0, rest) = scores3[..3 * key_len].split_at_mut(key_len);
    let (s1, s2) = rest.split_at_mut(key_len);
    let (q0v, q0t) = S::as_simd_f32s(qs[0]);
    let (q1v, q1t) = S::as_simd_f32s(qs[1]);
    let (q2v, q2t) = S::as_simd_f32s(qs[2]);
    let mut m0 = f32::NEG_INFINITY;
    let mut m1 = f32::NEG_INFINITY;
    let mut m2 = f32::NEG_INFINITY;
    let zero = simd.splat_f32s(0.0);
    for t in 0..key_len {
        let k_row = &k_mat[t * hd..(t + 1) * hd];
        let (kv, kt) = S::as_simd_f32s(k_row);
        let mut a0 = zero;
        let mut a1 = zero;
        let mut a2 = zero;
        for i in 0..kv.len() {
            let k_lane = kv[i];
            a0 = simd.mul_add_e_f32s(q0v[i], k_lane, a0);
            a1 = simd.mul_add_e_f32s(q1v[i], k_lane, a1);
            a2 = simd.mul_add_e_f32s(q2v[i], k_lane, a2);
        }
        let mut d0 = simd.reduce_sum_f32s(a0);
        let mut d1 = simd.reduce_sum_f32s(a1);
        let mut d2 = simd.reduce_sum_f32s(a2);
        for i in 0..kt.len() {
            let k_lane = kt[i];
            d0 += q0t[i] * k_lane;
            d1 += q1t[i] * k_lane;
            d2 += q2t[i] * k_lane;
        }
        let b_val = bias.map_or(0.0, |b| b[t]);
        let v0 = d0 * scale + b_val;
        let v1 = d1 * scale + b_val;
        let v2 = d2 * scale + b_val;
        m0 = m0.max(v0);
        m1 = m1.max(v1);
        m2 = m2.max(v2);
        s0[t] = v0;
        s1[t] = v1;
        s2[t] = v2;
    }
    let inv0 = softmax_scores_simd(simd, s0, m0);
    let inv1 = softmax_scores_simd(simd, s1, m1);
    let inv2 = softmax_scores_simd(simd, s2, m2);

    if hd <= 64 {
        let mut o0 = [0.0f32; 64];
        let mut o1 = [0.0f32; 64];
        let mut o2 = [0.0f32; 64];
        let (o0v, o0t) = S::as_mut_simd_f32s(&mut o0[..hd]);
        let (o1v, o1t) = S::as_mut_simd_f32s(&mut o1[..hd]);
        let (o2v, o2t) = S::as_mut_simd_f32s(&mut o2[..hd]);
        for t in 0..key_len {
            let w0 = s0[t] * inv0;
            let w1 = s1[t] * inv1;
            let w2 = s2[t] * inv2;
            let w0v = simd.splat_f32s(w0);
            let w1v = simd.splat_f32s(w1);
            let w2v = simd.splat_f32s(w2);
            let v_row = &v_mat[t * hd..(t + 1) * hd];
            let (vv, vt) = S::as_simd_f32s(v_row);
            for i in 0..vv.len() {
                let vl = vv[i];
                o0v[i] = simd.mul_add_e_f32s(w0v, vl, o0v[i]);
                o1v[i] = simd.mul_add_e_f32s(w1v, vl, o1v[i]);
                o2v[i] = simd.mul_add_e_f32s(w2v, vl, o2v[i]);
            }
            for i in 0..vt.len() {
                let vl = vt[i];
                o0t[i] += w0 * vl;
                o1t[i] += w1 * vl;
                o2t[i] += w2 * vl;
            }
        }
        outs[0].copy_from_slice(&o0[..hd]);
        outs[1].copy_from_slice(&o1[..hd]);
        outs[2].copy_from_slice(&o2[..hd]);
    } else {
        let [out0, out1, out2] = outs;
        out0.fill(0.0);
        out1.fill(0.0);
        out2.fill(0.0);
        let (o0v, o0t) = S::as_mut_simd_f32s(out0);
        let (o1v, o1t) = S::as_mut_simd_f32s(out1);
        let (o2v, o2t) = S::as_mut_simd_f32s(out2);
        for t in 0..key_len {
            let w0 = s0[t] * inv0;
            let w1 = s1[t] * inv1;
            let w2 = s2[t] * inv2;
            let w0v = simd.splat_f32s(w0);
            let w1v = simd.splat_f32s(w1);
            let w2v = simd.splat_f32s(w2);
            let v_row = &v_mat[t * hd..(t + 1) * hd];
            let (vv, vt) = S::as_simd_f32s(v_row);
            for i in 0..vv.len() {
                let vl = vv[i];
                o0v[i] = simd.mul_add_e_f32s(w0v, vl, o0v[i]);
                o1v[i] = simd.mul_add_e_f32s(w1v, vl, o1v[i]);
                o2v[i] = simd.mul_add_e_f32s(w2v, vl, o2v[i]);
            }
            for i in 0..vt.len() {
                let vl = vt[i];
                o0t[i] += w0 * vl;
                o1t[i] += w1 * vl;
                o2t[i] += w2 * vl;
            }
        }
    }
}

/// 4 查询共享 KV 的 SDPA 微内核（专为编码器多音节自注意力与前文注入设计，K/V 读流量降为 1/4）。
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn sdpa_4q_shared_kv_simd<S: Simd>(
    simd: S,
    qs: [&[f32]; 4],
    k_mat: &[f32],
    v_mat: &[f32],
    key_len: usize,
    hd: usize,
    scale: f32,
    bias: Option<&[f32]>,
    scores4: &mut [f32],
    outs: [&mut [f32]; 4],
) {
    let (s0, r1) = scores4[..4 * key_len].split_at_mut(key_len);
    let (s1, r2) = r1.split_at_mut(key_len);
    let (s2, s3) = r2.split_at_mut(key_len);
    let (q0v, q0t) = S::as_simd_f32s(qs[0]);
    let (q1v, q1t) = S::as_simd_f32s(qs[1]);
    let (q2v, q2t) = S::as_simd_f32s(qs[2]);
    let (q3v, q3t) = S::as_simd_f32s(qs[3]);
    let mut m0 = f32::NEG_INFINITY;
    let mut m1 = f32::NEG_INFINITY;
    let mut m2 = f32::NEG_INFINITY;
    let mut m3 = f32::NEG_INFINITY;
    let zero = simd.splat_f32s(0.0);
    for t in 0..key_len {
        let k_row = &k_mat[t * hd..(t + 1) * hd];
        let (kv, kt) = S::as_simd_f32s(k_row);
        let mut a0 = zero;
        let mut a1 = zero;
        let mut a2 = zero;
        let mut a3 = zero;
        for i in 0..kv.len() {
            let k_lane = kv[i];
            a0 = simd.mul_add_e_f32s(q0v[i], k_lane, a0);
            a1 = simd.mul_add_e_f32s(q1v[i], k_lane, a1);
            a2 = simd.mul_add_e_f32s(q2v[i], k_lane, a2);
            a3 = simd.mul_add_e_f32s(q3v[i], k_lane, a3);
        }
        let mut d0 = simd.reduce_sum_f32s(a0);
        let mut d1 = simd.reduce_sum_f32s(a1);
        let mut d2 = simd.reduce_sum_f32s(a2);
        let mut d3 = simd.reduce_sum_f32s(a3);
        for i in 0..kt.len() {
            let k_lane = kt[i];
            d0 += q0t[i] * k_lane;
            d1 += q1t[i] * k_lane;
            d2 += q2t[i] * k_lane;
            d3 += q3t[i] * k_lane;
        }
        let b_val = bias.map_or(0.0, |b| b[t]);
        let v0 = d0 * scale + b_val;
        let v1 = d1 * scale + b_val;
        let v2 = d2 * scale + b_val;
        let v3 = d3 * scale + b_val;
        m0 = m0.max(v0);
        m1 = m1.max(v1);
        m2 = m2.max(v2);
        m3 = m3.max(v3);
        s0[t] = v0;
        s1[t] = v1;
        s2[t] = v2;
        s3[t] = v3;
    }
    let inv0 = softmax_scores_simd(simd, s0, m0);
    let inv1 = softmax_scores_simd(simd, s1, m1);
    let inv2 = softmax_scores_simd(simd, s2, m2);
    let inv3 = softmax_scores_simd(simd, s3, m3);

    if hd <= 64 {
        let mut o0 = [0.0f32; 64];
        let mut o1 = [0.0f32; 64];
        let mut o2 = [0.0f32; 64];
        let mut o3 = [0.0f32; 64];
        let (o0v, o0t) = S::as_mut_simd_f32s(&mut o0[..hd]);
        let (o1v, o1t) = S::as_mut_simd_f32s(&mut o1[..hd]);
        let (o2v, o2t) = S::as_mut_simd_f32s(&mut o2[..hd]);
        let (o3v, o3t) = S::as_mut_simd_f32s(&mut o3[..hd]);
        for t in 0..key_len {
            let w0 = s0[t] * inv0;
            let w1 = s1[t] * inv1;
            let w2 = s2[t] * inv2;
            let w3 = s3[t] * inv3;
            let w0v = simd.splat_f32s(w0);
            let w1v = simd.splat_f32s(w1);
            let w2v = simd.splat_f32s(w2);
            let w3v = simd.splat_f32s(w3);
            let v_row = &v_mat[t * hd..(t + 1) * hd];
            let (vv, vt) = S::as_simd_f32s(v_row);
            for i in 0..vv.len() {
                let vl = vv[i];
                o0v[i] = simd.mul_add_e_f32s(w0v, vl, o0v[i]);
                o1v[i] = simd.mul_add_e_f32s(w1v, vl, o1v[i]);
                o2v[i] = simd.mul_add_e_f32s(w2v, vl, o2v[i]);
                o3v[i] = simd.mul_add_e_f32s(w3v, vl, o3v[i]);
            }
            for i in 0..vt.len() {
                let vl = vt[i];
                o0t[i] += w0 * vl;
                o1t[i] += w1 * vl;
                o2t[i] += w2 * vl;
                o3t[i] += w3 * vl;
            }
        }
        outs[0].copy_from_slice(&o0[..hd]);
        outs[1].copy_from_slice(&o1[..hd]);
        outs[2].copy_from_slice(&o2[..hd]);
        outs[3].copy_from_slice(&o3[..hd]);
    } else {
        let [out0, out1, out2, out3] = outs;
        out0.fill(0.0);
        out1.fill(0.0);
        out2.fill(0.0);
        out3.fill(0.0);
        let (o0v, o0t) = S::as_mut_simd_f32s(out0);
        let (o1v, o1t) = S::as_mut_simd_f32s(out1);
        let (o2v, o2t) = S::as_mut_simd_f32s(out2);
        let (o3v, o3t) = S::as_mut_simd_f32s(out3);
        for t in 0..key_len {
            let w0 = s0[t] * inv0;
            let w1 = s1[t] * inv1;
            let w2 = s2[t] * inv2;
            let w3 = s3[t] * inv3;
            let w0v = simd.splat_f32s(w0);
            let w1v = simd.splat_f32s(w1);
            let w2v = simd.splat_f32s(w2);
            let w3v = simd.splat_f32s(w3);
            let v_row = &v_mat[t * hd..(t + 1) * hd];
            let (vv, vt) = S::as_simd_f32s(v_row);
            for i in 0..vv.len() {
                let vl = vv[i];
                o0v[i] = simd.mul_add_e_f32s(w0v, vl, o0v[i]);
                o1v[i] = simd.mul_add_e_f32s(w1v, vl, o1v[i]);
                o2v[i] = simd.mul_add_e_f32s(w2v, vl, o2v[i]);
                o3v[i] = simd.mul_add_e_f32s(w3v, vl, o3v[i]);
            }
            for i in 0..vt.len() {
                let vl = vt[i];
                o0t[i] += w0 * vl;
                o1t[i] += w1 * vl;
                o2t[i] += w2 * vl;
                o3t[i] += w3 * vl;
            }
        }
    }
}

/// 单派发多头批处理共享 KV 注意力（用于编码器自注意力及编码器/解码器前文注入）。
///
/// 通过 `q_head_stride` 与 `q_row_stride` 统一支持 `[heads, n_q, hd]` 与 `[n_q, heads * hd]` 两种查询布局。
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn sdpa_multihead_shared_kv(
    arch: Arch,
    q_buf: &[f32],
    q_head_stride: usize,
    q_row_stride: usize,
    n_q: usize,
    k_heads: &[f32],
    v_heads: &[f32],
    heads: usize,
    key_len: usize,
    hd: usize,
    scale: f32,
    scores_buf: &mut [f32],
    attn_out: &mut [f32],
) {
    struct Kernel<'a> {
        q_buf: &'a [f32],
        q_head_stride: usize,
        q_row_stride: usize,
        n_q: usize,
        k_heads: &'a [f32],
        v_heads: &'a [f32],
        heads: usize,
        key_len: usize,
        hd: usize,
        scale: f32,
        scores_buf: &'a mut [f32],
        attn_out: &'a mut [f32],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let h_dim = self.heads * self.hd;
            let hd = self.hd;
            let key_len = self.key_len;
            for head in 0..self.heads {
                let kh = &self.k_heads[head * key_len * hd..(head + 1) * key_len * hd];
                let vh = &self.v_heads[head * key_len * hd..(head + 1) * key_len * hd];
                let q_base = head * self.q_head_stride;
                let mut r = 0usize;
                while r + 4 <= self.n_q {
                    let q0 = &self.q_buf[q_base + r * self.q_row_stride..q_base + r * self.q_row_stride + hd];
                    let q1 = &self.q_buf[q_base + (r + 1) * self.q_row_stride..q_base + (r + 1) * self.q_row_stride + hd];
                    let q2 = &self.q_buf[q_base + (r + 2) * self.q_row_stride..q_base + (r + 2) * self.q_row_stride + hd];
                    let q3 = &self.q_buf[q_base + (r + 3) * self.q_row_stride..q_base + (r + 3) * self.q_row_stride + hd];
                    let (r0, rest1) = self.attn_out[r * h_dim..(r + 4) * h_dim].split_at_mut(h_dim);
                    let (r1, rest2) = rest1.split_at_mut(h_dim);
                    let (r2, r3) = rest2.split_at_mut(h_dim);
                    sdpa_4q_shared_kv_simd(
                        simd,
                        [q0, q1, q2, q3],
                        kh,
                        vh,
                        key_len,
                        hd,
                        self.scale,
                        None,
                        self.scores_buf,
                        [
                            &mut r0[head * hd..(head + 1) * hd],
                            &mut r1[head * hd..(head + 1) * hd],
                            &mut r2[head * hd..(head + 1) * hd],
                            &mut r3[head * hd..(head + 1) * hd],
                        ],
                    );
                    r += 4;
                }
                if self.n_q - r == 3 {
                    let q0 = &self.q_buf[q_base + r * self.q_row_stride..q_base + r * self.q_row_stride + hd];
                    let q1 = &self.q_buf[q_base + (r + 1) * self.q_row_stride..q_base + (r + 1) * self.q_row_stride + hd];
                    let q2 = &self.q_buf[q_base + (r + 2) * self.q_row_stride..q_base + (r + 2) * self.q_row_stride + hd];
                    let (r0, rest1) = self.attn_out[r * h_dim..(r + 3) * h_dim].split_at_mut(h_dim);
                    let (r1, r2) = rest1.split_at_mut(h_dim);
                    sdpa_3q_shared_kv_simd(
                        simd,
                        [q0, q1, q2],
                        kh,
                        vh,
                        key_len,
                        hd,
                        self.scale,
                        None,
                        self.scores_buf,
                        [
                            &mut r0[head * hd..(head + 1) * hd],
                            &mut r1[head * hd..(head + 1) * hd],
                            &mut r2[head * hd..(head + 1) * hd],
                        ],
                    );
                } else {
                    while r < self.n_q {
                        let qr = &self.q_buf[q_base + r * self.q_row_stride..q_base + r * self.q_row_stride + hd];
                        let out_slice =
                            &mut self.attn_out[r * h_dim + head * hd..r * h_dim + (head + 1) * hd];
                        sdpa_1q_simd(
                            simd,
                            qr,
                            kh,
                            vh,
                            key_len,
                            hd,
                            self.scale,
                            None,
                            self.scores_buf,
                            out_slice,
                        );
                        r += 1;
                    }
                }
            }
        }
    }
    arch.dispatch(Kernel {
        q_buf,
        q_head_stride,
        q_row_stride,
        n_q,
        k_heads,
        v_heads,
        heads,
        key_len,
        hd,
        scale,
        scores_buf,
        attn_out,
    });
}

/// 单派发融合解码器拼音跨注意力：一次 `arch.dispatch` 内完成全部头与束的 `qk_norm`、RoPE、对齐偏置与共享 KV 批处理 SDPA。
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn sdpa_decoder_ca_all_heads(
    arch: Arch,
    ca_q_buf: &[f32],
    ca_stride: usize,
    width: usize,
    mk: &[f32],
    mv: &[f32],
    heads: usize,
    src_len: usize,
    hd: usize,
    scale: f32,
    qk_norm: bool,
    rms_eps: f32,
    cos_r: &[f32],
    sin_r: &[f32],
    pointer: usize,
    ca_align_bias: Option<(&[f32], usize)>,
    bias_buf: &mut [f32],
    scores_buf: &mut [f32],
    attn_out: &mut [f32],
) {
    struct Kernel<'a> {
        ca_q_buf: &'a [f32],
        ca_stride: usize,
        width: usize,
        mk: &'a [f32],
        mv: &'a [f32],
        heads: usize,
        src_len: usize,
        hd: usize,
        scale: f32,
        qk_norm: bool,
        rms_eps: f32,
        cos_r: &'a [f32],
        sin_r: &'a [f32],
        pointer: usize,
        ca_align_bias: Option<(&'a [f32], usize)>,
        bias_buf: &'a mut [f32],
        scores_buf: &'a mut [f32],
        attn_out: &'a mut [f32],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let h_dim = self.heads * self.hd;
            let hd = self.hd;
            let src_len = self.src_len;
            let mut q_tiles = [[0.0f32; 128]; 4];
            debug_assert!(hd <= 128);
            for head in 0..self.heads {
                let kh = &self.mk[head * src_len * hd..(head + 1) * src_len * hd];
                let vh = &self.mv[head * src_len * hd..(head + 1) * src_len * hd];
                let align_slice = if let Some((table, radius)) = self.ca_align_bias {
                    let stride = 2 * radius + 1;
                    let r_isize = radius as isize;
                    let row_off = head * stride;
                    for s_pos in 0..src_len {
                        let rel = ((s_pos as isize) - (self.pointer as isize)).clamp(-r_isize, r_isize);
                        self.bias_buf[s_pos] = table[row_off + (rel + r_isize) as usize];
                    }
                    Some(&self.bias_buf[..src_len])
                } else {
                    None
                };

                let mut b = 0usize;
                while b + 4 <= self.width {
                    for (k, tile) in q_tiles.iter_mut().enumerate() {
                        let dst = &mut tile[..hd];
                        dst.copy_from_slice(
                            &self.ca_q_buf[(b + k) * self.ca_stride + head * hd
                                ..(b + k) * self.ca_stride + (head + 1) * hd],
                        );
                        if self.qk_norm {
                            unit_rms_norm_simd(simd, dst, self.rms_eps);
                        }
                        apply_rope_vec(dst, self.cos_r, self.sin_r);
                    }
                    let (r0, rest1) = self.attn_out[b * h_dim..(b + 4) * h_dim].split_at_mut(h_dim);
                    let (r1, rest2) = rest1.split_at_mut(h_dim);
                    let (r2, r3) = rest2.split_at_mut(h_dim);
                    sdpa_4q_shared_kv_simd(
                        simd,
                        [
                            &q_tiles[0][..hd],
                            &q_tiles[1][..hd],
                            &q_tiles[2][..hd],
                            &q_tiles[3][..hd],
                        ],
                        kh,
                        vh,
                        src_len,
                        hd,
                        self.scale,
                        align_slice,
                        self.scores_buf,
                        [
                            &mut r0[head * hd..(head + 1) * hd],
                            &mut r1[head * hd..(head + 1) * hd],
                            &mut r2[head * hd..(head + 1) * hd],
                            &mut r3[head * hd..(head + 1) * hd],
                        ],
                    );
                    b += 4;
                }
                if self.width - b == 3 {
                    for (k, tile) in q_tiles.iter_mut().enumerate().take(3) {
                        let dst = &mut tile[..hd];
                        dst.copy_from_slice(
                            &self.ca_q_buf[(b + k) * self.ca_stride + head * hd
                                ..(b + k) * self.ca_stride + (head + 1) * hd],
                        );
                        if self.qk_norm {
                            unit_rms_norm_simd(simd, dst, self.rms_eps);
                        }
                        apply_rope_vec(dst, self.cos_r, self.sin_r);
                    }
                    let (r0, rest1) = self.attn_out[b * h_dim..(b + 3) * h_dim].split_at_mut(h_dim);
                    let (r1, r2) = rest1.split_at_mut(h_dim);
                    sdpa_3q_shared_kv_simd(
                        simd,
                        [&q_tiles[0][..hd], &q_tiles[1][..hd], &q_tiles[2][..hd]],
                        kh,
                        vh,
                        src_len,
                        hd,
                        self.scale,
                        align_slice,
                        self.scores_buf,
                        [
                            &mut r0[head * hd..(head + 1) * hd],
                            &mut r1[head * hd..(head + 1) * hd],
                            &mut r2[head * hd..(head + 1) * hd],
                        ],
                    );
                } else {
                    while b < self.width {
                        let dst = &mut q_tiles[0][..hd];
                        dst.copy_from_slice(
                            &self.ca_q_buf[b * self.ca_stride + head * hd
                                ..b * self.ca_stride + (head + 1) * hd],
                        );
                        if self.qk_norm {
                            unit_rms_norm_simd(simd, dst, self.rms_eps);
                        }
                        apply_rope_vec(dst, self.cos_r, self.sin_r);
                        let out_slice =
                            &mut self.attn_out[b * h_dim + head * hd..b * h_dim + (head + 1) * hd];
                        sdpa_1q_simd(
                            simd,
                            dst,
                            kh,
                            vh,
                            src_len,
                            hd,
                            self.scale,
                            align_slice,
                            self.scores_buf,
                            out_slice,
                        );
                        b += 1;
                    }
                }
            }
        }
    }
    arch.dispatch(Kernel {
        ca_q_buf,
        ca_stride,
        width,
        mk,
        mv,
        heads,
        src_len,
        hd,
        scale,
        qk_norm,
        rms_eps,
        cos_r,
        sin_r,
        pointer,
        ca_align_bias,
        bias_buf,
        scores_buf,
        attn_out,
    });
}

/// 单派发融合解码器增量自注意力：原地写入全部 `(beam, head)` 的 KV 槽并向量化完成 Value Residual、qk_norm、RoPE 与 SDPA。
///
/// 当 `width >= 2 && shared_prefix_len > 0` 时，对各束共享前缀 `[0..shared_prefix_len]` 仅读取 `beam 0` 的权威 KV 一次，
/// 同时服务所有活跃束并与各自独立后缀 `[shared_prefix_len..=pointer]` 精确合并 Softmax（零近似）。
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn sdpa_decoder_self_all_heads(
    arch: Arch,
    qkv_buf: &[f32],
    sa_stride: usize,
    width: usize,
    heads: usize,
    hd: usize,
    max_len: usize,
    pointer: usize,
    shared_prefix_len: usize,
    scale: f32,
    qk_norm: bool,
    rms_eps: f32,
    cos_r: &[f32],
    sin_r: &[f32],
    v_res_alpha: Option<&[f32]>,
    v0_buf: &[f32],
    write_kv_only: bool,
    k_layer: &mut [f32],
    v_layer: &mut [f32],
    scores_buf: &mut [f32],
    attn_out: &mut [f32],
) {
    struct Kernel<'a> {
        qkv_buf: &'a [f32],
        sa_stride: usize,
        width: usize,
        heads: usize,
        hd: usize,
        max_len: usize,
        pointer: usize,
        shared_prefix_len: usize,
        scale: f32,
        qk_norm: bool,
        rms_eps: f32,
        cos_r: &'a [f32],
        sin_r: &'a [f32],
        v_res_alpha: Option<&'a [f32]>,
        v0_buf: &'a [f32],
        write_kv_only: bool,
        k_layer: &'a mut [f32],
        v_layer: &'a mut [f32],
        scores_buf: &'a mut [f32],
        attn_out: &'a mut [f32],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let h_dim = self.heads * self.hd;
            let hd = self.hd;
            let self_kv_len = self.pointer + 1;
            let shared_len = if self.width >= 2 {
                self.shared_prefix_len.min(self.pointer)
            } else {
                0
            };

            // 阶段 1：写入全部 (beam, head) 当前步的 K/V 槽（含 Value Residual、qk_norm 与向量化 RoPE）。
            for b in 0..self.width {
                let row = &self.qkv_buf[b * self.sa_stride..(b + 1) * self.sa_stride];
                for head in 0..self.heads {
                    let base_off = (b * self.heads + head) * self.max_len * hd;
                    let slot_off = base_off + self.pointer * hd;
                    let k_slot = &mut self.k_layer[slot_off..slot_off + hd];
                    k_slot.copy_from_slice(&row[h_dim + head * hd..h_dim + (head + 1) * hd]);

                    let v_slot = &mut self.v_layer[slot_off..slot_off + hd];
                    if let Some(alphas) = self.v_res_alpha {
                        let alpha = alphas[head];
                        let one_minus = 1.0 - alpha;
                        let av = simd.splat_f32s(alpha);
                        let omv = simd.splat_f32s(one_minus);
                        let v_raw = &row[2 * h_dim + head * hd..2 * h_dim + (head + 1) * hd];
                        let v0_h = &self.v0_buf[b * h_dim + head * hd..b * h_dim + (head + 1) * hd];
                        let (dv, dt) = S::as_mut_simd_f32s(v_slot);
                        let (rv, rt) = S::as_simd_f32s(v_raw);
                        let (v0v, v0t) = S::as_simd_f32s(v0_h);
                        for ((d, &r), &v0) in dv.iter_mut().zip(rv.iter()).zip(v0v.iter()) {
                            *d = simd.mul_add_e_f32s(av, v0, simd.mul_f32s(omv, r));
                        }
                        for ((d, &r), &v0) in dt.iter_mut().zip(rt.iter()).zip(v0t.iter()) {
                            *d = one_minus * r + alpha * v0;
                        }
                    } else {
                        v_slot.copy_from_slice(
                            &row[2 * h_dim + head * hd..2 * h_dim + (head + 1) * hd],
                        );
                    }

                    if self.qk_norm {
                        unit_rms_norm_simd(simd, k_slot, self.rms_eps);
                    }
                    apply_rope_vec(k_slot, self.cos_r, self.sin_r);

                    if self.pointer == 0 && !self.write_kv_only {
                        let out_slice =
                            &mut self.attn_out[b * h_dim + head * hd..b * h_dim + (head + 1) * hd];
                        out_slice.copy_from_slice(v_slot);
                    }
                }
            }

            if self.write_kv_only || self.pointer == 0 {
                return;
            }

            // 阶段 2：当多束共享前缀 [0..shared_len] 时，共享前缀 K/V 仅从 beam 0 读一遍。
            // 为最常见的 width == 3 && hd <= 64 提供紧凑栈热路径（仅 768 B，避免 8 KiB 栈清零）。
            if shared_len > 0 && self.width == 3 && hd <= 64 && self.scores_buf.len() >= 3 * self_kv_len {
                let mut q0 = [0.0f32; 64];
                let mut q1 = [0.0f32; 64];
                let mut q2 = [0.0f32; 64];
                let zero = simd.splat_f32s(0.0);
                for head in 0..self.heads {
                    for (b, qt) in [(0usize, &mut q0), (1, &mut q1), (2, &mut q2)] {
                        let row = &self.qkv_buf[b * self.sa_stride..(b + 1) * self.sa_stride];
                        let qs = &mut qt[..hd];
                        qs.copy_from_slice(&row[head * hd..(head + 1) * hd]);
                        if self.qk_norm {
                            unit_rms_norm_simd(simd, qs, self.rms_eps);
                        }
                        apply_rope_vec(qs, self.cos_r, self.sin_r);
                    }
                    let b0_base = head * self.max_len * hd;
                    let k0_mat = &self.k_layer[b0_base..b0_base + shared_len * hd];
                    let v0_mat = &self.v_layer[b0_base..b0_base + shared_len * hd];
                    let (q0v, q0t) = S::as_simd_f32s(&q0[..hd]);
                    let (q1v, q1t) = S::as_simd_f32s(&q1[..hd]);
                    let (q2v, q2t) = S::as_simd_f32s(&q2[..hd]);
                    let (s0, rest) = self.scores_buf[..3 * self_kv_len].split_at_mut(self_kv_len);
                    let (s1, s2) = rest.split_at_mut(self_kv_len);
                    let mut m0 = f32::NEG_INFINITY;
                    let mut m1 = f32::NEG_INFINITY;
                    let mut m2 = f32::NEG_INFINITY;
                    for t in 0..shared_len {
                        let (kv, kt) = S::as_simd_f32s(&k0_mat[t * hd..(t + 1) * hd]);
                        let mut a0 = zero;
                        let mut a1 = zero;
                        let mut a2 = zero;
                        for i in 0..kv.len() {
                            let kl = kv[i];
                            a0 = simd.mul_add_e_f32s(q0v[i], kl, a0);
                            a1 = simd.mul_add_e_f32s(q1v[i], kl, a1);
                            a2 = simd.mul_add_e_f32s(q2v[i], kl, a2);
                        }
                        let mut d0 = simd.reduce_sum_f32s(a0);
                        let mut d1 = simd.reduce_sum_f32s(a1);
                        let mut d2 = simd.reduce_sum_f32s(a2);
                        for i in 0..kt.len() {
                            let kl = kt[i];
                            d0 += q0t[i] * kl;
                            d1 += q1t[i] * kl;
                            d2 += q2t[i] * kl;
                        }
                        let v0 = d0 * self.scale;
                        let v1 = d1 * self.scale;
                        let v2 = d2 * self.scale;
                        s0[t] = v0;
                        s1[t] = v1;
                        s2[t] = v2;
                        m0 = m0.max(v0);
                        m1 = m1.max(v1);
                        m2 = m2.max(v2);
                    }
                    let mut inv_sums = [0.0f32; 3];
                    let qs = [&q0[..hd], &q1[..hd], &q2[..hd]];
                    let mut maxs = [m0, m1, m2];
                    for (b, sb) in [s0, s1, s2].into_iter().enumerate() {
                        let base_off = (b * self.heads + head) * self.max_len * hd;
                        let kh = &self.k_layer[base_off..base_off + self_kv_len * hd];
                        for t in shared_len..self_kv_len {
                            let v = dot_f32_simd(simd, qs[b], &kh[t * hd..(t + 1) * hd]) * self.scale;
                            sb[t] = v;
                            maxs[b] = maxs[b].max(v);
                        }
                        inv_sums[b] = softmax_scores_simd(simd, sb, maxs[b]);
                    }
                    let mut o0 = [0.0f32; 64];
                    let mut o1 = [0.0f32; 64];
                    let mut o2 = [0.0f32; 64];
                    let (s0, rest) = self.scores_buf[..3 * self_kv_len].split_at(self_kv_len);
                    let (s1, s2) = rest.split_at(self_kv_len);
                    {
                        let (o0v, o0t) = S::as_mut_simd_f32s(&mut o0[..hd]);
                        let (o1v, o1t) = S::as_mut_simd_f32s(&mut o1[..hd]);
                        let (o2v, o2t) = S::as_mut_simd_f32s(&mut o2[..hd]);
                        for t in 0..shared_len {
                            let w0 = s0[t] * inv_sums[0];
                            let w1 = s1[t] * inv_sums[1];
                            let w2 = s2[t] * inv_sums[2];
                            let w0v = simd.splat_f32s(w0);
                            let w1v = simd.splat_f32s(w1);
                            let w2v = simd.splat_f32s(w2);
                            let (vv, vt) = S::as_simd_f32s(&v0_mat[t * hd..(t + 1) * hd]);
                            for i in 0..vv.len() {
                                let vl = vv[i];
                                o0v[i] = simd.mul_add_e_f32s(w0v, vl, o0v[i]);
                                o1v[i] = simd.mul_add_e_f32s(w1v, vl, o1v[i]);
                                o2v[i] = simd.mul_add_e_f32s(w2v, vl, o2v[i]);
                            }
                            for i in 0..vt.len() {
                                let vl = vt[i];
                                o0t[i] += w0 * vl;
                                o1t[i] += w1 * vl;
                                o2t[i] += w2 * vl;
                            }
                        }
                    }
                    for (b, ob) in [&mut o0[..hd], &mut o1[..hd], &mut o2[..hd]]
                        .into_iter()
                        .enumerate()
                    {
                        let base_off = (b * self.heads + head) * self.max_len * hd;
                        let vh = &self.v_layer[base_off..base_off + self_kv_len * hd];
                        let sb = &self.scores_buf[b * self_kv_len..(b + 1) * self_kv_len];
                        let (ov, ot) = S::as_mut_simd_f32s(ob);
                        for t in shared_len..self_kv_len {
                            let w = sb[t] * inv_sums[b];
                            let wv = simd.splat_f32s(w);
                            let (vv, vt) = S::as_simd_f32s(&vh[t * hd..(t + 1) * hd]);
                            for i in 0..vv.len() {
                                ov[i] = simd.mul_add_e_f32s(wv, vv[i], ov[i]);
                            }
                            for i in 0..vt.len() {
                                ot[i] += w * vt[i];
                            }
                        }
                        self.attn_out[b * h_dim + head * hd..b * h_dim + (head + 1) * hd]
                            .copy_from_slice(ob);
                    }
                }
                return;
            }
            if shared_len > 0 && self.width <= 16 && self.scores_buf.len() >= self.width * self_kv_len {
                let mut q_tiles = [[0.0f32; 128]; 16];
                let zero = simd.splat_f32s(0.0);
                for head in 0..self.heads {
                    for (b, q_tile) in q_tiles.iter_mut().enumerate().take(self.width) {
                        let row = &self.qkv_buf[b * self.sa_stride..(b + 1) * self.sa_stride];
                        let q_slice = &mut q_tile[..hd];
                        q_slice.copy_from_slice(&row[head * hd..(head + 1) * hd]);
                        if self.qk_norm {
                            unit_rms_norm_simd(simd, q_slice, self.rms_eps);
                        }
                        apply_rope_vec(q_slice, self.cos_r, self.sin_r);
                    }

                    let b0_base = head * self.max_len * hd;
                    let k0_mat = &self.k_layer[b0_base..b0_base + shared_len * hd];
                    let v0_mat = &self.v_layer[b0_base..b0_base + shared_len * hd];
                    let mut max_s = [f32::NEG_INFINITY; 16];

                    // 2a. 共享前缀段：每步 t 仅读一次 k0_mat[t] 同时计算全部活跃束点积。
                    if self.width == 3 {
                        let (q0v, q0t) = S::as_simd_f32s(&q_tiles[0][..hd]);
                        let (q1v, q1t) = S::as_simd_f32s(&q_tiles[1][..hd]);
                        let (q2v, q2t) = S::as_simd_f32s(&q_tiles[2][..hd]);
                        let (s0, rest) = self.scores_buf[..3 * self_kv_len].split_at_mut(self_kv_len);
                        let (s1, s2) = rest.split_at_mut(self_kv_len);
                        for t in 0..shared_len {
                            let (kv, kt) = S::as_simd_f32s(&k0_mat[t * hd..(t + 1) * hd]);
                            let mut a0 = zero;
                            let mut a1 = zero;
                            let mut a2 = zero;
                            for i in 0..kv.len() {
                                let kl = kv[i];
                                a0 = simd.mul_add_e_f32s(q0v[i], kl, a0);
                                a1 = simd.mul_add_e_f32s(q1v[i], kl, a1);
                                a2 = simd.mul_add_e_f32s(q2v[i], kl, a2);
                            }
                            let mut d0 = simd.reduce_sum_f32s(a0);
                            let mut d1 = simd.reduce_sum_f32s(a1);
                            let mut d2 = simd.reduce_sum_f32s(a2);
                            for i in 0..kt.len() {
                                let kl = kt[i];
                                d0 += q0t[i] * kl;
                                d1 += q1t[i] * kl;
                                d2 += q2t[i] * kl;
                            }
                            let v0 = d0 * self.scale;
                            let v1 = d1 * self.scale;
                            let v2 = d2 * self.scale;
                            s0[t] = v0;
                            s1[t] = v1;
                            s2[t] = v2;
                            max_s[0] = max_s[0].max(v0);
                            max_s[1] = max_s[1].max(v1);
                            max_s[2] = max_s[2].max(v2);
                        }
                    } else {
                        for t in 0..shared_len {
                            let k_row = &k0_mat[t * hd..(t + 1) * hd];
                            for b in 0..self.width {
                                let v = dot_f32_simd(simd, &q_tiles[b][..hd], k_row) * self.scale;
                                self.scores_buf[b * self_kv_len + t] = v;
                                max_s[b] = max_s[b].max(v);
                            }
                        }
                    }

                    // 2b. 各束独立后缀段 [shared_len..self_kv_len] + 全长精确 Softmax。
                    let mut inv_sums = [0.0f32; 16];
                    for b in 0..self.width {
                        let base_off = (b * self.heads + head) * self.max_len * hd;
                        let kh = &self.k_layer[base_off..base_off + self_kv_len * hd];
                        let sb = &mut self.scores_buf[b * self_kv_len..(b + 1) * self_kv_len];
                        let q_slice = &q_tiles[b][..hd];
                        for t in shared_len..self_kv_len {
                            let v = dot_f32_simd(simd, q_slice, &kh[t * hd..(t + 1) * hd]) * self.scale;
                            sb[t] = v;
                            max_s[b] = max_s[b].max(v);
                        }
                        inv_sums[b] = softmax_scores_simd(simd, sb, max_s[b]);
                    }

                    // 2c. V 加权求和：共享前缀段仅读一次 v0_mat[t]，随后累加各束独立后缀。
                    if self.width == 3 && hd <= 64 {
                        let mut o0 = [0.0f32; 64];
                        let mut o1 = [0.0f32; 64];
                        let mut o2 = [0.0f32; 64];
                        let (s0, rest) = self.scores_buf[..3 * self_kv_len].split_at(self_kv_len);
                        let (s1, s2) = rest.split_at(self_kv_len);
                        {
                            let (o0v, o0t) = S::as_mut_simd_f32s(&mut o0[..hd]);
                            let (o1v, o1t) = S::as_mut_simd_f32s(&mut o1[..hd]);
                            let (o2v, o2t) = S::as_mut_simd_f32s(&mut o2[..hd]);
                            for t in 0..shared_len {
                                let w0 = s0[t] * inv_sums[0];
                                let w1 = s1[t] * inv_sums[1];
                                let w2 = s2[t] * inv_sums[2];
                                let w0v = simd.splat_f32s(w0);
                                let w1v = simd.splat_f32s(w1);
                                let w2v = simd.splat_f32s(w2);
                                let (vv, vt) = S::as_simd_f32s(&v0_mat[t * hd..(t + 1) * hd]);
                                for i in 0..vv.len() {
                                    let vl = vv[i];
                                    o0v[i] = simd.mul_add_e_f32s(w0v, vl, o0v[i]);
                                    o1v[i] = simd.mul_add_e_f32s(w1v, vl, o1v[i]);
                                    o2v[i] = simd.mul_add_e_f32s(w2v, vl, o2v[i]);
                                }
                                for i in 0..vt.len() {
                                    let vl = vt[i];
                                    o0t[i] += w0 * vl;
                                    o1t[i] += w1 * vl;
                                    o2t[i] += w2 * vl;
                                }
                            }
                        }
                        let outs = [&mut o0[..hd], &mut o1[..hd], &mut o2[..hd]];
                        for (b, ob) in outs.into_iter().enumerate() {
                            let base_off = (b * self.heads + head) * self.max_len * hd;
                            let vh = &self.v_layer[base_off..base_off + self_kv_len * hd];
                            let sb = &self.scores_buf[b * self_kv_len..(b + 1) * self_kv_len];
                            let (ov, ot) = S::as_mut_simd_f32s(ob);
                            for t in shared_len..self_kv_len {
                                let w = sb[t] * inv_sums[b];
                                let wv = simd.splat_f32s(w);
                                let (vv, vt) = S::as_simd_f32s(&vh[t * hd..(t + 1) * hd]);
                                for i in 0..vv.len() {
                                    ov[i] = simd.mul_add_e_f32s(wv, vv[i], ov[i]);
                                }
                                for i in 0..vt.len() {
                                    ot[i] += w * vt[i];
                                }
                            }
                            self.attn_out[b * h_dim + head * hd..b * h_dim + (head + 1) * hd]
                                .copy_from_slice(ob);
                        }
                    } else {
                        for (b, &inv_sum_b) in inv_sums.iter().enumerate().take(self.width) {
                            let out_slice =
                                &mut self.attn_out[b * h_dim + head * hd..b * h_dim + (head + 1) * hd];
                            out_slice.fill(0.0);
                            let sb = &self.scores_buf[b * self_kv_len..(b + 1) * self_kv_len];
                            let base_off = (b * self.heads + head) * self.max_len * hd;
                            let vh = &self.v_layer[base_off..base_off + self_kv_len * hd];
                            let (ov, ot) = S::as_mut_simd_f32s(out_slice);
                            for t in 0..shared_len {
                                let w = sb[t] * inv_sum_b;
                                let wv = simd.splat_f32s(w);
                                let (vv, vt) = S::as_simd_f32s(&v0_mat[t * hd..(t + 1) * hd]);
                                for i in 0..vv.len() {
                                    ov[i] = simd.mul_add_e_f32s(wv, vv[i], ov[i]);
                                }
                                for i in 0..vt.len() {
                                    ot[i] += w * vt[i];
                                }
                            }
                            for t in shared_len..self_kv_len {
                                let w = sb[t] * inv_sum_b;
                                let wv = simd.splat_f32s(w);
                                let (vv, vt) = S::as_simd_f32s(&vh[t * hd..(t + 1) * hd]);
                                for i in 0..vv.len() {
                                    ov[i] = simd.mul_add_e_f32s(wv, vv[i], ov[i]);
                                }
                                for i in 0..vt.len() {
                                    ot[i] += w * vt[i];
                                }
                            }
                        }
                    }
                }
                return;
            }

            // 常规路径（单束或无共享前缀）：逐束逐头执行 4-Key 展开 SDPA。
            let mut q_head_buf = [0.0f32; 128];
            debug_assert!(hd <= q_head_buf.len());
            for b in 0..self.width {
                let row = &self.qkv_buf[b * self.sa_stride..(b + 1) * self.sa_stride];
                for head in 0..self.heads {
                    let base_off = (b * self.heads + head) * self.max_len * hd;
                    let q_slice = &mut q_head_buf[..hd];
                    q_slice.copy_from_slice(&row[head * hd..(head + 1) * hd]);
                    if self.qk_norm {
                        unit_rms_norm_simd(simd, q_slice, self.rms_eps);
                    }
                    apply_rope_vec(q_slice, self.cos_r, self.sin_r);

                    let kh = &self.k_layer[base_off..base_off + self_kv_len * hd];
                    let vh = &self.v_layer[base_off..base_off + self_kv_len * hd];
                    let out_slice =
                        &mut self.attn_out[b * h_dim + head * hd..b * h_dim + (head + 1) * hd];
                    sdpa_1q_simd(
                        simd,
                        q_slice,
                        kh,
                        vh,
                        self_kv_len,
                        hd,
                        self.scale,
                        None,
                        self.scores_buf,
                        out_slice,
                    );
                }
            }
        }
    }
    arch.dispatch(Kernel {
        qkv_buf,
        sa_stride,
        width,
        heads,
        hd,
        max_len,
        pointer,
        shared_prefix_len,
        scale,
        qk_norm,
        rms_eps,
        cos_r,
        sin_r,
        v_res_alpha,
        v0_buf,
        write_kv_only,
        k_layer,
        v_layer,
        scores_buf,
        attn_out,
    });
}

/// 单派发多头因果增量自注意力（用于前文编码器 `NativeContextEncoder`）。
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn sdpa_causal_multihead(
    arch: Arch,
    q_heads: &[f32],
    k_full: &[f32],
    v_full: &[f32],
    heads: usize,
    past_len: usize,
    delta_len: usize,
    hd: usize,
    scale: f32,
    scores_buf: &mut [f32],
    attn_out: &mut [f32],
) {
    struct Kernel<'a> {
        q_heads: &'a [f32],
        k_full: &'a [f32],
        v_full: &'a [f32],
        heads: usize,
        past_len: usize,
        delta_len: usize,
        hd: usize,
        scale: f32,
        scores_buf: &'a mut [f32],
        attn_out: &'a mut [f32],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let total_len = self.past_len + self.delta_len;
            let h_dim = self.heads * self.hd;
            let hd = self.hd;
            for head in 0..self.heads {
                let kh = &self.k_full[head * total_len * hd..(head + 1) * total_len * hd];
                let vh = &self.v_full[head * total_len * hd..(head + 1) * total_len * hd];
                for t in 0..self.delta_len {
                    let out_slice =
                        &mut self.attn_out[t * h_dim + head * hd..t * h_dim + (head + 1) * hd];
                    if self.past_len == 0 && t == 0 {
                        out_slice.copy_from_slice(&vh[..hd]);
                        continue;
                    }
                    let q_row = &self.q_heads
                        [(head * self.delta_len + t) * hd..(head * self.delta_len + t + 1) * hd];
                    sdpa_1q_simd(
                        simd,
                        q_row,
                        kh,
                        vh,
                        self.past_len + t + 1,
                        hd,
                        self.scale,
                        None,
                        self.scores_buf,
                        out_slice,
                    );
                }
            }
        }
    }
    arch.dispatch(Kernel {
        q_heads,
        k_full,
        v_full,
        heads,
        past_len,
        delta_len,
        hd,
        scale,
        scores_buf,
        attn_out,
    });
}

