//! Group-32 对称 4-bit 权重 × Group-32 对称 8-bit 激活（W4A8）线性投影内核。
//!
//! 打包格式（跨架构统一）：
//! - 输出通道 `N` 向上对齐至 16 的倍数（`n_blks = padded_n / 16`），输入维 `K` 为 32 的倍数（`k_grps = K / 32`）；
//! - 权重 `packed` 按 `[n_blks, k_grps, 4, 16, 4]` 排布（每 64 字节覆盖 16 输出通道 × 8 连续 `K`，
//!   低半字节存前 4 个 `K`，高半字节存后 4 个 `K`，无符号 `0..15` 表示 `q4 + 8`）；
//! - 缩放因子 `scales` 按 `[n_blks, k_grps, 16]` 存 `f32`，精确匹配 ONNX `MatMulNBits` 语义并支持负门控折叠。
//!
//! 跨平台指令派发（零手写外部汇编）：
//! - `x86_64` AVX-512 VNNI：`_mm512_dpbusd_epi32`（零饱和，16 通道单寄存器）；
//! - `x86_64` AVX2：`_mm256_maddubs_epi16` + `_mm256_madd_epi16`（`4-bit × 8-bit` 两项和上限 `3810 << 32767`，天然零饱和）；
//! - 其他架构（含 `aarch64`）：纯安全 `pulp` 泛型 SIMD 回退，确保全平台零编译风险。
//!
//! 许可证：GPL-3.0-or-later

use super::pool::{DisjointOutCols, HybridSpinPool};
use anyhow::{Result, ensure};
use pulp::{Arch, Simd, WithSimd};
use zeroize::Zeroize;

/// W4A8 复用的动态分组激活量化缓冲（退出或隐私清零时物理擦除）。
pub(super) struct W4Scratch {
    pub(super) x_i8: Vec<i8>,
    pub(super) x_scales: Vec<f32>,
    pub(super) x_sum8: Vec<i32>,
}

impl W4Scratch {
    pub(super) fn new() -> Self {
        Self {
            x_i8: Vec::new(),
            x_scales: Vec::new(),
            x_sum8: Vec::new(),
        }
    }

    pub(super) fn ensure_capacity(&mut self, rows: usize, k: usize) {
        let q_len = rows * k;
        let g_len = rows * (k / 32);
        if self.x_i8.len() < q_len {
            self.x_i8.resize(q_len, 0);
        }
        if self.x_scales.len() < g_len {
            self.x_scales.resize(g_len, 0.0);
        }
        if self.x_sum8.len() < g_len {
            self.x_sum8.resize(g_len, 0);
        }
    }

    pub(super) fn zeroize_buffers(&mut self) {
        self.x_i8.zeroize();
        self.x_scales.zeroize();
        self.x_sum8.zeroize();
    }
}

impl Drop for W4Scratch {
    fn drop(&mut self) {
        self.zeroize_buffers();
    }
}

/// 加载期暂存的未重排 `MatMulNBits` 4-bit block32 权重（支持纵向融合后再重排打包）。
pub(super) struct RawW4G32Linear {
    pub(super) in_dim: usize,
    pub(super) out_dim: usize,
    /// ONNX `MatMulNBits` 原始布局：`[out_dim, in_dim / 32, 16]`（每字节低半字节偶列、高半字节奇列）。
    pub(super) b_pack_nk: Vec<u8>,
    /// 每块缩放因子：`[out_dim, in_dim / 32]`。
    pub(super) scales_ng: Vec<f32>,
    pub(super) bias: Option<Vec<f32>>,
}

impl RawW4G32Linear {
    /// 沿输出通道维（`N`）纵向融合两个共享输入的 W4G32 线性层。
    pub(super) fn fuse_vertical(first: Self, second: Self) -> Result<Self> {
        ensure!(
            first.in_dim == second.in_dim,
            "纵向融合 W4G32 线性层输入维度不匹配：{} vs {}",
            first.in_dim,
            second.in_dim
        );
        let n1 = first.out_dim;
        let n2 = second.out_dim;
        let n = n1 + n2;

        let mut b_pack_nk = Vec::with_capacity(first.b_pack_nk.len() + second.b_pack_nk.len());
        b_pack_nk.extend_from_slice(&first.b_pack_nk);
        b_pack_nk.extend_from_slice(&second.b_pack_nk);

        let mut scales_ng = Vec::with_capacity(first.scales_ng.len() + second.scales_ng.len());
        scales_ng.extend_from_slice(&first.scales_ng);
        scales_ng.extend_from_slice(&second.scales_ng);

        let bias = match (first.bias, second.bias) {
            (None, None) => None,
            (Some(b1), Some(b2)) => {
                let mut b = Vec::with_capacity(n);
                b.extend_from_slice(&b1);
                b.extend_from_slice(&b2);
                Some(b)
            }
            (Some(b1), None) => {
                let mut b = Vec::with_capacity(n);
                b.extend_from_slice(&b1);
                b.resize(n, 0.0);
                Some(b)
            }
            (None, Some(b2)) => {
                let mut b = vec![0.0f32; n1];
                b.extend_from_slice(&b2);
                Some(b)
            }
        };

        Ok(Self {
            in_dim: first.in_dim,
            out_dim: n,
            b_pack_nk,
            scales_ng,
            bias,
        })
    }

    /// 重排为 SIMD 友好的 `[n_blks, k_grps, 256]` 预打包权重。
    pub(super) fn into_packed(self) -> Result<W4G32Linear> {
        let k = self.in_dim;
        let n = self.out_dim;
        ensure!(k > 0 && k.is_multiple_of(32), "W4G32 要求输入维 K 为 32 的正倍数（实际 {k}）");
        let k_grps = k / 32;
        ensure!(
            self.b_pack_nk.len() == n * k_grps * 16,
            "W4G32 打包权重字节数不匹配：预期 {}，实际 {}",
            n * k_grps * 16,
            self.b_pack_nk.len()
        );
        ensure!(
            self.scales_ng.len() == n * k_grps,
            "W4G32 缩放因子长度不匹配：预期 {}，实际 {}",
            n * k_grps,
            self.scales_ng.len()
        );

        let n_blks = n.div_ceil(16);
        let padded_n = n_blks * 16;
        // 填充通道置为 0x88（高低半字节均为零点 8，对应权重 0）且 scale = 0。
        let mut packed = vec![0x88u8; n_blks * k_grps * 256];
        let mut scales = vec![0.0f32; n_blks * k_grps * 16];

        let read_u4 = |ch: usize, g: usize, kk: usize| -> u8 {
            let byte = self.b_pack_nk[(ch * k_grps + g) * 16 + (kk >> 1)];
            if (kk & 1) == 0 {
                byte & 0x0F
            } else {
                byte >> 4
            }
        };

        for nb in 0..n_blks {
            for g in 0..k_grps {
                let blk_off = (nb * k_grps + g) * 256;
                let sc_off = (nb * k_grps + g) * 16;
                for lane in 0..16 {
                    let ch = nb * 16 + lane;
                    if ch >= n {
                        continue;
                    }
                    scales[sc_off + lane] = self.scales_ng[ch * k_grps + g];
                    for sub in 0..4 {
                        let sub_off = blk_off + sub * 64 + lane * 4;
                        for t in 0..4 {
                            let lo = read_u4(ch, g, sub * 8 + t);
                            let hi = read_u4(ch, g, sub * 8 + 4 + t);
                            packed[sub_off + t] = lo | (hi << 4);
                        }
                    }
                }
            }
        }

        let bias = self.bias.map(|mut b| {
            b.resize(padded_n, 0.0);
            b
        });

        Ok(W4G32Linear {
            in_dim: k,
            out_dim: n,
            n_blks,
            packed,
            scales,
            bias,
        })
    }
}

/// 预打包的 Group-32 W4A8 线性层。
pub(super) struct W4G32Linear {
    pub(super) in_dim: usize,
    pub(super) out_dim: usize,
    pub(super) n_blks: usize,
    pub(super) packed: Vec<u8>,
    pub(super) scales: Vec<f32>,
    pub(super) bias: Option<Vec<f32>>,
}

impl W4G32Linear {
    /// 将固定的逐通道输出门控系数离线折叠进每组缩放因子与偏置中（支持负数门控）。
    pub(super) fn fold_output_gate(&mut self, gate: &[f32]) -> Result<()> {
        ensure!(
            gate.len() == self.out_dim,
            "W4G32 输出门控维度不匹配：预期 {}，实际 {}",
            self.out_dim,
            gate.len()
        );
        let k_grps = self.in_dim / 32;
        for nb in 0..self.n_blks {
            for g in 0..k_grps {
                let sc_off = (nb * k_grps + g) * 16;
                for lane in 0..16 {
                    let ch = nb * 16 + lane;
                    if ch < self.out_dim {
                        self.scales[sc_off + lane] *= gate[ch];
                    }
                }
            }
        }
        if let Some(ref mut bias) = self.bias {
            for (b, &g) in bias.iter_mut().zip(gate.iter()) {
                *b *= g;
            }
        }
        Ok(())
    }

