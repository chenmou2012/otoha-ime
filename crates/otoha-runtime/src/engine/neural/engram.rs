//! Engram 哈希计算、向量点积、KV 行重排与多切分路径假说合并。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    package::manifest::{EncoderEngramSpec as EncoderEngram, EngramSpec as Engram},
    protocol::Hypothesis,
};
use pulp::{Arch, Simd, WithSimd};
use std::collections::HashMap;

/// 跨架构 SIMD 快速精确 `exp(x)`（Cody-Waite 范围归约 + 5 次霍纳多项式），用于 LM Head LSE 融合。
#[inline(always)]
fn exp_f32s_lm<S: Simd>(simd: S, x: S::f32s) -> S::f32s {
    let x = simd.max_f32s(
        simd.splat_f32s(-87.3),
        simd.min_f32s(simd.splat_f32s(88.3), x),
    );
    let magic = simd.splat_f32s(12_582_912.0);
    let z = simd.mul_add_e_f32s(x, simd.splat_f32s(std::f32::consts::LOG2_E), magic);
    let kf = simd.sub_f32s(z, magic);
    let r = simd.mul_add_e_f32s(kf, simd.splat_f32s(-0.693_359_4), x);
    let r = simd.mul_add_e_f32s(kf, simd.splat_f32s(2.121_944_4e-4), r);

    let mut p = simd.mul_add_e_f32s(
        r,
        simd.splat_f32s(0.008_333_334),
        simd.splat_f32s(0.041_666_668),
    );
    p = simd.mul_add_e_f32s(r, p, simd.splat_f32s(0.166_666_67));
    p = simd.mul_add_e_f32s(r, p, simd.splat_f32s(0.5));
    p = simd.mul_add_e_f32s(r, p, simd.splat_f32s(1.0));
    p = simd.mul_add_e_f32s(r, p, simd.splat_f32s(1.0));

    let k_plus_127 = simd.sub_u32s(
        simd.transmute_u32s_f32s(z),
        simd.splat_u32s(0x4B40_0000u32 - 127),
    );
    let pow2k = simd.transmute_f32s_u32s(simd.mul_u32s(k_plus_127, simd.splat_u32s(1u32 << 23)));
    simd.mul_f32s(p, pow2k)
}

