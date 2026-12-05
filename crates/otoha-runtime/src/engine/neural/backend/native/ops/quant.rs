//! 激活量化、反量化及融合 `LayerNorm + Quant`、`Dequant + SwiGLU` 微内核。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    norm_act::layer_norm_rows,
    silu, silu_f32s,
};
use crate::engine::neural::backend::native::{
    pool::DisjointOutCols,
    w4a8::{W4Scratch, quantize_rows_g32_i8},
};
use pulp::{Arch, Simd, WithSimd};

/// 动态逐行非对称激活量化（对齐 ONNX `DynamicQuantizeLinear`，兼容有/无饱和风险指令集）。
///
/// 当 `qmax_f == 255.0`（AVX-512 VNNI、ARM64 DotProd/i8mm、通用核）时使用完整 `[0, 255]` 区间；
/// 当 `qmax_f == 127.0`（非 VNNI AVX2）时限制在 `[0, 127]` 以避免 `vpmaddubsw` 中间 `i16` 饱和溢出。
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn quantize_rows_u8(
    arch: Arch,
    x: &[f32],
    rows: usize,
    k: usize,
    qmax_f: f32,
    q_u8: &mut [u8],
    row_scales: &mut [f32],
    row_zps: &mut [u8],
) {
    struct Kernel<'a> {
        x: &'a [f32],
        rows: usize,
        k: usize,
        qmax_f: f32,
        q_u8: &'a mut [u8],
        row_scales: &'a mut [f32],
        row_zps: &'a mut [u8],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let zero_v = simd.splat_f32s(0.0);
            let qmax = self.qmax_f;
            for m in 0..self.rows {
                let row = &self.x[m * self.k..(m + 1) * self.k];
                let (rv, rt) = S::as_simd_f32s(row);
                let mut vmin = zero_v;
                let mut vmax = zero_v;
                for &v in rv {
                    vmin = simd.min_f32s(vmin, v);
                    vmax = simd.max_f32s(vmax, v);
                }
                let mut x_min = simd.reduce_min_f32s(vmin).min(0.0);
                let mut x_max = simd.reduce_max_f32s(vmax).max(0.0);
                for &v in rt {
                    if v < x_min {
                        x_min = v;
                    }
                    if v > x_max {
                        x_max = v;
                    }
                }

                let dst = &mut self.q_u8[m * self.k..(m + 1) * self.k];
                let range = x_max - x_min;
                if !range.is_finite() || range <= 1e-12 {
                    self.row_scales[m] = 0.0;
                    self.row_zps[m] = 0;
                    dst.fill(0);
                    continue;
                }

                let scale = range / qmax;
                let inv_scale = qmax / range;
                let zp_f = (-x_min * inv_scale).round().clamp(0.0, qmax);
                self.row_scales[m] = scale;
                self.row_zps[m] = zp_f as u8;

                // 利用 IEEE-754 魔数加法（1.5 * 2^23）实现无分支向量化就近偶数舍入，
                // 直接从尾数低 8 位提取量化值，消除逐元素标量浮点转整数饱和判断。
                let inv_scale_v = simd.splat_f32s(inv_scale);
                let zp_v = simd.splat_f32s(zp_f);
                let qmax_v = simd.splat_f32s(qmax);
                let magic_v = simd.splat_f32s(12_582_912.0);

                let (xc, xr) = row.as_chunks::<16>();
                let (dc, dr) = dst.as_chunks_mut::<16>();
                for (x16, d16) in xc.iter().zip(dc.iter_mut()) {
                    let (xv, _) = S::as_simd_f32s(x16);
                    let mut tmp_u32 = [0u32; 16];
                    let (tv, _) = S::as_mut_simd_u32s(&mut tmp_u32);
                    for (t_lane, &x_lane) in tv.iter_mut().zip(xv.iter()) {
                        let scaled = simd.mul_add_e_f32s(x_lane, inv_scale_v, zp_v);
                        let clamped = simd.min_f32s(simd.max_f32s(scaled, zero_v), qmax_v);
                        *t_lane = simd.transmute_u32s_f32s(simd.add_f32s(clamped, magic_v));
                    }
                    for j in 0..16 {
                        d16[j] = tmp_u32[j] as u8;
                    }
                }
                for (d, &v) in dr.iter_mut().zip(xr.iter()) {
                    let clamped = (v * inv_scale + zp_f).clamp(0.0, qmax);
                    *d = (clamped + 12_582_912.0).to_bits() as u8;
                }
            }
        }
    }
    arch.dispatch(Kernel {
        x,
        rows,
        k,
        qmax_f,
        q_u8,
        row_scales,
        row_zps,
    });
}

