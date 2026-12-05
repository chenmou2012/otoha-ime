//! 基于 `rten-gemm`（W8A8 整数矩阵乘）、`W4A8` 与 `pulp` 跨架构 SIMD 派发的原生推理算子库。
//!
//! 按算子职责拆分为 `quant`（量化/反量化与融合归一化）、`linear`（W8/W4 线性层）、
//! `norm_act`（归一化/激活/卷积/RoPE/Engram）与 `sdpa`（多头注意力）四个子模块。
//!
//! 许可证：GPL-3.0-or-later

mod linear;
mod norm_act;
mod quant;
mod sdpa;

pub(super) use norm_act::{
    apply_rope_vec, blend_v_residual_heads, depthwise_conv1d_silu,
    fused_dual_engram_gate_add_rows, fused_engram_gate_add_rows, gather_engram_row_into, glu_rows,
    layer_norm_rows, mul_sigmoid_strided_inplace, unit_rms_norm_inplace,
    weighted_sum_layers_simd,
};
pub(super) use sdpa::{
    sdpa_causal_multihead, sdpa_decoder_ca_all_heads, sdpa_decoder_self_all_heads,
    sdpa_multihead_shared_kv,
};

use super::w4a8::W4Scratch;
use pulp::Simd;
use rten_gemm::GemmExecutor;
use std::{
    cell::RefCell,
    sync::{Once, OnceLock},
};
use zeroize::Zeroize;

static GEMM_RAYON_INIT: Once = Once::new();

/// 初始化全局 Rayon 线程池为单线程（默认 `1`，可通过 `OTOHA_GEMM_THREADS` 覆盖），
/// 消除 `rten-gemm` 在毫秒级小矩阵上的线程池同步开销。
pub(super) fn ensure_single_thread_gemm_pool() {
    GEMM_RAYON_INIT.call_once(|| {
        let threads = std::env::var("OTOHA_GEMM_THREADS")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|&n| n >= 1)
            .unwrap_or(1);
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build_global();
    });
}

thread_local! {
    static INT8_GEMM_EXECUTOR: GemmExecutor<u8, i8, i32> = {
        ensure_single_thread_gemm_pool();
        GemmExecutor::<u8, i8, i32>::new()
    };
    /// 每个工作线程独享的 W8 分片累加缓冲（无锁复用，隐私清零时由池广播擦除）。
    static W8_SHARD_ACC: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
}

/// 物理清零当前线程私有 W8 分片累加缓冲。
pub(super) fn zeroize_thread_local_w8_acc() {
    W8_SHARD_ACC.with(|cell| {
        let mut v = cell.borrow_mut();
        v.as_mut_slice().zeroize();
    });
}

/// 在当前线程缓存的 `GemmExecutor<u8, i8, i32>` 上执行闭包（无锁、零 `unsafe`、保持后端 `Send`）。
#[inline]
pub(super) fn with_int8_gemm_executor<R>(f: impl FnOnce(&GemmExecutor<u8, i8, i32>) -> R) -> R {
    INT8_GEMM_EXECUTOR.with(f)
}

/// W8A8 / W4A8 整数 GEMM 复用的量化/累加临时缓冲（零热路径堆分配，退出或清空时擦除内存）。
pub(super) struct GemmScratch {
    may_saturate: bool,
    q_u8: Vec<u8>,
    row_scales: Vec<f32>,
    row_zps: Vec<u8>,
    acc_i32: Vec<i32>,
    /// 单遍融合 `LayerNorm + 量化` 复用的 L1 常驻缓冲（免除每次调用 8 KiB 栈零初始化）。
    ln_tmp: Vec<f32>,
    pub(super) w4: W4Scratch,
}

impl GemmScratch {
    pub(super) fn new() -> Self {
        let may_saturate = with_int8_gemm_executor(|exec| exec.may_saturate());
        Self {
            may_saturate,
            q_u8: Vec::new(),
            row_scales: Vec::new(),
            row_zps: Vec::new(),
            acc_i32: Vec::new(),
            ln_tmp: Vec::new(),
            w4: W4Scratch::new(),
        }
    }

    pub(super) fn zeroize_buffers(&mut self) {
        self.q_u8.zeroize();
        self.row_scales.zeroize();
        self.row_zps.zeroize();
        self.acc_i32.zeroize();
        self.ln_tmp.zeroize();
        self.w4.zeroize_buffers();
    }
}

impl Drop for GemmScratch {
    fn drop(&mut self) {
        self.zeroize_buffers();
    }
}

/// IEEE 754 binary16（`u16`）无损转换为 `f32` 的标量初始化函数。
#[inline]
fn f16_to_f32_slow(bits: u16) -> f32 {
    let sign = ((bits & 0x8000) as u32) << 16;
    let exp = (bits >> 10) & 0x1f;
    let frac = (bits & 0x03ff) as u32;
    let out_bits = if exp == 0 {
        if frac == 0 {
            sign
        } else {
            let mut f = frac;
            let mut e = 127 - 14u32;
            while (f & 0x0400) == 0 {
                f <<= 1;
                e -= 1;
            }
            f &= 0x03ff;
            sign | (e << 23) | (f << 13)
        }
    } else if exp == 31 {
        sign | 0x7f80_0000 | (frac << 13)
    } else {
        let e = (exp as u32) + (127 - 15);
        sign | (e << 23) | (frac << 13)
    };
    f32::from_bits(out_bits)
}

/// 65,536 项 IEEE 754 binary16 -> `f32` 一次性静态查找表（256 KiB，热循环单次数组查表无分支）。
#[inline]
pub(super) fn f16_lut() -> &'static [f32; 65536] {
    static LUT: OnceLock<Box<[f32; 65536]>> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = vec![0.0f32; 65536].into_boxed_slice();
        for (i, slot) in table.iter_mut().enumerate() {
            *slot = f16_to_f32_slow(i as u16);
        }
        table.try_into().expect("f16 LUT 长度固定为 65536")
    })
}

#[inline(always)]
pub(super) fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

#[inline(always)]
pub(super) fn silu(x: f32) -> f32 {
    x / (1.0 + (-x).exp())
}