    /// 使用已完成 Group-32 对称 `i8` 量化的激活缓冲执行矩阵乘（支持多核池与残差累加）。
    pub(super) fn forward_quantized(
        &self,
        arch: Arch,
        pool: Option<&HybridSpinPool>,
        scratch: &W4Scratch,
        rows: usize,
        accumulate: bool,
        out: &mut [f32],
    ) {
        if rows == 0 {
            return;
        }
        let work_ops = rows * self.in_dim * self.out_dim;
        if let Some(p) = pool
            && p.should_parallelize(work_ops, self.n_blks)
        {
            let cols = DisjointOutCols::new(out, rows, self.out_dim);
            let n_blks = self.n_blks;
            p.run_all(|tid, nt| {
                let chunk = n_blks.div_ceil(nt);
                let s = (tid * chunk).min(n_blks);
                let e = ((tid + 1) * chunk).min(n_blks);
                if s < e {
                    dispatch_w4a8_nrange(
                        arch,
                        self,
                        &scratch.x_i8,
                        &scratch.x_scales,
                        &scratch.x_sum8,
                        rows,
                        s,
                        e,
                        accumulate,
                        cols,
                    );
                }
            });
            return;
        }
        let cols = DisjointOutCols::new(out, rows, self.out_dim);
        dispatch_w4a8_nrange(
            arch,
            self,
            &scratch.x_i8,
            &scratch.x_scales,
            &scratch.x_sum8,
            rows,
            0,
            self.n_blks,
            accumulate,
            cols,
        );
    }

    /// 端到端 W4A8 前向：动态 Group-32 量化激活 + 分片矩阵乘。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn forward_impl(
        &self,
        arch: Arch,
        pool: Option<&HybridSpinPool>,
        scratch: &mut W4Scratch,
        x: &[f32],
        rows: usize,
        accumulate: bool,
        out: &mut [f32],
    ) {
        if rows == 0 {
            return;
        }
        scratch.ensure_capacity(rows, self.in_dim);
        quantize_rows_g32_i8(
            arch,
            x,
            rows,
            self.in_dim,
            &mut scratch.x_i8[..rows * self.in_dim],
            &mut scratch.x_scales[..rows * (self.in_dim / 32)],
            &mut scratch.x_sum8[..rows * (self.in_dim / 32)],
        );
        self.forward_quantized(arch, pool, scratch, rows, accumulate, out);
    }
}

/// 动态 Group-32 对称 `i8` 激活量化（同时产出每组缩放因子与 `8 * sum(x_i8)` 零点修正项）。
pub(super) fn quantize_rows_g32_i8(
    arch: Arch,
    x: &[f32],
    rows: usize,
    k: usize,
    x_i8: &mut [i8],
    x_scales: &mut [f32],
    x_sum8: &mut [i32],
) {
    debug_assert!(k.is_multiple_of(32));
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx512f")
            && is_x86_feature_detected!("avx512bw")
            && is_x86_feature_detected!("avx512vl")
        {
            unsafe {
                quantize_g32_i8_avx512(x, rows, k, x_i8, x_scales, x_sum8);
            }
            return;
        }
        if is_x86_feature_detected!("avx2") {
            unsafe {
                quantize_g32_i8_avx2(x, rows, k, x_i8, x_scales, x_sum8);
            }
            return;
        }
    }
    quantize_g32_i8_pulp(arch, x, rows, k, x_i8, x_scales, x_sum8);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl")]