#[inline(always)]
fn i32x16_to_f32x16(acc: &[i32; 16]) -> [f32; 16] {
    [
        acc[0] as f32,
        acc[1] as f32,
        acc[2] as f32,
        acc[3] as f32,
        acc[4] as f32,
        acc[5] as f32,
        acc[6] as f32,
        acc[7] as f32,
        acc[8] as f32,
        acc[9] as f32,
        acc[10] as f32,
        acc[11] as f32,
        acc[12] as f32,
        acc[13] as f32,
        acc[14] as f32,
        acc[15] as f32,
    ]
}

/// 批量反量化尾声：将 `acc_i32 [rows, n_out]` 乘以 `row_scale * weight_scale[n]`，
/// 按需加上偏置，并覆写或直接累加（残差融合）至 `out`。
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn dequantize_rows(
    arch: Arch,
    acc: &[i32],
    row_scales: &[f32],
    weight_scales: &[f32],
    bias: Option<&[f32]>,
    rows: usize,
    n_out: usize,
    accumulate: bool,
    out: &mut [f32],
) {
    struct Kernel<'a> {
        acc: &'a [i32],
        row_scales: &'a [f32],
        weight_scales: &'a [f32],
        bias: Option<&'a [f32]>,
        rows: usize,
        n_out: usize,
        accumulate: bool,
        out: &'a mut [f32],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let (sc_chunks, sc_rem) = self.weight_scales.as_chunks::<16>();
            for m in 0..self.rows {
                let rscale = self.row_scales[m];
                let rscale_v = simd.splat_f32s(rscale);
                let acc_row = &self.acc[m * self.n_out..(m + 1) * self.n_out];
                let out_row = &mut self.out[m * self.n_out..(m + 1) * self.n_out];
                let (ac_chunks, ac_rem) = acc_row.as_chunks::<16>();
                let (out_chunks, out_rem) = out_row.as_chunks_mut::<16>();

                match (self.accumulate, self.bias) {
                    (false, Some(b)) => {
                        let (b_chunks, b_rem) = b.as_chunks::<16>();
                        for (((ac16, sc16), b16), o16) in ac_chunks
                            .iter()
                            .zip(sc_chunks.iter())
                            .zip(b_chunks.iter())
                            .zip(out_chunks.iter_mut())
                        {
                            let af = i32x16_to_f32x16(ac16);
                            let (av, _) = S::as_simd_f32s(&af);
                            let (sv, _) = S::as_simd_f32s(sc16);
                            let (bv, _) = S::as_simd_f32s(b16);
                            let (ov, _) = S::as_mut_simd_f32s(o16);
                            for k in 0..ov.len() {
                                let eff = simd.mul_f32s(rscale_v, sv[k]);
                                ov[k] = simd.mul_add_e_f32s(av[k], eff, bv[k]);
                            }
                        }
                        for (((&a, &s), &bv), o) in ac_rem
                            .iter()
                            .zip(sc_rem.iter())
                            .zip(b_rem.iter())
                            .zip(out_rem.iter_mut())
                        {
                            *o = (a as f32) * (rscale * s) + bv;
                        }
                    }
                    (false, None) => {
                        for ((ac16, sc16), o16) in ac_chunks
                            .iter()
                            .zip(sc_chunks.iter())
                            .zip(out_chunks.iter_mut())
                        {
                            let af = i32x16_to_f32x16(ac16);
                            let (av, _) = S::as_simd_f32s(&af);
                            let (sv, _) = S::as_simd_f32s(sc16);
                            let (ov, _) = S::as_mut_simd_f32s(o16);
                            for k in 0..ov.len() {
                                let eff = simd.mul_f32s(rscale_v, sv[k]);
                                ov[k] = simd.mul_f32s(av[k], eff);
                            }
                        }
                        for ((&a, &s), o) in ac_rem
                            .iter()
                            .zip(sc_rem.iter())
                            .zip(out_rem.iter_mut())
                        {
                            *o = (a as f32) * (rscale * s);
                        }
                    }
                    (true, Some(b)) => {
                        let (b_chunks, b_rem) = b.as_chunks::<16>();
                        for (((ac16, sc16), b16), o16) in ac_chunks
                            .iter()
                            .zip(sc_chunks.iter())
                            .zip(b_chunks.iter())
                            .zip(out_chunks.iter_mut())
                        {
                            let af = i32x16_to_f32x16(ac16);
                            let (av, _) = S::as_simd_f32s(&af);
                            let (sv, _) = S::as_simd_f32s(sc16);
                            let (bv, _) = S::as_simd_f32s(b16);
                            let (ov, _) = S::as_mut_simd_f32s(o16);
                            for k in 0..ov.len() {
                                let eff = simd.mul_f32s(rscale_v, sv[k]);
                                let base = simd.add_f32s(ov[k], bv[k]);
                                ov[k] = simd.mul_add_e_f32s(av[k], eff, base);
                            }
                        }
                        for (((&a, &s), &bv), o) in ac_rem
                            .iter()
                            .zip(sc_rem.iter())
                            .zip(b_rem.iter())
                            .zip(out_rem.iter_mut())
                        {
                            *o += (a as f32) * (rscale * s) + bv;
                        }
                    }
                    (true, None) => {
                        for ((ac16, sc16), o16) in ac_chunks
                            .iter()
                            .zip(sc_chunks.iter())
                            .zip(out_chunks.iter_mut())
                        {
                            let af = i32x16_to_f32x16(ac16);
                            let (av, _) = S::as_simd_f32s(&af);
                            let (sv, _) = S::as_simd_f32s(sc16);
                            let (ov, _) = S::as_mut_simd_f32s(o16);
                            for k in 0..ov.len() {
                                let eff = simd.mul_f32s(rscale_v, sv[k]);
                                ov[k] = simd.mul_add_e_f32s(av[k], eff, ov[k]);
                            }
                        }
                        for ((&a, &s), o) in ac_rem
                            .iter()
                            .zip(sc_rem.iter())
                            .zip(out_rem.iter_mut())
                        {
                            *o += (a as f32) * (rscale * s);
                        }
                    }
                }
            }
        }
    }
    arch.dispatch(Kernel {
        acc,
        row_scales,
        weight_scales,
        bias,
        rows,
        n_out,
        accumulate,
        out,
    });
}