/// 基于 `pulp` 运行时指令集派发的多束融合 `lm_head` 投影与向量化 `log_sum_exp`：
/// 外层遍历候选字权重行、内层按最多 3 束共享同一行权重，降低 L2/L3 重复访存；
/// 输出 `logits` 按 `[beam_idx * cands.len() + cand_idx]` 布局，并同步将每束的 `log_sum_exp` 写入 `lse_vals`。
#[allow(clippy::too_many_arguments)]
pub(super) fn project_lm_head_multi_beam(
    arch: Arch,
    hidden_out: &[f32],
    width: usize,
    hidden: usize,
    weights: &[f32],
    bias: &[f32],
    cands: &[usize],
    logits: &mut Vec<f32>,
    lse_vals: &mut Vec<f32>,
) {
    let cand_count = cands.len();
    logits.resize(width * cand_count, 0.0);
    lse_vals.clear();
    lse_vals.resize(width, f32::NEG_INFINITY);

    struct Kernel<'a> {
        hidden_out: &'a [f32],
        width: usize,
        hidden: usize,
        weights: &'a [f32],
        bias: &'a [f32],
        cands: &'a [usize],
        logits: &'a mut [f32],
        lse_vals: &'a mut [f32],
    }

    #[inline(always)]
    fn dot1_simd<S: Simd>(simd: S, a: &[f32], b: &[f32]) -> f32 {
        let (av, at) = S::as_simd_f32s(a);
        let (bv, bt) = S::as_simd_f32s(b);
        let mut s0 = simd.splat_f32s(0.0);
        let mut s1 = simd.splat_f32s(0.0);
        let mut s2 = simd.splat_f32s(0.0);
        let mut s3 = simd.splat_f32s(0.0);
        let n = av.len();
        let n4 = n & !3;
        let mut i = 0;
        while i < n4 {
            s0 = simd.mul_add_f32s(av[i], bv[i], s0);
            s1 = simd.mul_add_f32s(av[i + 1], bv[i + 1], s1);
            s2 = simd.mul_add_f32s(av[i + 2], bv[i + 2], s2);
            s3 = simd.mul_add_f32s(av[i + 3], bv[i + 3], s3);
            i += 4;
        }
        while i < n {
            s0 = simd.mul_add_f32s(av[i], bv[i], s0);
            i += 1;
        }
        let sum_v = simd.add_f32s(simd.add_f32s(s0, s1), simd.add_f32s(s2, s3));
        let mut sum = simd.reduce_sum_f32s(sum_v);
        for (&x, &y) in at.iter().zip(bt.iter()) {
            sum += x * y;
        }
        sum
    }

    #[inline(always)]
    fn dot2_simd<S: Simd>(simd: S, h0: &[f32], h1: &[f32], w: &[f32]) -> (f32, f32) {
        let (h0v, h0t) = S::as_simd_f32s(h0);
        let (h1v, h1t) = S::as_simd_f32s(h1);
        let (wv, wt) = S::as_simd_f32s(w);
        let mut a0_0 = simd.splat_f32s(0.0);
        let mut a0_1 = simd.splat_f32s(0.0);
        let mut a1_0 = simd.splat_f32s(0.0);
        let mut a1_1 = simd.splat_f32s(0.0);
        let n = wv.len();
        let n2 = n & !1;
        let mut i = 0;
        while i < n2 {
            let w0 = wv[i];
            let w1 = wv[i + 1];
            a0_0 = simd.mul_add_f32s(h0v[i], w0, a0_0);
            a0_1 = simd.mul_add_f32s(h0v[i + 1], w1, a0_1);
            a1_0 = simd.mul_add_f32s(h1v[i], w0, a1_0);
            a1_1 = simd.mul_add_f32s(h1v[i + 1], w1, a1_1);
            i += 2;
        }
        if i < n {
            let wi = wv[i];
            a0_0 = simd.mul_add_f32s(h0v[i], wi, a0_0);
            a1_0 = simd.mul_add_f32s(h1v[i], wi, a1_0);
        }
        let mut s0 = simd.reduce_sum_f32s(simd.add_f32s(a0_0, a0_1));
        let mut s1 = simd.reduce_sum_f32s(simd.add_f32s(a1_0, a1_1));
        for ((&x0, &x1), &yw) in h0t.iter().zip(h1t.iter()).zip(wt.iter()) {
            s0 += x0 * yw;
            s1 += x1 * yw;
        }
        (s0, s1)
    }

    #[inline(always)]
    fn dot3_simd<S: Simd>(
        simd: S,
        h0: &[f32],
        h1: &[f32],
        h2: &[f32],
        w: &[f32],
    ) -> (f32, f32, f32) {
        let (h0v, h0t) = S::as_simd_f32s(h0);
        let (h1v, h1t) = S::as_simd_f32s(h1);
        let (h2v, h2t) = S::as_simd_f32s(h2);
        let (wv, wt) = S::as_simd_f32s(w);
        let mut a0_0 = simd.splat_f32s(0.0);
        let mut a0_1 = simd.splat_f32s(0.0);
        let mut a1_0 = simd.splat_f32s(0.0);
        let mut a1_1 = simd.splat_f32s(0.0);
        let mut a2_0 = simd.splat_f32s(0.0);
        let mut a2_1 = simd.splat_f32s(0.0);
        let n = wv.len();
        let n2 = n & !1;
        let mut i = 0;
        while i < n2 {
            let w0 = wv[i];
            let w1 = wv[i + 1];
            a0_0 = simd.mul_add_f32s(h0v[i], w0, a0_0);
            a0_1 = simd.mul_add_f32s(h0v[i + 1], w1, a0_1);
            a1_0 = simd.mul_add_f32s(h1v[i], w0, a1_0);
            a1_1 = simd.mul_add_f32s(h1v[i + 1], w1, a1_1);
            a2_0 = simd.mul_add_f32s(h2v[i], w0, a2_0);
            a2_1 = simd.mul_add_f32s(h2v[i + 1], w1, a2_1);
            i += 2;
        }
        if i < n {
            let wi = wv[i];
            a0_0 = simd.mul_add_f32s(h0v[i], wi, a0_0);
            a1_0 = simd.mul_add_f32s(h1v[i], wi, a1_0);
            a2_0 = simd.mul_add_f32s(h2v[i], wi, a2_0);
        }
        let mut s0 = simd.reduce_sum_f32s(simd.add_f32s(a0_0, a0_1));
        let mut s1 = simd.reduce_sum_f32s(simd.add_f32s(a1_0, a1_1));
        let mut s2 = simd.reduce_sum_f32s(simd.add_f32s(a2_0, a2_1));
        for (((&x0, &x1), &x2), &yw) in h0t.iter().zip(h1t.iter()).zip(h2t.iter()).zip(wt.iter()) {
            s0 += x0 * yw;
            s1 += x1 * yw;
            s2 += x2 * yw;
        }
        (s0, s1, s2)
    }

    impl WithSimd for Kernel<'_> {
        type Output = ();

        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let cand_count = self.cands.len();
            let hidden = self.hidden;
            let mut b = 0usize;
            while b + 3 <= self.width {
                let h0 = &self.hidden_out[b * hidden..(b + 1) * hidden];
                let h1 = &self.hidden_out[(b + 1) * hidden..(b + 2) * hidden];
                let h2 = &self.hidden_out[(b + 2) * hidden..(b + 3) * hidden];
                let mut m0 = f32::NEG_INFINITY;
                let mut m1 = f32::NEG_INFINITY;
                let mut m2 = f32::NEG_INFINITY;
                let off0 = b * cand_count;
                let off1 = (b + 1) * cand_count;
                let off2 = (b + 2) * cand_count;
                for (ci, &t) in self.cands.iter().enumerate() {
                    let w = &self.weights[t * hidden..(t + 1) * hidden];
                    let bt = self.bias[t];
                    let (d0, d1, d2) = dot3_simd(simd, h0, h1, h2, w);
                    let v0 = d0 + bt;
                    let v1 = d1 + bt;
                    let v2 = d2 + bt;
                    if v0 > m0 {
                        m0 = v0;
                    }
                    if v1 > m1 {
                        m1 = v1;
                    }
                    if v2 > m2 {
                        m2 = v2;
                    }
                    self.logits[off0 + ci] = v0;
                    self.logits[off1 + ci] = v1;
                    self.logits[off2 + ci] = v2;
                }
                self.lse_vals[b] = m0;
                self.lse_vals[b + 1] = m1;
                self.lse_vals[b + 2] = m2;
                b += 3;
            }
            let rem = self.width - b;
            if rem == 2 {
                let h0 = &self.hidden_out[b * hidden..(b + 1) * hidden];
                let h1 = &self.hidden_out[(b + 1) * hidden..(b + 2) * hidden];
                let mut m0 = f32::NEG_INFINITY;
                let mut m1 = f32::NEG_INFINITY;
                let off0 = b * cand_count;
                let off1 = (b + 1) * cand_count;
                for (ci, &t) in self.cands.iter().enumerate() {
                    let w = &self.weights[t * hidden..(t + 1) * hidden];
                    let bt = self.bias[t];
                    let (d0, d1) = dot2_simd(simd, h0, h1, w);
                    let v0 = d0 + bt;
                    let v1 = d1 + bt;
                    if v0 > m0 {
                        m0 = v0;
                    }
                    if v1 > m1 {
                        m1 = v1;
                    }
                    self.logits[off0 + ci] = v0;
                    self.logits[off1 + ci] = v1;
                }
                self.lse_vals[b] = m0;
                self.lse_vals[b + 1] = m1;
            } else if rem == 1 {
                let h0 = &self.hidden_out[b * hidden..(b + 1) * hidden];
                let mut m0 = f32::NEG_INFINITY;
                let off0 = b * cand_count;
                for (ci, &t) in self.cands.iter().enumerate() {
                    let w = &self.weights[t * hidden..(t + 1) * hidden];
                    let v0 = dot1_simd(simd, h0, w) + self.bias[t];
                    if v0 > m0 {
                        m0 = v0;
                    }
                    self.logits[off0 + ci] = v0;
                }
                self.lse_vals[b] = m0;
            }

            // 在同一次 SIMD 派发内完成各束受限候选的向量化 log_sum_exp，消除外部标量 exp 循环。
            for beam in 0..self.width {
                let max_v = self.lse_vals[beam];
                let row = &self.logits[beam * cand_count..(beam + 1) * cand_count];
                let max_vec = simd.splat_f32s(max_v);
                let mut sum_vec = simd.splat_f32s(0.0);
                let (rv, rt) = S::as_simd_f32s(row);
                for &v in rv {
                    sum_vec = simd.add_f32s(sum_vec, exp_f32s_lm(simd, simd.sub_f32s(v, max_vec)));
                }
                let mut sum_exp = simd.reduce_sum_f32s(sum_vec);
                for &v in rt {
                    sum_exp += (v - max_v).exp();
                }
                self.lse_vals[beam] = sum_exp.ln() + max_v;
            }
        }
    }

    arch.dispatch(Kernel {
        hidden_out,
        width,
        hidden,
        weights,
        bias,
        cands,
        logits: &mut logits[..],
        lse_vals: &mut lse_vals[..],
    });
}