unsafe fn quantize_g32_i8_avx512(
    x: &[f32],
    rows: usize,
    k: usize,
    x_i8: &mut [i8],
    x_scales: &mut [f32],
    x_sum8: &mut [i32],
) {
    use std::arch::x86_64::*;
    let k_grps = k / 32;
    unsafe {
        let abs_mask = _mm512_set1_epi32(0x7FFF_FFFFu32 as i32);
        let c127 = _mm512_set1_ps(127.0);
        let cm127 = _mm512_set1_ps(-127.0);
        for r in 0..rows {
            let row_ptr = x.as_ptr().add(r * k);
            let dst_ptr = x_i8.as_mut_ptr().add(r * k);
            for g in 0..k_grps {
                let v0 = _mm512_loadu_ps(row_ptr.add(g * 32));
                let v1 = _mm512_loadu_ps(row_ptr.add(g * 32 + 16));
                let a0 = _mm512_castsi512_ps(_mm512_and_si512(_mm512_castps_si512(v0), abs_mask));
                let a1 = _mm512_castsi512_ps(_mm512_and_si512(_mm512_castps_si512(v1), abs_mask));
                let amax = _mm512_reduce_max_ps(_mm512_max_ps(a0, a1));
                if !amax.is_finite() || amax <= 1e-12 {
                    _mm256_storeu_si256(dst_ptr.add(g * 32) as *mut _, _mm256_setzero_si256());
                    *x_scales.get_unchecked_mut(r * k_grps + g) = 0.0;
                    *x_sum8.get_unchecked_mut(r * k_grps + g) = 0;
                    continue;
                }
                let inv = _mm512_set1_ps(127.0 / amax);
                let q0_i32 = _mm512_cvtps_epi32(_mm512_max_ps(
                    cm127,
                    _mm512_min_ps(c127, _mm512_mul_ps(v0, inv)),
                ));
                let q1_i32 = _mm512_cvtps_epi32(_mm512_max_ps(
                    cm127,
                    _mm512_min_ps(c127, _mm512_mul_ps(v1, inv)),
                ));
                let sum = _mm512_reduce_add_epi32(_mm512_add_epi32(q0_i32, q1_i32));
                let q0_i8 = _mm512_cvtsepi32_epi8(q0_i32);
                let q1_i8 = _mm512_cvtsepi32_epi8(q1_i32);
                _mm_storeu_si128(dst_ptr.add(g * 32) as *mut _, q0_i8);
                _mm_storeu_si128(dst_ptr.add(g * 32 + 16) as *mut _, q1_i8);
                *x_scales.get_unchecked_mut(r * k_grps + g) = amax / 127.0;
                *x_sum8.get_unchecked_mut(r * k_grps + g) = sum * 8;
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn quantize_g32_i8_avx2(
    x: &[f32],
    rows: usize,
    k: usize,
    x_i8: &mut [i8],
    x_scales: &mut [f32],
    x_sum8: &mut [i32],
) {
    use std::arch::x86_64::*;
    let k_grps = k / 32;
    unsafe {
        let abs_mask = _mm256_castsi256_ps(_mm256_set1_epi32(0x7FFF_FFFFu32 as i32));
        let c127 = _mm256_set1_ps(127.0);
        let cm127 = _mm256_set1_ps(-127.0);
        for r in 0..rows {
            let row_ptr = x.as_ptr().add(r * k);
            let dst_ptr = x_i8.as_mut_ptr().add(r * k);
            for g in 0..k_grps {
                let p = row_ptr.add(g * 32);
                let v0 = _mm256_loadu_ps(p);
                let v1 = _mm256_loadu_ps(p.add(8));
                let v2 = _mm256_loadu_ps(p.add(16));
                let v3 = _mm256_loadu_ps(p.add(24));
                let m01 = _mm256_max_ps(_mm256_and_ps(v0, abs_mask), _mm256_and_ps(v1, abs_mask));
                let m23 = _mm256_max_ps(_mm256_and_ps(v2, abs_mask), _mm256_and_ps(v3, abs_mask));
                let m8 = _mm256_max_ps(m01, m23);
                let hi = _mm256_extractf128_ps(m8, 1);
                let lo = _mm256_castps256_ps128(m8);
                let m4 = _mm_max_ps(lo, hi);
                let m2 = _mm_max_ps(m4, _mm_movehl_ps(m4, m4));
                let m1 = _mm_max_ss(m2, _mm_shuffle_ps(m2, m2, 1));
                let amax = _mm_cvtss_f32(m1);
                if !amax.is_finite() || amax <= 1e-12 {
                    _mm256_storeu_si256(dst_ptr.add(g * 32) as *mut _, _mm256_setzero_si256());
                    *x_scales.get_unchecked_mut(r * k_grps + g) = 0.0;
                    *x_sum8.get_unchecked_mut(r * k_grps + g) = 0;
                    continue;
                }
                let inv = _mm256_set1_ps(127.0 / amax);
                let q0 = _mm256_cvtps_epi32(_mm256_max_ps(cm127, _mm256_min_ps(c127, _mm256_mul_ps(v0, inv))));
                let q1 = _mm256_cvtps_epi32(_mm256_max_ps(cm127, _mm256_min_ps(c127, _mm256_mul_ps(v1, inv))));
                let q2 = _mm256_cvtps_epi32(_mm256_max_ps(cm127, _mm256_min_ps(c127, _mm256_mul_ps(v2, inv))));
                let q3 = _mm256_cvtps_epi32(_mm256_max_ps(cm127, _mm256_min_ps(c127, _mm256_mul_ps(v3, inv))));

                let s8 = _mm256_add_epi32(_mm256_add_epi32(q0, q1), _mm256_add_epi32(q2, q3));
                let s4 = _mm_add_epi32(_mm256_castsi256_si128(s8), _mm256_extracti128_si256(s8, 1));
                let s2 = _mm_add_epi32(s4, _mm_unpackhi_epi64(s4, s4));
                let s1 = _mm_add_epi32(s2, _mm_shuffle_epi32(s2, 1));
                let sum = _mm_cvtsi128_si32(s1);

                // 按线性顺序打包 32 个 i32 -> 32 个 i8（消除 AVX2 跨 128-bit 车道交错）。
                let p01 = _mm256_packs_epi32(q0, q1);
                let p01 = _mm256_permute4x64_epi64(p01, 0b11_01_10_00);
                let p23 = _mm256_packs_epi32(q2, q3);
                let p23 = _mm256_permute4x64_epi64(p23, 0b11_01_10_00);
                let packed = _mm256_packs_epi16(p01, p23);
                let packed = _mm256_permute4x64_epi64(packed, 0b11_01_10_00);
                _mm256_storeu_si256(dst_ptr.add(g * 32) as *mut _, packed);

                *x_scales.get_unchecked_mut(r * k_grps + g) = amax / 127.0;
                *x_sum8.get_unchecked_mut(r * k_grps + g) = sum * 8;
            }
        }
    }
}

/// 跨架构纯安全 `pulp` Group-32 量化回退。
pub(super) fn quantize_g32_i8_pulp(
    arch: Arch,
    x: &[f32],
    rows: usize,
    k: usize,
    x_i8: &mut [i8],
    x_scales: &mut [f32],
    x_sum8: &mut [i32],
) {
    struct Kernel<'a> {
        x: &'a [f32],
        rows: usize,
        k: usize,
        x_i8: &'a mut [i8],
        x_scales: &'a mut [f32],
        x_sum8: &'a mut [i32],
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let k_grps = self.k / 32;
            for r in 0..self.rows {
                for g in 0..k_grps {
                    let off = r * self.k + g * 32;
                    let slice = &self.x[off..off + 32];
                    let (sv, st) = S::as_simd_f32s(slice);
                    let mut vmax = simd.splat_f32s(0.0);
                    for &v in sv {
                        vmax = simd.max_f32s(vmax, simd.abs_f32s(v));
                    }
                    let mut amax = simd.reduce_max_f32s(vmax);
                    for &v in st {
                        amax = amax.max(v.abs());
                    }
                    if !amax.is_finite() || amax <= 1e-12 {
                        self.x_i8[off..off + 32].fill(0);
                        self.x_scales[r * k_grps + g] = 0.0;
                        self.x_sum8[r * k_grps + g] = 0;
                        continue;
                    }
                    let inv = 127.0 / amax;
                    let mut sum = 0i32;
                    for (i, &val) in slice.iter().enumerate().take(32) {
                        let q = (val * inv).round_ties_even().clamp(-127.0, 127.0) as i8;
                        self.x_i8[off + i] = q;
                        sum += q as i32;
                    }
                    self.x_scales[r * k_grps + g] = amax / 127.0;
                    self.x_sum8[r * k_grps + g] = sum * 8;
                }
            }
        }
    }
    arch.dispatch(Kernel {
        x,
        rows,
        k,
        x_i8,
        x_scales,
        x_sum8,
    });
}

#[allow(clippy::too_many_arguments)]
fn dispatch_w4a8_nrange(
    arch: Arch,
    lin: &W4G32Linear,
    x_i8: &[i8],
    x_scales: &[f32],
    x_sum8: &[i32],
    rows: usize,
    n_blk_start: usize,
    n_blk_end: usize,
    accumulate: bool,
    cols: DisjointOutCols,
) {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx512f")
            && is_x86_feature_detected!("avx512bw")
            && is_x86_feature_detected!("avx512vl")
            && is_x86_feature_detected!("avx512vnni")
        {
            unsafe {
                w4a8_gemm_avx512vnni(
                    lin,
                    x_i8,
                    x_scales,
                    x_sum8,
                    rows,
                    n_blk_start,
                    n_blk_end,
                    accumulate,
                    cols,
                );
            }
            return;
        }
        if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
            unsafe {
                w4a8_gemm_avx2(
                    lin,
                    x_i8,
                    x_scales,
                    x_sum8,
                    rows,
                    n_blk_start,
                    n_blk_end,
                    accumulate,
                    cols,
                );
            }
            return;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if std::arch::is_aarch64_feature_detected!("dotprod") {
            unsafe {
                w4a8_gemm_aarch64_dotprod(
                    lin,
                    x_i8,
                    x_scales,
                    rows,
                    n_blk_start,
                    n_blk_end,
                    accumulate,
                    cols,
                );
            }
            return;
        }
    }
    w4a8_gemm_pulp_fallback(
        arch,
        lin,
        x_i8,
        x_scales,
        x_sum8,
        rows,
        n_blk_start,
        n_blk_end,
        accumulate,
        cols,
    );
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
#[allow(clippy::too_many_arguments)]
unsafe fn store_16_avx512(
    cols: DisjointOutCols,
    row: usize,
    col_start: usize,
    out_dim: usize,
    val: std::arch::x86_64::__m512,
    accumulate: bool,
) {
    use std::arch::x86_64::*;
    let len = (out_dim - col_start).min(16);
    unsafe {
        let dst = cols.row_cols_mut(row, col_start, col_start + len);
        if len == 16 {
            let final_v = if accumulate {
                _mm512_add_ps(_mm512_loadu_ps(dst.as_ptr()), val)
            } else {
                val
            };
            _mm512_storeu_ps(dst.as_mut_ptr(), final_v);
        } else {
            let mut tmp = [0.0f32; 16];
            _mm512_storeu_ps(tmp.as_mut_ptr(), val);
            if accumulate {
                for i in 0..len {
                    dst[i] += tmp[i];
                }
            } else {
                dst.copy_from_slice(&tmp[..len]);
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
#[allow(clippy::too_many_arguments)]
unsafe fn w4a8_gemm_avx512vnni(
    lin: &W4G32Linear,
    x_i8: &[i8],
    x_scales: &[f32],
    x_sum8: &[i32],
    rows: usize,
    n_blk_start: usize,
    n_blk_end: usize,
    accumulate: bool,
    cols: DisjointOutCols,
) {
    use std::arch::x86_64::*;
    let k = lin.in_dim;
    let k_grps = k / 32;
    let out_dim = lin.out_dim;
    unsafe {
        let mask_lo = _mm512_set1_epi8(0x0F);
        let mut m0 = 0usize;
        while m0 < rows {
            let rem = rows - m0;
            let mb = if rem >= 4 {
                4
            } else if rem == 3 {
                3
            } else if rem == 2 {
                2
            } else {
                1
            };

            match mb {
                4 => {
                    let x0 = x_i8.as_ptr().add(m0 * k) as *const i32;
                    let x1 = x_i8.as_ptr().add((m0 + 1) * k) as *const i32;
                    let x2 = x_i8.as_ptr().add((m0 + 2) * k) as *const i32;
                    let x3 = x_i8.as_ptr().add((m0 + 3) * k) as *const i32;
                    for nb in n_blk_start..n_blk_end {
                        let mut acc0 = _mm512_setzero_ps();
                        let mut acc1 = _mm512_setzero_ps();
                        let mut acc2 = _mm512_setzero_ps();
                        let mut acc3 = _mm512_setzero_ps();
                        let w_base = lin.packed.as_ptr().add(nb * k_grps * 256);
                        let s_base = lin.scales.as_ptr().add(nb * k_grps * 16);
                        for g in 0..k_grps {
                            let wg = w_base.add(g * 256);
                            let mut i0 = _mm512_setzero_si512();
                            let mut i1 = _mm512_setzero_si512();
                            let mut i2 = _mm512_setzero_si512();
                            let mut i3 = _mm512_setzero_si512();
                            for sub in 0..4usize {
                                let p64 = _mm512_loadu_si512(wg.add(sub * 64) as *const _);
                                let w_lo = _mm512_and_si512(p64, mask_lo);
                                let w_hi = _mm512_and_si512(_mm512_srli_epi16(p64, 4), mask_lo);
                                let k0 = g * 8 + sub * 2;
                                i0 = _mm512_dpbusd_epi32(i0, w_lo, _mm512_set1_epi32(x0.add(k0).read_unaligned()));
                                i1 = _mm512_dpbusd_epi32(i1, w_lo, _mm512_set1_epi32(x1.add(k0).read_unaligned()));
                                i2 = _mm512_dpbusd_epi32(i2, w_lo, _mm512_set1_epi32(x2.add(k0).read_unaligned()));
                                i3 = _mm512_dpbusd_epi32(i3, w_lo, _mm512_set1_epi32(x3.add(k0).read_unaligned()));
                                i0 = _mm512_dpbusd_epi32(i0, w_hi, _mm512_set1_epi32(x0.add(k0 + 1).read_unaligned()));
                                i1 = _mm512_dpbusd_epi32(i1, w_hi, _mm512_set1_epi32(x1.add(k0 + 1).read_unaligned()));
                                i2 = _mm512_dpbusd_epi32(i2, w_hi, _mm512_set1_epi32(x2.add(k0 + 1).read_unaligned()));
                                i3 = _mm512_dpbusd_epi32(i3, w_hi, _mm512_set1_epi32(x3.add(k0 + 1).read_unaligned()));
                            }
                            i0 = _mm512_sub_epi32(i0, _mm512_set1_epi32(*x_sum8.get_unchecked(m0 * k_grps + g)));
                            i1 = _mm512_sub_epi32(i1, _mm512_set1_epi32(*x_sum8.get_unchecked((m0 + 1) * k_grps + g)));
                            i2 = _mm512_sub_epi32(i2, _mm512_set1_epi32(*x_sum8.get_unchecked((m0 + 2) * k_grps + g)));
                            i3 = _mm512_sub_epi32(i3, _mm512_set1_epi32(*x_sum8.get_unchecked((m0 + 3) * k_grps + g)));
                            let ws = _mm512_loadu_ps(s_base.add(g * 16));
                            acc0 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(i0), _mm512_mul_ps(ws, _mm512_set1_ps(*x_scales.get_unchecked(m0 * k_grps + g))), acc0);
                            acc1 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(i1), _mm512_mul_ps(ws, _mm512_set1_ps(*x_scales.get_unchecked((m0 + 1) * k_grps + g))), acc1);
                            acc2 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(i2), _mm512_mul_ps(ws, _mm512_set1_ps(*x_scales.get_unchecked((m0 + 2) * k_grps + g))), acc2);
                            acc3 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(i3), _mm512_mul_ps(ws, _mm512_set1_ps(*x_scales.get_unchecked((m0 + 3) * k_grps + g))), acc3);
                        }
                        if let Some(ref b) = lin.bias {
                            let bv = _mm512_loadu_ps(b.as_ptr().add(nb * 16));
                            acc0 = _mm512_add_ps(acc0, bv);
                            acc1 = _mm512_add_ps(acc1, bv);
                            acc2 = _mm512_add_ps(acc2, bv);
                            acc3 = _mm512_add_ps(acc3, bv);
                        }
                        let cs = nb * 16;
                        store_16_avx512(cols, m0, cs, out_dim, acc0, accumulate);
                        store_16_avx512(cols, m0 + 1, cs, out_dim, acc1, accumulate);
                        store_16_avx512(cols, m0 + 2, cs, out_dim, acc2, accumulate);
                        store_16_avx512(cols, m0 + 3, cs, out_dim, acc3, accumulate);
                    }
                }
                3 => {
                    let x0 = x_i8.as_ptr().add(m0 * k) as *const i32;
                    let x1 = x_i8.as_ptr().add((m0 + 1) * k) as *const i32;
                    let x2 = x_i8.as_ptr().add((m0 + 2) * k) as *const i32;
                    for nb in n_blk_start..n_blk_end {
                        let mut acc0 = _mm512_setzero_ps();
                        let mut acc1 = _mm512_setzero_ps();
                        let mut acc2 = _mm512_setzero_ps();
                        let w_base = lin.packed.as_ptr().add(nb * k_grps * 256);
                        let s_base = lin.scales.as_ptr().add(nb * k_grps * 16);
                        for g in 0..k_grps {
                            let wg = w_base.add(g * 256);
                            let mut i0 = _mm512_setzero_si512();
                            let mut i1 = _mm512_setzero_si512();
                            let mut i2 = _mm512_setzero_si512();
                            for sub in 0..4usize {
                                let p64 = _mm512_loadu_si512(wg.add(sub * 64) as *const _);
                                let w_lo = _mm512_and_si512(p64, mask_lo);
                                let w_hi = _mm512_and_si512(_mm512_srli_epi16(p64, 4), mask_lo);
                                let k0 = g * 8 + sub * 2;
                                i0 = _mm512_dpbusd_epi32(i0, w_lo, _mm512_set1_epi32(x0.add(k0).read_unaligned()));
                                i1 = _mm512_dpbusd_epi32(i1, w_lo, _mm512_set1_epi32(x1.add(k0).read_unaligned()));
                                i2 = _mm512_dpbusd_epi32(i2, w_lo, _mm512_set1_epi32(x2.add(k0).read_unaligned()));
                                i0 = _mm512_dpbusd_epi32(i0, w_hi, _mm512_set1_epi32(x0.add(k0 + 1).read_unaligned()));
                                i1 = _mm512_dpbusd_epi32(i1, w_hi, _mm512_set1_epi32(x1.add(k0 + 1).read_unaligned()));
                                i2 = _mm512_dpbusd_epi32(i2, w_hi, _mm512_set1_epi32(x2.add(k0 + 1).read_unaligned()));
                            }
                            i0 = _mm512_sub_epi32(i0, _mm512_set1_epi32(*x_sum8.get_unchecked(m0 * k_grps + g)));
                            i1 = _mm512_sub_epi32(i1, _mm512_set1_epi32(*x_sum8.get_unchecked((m0 + 1) * k_grps + g)));
                            i2 = _mm512_sub_epi32(i2, _mm512_set1_epi32(*x_sum8.get_unchecked((m0 + 2) * k_grps + g)));
                            let ws = _mm512_loadu_ps(s_base.add(g * 16));
                            acc0 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(i0), _mm512_mul_ps(ws, _mm512_set1_ps(*x_scales.get_unchecked(m0 * k_grps + g))), acc0);
                            acc1 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(i1), _mm512_mul_ps(ws, _mm512_set1_ps(*x_scales.get_unchecked((m0 + 1) * k_grps + g))), acc1);
                            acc2 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(i2), _mm512_mul_ps(ws, _mm512_set1_ps(*x_scales.get_unchecked((m0 + 2) * k_grps + g))), acc2);
                        }
                        if let Some(ref b) = lin.bias {
                            let bv = _mm512_loadu_ps(b.as_ptr().add(nb * 16));
                            acc0 = _mm512_add_ps(acc0, bv);
                            acc1 = _mm512_add_ps(acc1, bv);
                            acc2 = _mm512_add_ps(acc2, bv);
                        }
                        let cs = nb * 16;
                        store_16_avx512(cols, m0, cs, out_dim, acc0, accumulate);
                        store_16_avx512(cols, m0 + 1, cs, out_dim, acc1, accumulate);
                        store_16_avx512(cols, m0 + 2, cs, out_dim, acc2, accumulate);
                    }
                }
                2 => {
                    let x0 = x_i8.as_ptr().add(m0 * k) as *const i32;
                    let x1 = x_i8.as_ptr().add((m0 + 1) * k) as *const i32;
                    for nb in n_blk_start..n_blk_end {
                        let mut acc0 = _mm512_setzero_ps();
                        let mut acc1 = _mm512_setzero_ps();
                        let w_base = lin.packed.as_ptr().add(nb * k_grps * 256);
                        let s_base = lin.scales.as_ptr().add(nb * k_grps * 16);
                        for g in 0..k_grps {
                            let wg = w_base.add(g * 256);
                            let mut i0 = _mm512_setzero_si512();
                            let mut i1 = _mm512_setzero_si512();
                            for sub in 0..4usize {
                                let p64 = _mm512_loadu_si512(wg.add(sub * 64) as *const _);
                                let w_lo = _mm512_and_si512(p64, mask_lo);
                                let w_hi = _mm512_and_si512(_mm512_srli_epi16(p64, 4), mask_lo);
                                let k0 = g * 8 + sub * 2;
                                i0 = _mm512_dpbusd_epi32(i0, w_lo, _mm512_set1_epi32(x0.add(k0).read_unaligned()));
                                i1 = _mm512_dpbusd_epi32(i1, w_lo, _mm512_set1_epi32(x1.add(k0).read_unaligned()));
                                i0 = _mm512_dpbusd_epi32(i0, w_hi, _mm512_set1_epi32(x0.add(k0 + 1).read_unaligned()));
                                i1 = _mm512_dpbusd_epi32(i1, w_hi, _mm512_set1_epi32(x1.add(k0 + 1).read_unaligned()));
                            }
                            i0 = _mm512_sub_epi32(i0, _mm512_set1_epi32(*x_sum8.get_unchecked(m0 * k_grps + g)));
                            i1 = _mm512_sub_epi32(i1, _mm512_set1_epi32(*x_sum8.get_unchecked((m0 + 1) * k_grps + g)));
                            let ws = _mm512_loadu_ps(s_base.add(g * 16));
                            acc0 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(i0), _mm512_mul_ps(ws, _mm512_set1_ps(*x_scales.get_unchecked(m0 * k_grps + g))), acc0);
                            acc1 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(i1), _mm512_mul_ps(ws, _mm512_set1_ps(*x_scales.get_unchecked((m0 + 1) * k_grps + g))), acc1);
                        }
                        if let Some(ref b) = lin.bias {
                            let bv = _mm512_loadu_ps(b.as_ptr().add(nb * 16));
                            acc0 = _mm512_add_ps(acc0, bv);
                            acc1 = _mm512_add_ps(acc1, bv);
                        }
                        let cs = nb * 16;
                        store_16_avx512(cols, m0, cs, out_dim, acc0, accumulate);
                        store_16_avx512(cols, m0 + 1, cs, out_dim, acc1, accumulate);
                    }
                }
                _ => {
                    let x0 = x_i8.as_ptr().add(m0 * k) as *const i32;
                    for nb in n_blk_start..n_blk_end {
                        let mut acc0 = _mm512_setzero_ps();
                        let w_base = lin.packed.as_ptr().add(nb * k_grps * 256);
                        let s_base = lin.scales.as_ptr().add(nb * k_grps * 16);
                        for g in 0..k_grps {
                            let wg = w_base.add(g * 256);
                            let mut i0 = _mm512_setzero_si512();
                            for sub in 0..4usize {
                                let p64 = _mm512_loadu_si512(wg.add(sub * 64) as *const _);
                                let w_lo = _mm512_and_si512(p64, mask_lo);
                                let w_hi = _mm512_and_si512(_mm512_srli_epi16(p64, 4), mask_lo);
                                let k0 = g * 8 + sub * 2;
                                i0 = _mm512_dpbusd_epi32(i0, w_lo, _mm512_set1_epi32(x0.add(k0).read_unaligned()));
                                i0 = _mm512_dpbusd_epi32(i0, w_hi, _mm512_set1_epi32(x0.add(k0 + 1).read_unaligned()));
                            }
                            i0 = _mm512_sub_epi32(i0, _mm512_set1_epi32(*x_sum8.get_unchecked(m0 * k_grps + g)));
                            let ws = _mm512_loadu_ps(s_base.add(g * 16));
                            acc0 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(i0), _mm512_mul_ps(ws, _mm512_set1_ps(*x_scales.get_unchecked(m0 * k_grps + g))), acc0);
                        }
                        if let Some(ref b) = lin.bias {
                            acc0 = _mm512_add_ps(acc0, _mm512_loadu_ps(b.as_ptr().add(nb * 16)));
                        }
                        store_16_avx512(cols, m0, nb * 16, out_dim, acc0, accumulate);
                    }
                }
            }
            m0 += mb;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn store_8_avx2(
    cols: DisjointOutCols,
    row: usize,
    col_start: usize,
    out_dim: usize,
    val: std::arch::x86_64::__m256,
    accumulate: bool,
) {
    use std::arch::x86_64::*;
    if col_start >= out_dim {
        return;
    }
    let len = (out_dim - col_start).min(8);
    unsafe {
        let dst = cols.row_cols_mut(row, col_start, col_start + len);
        if len == 8 {
            let final_v = if accumulate {
                _mm256_add_ps(_mm256_loadu_ps(dst.as_ptr()), val)
            } else {
                val
            };
            _mm256_storeu_ps(dst.as_mut_ptr(), final_v);
        } else {
            let mut tmp = [0.0f32; 8];
            _mm256_storeu_ps(tmp.as_mut_ptr(), val);
            if accumulate {
                for i in 0..len {
                    dst[i] += tmp[i];
                }
            } else {
                dst.copy_from_slice(&tmp[..len]);
            }
        }
    }
}