/// 跨架构 SIMD 快速精确 `exp(x)`（Cody-Waite 范围归约 + 5 次霍纳多项式）。
#[inline(always)]
fn exp_f32s<S: Simd>(simd: S, x: S::f32s) -> S::f32s {
    // 钳位至 [-87.3, 88.3] 保证 k + 127 恒为正正规指数，杜绝无符号下溢或 Inf 溢出。
    let x = simd.max_f32s(
        simd.splat_f32s(-87.3),
        simd.min_f32s(simd.splat_f32s(88.3), x),
    );
    let magic = simd.splat_f32s(12_582_912.0); // 1.5 * 2^23 = 0x4B40_0000
    let z = simd.mul_add_e_f32s(x, simd.splat_f32s(std::f32::consts::LOG2_E), magic);
    let kf = simd.sub_f32s(z, magic);
    let r = simd.mul_add_e_f32s(kf, simd.splat_f32s(-0.693_359_4), x);
    let r = simd.mul_add_e_f32s(kf, simd.splat_f32s(2.121_944_4e-4), r);

    let mut p = simd.mul_add_e_f32s(r, simd.splat_f32s(0.008_333_334), simd.splat_f32s(0.041_666_668));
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

#[inline(always)]
fn sigmoid_f32s<S: Simd>(simd: S, x: S::f32s) -> S::f32s {
    let one = simd.splat_f32s(1.0);
    simd.div_f32s(one, simd.add_f32s(one, exp_f32s(simd, simd.neg_f32s(x))))
}

#[inline(always)]
fn silu_f32s<S: Simd>(simd: S, x: S::f32s) -> S::f32s {
    simd.mul_f32s(x, sigmoid_f32s(simd, x))
}

/// 跨平台 SIMD 单向量点积（`f32`）。
#[inline(always)]
fn dot_f32_simd<S: Simd>(simd: S, a: &[f32], b: &[f32]) -> f32 {
    let (av, at) = S::as_simd_f32s(a);
    let (bv, bt) = S::as_simd_f32s(b);
    let mut s0 = simd.splat_f32s(0.0);
    let mut s1 = simd.splat_f32s(0.0);
    let n = av.len();
    let n2 = n & !1;
    let mut i = 0;
    while i < n2 {
        s0 = simd.mul_add_e_f32s(av[i], bv[i], s0);
        s1 = simd.mul_add_e_f32s(av[i + 1], bv[i + 1], s1);
        i += 2;
    }
    if i < n {
        s0 = simd.mul_add_e_f32s(av[i], bv[i], s0);
    }
    let mut sum = simd.reduce_sum_f32s(simd.add_f32s(s0, s1));
    for (&x, &y) in at.iter().zip(bt.iter()) {
        sum += x * y;
    }
    sum
}


#[cfg(test)]
mod tests {
    use super::*;
    use super::norm_act::swiglu_rows;
    use super::quant::{dequantize_rows, dequantize_swiglu_rows, layer_norm_and_quantize_u8, quantize_rows_u8};
    use super::sdpa::{sdpa_1q_simd, softmax_scores_simd};
    use crate::engine::neural::backend::native::{onnx_loader::{EngramTable, QLinear}, pool::HybridSpinPool};
    use pulp::{Arch, WithSimd};
    use crate::engine::neural::backend::native::onnx_loader::{RawQLinear, RawW8Linear};

    /// 极简标量 W8A32 参考实现（仅用于单元测试核验 W8A8 精度与融合/折叠等价性）。
    fn scalar_w8a32_ref(
        x: &[f32],
        w_kn: &[i8],
        scales: &[f32],
        bias: Option<&[f32]>,
        rows: usize,
        k: usize,
        n_out: usize,
    ) -> Vec<f32> {
        let mut out = vec![0.0f32; rows * n_out];
        for m in 0..rows {
            for n in 0..n_out {
                let mut acc = 0.0f64;
                for kk in 0..k {
                    acc += (x[m * k + kk] as f64) * (w_kn[kk * n_out + n] as f64);
                }
                let mut v = (acc as f32) * scales[n];
                if let Some(b) = bias {
                    v += b[n];
                }
                out[m * n_out + n] = v;
            }
        }
        out
    }

    fn deterministic_inputs(len: usize, seed: u64) -> Vec<f32> {
        let mut s = seed;
        (0..len)
            .map(|_| {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let u = ((s >> 33) as f32) / (u32::MAX as f32 * 0.5) - 1.0;
                u * 2.5
            })
            .collect()
    }

    fn deterministic_weights(len: usize, seed: u64) -> Vec<i8> {
        let mut s = seed;
        (0..len)
            .map(|_| {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
                ((s >> 56) as i8).clamp(-127, 127)
            })
            .collect()
    }

    #[test]
    fn qlinear_w8a8_matches_scalar_reference_and_sharded_pool() {
        let arch = Arch::new();
        let pool = HybridSpinPool::new(4);
        pool.begin_burst();
        let mut scratch = GemmScratch::new();
        let shapes = [
            (1, 32, 64),
            (2, 48, 256),
            (3, 256, 256),
            (4, 256, 768),
            (8, 768, 256),
            (17, 256, 512),
            (5, 37, 53),
        ];

        for &(rows, k, n_out) in &shapes {
            let x = deterministic_inputs(rows * k, (rows * 131 + k * 17 + n_out) as u64);
            let w_kn = deterministic_weights(k * n_out, (k * 97 + n_out * 31) as u64);
            let scales: Vec<f32> = (0..n_out)
                .map(|n| 0.002 + ((n % 19) as f32) * 0.0007)
                .collect();
            let bias: Vec<f32> = (0..n_out)
                .map(|n| ((n as f32) * 0.031).sin() * 0.5)
                .collect();

            let raw1 = RawQLinear::W8(RawW8Linear {
                in_dim: k,
                out_dim: n_out,
                weights_kn: w_kn.clone(),
                scales: scales.clone(),
                bias: Some(bias.clone()),
            });
            let raw4 = RawQLinear::W8(RawW8Linear {
                in_dim: k,
                out_dim: n_out,
                weights_kn: w_kn.clone(),
                scales: scales.clone(),
                bias: Some(bias.clone()),
            });
            let (ql1, ql4) = with_int8_gemm_executor(|exec| {
                (raw1.into_packed(exec, 1).unwrap(), raw4.into_packed(exec, 4).unwrap())
            });

            let expected = scalar_w8a32_ref(&x, &w_kn, &scales, Some(&bias), rows, k, n_out);
            let mut got1 = vec![0.0f32; rows * n_out];
            let mut got4 = vec![0.0f32; rows * n_out];
            ql1.forward(arch, None, &mut scratch, &x, rows, &mut got1);
            ql4.forward(arch, Some(&pool), &mut scratch, &x, rows, &mut got4);

            let max_ref = expected
                .iter()
                .fold(0.0f32, |acc, &v| acc.max(v.abs()))
                .max(1.0);
            for i in 0..expected.len() {
                assert!(
                    (got1[i] - got4[i]).abs() < 1e-4,
                    "W8 单分片 vs 4 分片并行不一致 shape=({rows},{k},{n_out}) idx={i}"
                );
                assert!(
                    (got1[i] - expected[i]).abs() / max_ref < 0.025,
                    "shape=({rows},{k},{n_out}) idx={i}"
                );
            }

            let base = deterministic_inputs(rows * n_out, 777);
            let mut acc_out = base.clone();
            ql4.forward_add(arch, Some(&pool), &mut scratch, &x, rows, &mut acc_out);
            for i in 0..acc_out.len() {
                assert!((acc_out[i] - (base[i] + got1[i])).abs() < 1e-4);
            }
        }
        pool.end_burst();
    }

    #[test]
    fn qlinear_zero_row_fuse_vertical_and_fold_gate_exact() {
        let arch = Arch::new();
        let mut scratch = GemmScratch::new();
        let (rows, k, n1, n2) = (3, 256, 768, 256);
        let mut x = deterministic_inputs(rows * k, 42);
        x[k..2 * k].fill(0.0);

        let r1 = RawW8Linear {
            in_dim: k,
            out_dim: n1,
            weights_kn: deterministic_weights(k * n1, 101),
            scales: vec![0.005; n1],
            bias: Some(vec![0.125; n1]),
        };
        let r2 = RawW8Linear {
            in_dim: k,
            out_dim: n2,
            weights_kn: deterministic_weights(k * n2, 202),
            scales: vec![0.003; n2],
            bias: None,
        };
        let fused_raw = RawQLinear::fuse_vertical(
            RawQLinear::W8(RawW8Linear {
                in_dim: r1.in_dim,
                out_dim: r1.out_dim,
                weights_kn: r1.weights_kn.clone(),
                scales: r1.scales.clone(),
                bias: r1.bias.clone(),
            }),
            RawQLinear::W8(RawW8Linear {
                in_dim: r2.in_dim,
                out_dim: r2.out_dim,
                weights_kn: r2.weights_kn.clone(),
                scales: r2.scales.clone(),
                bias: r2.bias.clone(),
            }),
        )
        .unwrap();

        let (q1, q2, mut q_fused) = with_int8_gemm_executor(|exec| {
            (
                RawQLinear::W8(r1).into_packed(exec, 1).unwrap(),
                RawQLinear::W8(r2).into_packed(exec, 1).unwrap(),
                fused_raw.into_packed(exec, 1).unwrap(),
            )
        });

        let mut o1 = vec![0.0f32; rows * n1];
        let mut o2 = vec![0.0f32; rows * n2];
        let mut of = vec![0.0f32; rows * (n1 + n2)];
        q1.forward(arch, None, &mut scratch, &x, rows, &mut o1);
        q2.forward(arch, None, &mut scratch, &x, rows, &mut o2);
        q_fused.forward(arch, None, &mut scratch, &x, rows, &mut of);

        for m in 0..rows {
            for j in 0..n1 {
                assert!((of[m * (n1 + n2) + j] - o1[m * n1 + j]).abs() < 1e-5);
            }
            for j in 0..n2 {
                assert!((of[m * (n1 + n2) + n1 + j] - o2[m * n2 + j]).abs() < 1e-5);
            }
        }
        for j in 0..n1 {
            assert!((o1[n1 + j] - 0.125).abs() < 1e-6);
        }
        for j in 0..n2 {
            assert!(o2[n2 + j].abs() < 1e-6);
        }

        let gate: Vec<f32> = (0..(n1 + n2))
            .map(|i| ((i as f32) * 0.17).cos())
            .collect();
        q_fused.fold_output_gate(&gate).unwrap();
        let mut of_gated = vec![0.0f32; rows * (n1 + n2)];
        q_fused.forward(arch, None, &mut scratch, &x, rows, &mut of_gated);
        for m in 0..rows {
            for j in 0..(n1 + n2) {
                let want = of[m * (n1 + n2) + j] * gate[j];
                assert!((of_gated[m * (n1 + n2) + j] - want).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn fused_ln_quant_and_swiglu_and_shared_prefix_sdpa_exact() {
        let arch = Arch::new();
        let mut scratch = GemmScratch::new();
        let (rows, dim, ffn) = (3, 256, 768);
        let x = deterministic_inputs(rows * dim, 99);
        let ln_w = deterministic_inputs(dim, 12);
        let ln_b = deterministic_inputs(dim, 34);

        let raw = RawQLinear::W8(RawW8Linear {
            in_dim: dim,
            out_dim: 2 * ffn,
            weights_kn: deterministic_weights(dim * 2 * ffn, 56),
            scales: vec![0.004; 2 * ffn],
            bias: Some(deterministic_inputs(2 * ffn, 78)),
        });
        let ql = with_int8_gemm_executor(|exec| raw.into_packed(exec, 1).unwrap());

        // 分离参考：LayerNorm -> QLinear -> SwiGLU
        let mut h_buf = vec![0.0f32; rows * dim];
        let mut gu_ref = vec![0.0f32; rows * 2 * ffn];
        let mut act_ref = vec![0.0f32; rows * ffn];
        layer_norm_rows(arch, &x, &ln_w, &ln_b, rows, dim, 1e-5, &mut h_buf);
        ql.forward(arch, None, &mut scratch, &h_buf, rows, &mut gu_ref);
        swiglu_rows(arch, &gu_ref, rows, ffn, &mut act_ref);

        // 融合路径：LayerNorm+Quant -> QLinear+Dequant+SwiGLU
        let mut gu_fused = vec![0.0f32; rows * 2 * ffn];
        let mut act_fused = vec![0.0f32; rows * ffn];
        ql.forward_swiglu_after_layernorm(
            arch,
            None,
            &mut scratch,
            &x,
            &ln_w,
            &ln_b,
            1e-5,
            rows,
            ffn,
            &mut gu_fused,
            &mut act_fused,
        );
        for i in 0..act_ref.len() {
            assert!(
                (act_ref[i] - act_fused[i]).abs() < 1e-4,
                "融合 LN+Quant+SwiGLU 偏差 idx={i}: {} vs {}",
                act_ref[i],
                act_fused[i]
            );
        }

        // 校验束间公共前缀 SDPA 与常规独立 SDPA 完全等价（含 beam 1/2 前缀槽填脏数据，验证只读 beam 0 权威前缀）。
        let (width, heads, hd, max_len, pointer, shared_prefix) = (3, 4, 64, 32, 18, 12);
        let qkv = deterministic_inputs(width * 3 * heads * hd, 303);
        let cos_r: Vec<f32> = (0..hd / 2).map(|i| (i as f32 * 0.1).cos()).collect();
        let sin_r: Vec<f32> = (0..hd / 2).map(|i| (i as f32 * 0.1).sin()).collect();
        let mut k_ref = deterministic_inputs(width * heads * max_len * hd, 404);
        let mut v_ref = deterministic_inputs(width * heads * max_len * hd, 505);
        // 让 3 条束在前 shared_prefix 个时间步共享 beam 0 的 K/V。
        for b in 1..width {
            for h in 0..heads {
                let src = h * max_len * hd;
                let dst = (b * heads + h) * max_len * hd;
                let n = shared_prefix * hd;
                let ks = k_ref[src..src + n].to_vec();
                let vs = v_ref[src..src + n].to_vec();
                k_ref[dst..dst + n].copy_from_slice(&ks);
                v_ref[dst..dst + n].copy_from_slice(&vs);
            }
        }
        let mut k_shared = k_ref.clone();
        let mut v_shared = v_ref.clone();
        // 刻意污染 beam 1/2 的 [0..shared_prefix] 槽，确保共享前缀路径严格只读 beam 0。
        for b in 1..width {
            for h in 0..heads {
                let dst = (b * heads + h) * max_len * hd;
                k_shared[dst..dst + shared_prefix * hd].fill(9999.0);
                v_shared[dst..dst + shared_prefix * hd].fill(-9999.0);
            }
        }

        let mut scores = vec![0.0f32; 4 * max_len];
        let mut out_ref = vec![0.0f32; width * heads * hd];
        let mut out_shared = vec![0.0f32; width * heads * hd];
        sdpa_decoder_self_all_heads(
            arch, &qkv, 3 * heads * hd, width, heads, hd, max_len, pointer, 0,
            (hd as f32).powf(-0.5), true, 1e-6, &cos_r, &sin_r, None, &[], false,
            &mut k_ref, &mut v_ref, &mut scores, &mut out_ref,
        );
        sdpa_decoder_self_all_heads(
            arch, &qkv, 3 * heads * hd, width, heads, hd, max_len, pointer, shared_prefix,
            (hd as f32).powf(-0.5), true, 1e-6, &cos_r, &sin_r, None, &[], false,
            &mut k_shared, &mut v_shared, &mut scores, &mut out_shared,
        );
        for i in 0..out_ref.len() {
            assert!(
                (out_ref[i] - out_shared[i]).abs() < 1e-5,
                "共享前缀 SDPA 与参考偏差 idx={i}: {} vs {}",
                out_ref[i],
                out_shared[i]
            );
        }

    }

    /// 实测被淘汰的栈拆偶奇 RoPE 方案（仅保留于测试中以复现实证结论，不进入生产路径）。
    #[inline(always)]
    fn apply_rope_vec_stack_simd_rejected<S: Simd>(
        simd: S,
        v: &mut [f32],
        cos_row: &[f32],
        sin_row: &[f32],
    ) {
        let half = cos_row.len();
        let mut even_buf = [0.0f32; 64];
        let mut odd_buf = [0.0f32; 64];
        for i in 0..half {
            even_buf[i] = v[2 * i];
            odd_buf[i] = v[2 * i + 1];
        }
        let (ev, et) = S::as_mut_simd_f32s(&mut even_buf[..half]);
        let (ov, ot) = S::as_mut_simd_f32s(&mut odd_buf[..half]);
        let (cv, ct) = S::as_simd_f32s(cos_row);
        let (sv, st) = S::as_simd_f32s(sin_row);
        for (((e, o), &c), &s) in ev.iter_mut().zip(ov.iter_mut()).zip(cv.iter()).zip(sv.iter()) {
            let e0 = *e;
            let o0 = *o;
            *e = simd.sub_f32s(simd.mul_f32s(e0, c), simd.mul_f32s(o0, s));
            *o = simd.mul_add_e_f32s(e0, s, simd.mul_f32s(o0, c));
        }
        for (((e, o), &c), &s) in et.iter_mut().zip(ot.iter_mut()).zip(ct.iter()).zip(st.iter()) {
            let e0 = *e;
            let o0 = *o;
            *e = e0 * c - o0 * s;
            *o = e0 * s + o0 * c;
        }
        for i in 0..half {
            v[2 * i] = even_buf[i];
            v[2 * i + 1] = odd_buf[i];
        }
    }

    /// 单 Key 未展开标量循环参考版 SDPA（仅用于 `--release` 微内核 A/B 实证对比）。
    #[allow(clippy::too_many_arguments)]
    fn sdpa_1q_unrolled1_ref<S: Simd>(
        simd: S,
        q: &[f32],
        k_mat: &[f32],
        v_mat: &[f32],
        key_len: usize,
        hd: usize,
        scale: f32,
        scores: &mut [f32],
        out_row: &mut [f32],
    ) {
        let mut max_s = f32::NEG_INFINITY;
        for t in 0..key_len {
            let s = dot_f32_simd(simd, q, &k_mat[t * hd..(t + 1) * hd]) * scale;
            if s > max_s {
                max_s = s;
            }
            scores[t] = s;
        }
        let inv_sum = softmax_scores_simd(simd, &mut scores[..key_len], max_s);
        out_row.fill(0.0);
        let (ov, ot) = S::as_mut_simd_f32s(out_row);
        for t in 0..key_len {
            let w = scores[t] * inv_sum;
            let wv = simd.splat_f32s(w);
            let (vv, vt) = S::as_simd_f32s(&v_mat[t * hd..(t + 1) * hd]);
            for (o, &vr) in ov.iter_mut().zip(vv.iter()) {
                *o = simd.mul_add_e_f32s(wv, vr, *o);
            }
            for (o, &vr) in ot.iter_mut().zip(vt.iter()) {
                *o += w * vr;
            }
        }
    }

    /// 逐项微内核受控 A/B 实测（使用 `--release -- --ignored --nocapture` 运行）。
    #[test]
    #[ignore]
    fn microkernel_ab_proof() {
        use crate::engine::neural::backend::native::w4a8::RawW4G32Linear;
        use std::hint::black_box;
        use std::time::Instant;

        let arch = Arch::new();
        let mut scratch = GemmScratch::new();

        fn bench_us(iters: usize, mut f: impl FnMut()) -> f64 {
            for _ in 0..iters.min(200) {
                f();
            }
            let t0 = Instant::now();
            for _ in 0..iters {
                f();
            }
            t0.elapsed().as_secs_f64() * 1e6 / (iters as f64)
        }

        // 构造 W8 与 W4G32 权重（256 -> 1536，与 7E4D d=256 FFN GateUp 完全同形）
        let make_w8_w4 = |k: usize, n: usize, shards: usize| -> (QLinear, QLinear) {
            let w_kn = deterministic_weights(k * n, (k * 31 + n * 17) as u64);
            let scales = vec![0.004f32; n];
            let bias = Some(deterministic_inputs(n, 77));
            let raw_w8 = RawQLinear::W8(RawW8Linear {
                in_dim: k,
                out_dim: n,
                weights_kn: w_kn.clone(),
                scales: scales.clone(),
                bias: bias.clone(),
            });
            let k_grps = k / 32;
            let mut packed = vec![0u8; n * k_grps * 16];
            for (i, b) in packed.iter_mut().enumerate() {
                let lo = ((i * 7 + 3) % 15) as u8;
                let hi = ((i * 11 + 5) % 15) as u8;
                *b = (lo & 0x0F) | ((hi & 0x0F) << 4);
            }
            let raw_w4 = RawQLinear::W4G32(RawW4G32Linear {
                in_dim: k,
                out_dim: n,
                b_pack_nk: packed,
                scales_ng: vec![0.02f32; n * k_grps],
                bias,
            });
            with_int8_gemm_executor(|exec| {
                (
                    raw_w8.into_packed(exec, shards).unwrap(),
                    raw_w4.into_packed(exec, shards).unwrap(),
                )
            })
        };

        println!("=== [A/B 1] W4A8 vs W8A8 单核线性层 (k=256, n=1536) ===");
        let (w8_1, w4_1) = make_w8_w4(256, 1536, 1);
        for &m in &[1usize, 3, 16] {
            let x = deterministic_inputs(m * 256, 11 + m as u64);
            let mut out = vec![0.0f32; m * 1536];
            let iters = if m == 16 { 2000 } else { 8000 };
            let t_w8 = bench_us(iters, || {
                w8_1.forward(arch, None, &mut scratch, black_box(&x), m, black_box(&mut out));
            });
            let t_w4 = bench_us(iters, || {
                w4_1.forward(arch, None, &mut scratch, black_box(&x), m, black_box(&mut out));
            });
            println!(
                "  M={m:>2}: W8A8={t_w8:6.2} us | W4A8={t_w4:6.2} us | speedup={:.2}x",
                t_w8 / t_w4
            );
        }

        println!("=== [A/B 2] HybridSpinPool T=1 vs T=2 vs T=4 (k=256, n=1536) ===");
        let (w8_2, w4_2) = make_w8_w4(256, 1536, 2);
        let (w8_4, w4_4) = make_w8_w4(256, 1536, 4);
        let pool2 = HybridSpinPool::new(2);
        let pool4 = HybridSpinPool::new(4);
        pool2.begin_burst();
        pool4.begin_burst();
        for &m in &[3usize, 16] {
            let x = deterministic_inputs(m * 256, 21 + m as u64);
            let mut out = vec![0.0f32; m * 1536];
            let iters = if m == 16 { 2000 } else { 6000 };
            let w8_t1 = bench_us(iters, || {
                w8_1.forward(arch, None, &mut scratch, black_box(&x), m, black_box(&mut out));
            });
            let w8_t2 = bench_us(iters, || {
                w8_2.forward(arch, Some(&pool2), &mut scratch, black_box(&x), m, black_box(&mut out));
            });
            let w8_t4 = bench_us(iters, || {
                w8_4.forward(arch, Some(&pool4), &mut scratch, black_box(&x), m, black_box(&mut out));
            });
            let w4_t1 = bench_us(iters, || {
                w4_1.forward(arch, None, &mut scratch, black_box(&x), m, black_box(&mut out));
            });
            let w4_t2 = bench_us(iters, || {
                w4_2.forward(arch, Some(&pool2), &mut scratch, black_box(&x), m, black_box(&mut out));
            });
            let w4_t4 = bench_us(iters, || {
                w4_4.forward(arch, Some(&pool4), &mut scratch, black_box(&x), m, black_box(&mut out));
            });
            println!(
                "  W8 M={m:>2}: T1={w8_t1:6.2} | T2={w8_t2:6.2} ({:.2}x) | T4={w8_t4:6.2} ({:.2}x)",
                w8_t1 / w8_t2,
                w8_t1 / w8_t4
            );
            println!(
                "  W4 M={m:>2}: T1={w4_t1:6.2} | T2={w4_t2:6.2} ({:.2}x) | T4={w4_t4:6.2} ({:.2}x)",
                w4_t1 / w4_t2,
                w4_t1 / w4_t4
            );
        }
        pool2.end_burst();
        pool4.end_burst();

        println!("=== [A/B 3] 融合 LayerNorm+Quant vs 分离 LN+Quant ===");
        let ln_w = deterministic_inputs(256, 31);
        let ln_b = deterministic_inputs(256, 32);
        for &m in &[3usize, 16] {
            let x = deterministic_inputs(m * 256, 41 + m as u64);
            let mut h = vec![0.0f32; m * 256];
            let mut q_u8 = vec![0u8; m * 256];
            let mut sc = vec![0.0f32; m];
            let mut zp = vec![0u8; m];
            let iters = 30_000;
            let t_sep = bench_us(iters, || {
                layer_norm_rows(arch, black_box(&x), &ln_w, &ln_b, m, 256, 1e-5, &mut h);
                quantize_rows_u8(arch, &h, m, 256, 255.0, black_box(&mut q_u8), &mut sc, &mut zp);
            });
            let t_fus = bench_us(iters, || {
                layer_norm_and_quantize_u8(
                    arch,
                    black_box(&x),
                    &ln_w,
                    &ln_b,
                    m,
                    256,
                    1e-5,
                    255.0,
                    &mut scratch.ln_tmp,
                    black_box(&mut q_u8),
                    &mut sc,
                    &mut zp,
                );
            });
            println!(
                "  LN+Q_u8 M={m:>2}: sep={t_sep:5.3} us | fused={t_fus:5.3} us | speedup={:.2}x",
                t_sep / t_fus
            );
        }

        println!("=== [A/B 4] 融合 Dequant+SwiGLU vs 分离 Dequant+SwiGLU (ffn=768) ===");
        for &m in &[3usize, 16] {
            let acc = vec![1234i32; m * 1536];
            let r_sc = vec![0.01f32; m];
            let c_sc = vec![0.005f32; 1536];
            let bias = deterministic_inputs(1536, 55);
            let mut gu = vec![0.0f32; m * 1536];
            let mut act = vec![0.0f32; m * 768];
            let iters = 20_000;
            let t_sep = bench_us(iters, || {
                dequantize_rows(
                    arch,
                    black_box(&acc),
                    &r_sc,
                    &c_sc,
                    Some(&bias),
                    m,
                    1536,
                    false,
                    &mut gu,
                );
                swiglu_rows(arch, &gu, m, 768, black_box(&mut act));
            });
            let t_fus = bench_us(iters, || {
                dequantize_swiglu_rows(
                    arch,
                    black_box(&acc),
                    &r_sc,
                    &c_sc,
                    Some(&bias),
                    m,
                    768,
                    black_box(&mut act),
                );
            });
            println!(
                "  Dequant+SwiGLU M={m:>2}: sep={t_sep:5.3} us | fused={t_fus:5.3} us | speedup={:.2}x",
                t_sep / t_fus
            );
        }

        println!("=== [A/B 5] SDPA 4-Key 展开 vs 1-Key 原版 (hd=64) ===");
        for &kl in &[8usize, 16, 32, 64] {
            let q = deterministic_inputs(64, 61);
            let k_mat = deterministic_inputs(kl * 64, 62);
            let v_mat = deterministic_inputs(kl * 64, 63);
            let mut scores = vec![0.0f32; kl];
            let mut out = vec![0.0f32; 64];
            let iters = 50_000;
            struct Run1<'a>(&'a [f32], &'a [f32], &'a [f32], usize, &'a mut [f32], &'a mut [f32]);
            impl WithSimd for Run1<'_> {
                type Output = ();
                fn with_simd<S: Simd>(self, simd: S) {
                    sdpa_1q_unrolled1_ref(simd, self.0, self.1, self.2, self.3, 64, 0.125, self.4, self.5);
                }
            }
            struct Run4<'a>(&'a [f32], &'a [f32], &'a [f32], usize, &'a mut [f32], &'a mut [f32]);
            impl WithSimd for Run4<'_> {
                type Output = ();
                fn with_simd<S: Simd>(self, simd: S) {
                    sdpa_1q_simd(simd, self.0, self.1, self.2, self.3, 64, 0.125, None, self.4, self.5);
                }
            }
            let t_1k = bench_us(iters, || {
                arch.dispatch(Run1(black_box(&q), &k_mat, &v_mat, kl, &mut scores, black_box(&mut out)));
            });
            let t_4k = bench_us(iters, || {
                arch.dispatch(Run4(black_box(&q), &k_mat, &v_mat, kl, &mut scores, black_box(&mut out)));
            });
            println!(
                "  key_len={kl:>2}: 1-Key={t_1k:5.3} us | 4-Key={t_4k:5.3} us | speedup={:.2}x",
                t_1k / t_4k
            );
        }

        println!("=== [A/B 6] 束间共享前缀自注意力 vs 独立全扫 (B=3, H=4, hd=64) ===");
        let (width, heads, hd, max_len) = (3, 4, 64, 64);
        let qkv = deterministic_inputs(width * 3 * heads * hd, 71);
        let cos_r: Vec<f32> = (0..hd / 2).map(|i| (i as f32 * 0.1).cos()).collect();
        let sin_r: Vec<f32> = (0..hd / 2).map(|i| (i as f32 * 0.1).sin()).collect();
        let mut k_layer = deterministic_inputs(width * heads * max_len * hd, 72);
        let mut v_layer = deterministic_inputs(width * heads * max_len * hd, 73);
        let mut scores = vec![0.0f32; 4 * max_len];
        let mut out = vec![0.0f32; width * heads * hd];
        for &ptr in &[8usize, 16, 32, 60] {
            let shared = ptr.saturating_sub(2);
            let iters = 15_000;
            let t_ind = bench_us(iters, || {
                sdpa_decoder_self_all_heads(
                    arch, black_box(&qkv), 3 * heads * hd, width, heads, hd, max_len, ptr, 0,
                    0.125, true, 1e-6, &cos_r, &sin_r, None, &[], false,
                    &mut k_layer, &mut v_layer, &mut scores, black_box(&mut out),
                );
            });
            let t_shr = bench_us(iters, || {
                sdpa_decoder_self_all_heads(
                    arch, black_box(&qkv), 3 * heads * hd, width, heads, hd, max_len, ptr, shared,
                    0.125, true, 1e-6, &cos_r, &sin_r, None, &[], false,
                    &mut k_layer, &mut v_layer, &mut scores, black_box(&mut out),
                );
            });
            println!(
                "  ptr={ptr:>2} (shared={shared:>2}): indep={t_ind:5.3} us | shared={t_shr:5.3} us | speedup={:.2}x",
                t_ind / t_shr
            );
        }

        println!("=== [A/B 7] 淘汰验证：栈拆偶奇 RoPE vs 标量 apply_rope_vec (hd=64) ===");
        let mut v = deterministic_inputs(64, 81);
        let iters = 200_000;
        let t_scalar = bench_us(iters, || {
            apply_rope_vec(black_box(&mut v), &cos_r, &sin_r);
        });
        struct RopeBench<'a>(&'a mut [f32], &'a [f32], &'a [f32]);
        impl WithSimd for RopeBench<'_> {
            type Output = ();
            fn with_simd<S: Simd>(self, simd: S) {
                for _ in 0..1000 {
                    apply_rope_vec_stack_simd_rejected(simd, black_box(&mut *self.0), self.1, self.2);
                }
            }
        }
        let t_simd_1k = bench_us(iters / 1000, || {
            arch.dispatch(RopeBench(&mut v, &cos_r, &sin_r));
        }) / 1000.0;
        println!(
            "  RoPE hd=64: scalar={t_scalar:.4} us | simd_stack={t_simd_1k:.4} us | ratio={:.2}x",
            t_scalar / t_simd_1k
        );

        println!("=== [A/B 8] Engram 随机查表 Fp16 vs Int8Row vs Int4Row (65536x64) ===");
        let num_rows = 65_536usize;
        let tbl_fp16 = EngramTable::Fp16 {
            data: vec![0x3c00u16; num_rows * 64],
            rows: num_rows,
            head_dim: 64,
        };
        let tbl_i8 = EngramTable::Int8Row {
            data: vec![17i8; num_rows * 64],
            scales_f16: vec![0x3c00u16; num_rows],
            rows: num_rows,
            head_dim: 64,
        };
        let tbl_i4 = EngramTable::Int4Row {
            packed: vec![0x95u8; num_rows * 32],
            scales_f16: vec![0x3c00u16; num_rows],
            rows: num_rows,
            head_dim: 64,
        };
        let idxs: Vec<usize> = (0..1024).map(|i| (i * 2654435761) % num_rows).collect();
        let mut dst = vec![0.0f32; 64];
        let iters = 2000;
        let t_f16 = bench_us(iters, || {
            for &idx in &idxs {
                gather_engram_row_into(&tbl_fp16, idx, black_box(&mut dst));
            }
        }) / (idxs.len() as f64);
        let t_i8 = bench_us(iters, || {
            for &idx in &idxs {
                gather_engram_row_into(&tbl_i8, idx, black_box(&mut dst));
            }
        }) / (idxs.len() as f64);
        let t_i4 = bench_us(iters, || {
            for &idx in &idxs {
                gather_engram_row_into(&tbl_i4, idx, black_box(&mut dst));
            }
        }) / (idxs.len() as f64);
        println!(
            "  Engram gather/row: Fp16={t_f16:.4} us | Int8Row={t_i8:.4} us ({:.2}x) | Int4Row={t_i4:.4} us ({:.2}x)",
            t_f16 / t_i8,
            t_f16 / t_i4
        );
    }

    #[test]
    fn simd_kernels_and_w4g32_match_scalar_across_odd_dims_and_extreme_inputs() {
        use super::norm_act::{
            blend_v_residual_heads, glu_rows, layer_norm_rows, mul_sigmoid_strided_inplace,
            weighted_sum_layers_simd,
        };
        use super::sdpa::sdpa_multihead_shared_kv;
        use crate::engine::neural::backend::native::w4a8::{RawW4G32Linear, W4Scratch};

        let arch = Arch::new();
        let pool = HybridSpinPool::new(4);
        pool.begin_burst();

        // 1. 覆盖非 SIMD 对齐奇数维度与极端输入（全 0、全常量、-0.0、大幅值）
        for &dim in &[1usize, 3, 7, 15, 16, 17, 31, 32, 33, 63, 64, 65, 97, 129] {
            let rows = 4usize;
            let mut x = deterministic_inputs(rows * dim, 1000 + dim as u64);
            // 第 1 行全 0，第 2 行全常量，第 3 行大幅值与 -0.0
            for v in &mut x[dim..2 * dim] {
                *v = 0.0;
            }
            for v in &mut x[2 * dim..3 * dim] {
                *v = 3.5;
            }
            for (j, v) in x[3 * dim..4 * dim].iter_mut().enumerate() {
                *v = if j % 2 == 0 { -0.0 } else { 120.0 * if j % 4 == 1 { 1.0 } else { -1.0 } };
            }
            let ln_w: Vec<f32> = (0..dim).map(|i| 0.7 + (i % 7) as f32 * 0.1).collect();
            let ln_b: Vec<f32> = (0..dim).map(|i| -0.2 + (i % 5) as f32 * 0.08).collect();

            // 融合 LayerNorm+u8 量化 vs 两步 LayerNorm + u8 量化必须逐元素严格一致
            let mut ln_out = vec![0.0f32; rows * dim];
            layer_norm_rows(arch, &x, &ln_w, &ln_b, rows, dim, 1e-5, &mut ln_out);
            let mut q_sep = vec![0u8; rows * dim];
            let mut s_sep = vec![0.0f32; rows];
            let mut z_sep = vec![0u8; rows];
            quantize_rows_u8(arch, &ln_out, rows, dim, 255.0, &mut q_sep, &mut s_sep, &mut z_sep);

            let mut ln_tmp = Vec::new();
            let mut q_fused = vec![0u8; rows * dim];
            let mut s_fused = vec![0.0f32; rows];
            let mut z_fused = vec![0u8; rows];
            layer_norm_and_quantize_u8(
                arch,
                &x,
                &ln_w,
                &ln_b,
                rows,
                dim,
                1e-5,
                255.0,
                &mut ln_tmp,
                &mut q_fused,
                &mut s_fused,
                &mut z_fused,
            );
            assert_eq!(q_fused, q_sep, "fused LN+Q8 mismatch at dim={dim}");
            assert_eq!(z_fused, z_sep, "fused LN+Q8 zp mismatch at dim={dim}");
            for r in 0..rows {
                assert!((s_fused[r] - s_sep[r]).abs() <= 1e-6, "scale mismatch dim={dim} r={r}");
            }

            // SwiGLU / GLU / mul_sigmoid / blend_v_residual / weighted_sum_layers 与标量参考比对
            let gu = deterministic_inputs(rows * 2 * dim, 2000 + dim as u64);
            let mut sw_out = vec![0.0f32; rows * dim];
            swiglu_rows(arch, &gu, rows, dim, &mut sw_out);
            let mut gl_out = vec![0.0f32; rows * dim];
            glu_rows(arch, &gu, rows, dim, &mut gl_out);
            for r in 0..rows {
                for j in 0..dim {
                    let g = gu[r * 2 * dim + j];
                    let u = gu[r * 2 * dim + dim + j];
                    let ref_sw = silu(g) * u;
                    let ref_gl = g * sigmoid(u);
                    assert!((sw_out[r * dim + j] - ref_sw).abs() < 1e-4, "swiglu dim={dim}");
                    assert!((gl_out[r * dim + j] - ref_gl).abs() < 1e-4, "glu dim={dim}");
                }
            }

            let mut y_sig = deterministic_inputs(rows * dim, 3000 + dim as u64);
            let y_sig_orig = y_sig.clone();
            mul_sigmoid_strided_inplace(arch, &mut y_sig, &gu, rows, dim, 2 * dim, dim);
            for r in 0..rows {
                for j in 0..dim {
                    let want = y_sig_orig[r * dim + j] * sigmoid(gu[r * 2 * dim + dim + j]);
                    assert!((y_sig[r * dim + j] - want).abs() < 1e-4, "mul_sigmoid dim={dim}");
                }
            }

            let mut v_heads = deterministic_inputs(3 * dim, 4000 + dim as u64);
            let v_orig = v_heads.clone();
            let v0 = deterministic_inputs(3 * dim, 4500 + dim as u64);
            let alphas = [0.2f32, 0.5, 0.85];
            blend_v_residual_heads(arch, &mut v_heads, &v0, &alphas, dim);
            for h in 0..3 {
                for j in 0..dim {
                    let want = (1.0 - alphas[h]) * v_orig[h * dim + j] + alphas[h] * v0[h * dim + j];
                    assert!((v_heads[h * dim + j] - want).abs() < 1e-5, "blend_v dim={dim}");
                }
            }

            let l0 = deterministic_inputs(dim, 5000 + dim as u64);
            let l1 = deterministic_inputs(dim, 5100 + dim as u64);
            let l2 = deterministic_inputs(dim, 5200 + dim as u64);
            let ws = [0.25f32, 0.0, 0.75];
            let mut mix_out = vec![0.0f32; dim];
            weighted_sum_layers_simd(arch, &[l0.clone(), l1.clone(), l2.clone()], &ws, &mut mix_out);
            for j in 0..dim {
                let want = 0.25 * l0[j] + 0.75 * l2[j];
                assert!((mix_out[j] - want).abs() < 1e-5, "weighted_sum dim={dim}");
            }
        }

        // 2. SDPA 1Q/3Q/4Q 共享 KV 内核（覆盖 hd <= 64 与 hd > 64）与标量 FP32 精确比对
        for &(n_q, key_len, hd) in &[(1usize, 5, 33), (3, 7, 33), (4, 6, 64), (7, 9, 73)] {
            let heads = 2usize;
            let scale = 1.0 / (hd as f32).sqrt();
            let q = deterministic_inputs(n_q * heads * hd, (n_q * 100 + hd) as u64);
            let k = deterministic_inputs(heads * key_len * hd, (key_len * 200 + hd) as u64);
            let v = deterministic_inputs(heads * key_len * hd, (key_len * 300 + hd) as u64);
            let mut scores = vec![0.0f32; 4 * key_len];
            let mut got = vec![0.0f32; n_q * heads * hd];
            sdpa_multihead_shared_kv(
                arch,
                &q,
                hd,
                heads * hd,
                n_q,
                &k,
                &v,
                heads,
                key_len,
                hd,
                scale,
                &mut scores,
                &mut got,
            );
            for h in 0..heads {
                for qi in 0..n_q {
                    let q_row = &q[qi * heads * hd + h * hd..qi * heads * hd + (h + 1) * hd];
                    let mut sc = vec![0.0f32; key_len];
                    let mut mx = f32::NEG_INFINITY;
                    for t in 0..key_len {
                        let k_row = &k[(h * key_len + t) * hd..(h * key_len + t + 1) * hd];
                        let s: f32 = q_row.iter().zip(k_row).map(|(a, b)| a * b).sum::<f32>() * scale;
                        sc[t] = s;
                        mx = mx.max(s);
                    }
                    let exps: Vec<f32> = sc.iter().map(|&s| (s - mx).exp()).collect();
                    let inv = 1.0 / exps.iter().sum::<f32>();
                    for d in 0..hd {
                        let want: f32 = (0..key_len)
                            .map(|t| exps[t] * inv * v[(h * key_len + t) * hd + d])
                            .sum();
                        let actual = got[qi * heads * hd + h * hd + d];
                        assert!(
                            (actual - want).abs() < 2e-4,
                            "sdpa mismatch n_q={n_q} key_len={key_len} hd={hd} h={h} qi={qi} d={d}: {actual} vs {want}"
                        );
                    }
                }
            }
        }

        // 3. W4G32 线性层：奇数输出维度、负门控折叠、accumulate=true 与单/多核并行差分比对
        let mut w4_sc = W4Scratch::new();
        for &(rows, k, n_out) in &[(1usize, 32, 17), (3, 64, 33), (5, 96, 65)] {
            let k_grps = k / 32;
            let mut b_pack = vec![0u8; n_out * k_grps * 16];
            let mut scales = vec![0.0f32; n_out * k_grps];
            let mut w_deq = vec![0.0f32; n_out * k];
            let mut s = (k * 131 + n_out * 17) as u64;
            for ch in 0..n_out {
                for g in 0..k_grps {
                    scales[ch * k_grps + g] = 0.05 + ((ch + g) % 5) as f32 * 0.02;
                    for pair in 0..16 {
                        s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
                        let lo = ((s >> 56) as u8) & 0x0F;
                        let hi = ((s >> 60) as u8) & 0x0F;
                        b_pack[(ch * k_grps + g) * 16 + pair] = lo | (hi << 4);
                        w_deq[ch * k + g * 32 + pair * 2] = (lo as i32 - 8) as f32 * scales[ch * k_grps + g];
                        w_deq[ch * k + g * 32 + pair * 2 + 1] = (hi as i32 - 8) as f32 * scales[ch * k_grps + g];
                    }
                }
            }
            let bias: Vec<f32> = (0..n_out).map(|i| (i as f32 * 0.13).sin() * 0.3).collect();
            let gate: Vec<f32> = (0..n_out).map(|i| if i % 3 == 0 { -0.75 } else { 1.25 }).collect();
            let mut lin = RawW4G32Linear {
                in_dim: k,
                out_dim: n_out,
                b_pack_nk: b_pack,
                scales_ng: scales,
                bias: Some(bias.clone()),
            }
            .into_packed()
            .unwrap();
            lin.fold_output_gate(&gate).unwrap();

            let x = deterministic_inputs(rows * k, (rows * 71 + n_out) as u64);
            let mut out_st = vec![0.5f32; rows * n_out];
            let mut out_mt = vec![0.5f32; rows * n_out];
            lin.forward_impl(arch, None, &mut w4_sc, &x, rows, true, &mut out_st);
            lin.forward_impl(arch, Some(&pool), &mut w4_sc, &x, rows, true, &mut out_mt);

            for m in 0..rows {
                for ch in 0..n_out {
                    let mut ref_v = 0.0f32;
                    for kk in 0..k {
                        ref_v += x[m * k + kk] * w_deq[ch * k + kk];
                    }
                    let want = 0.5 + (ref_v + bias[ch]) * gate[ch];
                    let a = out_st[m * n_out + ch];
                    let b = out_mt[m * n_out + ch];
                    assert!((a - b).abs() < 1e-4, "W4G32 ST vs MT mismatch ({rows},{k},{n_out})");
                    assert!((a - want).abs() < 0.25, "W4G32 vs FP32 ref mismatch ({rows},{k},{n_out}): {a} vs {want}");
                }
            }
        }
    }
}