/// 将单分片 `acc_i32 [rows, shard_n]` 直接反量化写入互斥列区间的 `DisjointOutCols`。
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn dequantize_shard_cols(
    arch: Arch,
    acc: &[i32],
    row_scales: &[f32],
    weight_scales: &[f32],
    bias: Option<&[f32]>,
    rows: usize,
    col_start: usize,
    col_end: usize,
    accumulate: bool,
    cols: DisjointOutCols,
) {
    let shard_n = col_end - col_start;
    let w_sc = &weight_scales[col_start..col_end];
    let b_sl = bias.map(|b| &b[col_start..col_end]);
    for m in 0..rows {
        let dst = unsafe { cols.row_cols_mut(m, col_start, col_end) };
        dequantize_rows(
            arch,
            &acc[m * shard_n..(m + 1) * shard_n],
            &row_scales[m..m + 1],
            w_sc,
            b_sl,
            1,
            shard_n,
            accumulate,
            dst,
        );
    }
}

/// 融合反量化 + SwiGLU：直接从 `acc_i32 [rows, 2 * ffn_dim]` 输出 `out_act [rows, ffn_dim]`，
/// 省去中间 `2 * ffn_dim` 宽缓冲的写回与二次读取。
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn dequantize_swiglu_rows(
    arch: Arch,
    acc: &[i32],
    row_scales: &[f32],
    weight_scales: &[f32],
    bias: Option<&[f32]>,
    rows: usize,
    ffn_dim: usize,
    out_act: &mut [f32],
) {
    struct Kernel<'a> {
        acc: &'a [i32],
        row_scales: &'a [f32],
        weight_scales: &'a [f32],
        bias: Option<&'a [f32]>,
        rows: usize,
        ffn_dim: usize,
        out_act: &'a mut [f32],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let stride = 2 * self.ffn_dim;
            let (g_sc_c, g_sc_r) = self.weight_scales[..self.ffn_dim].as_chunks::<16>();
            let (u_sc_c, u_sc_r) = self.weight_scales[self.ffn_dim..stride].as_chunks::<16>();
            for m in 0..self.rows {
                let rs = self.row_scales[m];
                let rsv = simd.splat_f32s(rs);
                let g_acc = &self.acc[m * stride..m * stride + self.ffn_dim];
                let u_acc = &self.acc[m * stride + self.ffn_dim..(m + 1) * stride];
                let dst = &mut self.out_act[m * self.ffn_dim..(m + 1) * self.ffn_dim];
                let (ga_c, ga_r) = g_acc.as_chunks::<16>();
                let (ua_c, ua_r) = u_acc.as_chunks::<16>();
                let (o_c, o_r) = dst.as_chunks_mut::<16>();
                if let Some(b) = self.bias {
                    let (gb_c, gb_r) = b[..self.ffn_dim].as_chunks::<16>();
                    let (ub_c, ub_r) = b[self.ffn_dim..stride].as_chunks::<16>();
                    for i in 0..o_c.len() {
                        let gaf = i32x16_to_f32x16(&ga_c[i]);
                        let uaf = i32x16_to_f32x16(&ua_c[i]);
                        let (gav, _) = S::as_simd_f32s(&gaf);
                        let (uav, _) = S::as_simd_f32s(&uaf);
                        let (gsv, _) = S::as_simd_f32s(&g_sc_c[i]);
                        let (usv, _) = S::as_simd_f32s(&u_sc_c[i]);
                        let (gbv, _) = S::as_simd_f32s(&gb_c[i]);
                        let (ubv, _) = S::as_simd_f32s(&ub_c[i]);
                        let (ov, _) = S::as_mut_simd_f32s(&mut o_c[i]);
                        for k in 0..ov.len() {
                            let gv = simd.mul_add_e_f32s(gav[k], simd.mul_f32s(rsv, gsv[k]), gbv[k]);
                            let uv = simd.mul_add_e_f32s(uav[k], simd.mul_f32s(rsv, usv[k]), ubv[k]);
                            ov[k] = simd.mul_f32s(silu_f32s(simd, gv), uv);
                        }
                    }
                    for i in 0..o_r.len() {
                        let gv = (ga_r[i] as f32) * (rs * g_sc_r[i]) + gb_r[i];
                        let uv = (ua_r[i] as f32) * (rs * u_sc_r[i]) + ub_r[i];
                        o_r[i] = silu(gv) * uv;
                    }
                } else {
                    for i in 0..o_c.len() {
                        let gaf = i32x16_to_f32x16(&ga_c[i]);
                        let uaf = i32x16_to_f32x16(&ua_c[i]);
                        let (gav, _) = S::as_simd_f32s(&gaf);
                        let (uav, _) = S::as_simd_f32s(&uaf);
                        let (gsv, _) = S::as_simd_f32s(&g_sc_c[i]);
                        let (usv, _) = S::as_simd_f32s(&u_sc_c[i]);
                        let (ov, _) = S::as_mut_simd_f32s(&mut o_c[i]);
                        for k in 0..ov.len() {
                            let gv = simd.mul_f32s(gav[k], simd.mul_f32s(rsv, gsv[k]));
                            let uv = simd.mul_f32s(uav[k], simd.mul_f32s(rsv, usv[k]));
                            ov[k] = simd.mul_f32s(silu_f32s(simd, gv), uv);
                        }
                    }
                    for i in 0..o_r.len() {
                        let gv = (ga_r[i] as f32) * (rs * g_sc_r[i]);
                        let uv = (ua_r[i] as f32) * (rs * u_sc_r[i]);
                        o_r[i] = silu(gv) * uv;
                    }
                }
            }
        }
    }
    arch.dispatch(Kernel {
        acc,
        row_scales,
        weight_scales,
        bias,
        rows,
        ffn_dim,
        out_act,
    });
}