/// x86_64 AVX2 无饱和 W4A8 内核（`4-bit u4 × i8` 两项乘加和上限 `3810 << 32767`，无 16-bit 溢出）。
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn w4a8_gemm_avx2(
    lin: &W4G32Linear,
    x_i8: &[i8],
    x_scales: &[f32],
    x_sum8: &[i32],
    rows: usize,
    n_blk_start: usize,
    n_blk_end: usize,
    accumulate: bool,
    cols: DisjointOutCols,
) {
    use std::arch::x86_64::*;
    let k = lin.in_dim;
    let k_grps = k / 32;
    let out_dim = lin.out_dim;
    unsafe {
        let mask_lo = _mm256_set1_epi8(0x0F);
        let ones16 = _mm256_set1_epi16(1);

        #[inline]
        #[target_feature(enable = "avx2")]
        unsafe fn dpbusd_avx2(
            acc: __m256i,
            w_u8: __m256i,
            x_i8_bcast: __m256i,
            ones16: __m256i,
        ) -> __m256i {
            let p16 = _mm256_maddubs_epi16(w_u8, x_i8_bcast);
            let p32 = _mm256_madd_epi16(p16, ones16);
            _mm256_add_epi32(acc, p32)
        }

        let mut m0 = 0usize;
        while m0 < rows {
            let rem = rows - m0;
            let mb = if rem >= 3 { 3 } else { 1 };
            if mb == 3 {
                let x0 = x_i8.as_ptr().add(m0 * k) as *const i32;
                let x1 = x_i8.as_ptr().add((m0 + 1) * k) as *const i32;
                let x2 = x_i8.as_ptr().add((m0 + 2) * k) as *const i32;
                for nb in n_blk_start..n_blk_end {
                    let mut a0_lo = _mm256_setzero_ps();
                    let mut a1_lo = _mm256_setzero_ps();
                    let mut a2_lo = _mm256_setzero_ps();
                    let mut a0_hi = _mm256_setzero_ps();
                    let mut a1_hi = _mm256_setzero_ps();
                    let mut a2_hi = _mm256_setzero_ps();
                    let w_base = lin.packed.as_ptr().add(nb * k_grps * 256);
                    let s_base = lin.scales.as_ptr().add(nb * k_grps * 16);
                    for g in 0..k_grps {
                        let wg = w_base.add(g * 256);
                        let mut i0_lo = _mm256_setzero_si256();
                        let mut i1_lo = _mm256_setzero_si256();
                        let mut i2_lo = _mm256_setzero_si256();
                        let mut i0_hi = _mm256_setzero_si256();
                        let mut i1_hi = _mm256_setzero_si256();
                        let mut i2_hi = _mm256_setzero_si256();
                        for sub in 0..4usize {
                            let k0 = g * 8 + sub * 2;
                            let b0_0 = _mm256_set1_epi32(x0.add(k0).read_unaligned());
                            let b1_0 = _mm256_set1_epi32(x1.add(k0).read_unaligned());
                            let b2_0 = _mm256_set1_epi32(x2.add(k0).read_unaligned());
                            let b0_1 = _mm256_set1_epi32(x0.add(k0 + 1).read_unaligned());
                            let b1_1 = _mm256_set1_epi32(x1.add(k0 + 1).read_unaligned());
                            let b2_1 = _mm256_set1_epi32(x2.add(k0 + 1).read_unaligned());

                            let p_lo = _mm256_loadu_si256(wg.add(sub * 64) as *const _);
                            let wl0 = _mm256_and_si256(p_lo, mask_lo);
                            let wl1 = _mm256_and_si256(_mm256_srli_epi16(p_lo, 4), mask_lo);
                            i0_lo = dpbusd_avx2(i0_lo, wl0, b0_0, ones16);
                            i1_lo = dpbusd_avx2(i1_lo, wl0, b1_0, ones16);
                            i2_lo = dpbusd_avx2(i2_lo, wl0, b2_0, ones16);
                            i0_lo = dpbusd_avx2(i0_lo, wl1, b0_1, ones16);
                            i1_lo = dpbusd_avx2(i1_lo, wl1, b1_1, ones16);
                            i2_lo = dpbusd_avx2(i2_lo, wl1, b2_1, ones16);

                            let p_hi = _mm256_loadu_si256(wg.add(sub * 64 + 32) as *const _);
                            let wh0 = _mm256_and_si256(p_hi, mask_lo);
                            let wh1 = _mm256_and_si256(_mm256_srli_epi16(p_hi, 4), mask_lo);
                            i0_hi = dpbusd_avx2(i0_hi, wh0, b0_0, ones16);
                            i1_hi = dpbusd_avx2(i1_hi, wh0, b1_0, ones16);
                            i2_hi = dpbusd_avx2(i2_hi, wh0, b2_0, ones16);
                            i0_hi = dpbusd_avx2(i0_hi, wh1, b0_1, ones16);
                            i1_hi = dpbusd_avx2(i1_hi, wh1, b1_1, ones16);
                            i2_hi = dpbusd_avx2(i2_hi, wh1, b2_1, ones16);
                        }
                        let z0 = _mm256_set1_epi32(*x_sum8.get_unchecked(m0 * k_grps + g));
                        let z1 = _mm256_set1_epi32(*x_sum8.get_unchecked((m0 + 1) * k_grps + g));
                        let z2 = _mm256_set1_epi32(*x_sum8.get_unchecked((m0 + 2) * k_grps + g));
                        let ws_lo = _mm256_loadu_ps(s_base.add(g * 16));
                        let ws_hi = _mm256_loadu_ps(s_base.add(g * 16 + 8));
                        let xs0 = _mm256_set1_ps(*x_scales.get_unchecked(m0 * k_grps + g));
                        let xs1 = _mm256_set1_ps(*x_scales.get_unchecked((m0 + 1) * k_grps + g));
                        let xs2 = _mm256_set1_ps(*x_scales.get_unchecked((m0 + 2) * k_grps + g));

                        a0_lo = _mm256_fmadd_ps(_mm256_cvtepi32_ps(_mm256_sub_epi32(i0_lo, z0)), _mm256_mul_ps(ws_lo, xs0), a0_lo);
                        a1_lo = _mm256_fmadd_ps(_mm256_cvtepi32_ps(_mm256_sub_epi32(i1_lo, z1)), _mm256_mul_ps(ws_lo, xs1), a1_lo);
                        a2_lo = _mm256_fmadd_ps(_mm256_cvtepi32_ps(_mm256_sub_epi32(i2_lo, z2)), _mm256_mul_ps(ws_lo, xs2), a2_lo);
                        a0_hi = _mm256_fmadd_ps(_mm256_cvtepi32_ps(_mm256_sub_epi32(i0_hi, z0)), _mm256_mul_ps(ws_hi, xs0), a0_hi);
                        a1_hi = _mm256_fmadd_ps(_mm256_cvtepi32_ps(_mm256_sub_epi32(i1_hi, z1)), _mm256_mul_ps(ws_hi, xs1), a1_hi);
                        a2_hi = _mm256_fmadd_ps(_mm256_cvtepi32_ps(_mm256_sub_epi32(i2_hi, z2)), _mm256_mul_ps(ws_hi, xs2), a2_hi);
                    }
                    if let Some(ref b) = lin.bias {
                        let blo = _mm256_loadu_ps(b.as_ptr().add(nb * 16));
                        let bhi = _mm256_loadu_ps(b.as_ptr().add(nb * 16 + 8));
                        a0_lo = _mm256_add_ps(a0_lo, blo);
                        a1_lo = _mm256_add_ps(a1_lo, blo);
                        a2_lo = _mm256_add_ps(a2_lo, blo);
                        a0_hi = _mm256_add_ps(a0_hi, bhi);
                        a1_hi = _mm256_add_ps(a1_hi, bhi);
                        a2_hi = _mm256_add_ps(a2_hi, bhi);
                    }
                    let cs = nb * 16;
                    store_8_avx2(cols, m0, cs, out_dim, a0_lo, accumulate);
                    store_8_avx2(cols, m0, cs + 8, out_dim, a0_hi, accumulate);
                    store_8_avx2(cols, m0 + 1, cs, out_dim, a1_lo, accumulate);
                    store_8_avx2(cols, m0 + 1, cs + 8, out_dim, a1_hi, accumulate);
                    store_8_avx2(cols, m0 + 2, cs, out_dim, a2_lo, accumulate);
                    store_8_avx2(cols, m0 + 2, cs + 8, out_dim, a2_hi, accumulate);
                }
            } else {
                let x0 = x_i8.as_ptr().add(m0 * k) as *const i32;
                for nb in n_blk_start..n_blk_end {
                    let mut a0_lo = _mm256_setzero_ps();
                    let mut a0_hi = _mm256_setzero_ps();
                    let w_base = lin.packed.as_ptr().add(nb * k_grps * 256);
                    let s_base = lin.scales.as_ptr().add(nb * k_grps * 16);
                    for g in 0..k_grps {
                        let wg = w_base.add(g * 256);
                        let mut i0_lo = _mm256_setzero_si256();
                        let mut i0_hi = _mm256_setzero_si256();
                        for sub in 0..4usize {
                            let k0 = g * 8 + sub * 2;
                            let b0_0 = _mm256_set1_epi32(x0.add(k0).read_unaligned());
                            let b0_1 = _mm256_set1_epi32(x0.add(k0 + 1).read_unaligned());
                            let p_lo = _mm256_loadu_si256(wg.add(sub * 64) as *const _);
                            i0_lo = dpbusd_avx2(i0_lo, _mm256_and_si256(p_lo, mask_lo), b0_0, ones16);
                            i0_lo = dpbusd_avx2(i0_lo, _mm256_and_si256(_mm256_srli_epi16(p_lo, 4), mask_lo), b0_1, ones16);
                            let p_hi = _mm256_loadu_si256(wg.add(sub * 64 + 32) as *const _);
                            i0_hi = dpbusd_avx2(i0_hi, _mm256_and_si256(p_hi, mask_lo), b0_0, ones16);
                            i0_hi = dpbusd_avx2(i0_hi, _mm256_and_si256(_mm256_srli_epi16(p_hi, 4), mask_lo), b0_1, ones16);
                        }
                        let z0 = _mm256_set1_epi32(*x_sum8.get_unchecked(m0 * k_grps + g));
                        let ws_lo = _mm256_loadu_ps(s_base.add(g * 16));
                        let ws_hi = _mm256_loadu_ps(s_base.add(g * 16 + 8));
                        let xs0 = _mm256_set1_ps(*x_scales.get_unchecked(m0 * k_grps + g));
                        a0_lo = _mm256_fmadd_ps(_mm256_cvtepi32_ps(_mm256_sub_epi32(i0_lo, z0)), _mm256_mul_ps(ws_lo, xs0), a0_lo);
                        a0_hi = _mm256_fmadd_ps(_mm256_cvtepi32_ps(_mm256_sub_epi32(i0_hi, z0)), _mm256_mul_ps(ws_hi, xs0), a0_hi);
                    }
                    if let Some(ref b) = lin.bias {
                        a0_lo = _mm256_add_ps(a0_lo, _mm256_loadu_ps(b.as_ptr().add(nb * 16)));
                        a0_hi = _mm256_add_ps(a0_hi, _mm256_loadu_ps(b.as_ptr().add(nb * 16 + 8)));
                    }
                    let cs = nb * 16;
                    store_8_avx2(cols, m0, cs, out_dim, a0_lo, accumulate);
                    store_8_avx2(cols, m0, cs + 8, out_dim, a0_hi, accumulate);
                }
            }
            m0 += mb;
        }
    }
}