/// 基于 `pulp` 运行时 SIMD 派发的解码器输入向量相加：`out[k] = a[k] + b[k]`。
pub(super) fn add_slices_into(arch: Arch, a: &[f32], b: &[f32], out: &mut [f32]) {
    struct AddKernel<'a> {
        a: &'a [f32],
        b: &'a [f32],
        out: &'a mut [f32],
    }
    impl WithSimd for AddKernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let (av, at) = S::as_simd_f32s(self.a);
            let (bv, bt) = S::as_simd_f32s(self.b);
            let (ov, ot) = S::as_mut_simd_f32s(self.out);
            for ((o, &x), &y) in ov.iter_mut().zip(av.iter()).zip(bv.iter()) {
                *o = simd.add_f32s(x, y);
            }
            for ((o, &x), &y) in ot.iter_mut().zip(at.iter()).zip(bt.iter()) {
                *o = x + y;
            }
        }
    }
    arch.dispatch(AddKernel { a, b, out });
}

#[cfg(test)]
#[inline]
pub(super) fn dot_f32_scalar_ref(a: &[f32], b: &[f32]) -> f32 {
    debug_assert_eq!(a.len(), b.len());
    let mut s0 = 0.0f32;
    let mut s1 = 0.0f32;
    let mut s2 = 0.0f32;
    let mut s3 = 0.0f32;
    let (a_chunks, a_rem) = a.as_chunks::<4>();
    let (b_chunks, b_rem) = b.as_chunks::<4>();
    for (ac, bc) in a_chunks.iter().zip(b_chunks.iter()) {
        s0 += ac[0] * bc[0];
        s1 += ac[1] * bc[1];
        s2 += ac[2] * bc[2];
        s3 += ac[3] * bc[3];
    }
    let mut sum = (s0 + s1) + (s2 + s3);
    for (&x, &y) in a_rem.iter().zip(b_rem.iter()) {
        sum += x * y;
    }
    sum
}