/// 单遍融合 `LayerNorm + 动态逐行 u8 量化`（复用 L1 常驻 `ln_tmp` 完成归一化与 min/max 收集，无栈零化开销）。
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn layer_norm_and_quantize_u8(
    arch: Arch,
    x: &[f32],
    ln_w: &[f32],
    ln_b: &[f32],
    rows: usize,
    dim: usize,
    eps: f32,
    qmax_f: f32,
    ln_tmp: &mut Vec<f32>,
    q_u8: &mut [u8],
    row_scales: &mut [f32],
    row_zps: &mut [u8],
) {
    if ln_tmp.len() < dim {
        ln_tmp.resize(dim, 0.0);
    }
    struct Kernel<'a> {
        x: &'a [f32],
        ln_w: &'a [f32],
        ln_b: &'a [f32],
        rows: usize,
        dim: usize,
        eps: f32,
        qmax_f: f32,
        nbuf: &'a mut [f32],
        q_u8: &'a mut [u8],
        row_scales: &'a mut [f32],
        row_zps: &'a mut [u8],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let inv_d = 1.0 / (self.dim as f32);
            let zero_v = simd.splat_f32s(0.0);
            let qmax_v = simd.splat_f32s(self.qmax_f);
            let magic_v = simd.splat_f32s(12_582_912.0);
            let (wv, wt) = S::as_simd_f32s(self.ln_w);
            let (bv, bt) = S::as_simd_f32s(self.ln_b);
            let nbuf = &mut self.nbuf[..self.dim];

            for r in 0..self.rows {
                let row = &self.x[r * self.dim..(r + 1) * self.dim];
                let (rv, rt) = S::as_simd_f32s(row);
                let mut sum_v = zero_v;
                for &v in rv {
                    sum_v = simd.add_f32s(sum_v, v);
                }
                let mut sum = simd.reduce_sum_f32s(sum_v);
                for &v in rt {
                    sum += v;
                }
                let mean = sum * inv_d;
                let mean_v = simd.splat_f32s(mean);
                let mut var_v = zero_v;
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

                let mut vmin = zero_v;
                let mut vmax = zero_v;
                {
                    let (ov, ot) = S::as_mut_simd_f32s(nbuf);
                    for (((o, &v), &w), &b) in
                        ov.iter_mut().zip(rv.iter()).zip(wv.iter()).zip(bv.iter())
                    {
                        let nval = simd.mul_add_e_f32s(
                            simd.mul_f32s(simd.sub_f32s(v, mean_v), inv_std_v),
                            w,
                            b,
                        );
                        *o = nval;
                        vmin = simd.min_f32s(vmin, nval);
                        vmax = simd.max_f32s(vmax, nval);
                    }
                    let mut x_min = simd.reduce_min_f32s(vmin).min(0.0);
                    let mut x_max = simd.reduce_max_f32s(vmax).max(0.0);
                    for (((o, &v), &w), &b) in
                        ot.iter_mut().zip(rt.iter()).zip(wt.iter()).zip(bt.iter())
                    {
                        let nval = (v - mean) * inv_std * w + b;
                        *o = nval;
                        if nval < x_min {
                            x_min = nval;
                        }
                        if nval > x_max {
                            x_max = nval;
                        }
                    }

                    let dst = &mut self.q_u8[r * self.dim..(r + 1) * self.dim];
                    let range = x_max - x_min;
                    if !range.is_finite() || range <= 1e-12 {
                        self.row_scales[r] = 0.0;
                        self.row_zps[r] = 0;
                        dst.fill(0);
                        continue;
                    }
                    let scale = range / self.qmax_f;
                    let inv_scale = self.qmax_f / range;
                    let zp_f = (-x_min * inv_scale).round().clamp(0.0, self.qmax_f);
                    self.row_scales[r] = scale;
                    self.row_zps[r] = zp_f as u8;

                    let inv_scale_v = simd.splat_f32s(inv_scale);
                    let zp_v = simd.splat_f32s(zp_f);
                    let (xc, xr) = nbuf.as_chunks::<16>();
                    let (dc, dr) = dst.as_chunks_mut::<16>();
                    for (x16, d16) in xc.iter().zip(dc.iter_mut()) {
                        let (xv, _) = S::as_simd_f32s(x16);
                        let mut tmp_u32 = [0u32; 16];
                        let (tv, _) = S::as_mut_simd_u32s(&mut tmp_u32);
                        for (t_lane, &x_lane) in tv.iter_mut().zip(xv.iter()) {
                            let scaled = simd.mul_add_e_f32s(x_lane, inv_scale_v, zp_v);
                            let clamped = simd.min_f32s(simd.max_f32s(scaled, zero_v), qmax_v);
                            *t_lane = simd.transmute_u32s_f32s(simd.add_f32s(clamped, magic_v));
                        }
                        for j in 0..16 {
                            d16[j] = tmp_u32[j] as u8;
                        }
                    }
                    for (d, &v) in dr.iter_mut().zip(xr.iter()) {
                        let clamped = (v * inv_scale + zp_f).clamp(0.0, self.qmax_f);
                        *d = (clamped + 12_582_912.0).to_bits() as u8;
                    }
                }
            }
        }
    }
    arch.dispatch(Kernel {
        x,
        ln_w,
        ln_b,
        rows,
        dim,
        eps,
        qmax_f,
        nbuf: &mut ln_tmp[..dim],
        q_u8,
        row_scales,
        row_zps,
    });
}

/// 融合 `LayerNorm + 动态 Group-32 i8 量化`（单次派发写入复用 `ln_tmp` 后立即完成整批分组量化）。
#[allow(clippy::too_many_arguments)]
pub(in crate::engine::neural::backend::native) fn layer_norm_and_quantize_g32_i8(
    arch: Arch,
    x: &[f32],
    ln_w: &[f32],
    ln_b: &[f32],
    rows: usize,
    dim: usize,
    eps: f32,
    ln_tmp: &mut Vec<f32>,
    w4_sc: &mut W4Scratch,
) {
    let total = rows * dim;
    if ln_tmp.len() < total {
        ln_tmp.resize(total, 0.0);
    }
    w4_sc.ensure_capacity(rows, dim);
    let k_grps = dim / 32;
    layer_norm_rows(arch, x, ln_w, ln_b, rows, dim, eps, &mut ln_tmp[..total]);
    quantize_rows_g32_i8(
        arch,
        &ln_tmp[..total],
        rows,
        dim,
        &mut w4_sc.x_i8[..total],
        &mut w4_sc.x_scales[..rows * k_grps],
        &mut w4_sc.x_sum8[..rows * k_grps],
    );
}