/// 跨架构纯安全 `pulp` 回退内核（用于 aarch64 等非 x86 平台或无 AVX2 机器）。
#[allow(clippy::too_many_arguments)]
fn w4a8_gemm_pulp_fallback(
    arch: Arch,
    lin: &W4G32Linear,
    x_i8: &[i8],
    x_scales: &[f32],
    x_sum8: &[i32],
    rows: usize,
    n_blk_start: usize,
    n_blk_end: usize,
    accumulate: bool,
    cols: DisjointOutCols,
) {
    struct Kernel<'a> {
        lin: &'a W4G32Linear,
        x_i8: &'a [i8],
        x_scales: &'a [f32],
        x_sum8: &'a [i32],
        rows: usize,
        n_blk_start: usize,
        n_blk_end: usize,
        accumulate: bool,
        cols: DisjointOutCols,
    }
    impl WithSimd for Kernel<'_> {
        type Output = ();
        #[inline(always)]
        fn with_simd<S: Simd>(self, simd: S) {
            let k = self.lin.in_dim;
            let k_grps = k / 32;
            let out_dim = self.lin.out_dim;
            for r in 0..self.rows {
                let x_row = &self.x_i8[r * k..(r + 1) * k];
                for nb in self.n_blk_start..self.n_blk_end {
                    let mut acc = [0.0f32; 16];
                    for g in 0..k_grps {
                        let w_off = (nb * k_grps + g) * 256;
                        let s_off = (nb * k_grps + g) * 16;
                        let z = self.x_sum8[r * k_grps + g];
                        let xs = self.x_scales[r * k_grps + g];
                        let mut iacc = [0i32; 16];
                        for sub in 0..4usize {
                            let base_k = g * 32 + sub * 8;
                            let x_lo = &x_row[base_k..base_k + 4];
                            let x_hi = &x_row[base_k + 4..base_k + 8];
                            let sub_off = w_off + sub * 64;
                            for (lane, acc_slot) in iacc.iter_mut().enumerate() {
                                let lo = sub_off + lane * 4;
                                let mut s_dot = *acc_slot;
                                for t in 0..4 {
                                    let b = self.lin.packed[lo + t];
                                    s_dot += ((b & 0x0F) as i32) * (x_lo[t] as i32);
                                    s_dot += ((b >> 4) as i32) * (x_hi[t] as i32);
                                }
                                *acc_slot = s_dot;
                            }
                        }
                        let mut f_iacc = [0.0f32; 16];
                        for lane in 0..16 {
                            f_iacc[lane] = (iacc[lane] - z) as f32;
                        }
                        let (av, _) = S::as_mut_simd_f32s(&mut acc);
                        let (iv, _) = S::as_simd_f32s(&f_iacc);
                        let (wv, _) = S::as_simd_f32s(&self.lin.scales[s_off..s_off + 16]);
                        let xsv = simd.splat_f32s(xs);
                        for j in 0..av.len() {
                            av[j] = simd.mul_add_e_f32s(iv[j], simd.mul_f32s(wv[j], xsv), av[j]);
                        }
                    }
                    let cs = nb * 16;
                    let len = (out_dim - cs).min(16);
                    if let Some(ref bias) = self.lin.bias {
                        for j in 0..len {
                            acc[j] += bias[cs + j];
                        }
                    }
                    let dst = unsafe { self.cols.row_cols_mut(r, cs, cs + len) };
                    if self.accumulate {
                        for j in 0..len {
                            dst[j] += acc[j];
                        }
                    } else {
                        dst.copy_from_slice(&acc[..len]);
                    }
                }
            }
        }
    }
    arch.dispatch(Kernel {
        lin,
        x_i8,
        x_scales,
        x_sum8,
        rows,
        n_blk_start,
        n_blk_end,
        accumulate,
        cols,
    });
}