#[inline]
pub(super) fn hashes_into(
    history: &[usize],
    step: usize,
    token: usize,
    e: &Engram,
    max: usize,
    heads: usize,
    out: &mut Vec<i64>,
) {
    let prev_len = if step == 0 {
        0
    } else {
        1 + history.len().saturating_sub(1)
    };
    let lag = |i: usize| -> i64 {
        if i == 0 {
            token as i64
        } else if i <= prev_len {
            let idx = prev_len - i;
            if idx == 0 {
                1
            } else {
                history[idx - 1] as i64
            }
        } else {
            0
        }
    };
    let l0 = lag(0);
    for order in 2..=max {
        let row_offset = (order - 2) * heads;
        for h in 0..heads {
            let coeffs = &e.coefficients[h];
            let mut hash = l0.wrapping_mul(coeffs[0]);
            for (i, &coeff) in coeffs.iter().enumerate().take(order).skip(1) {
                hash ^= lag(i).wrapping_mul(coeff);
            }
            let col = row_offset + h;
            out.push(hash.rem_euclid(e.bucket_sizes[col]) + e.offsets[col]);
        }
    }
}

#[inline]
pub(super) fn dual_modal_hashes_into(
    history: &[usize],
    step: usize,
    token: usize,
    curr_syl: i64,
    e: &Engram,
    heads: usize,
    out: &mut Vec<i64>,
) {
    let lag0 = token as i64;
    let lag1 = if step == 0 {
        0i64
    } else if history.len() < 2 {
        1i64
    } else {
        history[history.len() - 2] as i64
    };
    for h in 0..heads {
        let coeffs = &e.coefficients[h];
        let hash = lag0.wrapping_mul(coeffs[0]) ^ lag1.wrapping_mul(coeffs[1]);
        out.push(hash.rem_euclid(e.bucket_sizes[h]) + e.offsets[h]);
    }
    for h in 0..heads {
        let coeffs = &e.coefficients[h];
        let hash = lag0.wrapping_mul(coeffs[0]) ^ curr_syl.wrapping_mul(coeffs[1]);
        let col = heads + h;
        out.push(hash.rem_euclid(e.bucket_sizes[col]) + e.offsets[col]);
    }
}