/// `aarch64` NEON `dotprod`（`vdotq_s32`）Group-32 W4A8 矩阵乘内核（Apple Silicon M1–M4 / ARMv8.2+）。
///
/// 权重块 `packed` 按每 16 输出通道 × 4 个子块（每子块 4 字节，低/高半字节分别对应连续 4 个 K 元素）排布，
/// 与 `vdotq_s32` 的 4×4 字节整数点积布局一一对齐；解包后直接减 8 得到有符号 `[-8, 7]`，无需 `x_sum8` 零点回补。
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments, unused_unsafe)]
unsafe fn store_16_neon(
    cols: DisjointOutCols,
    row: usize,
    col_start: usize,
    out_dim: usize,
    vals: [std::arch::aarch64::float32x4_t; 4],
    accumulate: bool,
) {
    use std::arch::aarch64::*;
    unsafe {
        if col_start + 16 <= out_dim {
            let dst = cols.row_cols_mut(row, col_start, col_start + 16);
            let p = dst.as_mut_ptr();
            if accumulate {
                for (q, &v) in vals.iter().enumerate() {
                    let cur = vld1q_f32(p.add(q * 4));
                    vst1q_f32(p.add(q * 4), vaddq_f32(cur, v));
                }
            } else {
                for (q, &v) in vals.iter().enumerate() {
                    vst1q_f32(p.add(q * 4), v);
                }
            }
        } else {
            let rem = out_dim - col_start;
            let mut tmp = [0.0f32; 16];
            for (q, &v) in vals.iter().enumerate() {
                vst1q_f32(tmp.as_mut_ptr().add(q * 4), v);
            }
            let dst = cols.row_cols_mut(row, col_start, col_start + rem);
            if accumulate {
                for i in 0..rem {
                    dst[i] += tmp[i];
                }
            } else {
                dst.copy_from_slice(&tmp[..rem]);
            }
        }
    }
}