#[inline]
pub(super) fn encoder_hashes_into(ids: &[i64], ee: &EncoderEngram, out: &mut Vec<i64>) {
    out.clear();
    let len = ids.len() as isize;
    let bos = ee.syllables as i64;
    let eos = (ee.syllables + 1) as i64;
    for pos in 0..len {
        for (w_idx, window) in ee.windows.iter().enumerate() {
            for h in 0..ee.heads {
                let coeffs = &ee.coefficients[h];
                let mut hash = 0i64;
                for (lag_i, &lag) in window.iter().enumerate() {
                    let idx = pos + lag;
                    let tok = if idx < 0 {
                        bos
                    } else if idx >= len {
                        eos
                    } else {
                        ids[idx as usize]
                    };
                    let term = tok.wrapping_mul(coeffs[lag_i]);
                    hash = if lag_i == 0 { term } else { hash ^ term };
                }
                let col = w_idx * ee.heads + h;
                out.push(hash.rem_euclid(ee.bucket_sizes[col]) + ee.offsets[col]);
            }
        }
    }
}

pub fn hashes(history: &[usize], token: usize, e: &Engram, max: usize, heads: usize) -> Vec<i64> {
    let lag = |i: usize| -> i64 {
        if i == 0 {
            token as i64
        } else if i <= history.len() {
            history[history.len() - i] as i64
        } else {
            0
        }
    };
    let l0 = lag(0);
    let mut result = Vec::with_capacity(max.saturating_sub(1) * heads);
    for order in 2..=max {
        let row_offset = (order - 2) * heads;
        for h in 0..heads {
            let coeffs = &e.coefficients[h];
            let mut hash = l0.wrapping_mul(coeffs[0]);
            for (i, &coeff) in coeffs.iter().enumerate().take(order).skip(1) {
                hash ^= lag(i).wrapping_mul(coeff);
            }
            let col = row_offset + h;
            result.push(hash.rem_euclid(e.bucket_sizes[col]) + e.offsets[col]);
        }
    }
    result
}

pub(in crate::engine::neural) fn gather_rows(src: &[f32], row_stride: usize, parents: &[usize], dst: &mut Vec<f32>) {
    dst.clear();
    dst.reserve(row_stride * parents.len());
    for &p in parents {
        let off = p * row_stride;
        dst.extend_from_slice(&src[off..off + row_stride]);
    }
}

/// 主路径对数概率低于该阈值时才触发 +1 音节拆分路径；等长切分路径始终参与评估。
pub const MULTIPATH_PRIMARY_SCORE_THRESHOLD: f32 = -0.20;

/// 跨切分路径比较时的额外音节对数先验惩罚，避免同分时把合法短词错误拆细。
pub const EXTRA_SYLLABLE_PENALTY: f32 = 0.15;
pub const ALT_EQUAL_LEN_TIEBREAK: f32 = 0.002;