/// 稳定版 Rust 的 AArch64 `sdot` 有符号 4×8 位整数点积累加封装。
///
/// 标准库 `vdotq_s32` 在稳定版工具链上仍受 `stdarch_neon_dotprod` 门控，
/// 此处通过内联汇编直接发射等价的 `sdot` 指令，以保证 Apple Silicon 与 ARM64 稳定版可编译。
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[inline]
unsafe fn vdotq_s32_sdot(
    mut acc: std::arch::aarch64::int32x4_t,
    a: std::arch::aarch64::int8x16_t,
    b: std::arch::aarch64::int8x16_t,
) -> std::arch::aarch64::int32x4_t {
    unsafe {
        core::arch::asm!(
            "sdot {acc:v}.4s, {a:v}.16b, {b:v}.16b",
            acc = inout(vreg) acc,
            a = in(vreg) a,
            b = in(vreg) b,
            options(pure, nomem, nostack),
        );
    }
    acc
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments, unused_unsafe)]
unsafe fn w4a8_gemm_aarch64_dotprod(
    lin: &W4G32Linear,
    x_i8: &[i8],
    x_scales: &[f32],
    rows: usize,
    n_blk_start: usize,
    n_blk_end: usize,
    accumulate: bool,
    cols: DisjointOutCols,
) {
    use std::arch::aarch64::*;
    let k = lin.in_dim;
    let k_grps = k / 32;
    let out_dim = lin.out_dim;

    unsafe {
        let mask_0f = vdupq_n_u8(0x0F);
        let eight_s8 = vdupq_n_s8(8);

        for nb in n_blk_start..n_blk_end {
            let col_start = nb * 16;
            let w_blk_base = lin.packed.as_ptr().add(nb * k_grps * 256);
            let s_blk_base = lin.scales.as_ptr().add(nb * k_grps * 16);
            let init_bias = || -> [float32x4_t; 4] {
                if let Some(ref b) = lin.bias {
                    let bp = b.as_ptr().add(col_start);
                    [
                        vld1q_f32(bp),
                        vld1q_f32(bp.add(4)),
                        vld1q_f32(bp.add(8)),
                        vld1q_f32(bp.add(12)),
                    ]
                } else {
                    let z = vdupq_n_f32(0.0);
                    [z, z, z, z]
                }
            };

            let mut r = 0usize;
            // 3 行联合复算路径（适配 Beam-3）：每解包 1 次权重同时服务 3 行激活，权重访存减为 1/3。
            while r + 3 <= rows {
                let mut f0 = init_bias();
                let mut f1 = f0;
                let mut f2 = f0;
                let xr0 = x_i8.as_ptr().add(r * k);
                let xr1 = x_i8.as_ptr().add((r + 1) * k);
                let xr2 = x_i8.as_ptr().add((r + 2) * k);

                for g in 0..k_grps {
                    let w_g = w_blk_base.add(g * 256);
                    let s_g = s_blk_base.add(g * 16);
                    let w_sc = [
                        vld1q_f32(s_g),
                        vld1q_f32(s_g.add(4)),
                        vld1q_f32(s_g.add(8)),
                        vld1q_f32(s_g.add(12)),
                    ];
                    let xsc0 = vdupq_n_f32(*x_scales.get_unchecked(r * k_grps + g));
                    let xsc1 = vdupq_n_f32(*x_scales.get_unchecked((r + 1) * k_grps + g));
                    let xsc2 = vdupq_n_f32(*x_scales.get_unchecked((r + 2) * k_grps + g));

                    let z32 = vdupq_n_s32(0);
                    let mut a0 = [z32; 4];
                    let mut a1 = [z32; 4];
                    let mut a2 = [z32; 4];

                    for sub in 0..4 {
                        let sub_w = w_g.add(sub * 64);
                        let k_off = g * 32 + sub * 8;
                        let x0_lo = vreinterpretq_s8_s32(vdupq_n_s32(
                            (xr0.add(k_off) as *const i32).read_unaligned(),
                        ));
                        let x0_hi = vreinterpretq_s8_s32(vdupq_n_s32(
                            (xr0.add(k_off + 4) as *const i32).read_unaligned(),
                        ));
                        let x1_lo = vreinterpretq_s8_s32(vdupq_n_s32(
                            (xr1.add(k_off) as *const i32).read_unaligned(),
                        ));
                        let x1_hi = vreinterpretq_s8_s32(vdupq_n_s32(
                            (xr1.add(k_off + 4) as *const i32).read_unaligned(),
                        ));
                        let x2_lo = vreinterpretq_s8_s32(vdupq_n_s32(
                            (xr2.add(k_off) as *const i32).read_unaligned(),
                        ));
                        let x2_hi = vreinterpretq_s8_s32(vdupq_n_s32(
                            (xr2.add(k_off + 4) as *const i32).read_unaligned(),
                        ));

                        for q in 0..4 {
                            let raw = vld1q_u8(sub_w.add(q * 16));
                            let w_lo = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask_0f)), eight_s8);
                            let w_hi =
                                vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight_s8);
                            a0[q] = vdotq_s32_sdot(vdotq_s32_sdot(a0[q], w_lo, x0_lo), w_hi, x0_hi);
                            a1[q] = vdotq_s32_sdot(vdotq_s32_sdot(a1[q], w_lo, x1_lo), w_hi, x1_hi);
                            a2[q] = vdotq_s32_sdot(vdotq_s32_sdot(a2[q], w_lo, x2_lo), w_hi, x2_hi);
                        }
                    }

                    for q in 0..4 {
                        f0[q] = vfmaq_f32(f0[q], vcvtq_f32_s32(a0[q]), vmulq_f32(w_sc[q], xsc0));
                        f1[q] = vfmaq_f32(f1[q], vcvtq_f32_s32(a1[q]), vmulq_f32(w_sc[q], xsc1));
                        f2[q] = vfmaq_f32(f2[q], vcvtq_f32_s32(a2[q]), vmulq_f32(w_sc[q], xsc2));
                    }
                }
                store_16_neon(cols, r, col_start, out_dim, f0, accumulate);
                store_16_neon(cols, r + 1, col_start, out_dim, f1, accumulate);
                store_16_neon(cols, r + 2, col_start, out_dim, f2, accumulate);
                r += 3;
            }

            // 尾行单行路径
            while r < rows {
                let mut f0 = init_bias();
                let xr0 = x_i8.as_ptr().add(r * k);
                for g in 0..k_grps {
                    let w_g = w_blk_base.add(g * 256);
                    let s_g = s_blk_base.add(g * 16);
                    let xsc0 = vdupq_n_f32(*x_scales.get_unchecked(r * k_grps + g));
                    let z32 = vdupq_n_s32(0);
                    let mut a0 = [z32; 4];

                    for sub in 0..4 {
                        let sub_w = w_g.add(sub * 64);
                        let k_off = g * 32 + sub * 8;
                        let x0_lo = vreinterpretq_s8_s32(vdupq_n_s32(
                            (xr0.add(k_off) as *const i32).read_unaligned(),
                        ));
                        let x0_hi = vreinterpretq_s8_s32(vdupq_n_s32(
                            (xr0.add(k_off + 4) as *const i32).read_unaligned(),
                        ));
                        for (q, acc) in a0.iter_mut().enumerate() {
                            let raw = vld1q_u8(sub_w.add(q * 16));
                            let w_lo = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask_0f)), eight_s8);
                            let w_hi =
                                vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight_s8);
                            *acc = vdotq_s32_sdot(vdotq_s32_sdot(*acc, w_lo, x0_lo), w_hi, x0_hi);
                        }
                    }

                    for q in 0..4 {
                        let w_sc = vld1q_f32(s_g.add(q * 4));
                        f0[q] = vfmaq_f32(f0[q], vcvtq_f32_s32(a0[q]), vmulq_f32(w_sc, xsc0));
                    }
                }
                store_16_neon(cols, r, col_start, out_dim, f0, accumulate);
                r += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn det_f32(len: usize, seed: u64) -> Vec<f32> {
        let mut s = seed;
        (0..len)
            .map(|_| {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (((s >> 33) as f32) / (u32::MAX as f32 * 0.5) - 1.0) * 2.0
            })
            .collect()
    }

    fn make_raw_w4(k: usize, n: usize, seed: u64) -> (RawW4G32Linear, Vec<f32>) {
        let k_grps = k / 32;
        let w_f32 = det_f32(n * k, seed);
        let mut b_pack_nk = vec![0u8; n * k_grps * 16];
        let mut scales_ng = vec![0.0f32; n * k_grps];
        let mut w_deq = vec![0.0f32; n * k];
        for ch in 0..n {
            for g in 0..k_grps {
                let mut amax = 0.0f32;
                for i in 0..32 {
                    amax = amax.max(w_f32[ch * k + g * 32 + i].abs());
                }
                let sc = (amax / 7.0).max(1e-7);
                scales_ng[ch * k_grps + g] = sc;
                for i in 0..16 {
                    let q0 = (w_f32[ch * k + g * 32 + 2 * i] / sc).round().clamp(-7.0, 7.0) as i32;
                    let q1 = (w_f32[ch * k + g * 32 + 2 * i + 1] / sc).round().clamp(-7.0, 7.0) as i32;
                    b_pack_nk[(ch * k_grps + g) * 16 + i] = ((q0 + 8) as u8) | (((q1 + 8) as u8) << 4);
                    w_deq[ch * k + g * 32 + 2 * i] = (q0 as f32) * sc;
                    w_deq[ch * k + g * 32 + 2 * i + 1] = (q1 as f32) * sc;
                }
            }
        }
        let bias: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.07).sin() * 0.4).collect();
        let raw = RawW4G32Linear {
            in_dim: k,
            out_dim: n,
            b_pack_nk,
            scales_ng,
            bias: Some(bias),
        };
        (raw, w_deq)
    }

    fn scalar_ref(x: &[f32], w_nk: &[f32], bias: Option<&[f32]>, rows: usize, k: usize, n: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; rows * n];
        for r in 0..rows {
            for ch in 0..n {
                let mut acc = 0.0f64;
                for kk in 0..k {
                    acc += (x[r * k + kk] as f64) * (w_nk[ch * k + kk] as f64);
                }
                out[r * n + ch] = (acc as f32) + bias.map_or(0.0, |b| b[ch]);
            }
        }
        out
    }

    #[test]
    fn w4a8_all_backends_match_scalar_and_spin_pool() {
        let arch = Arch::new();
        let pool = HybridSpinPool::new(4);
        pool.begin_burst();
        let shapes = [(1, 64, 32), (2, 64, 53), (3, 256, 256), (4, 256, 768), (7, 128, 95), (16, 256, 512)];
        for &(rows, k, n) in &shapes {
            let (raw, w_deq) = make_raw_w4(k, n, (rows * 97 + k * 13 + n) as u64);
            let bias_copy = raw.bias.clone();
            let lin = raw.into_packed().unwrap();
            let mut x = det_f32(rows * k, (rows * 31 + k) as u64);
            if rows >= 2 {
                // 置零一行验证全零组保护。
                x[k..2 * k].fill(0.0);
            }
            let expected = scalar_ref(&x, &w_deq, bias_copy.as_deref(), rows, k, n);

            let mut sc = W4Scratch::new();
            let mut got_t1 = vec![0.0f32; rows * n];
            lin.forward_impl(arch, None, &mut sc, &x, rows, false, &mut got_t1);

            let mut got_mt = vec![0.0f32; rows * n];
            lin.forward_impl(arch, Some(&pool), &mut sc, &x, rows, false, &mut got_mt);

            // 同时单独验证 pulp 回退与 AVX2（如硬件支持）结果完全一致。
            let mut got_pulp = vec![0.0f32; rows * n];
            let mut sc_p = W4Scratch::new();
            sc_p.ensure_capacity(rows, k);
            quantize_g32_i8_pulp(arch, &x, rows, k, &mut sc_p.x_i8, &mut sc_p.x_scales, &mut sc_p.x_sum8);
            let cols_p = DisjointOutCols::new(&mut got_pulp, rows, n);
            w4a8_gemm_pulp_fallback(arch, &lin, &sc_p.x_i8, &sc_p.x_scales, &sc_p.x_sum8, rows, 0, lin.n_blks, false, cols_p);

            #[cfg(target_arch = "x86_64")]
            if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
                let mut got_avx2 = vec![0.0f32; rows * n];
                let cols_a = DisjointOutCols::new(&mut got_avx2, rows, n);
                unsafe {
                    w4a8_gemm_avx2(&lin, &sc_p.x_i8, &sc_p.x_scales, &sc_p.x_sum8, rows, 0, lin.n_blks, false, cols_a);
                }
                for i in 0..got_avx2.len() {
                    assert!(
                        (got_avx2[i] - got_pulp[i]).abs() < 1e-4,
                        "AVX2 vs pulp 不一致 shape=({rows},{k},{n}) idx={i}: {} vs {}",
                        got_avx2[i], got_pulp[i]
                    );
                }
            }

            #[cfg(target_arch = "aarch64")]
            if std::arch::is_aarch64_feature_detected!("dotprod") {
                let mut got_neon = vec![0.0f32; rows * n];
                let cols_n = DisjointOutCols::new(&mut got_neon, rows, n);
                unsafe {
                    w4a8_gemm_aarch64_dotprod(&lin, &sc_p.x_i8, &sc_p.x_scales, rows, 0, lin.n_blks, false, cols_n);
                }
                for i in 0..got_neon.len() {
                    assert!(
                        (got_neon[i] - got_pulp[i]).abs() < 1e-4,
                        "NEON dotprod vs pulp 不一致 shape=({rows},{k},{n}) idx={i}: {} vs {}",
                        got_neon[i], got_pulp[i]
                    );
                }
            }

            let max_ref = expected.iter().fold(1.0f32, |a, &b| a.max(b.abs()));
            for i in 0..expected.len() {
                assert!(
                    (got_t1[i] - got_mt[i]).abs() < 1e-5,
                    "T1 vs MT 不一致 shape=({rows},{k},{n}) idx={i}"
                );
                assert!(
                    (got_t1[i] - got_pulp[i]).abs() < 1e-3,
                    "SIMD vs pulp 不一致 shape=({rows},{k},{n}) idx={i}: {} vs {}",
                    got_t1[i], got_pulp[i]
                );
                assert!(
                    (got_t1[i] - expected[i]).abs() / max_ref < 0.02,
                    "W4A8 vs FP32 误差过大 shape=({rows},{k},{n}) idx={i}: {} vs {} (max_ref={max_ref})",
                    got_t1[i], expected[i]
                );
            }

            // 验证 accumulate = true 残差累加。
            let base = det_f32(rows * n, 555);
            let mut acc_out = base.clone();
            lin.forward_impl(arch, Some(&pool), &mut sc, &x, rows, true, &mut acc_out);
            for i in 0..acc_out.len() {
                assert!((acc_out[i] - (base[i] + got_t1[i])).abs() < 1e-4);
            }
        }
        pool.end_burst();
    }

    #[test]
    fn w4a8_fuse_vertical_and_fold_output_gate() {
        let arch = Arch::new();
        let (r1, _) = make_raw_w4(256, 768, 11);
        let (r2, _) = make_raw_w4(256, 256, 22);
        let l1 = RawW4G32Linear {
            in_dim: r1.in_dim,
            out_dim: r1.out_dim,
            b_pack_nk: r1.b_pack_nk.clone(),
            scales_ng: r1.scales_ng.clone(),
            bias: r1.bias.clone(),
        }
        .into_packed()
        .unwrap();
        let l2 = RawW4G32Linear {
            in_dim: r2.in_dim,
            out_dim: r2.out_dim,
            b_pack_nk: r2.b_pack_nk.clone(),
            scales_ng: r2.scales_ng.clone(),
            bias: r2.bias.clone(),
        }
        .into_packed()
        .unwrap();
        let mut lf = RawW4G32Linear::fuse_vertical(r1, r2).unwrap().into_packed().unwrap();

        let x = det_f32(3 * 256, 77);
        let mut sc = W4Scratch::new();
        let mut o1 = vec![0.0f32; 3 * 768];
        let mut o2 = vec![0.0f32; 3 * 256];
        let mut of = vec![0.0f32; 3 * 1024];
        l1.forward_impl(arch, None, &mut sc, &x, 3, false, &mut o1);
        l2.forward_impl(arch, None, &mut sc, &x, 3, false, &mut o2);
        lf.forward_impl(arch, None, &mut sc, &x, 3, false, &mut of);
        for r in 0..3 {
            for j in 0..768 {
                assert!((of[r * 1024 + j] - o1[r * 768 + j]).abs() < 1e-5);
            }
            for j in 0..256 {
                assert!((of[r * 1024 + 768 + j] - o2[r * 256 + j]).abs() < 1e-5);
            }
        }

        let gate: Vec<f32> = (0..1024).map(|i| ((i as f32) * 0.13).cos()).collect();
        lf.fold_output_gate(&gate).unwrap();
        let mut og = vec![0.0f32; 3 * 1024];
        lf.forward_impl(arch, None, &mut sc, &x, 3, false, &mut og);
        for r in 0..3 {
            for j in 0..1024 {
                assert!((og[r * 1024 + j] - of[r * 1024 + j] * gate[j]).abs() < 1e-4);
            }
        }
    }
}