pub fn merge_multi_path_hypotheses(
    path_results: Vec<(usize, usize, Vec<Hypothesis>)>,
    max_keep: usize,
) -> Vec<Hypothesis> {
    merge_multi_path_hypotheses_with_penalty(path_results, max_keep, EXTRA_SYLLABLE_PENALTY)
}

pub fn merge_multi_path_hypotheses_with_penalty(
    path_results: Vec<(usize, usize, Vec<Hypothesis>)>,
    max_keep: usize,
    extra_syllable_penalty: f32,
) -> Vec<Hypothesis> {
    let Some(min_len) = path_results.iter().map(|&(_, len, _)| len).min() else {
        return Vec::new();
    };
    let mut best_by_text: HashMap<String, Hypothesis> = HashMap::new();
    for (path_idx, path_len, hyps) in path_results {
        let extra = path_len.saturating_sub(min_len) as f32;
        let penalty = extra * extra_syllable_penalty
            + if path_idx > 0 && extra == 0.0 {
                ALT_EQUAL_LEN_TIEBREAK
            } else {
                0.0
            };
        for mut h in hyps {
            h.score -= penalty;
            h.path_index = path_idx;
            match best_by_text.get(&h.text) {
                Some(prev)
                    if prev.score > h.score
                        || (prev.score == h.score && prev.path_index <= h.path_index) => {}
                _ => {
                    best_by_text.insert(h.text.clone(), h);
                }
            }
        }
    }
    let mut merged: Vec<Hypothesis> = best_by_text.into_values().collect();
    merged.sort_unstable_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.path_index.cmp(&b.path_index))
            .then_with(|| a.text.cmp(&b.text))
    });
    merged.truncate(max_keep);
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulp_multi_beam_lm_head_matches_scalar_reference() {
        let arch = Arch::new();
        for &hidden in &[224usize, 256, 259] {
            let vocab = 64usize;
            let weights: Vec<f32> = (0..vocab * hidden)
                .map(|i| ((i as f32 * 0.017).sin() * 0.5) - 0.1)
                .collect();
            let bias: Vec<f32> = (0..vocab).map(|i| (i as f32 * 0.03).cos() * 0.2).collect();
            let cands: Vec<usize> = (0..37).map(|i| (i * 5 + 3) % vocab).collect();

            for width in 1..=5 {
                let hidden_out: Vec<f32> = (0..width * hidden)
                    .map(|i| ((i as f32 * 0.029).cos() * 0.7) + 0.05)
                    .collect();
                let mut logits = Vec::new();
                let mut max_vals = Vec::new();
                project_lm_head_multi_beam(
                    arch,
                    &hidden_out,
                    width,
                    hidden,
                    &weights,
                    &bias,
                    &cands,
                    &mut logits,
                    &mut max_vals,
                );
                assert_eq!(logits.len(), width * cands.len());
                assert_eq!(max_vals.len(), width);
                for b in 0..width {
                    let h = &hidden_out[b * hidden..(b + 1) * hidden];
                    let mut ref_max = f32::NEG_INFINITY;
                    let mut expected_vals = Vec::with_capacity(cands.len());
                    for (ci, &tok) in cands.iter().enumerate() {
                        let w = &weights[tok * hidden..(tok + 1) * hidden];
                        let expected = dot_f32_scalar_ref(h, w) + bias[tok];
                        if expected > ref_max {
                            ref_max = expected;
                        }
                        expected_vals.push(expected);
                        let got = logits[b * cands.len() + ci];
                        assert!(
                            (got - expected).abs() < 1e-4,
                            "hidden={hidden} width={width} b={b} ci={ci}: got={got} expected={expected}"
                        );
                    }
                    let ref_sum_exp: f32 = expected_vals.iter().map(|&v| (v - ref_max).exp()).sum();
                    let ref_lse = ref_sum_exp.ln() + ref_max;
                    assert!((max_vals[b] - ref_lse).abs() < 1e-4);
                }
            }
        }
    }
}
