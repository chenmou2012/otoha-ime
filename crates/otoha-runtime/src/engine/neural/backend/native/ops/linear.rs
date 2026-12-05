//! `W8Linear` 与 `QLinear` 统一线性层前向（含多核分片、融合 `LayerNorm` 与融合 `SwiGLU`）。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    GemmScratch, W8_SHARD_ACC,
    norm_act::{layer_norm_rows, swiglu_rows},
    quant::{
        dequantize_rows, dequantize_shard_cols, dequantize_swiglu_rows,
        layer_norm_and_quantize_g32_i8, layer_norm_and_quantize_u8, quantize_rows_u8,
    },
    with_int8_gemm_executor,
};
use crate::engine::neural::backend::native::{
    onnx_loader::{F32Linear, QLinear, W8Linear},
    pool::{DisjointOutCols, HybridSpinPool},
};
use pulp::Arch;
use rten_gemm::{GemmInputA, GemmInputB, GemmOptions, QuantParams};
use rten_tensor::Matrix;

impl W8Linear {
    /// 使用已完成 `q_u8` 量化的激活缓冲执行 W8A8 矩阵乘（单分片或按列分片多核并行）。
    fn forward_quantized(
        &self,
        arch: Arch,
        pool: Option<&HybridSpinPool>,
        scratch: &mut GemmScratch,
        rows: usize,
        accumulate: bool,
        out: &mut [f32],
    ) {
        let k = self.in_dim;
        let n_out = self.out_dim;
        let q_len = rows * k;
        let work_ops = rows * k * n_out;

        if let Some(p) = pool
            && self.shards.len() >= 2
            && p.should_parallelize(work_ops, self.shards.len())
        {
            let cols = DisjointOutCols::new(out, rows, n_out);
            let q_u8 = &scratch.q_u8[..q_len];
            let row_zps = &scratch.row_zps[..rows];
            let row_scales = &scratch.row_scales[..rows];
            let n_shards = self.shards.len();
            p.run_all(|tid, nt| {
                let mut s_idx = tid;
                while s_idx < n_shards {
                    let shard = &self.shards[s_idx];
                    let sn = shard.col_end - shard.col_start;
                    let a_mat = Matrix::from_data([rows, k], q_u8);
                    W8_SHARD_ACC.with(|cell| {
                        let mut acc = cell.borrow_mut();
                        if acc.len() < rows * sn {
                            acc.resize(rows * sn, 0);
                        }
                        with_int8_gemm_executor(|exec| {
                            exec.gemm(
                                &mut acc[..rows * sn],
                                GemmInputA::Unpacked(a_mat),
                                GemmInputB::Packed(&shard.packed_b),
                                GemmOptions {
                                    alpha: 1.0,
                                    beta: 0,
                                    bias: None,
                                    a_quant: Some(QuantParams { zero_point: row_zps }),
                                    b_quant: None,
                                },
                            )
                            .expect("rten-gemm INT8 分片矩阵乘维度或预打包内核不匹配");
                        });
                        dequantize_shard_cols(
                            arch,
                            &acc[..rows * sn],
                            row_scales,
                            &self.scales,
                            self.bias.as_deref(),
                            rows,
                            shard.col_start,
                            shard.col_end,
                            accumulate,
                            cols,
                        );
                    });
                    s_idx += nt;
                }
            });
            return;
        }

        // 单线程路径：若仅 1 分片走整块反量化，若已预分片则顺序遍历各分片写回。
        if self.shards.len() == 1 {
            let out_len = rows * n_out;
            if scratch.acc_i32.len() < out_len {
                scratch.acc_i32.resize(out_len, 0);
            }
            let a_mat = Matrix::from_data([rows, k], &scratch.q_u8[..q_len]);
            with_int8_gemm_executor(|exec| {
                exec.gemm(
                    &mut scratch.acc_i32[..out_len],
                    GemmInputA::Unpacked(a_mat),
                    GemmInputB::Packed(&self.shards[0].packed_b),
                    GemmOptions {
                        alpha: 1.0,
                        beta: 0,
                        bias: None,
                        a_quant: Some(QuantParams {
                            zero_point: &scratch.row_zps[..rows],
                        }),
                        b_quant: None,
                    },
                )
                .expect("rten-gemm INT8 矩阵乘维度或预打包内核不匹配");
            });
            dequantize_rows(
                arch,
                &scratch.acc_i32[..out_len],
                &scratch.row_scales[..rows],
                &self.scales,
                self.bias.as_deref(),
                rows,
                n_out,
                accumulate,
                out,
            );
        } else {
            let cols = DisjointOutCols::new(out, rows, n_out);
            let a_mat = Matrix::from_data([rows, k], &scratch.q_u8[..q_len]);
            for shard in &self.shards {
                let sn = shard.col_end - shard.col_start;
                if scratch.acc_i32.len() < rows * sn {
                    scratch.acc_i32.resize(rows * sn, 0);
                }
                with_int8_gemm_executor(|exec| {
                    exec.gemm(
                        &mut scratch.acc_i32[..rows * sn],
                        GemmInputA::Unpacked(a_mat.view()),
                        GemmInputB::Packed(&shard.packed_b),
                        GemmOptions {
                            alpha: 1.0,
                            beta: 0,
                            bias: None,
                            a_quant: Some(QuantParams {
                                zero_point: &scratch.row_zps[..rows],
                            }),
                            b_quant: None,
                        },
                    )
                    .expect("rten-gemm INT8 分片矩阵乘维度或预打包内核不匹配");
                });
                dequantize_shard_cols(
                    arch,
                    &scratch.acc_i32[..rows * sn],
                    &scratch.row_scales[..rows],
                    &self.scales,
                    self.bias.as_deref(),
                    rows,
                    shard.col_start,
                    shard.col_end,
                    accumulate,
                    cols,
                );
            }
        }
    }
}

impl F32Linear {
    fn forward_f32(&self, x: &[f32], rows: usize, accumulate: bool, out: &mut [f32]) {
        let k = self.in_dim;
        let n = self.out_dim;
        for m in 0..rows {
            let x_row = &x[m * k..(m + 1) * k];
            let out_row = &mut out[m * n..(m + 1) * n];
            if !accumulate {
                if let Some(ref b) = self.bias {
                    out_row.copy_from_slice(b);
                } else {
                    out_row.fill(0.0);
                }
            } else if let Some(ref b) = self.bias {
                for (o, &bv) in out_row.iter_mut().zip(b.iter()) {
                    *o += bv;
                }
            }
            for (kk, &xv) in x_row.iter().enumerate() {
                if xv == 0.0 {
                    continue;
                }
                let w_row = &self.weights_kn[kk * n..(kk + 1) * n];
                for (o, &wv) in out_row.iter_mut().zip(w_row.iter()) {
                    *o += xv * wv;
                }
            }
        }
    }
}

impl QLinear {
    fn ensure_w8_quant_scratch(scratch: &mut GemmScratch, rows: usize, k: usize) {
        let q_len = rows * k;
        if scratch.q_u8.len() < q_len {
            scratch.q_u8.resize(q_len, 0);
        }
        if scratch.row_scales.len() < rows {
            scratch.row_scales.resize(rows, 0.0);
        }
        if scratch.row_zps.len() < rows {
            scratch.row_zps.resize(rows, 0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn forward_impl(
        &self,
        arch: Arch,
        pool: Option<&HybridSpinPool>,
        scratch: &mut GemmScratch,
        x: &[f32],
        rows: usize,
        accumulate: bool,
        out: &mut [f32],
    ) {
        let k = self.in_dim();
        let n_out = self.out_dim();
        debug_assert_eq!(x.len(), rows * k);
        debug_assert_eq!(out.len(), rows * n_out);
        if rows == 0 || n_out == 0 {
            return;
        }
        match self {
            Self::W8(w8) => {
                Self::ensure_w8_quant_scratch(scratch, rows, k);
                let qmax_f = if scratch.may_saturate { 127.0 } else { 255.0 };
                quantize_rows_u8(
                    arch,
                    x,
                    rows,
                    k,
                    qmax_f,
                    &mut scratch.q_u8[..rows * k],
                    &mut scratch.row_scales[..rows],
                    &mut scratch.row_zps[..rows],
                );
                w8.forward_quantized(arch, pool, scratch, rows, accumulate, out);
            }
            Self::W4G32(w4) => {
                w4.forward_impl(arch, pool, &mut scratch.w4, x, rows, accumulate, out);
            }
            Self::F32(f32_lin) => {
                f32_lin.forward_f32(x, rows, accumulate, out);
            }
        }
    }

    /// 批量线性投影：`out[m, n] = dot(x[m, ..], w[.., n]) * scale[n] + bias[n]`。
    pub(in crate::engine::neural::backend::native) fn forward(
        &self,
        arch: Arch,
        pool: Option<&HybridSpinPool>,
        scratch: &mut GemmScratch,
        x: &[f32],
        rows: usize,
        out: &mut [f32],
    ) {
        self.forward_impl(arch, pool, scratch, x, rows, false, out);
    }

    /// 批量残差累加线性投影：`out[m, n] += dot(x[m, ..], w[.., n]) * scale[n] + bias[n]`。
    pub(in crate::engine::neural::backend::native) fn forward_add(
        &self,
        arch: Arch,
        pool: Option<&HybridSpinPool>,
        scratch: &mut GemmScratch,
        x: &[f32],
        rows: usize,
        out: &mut [f32],
    ) {
        self.forward_impl(arch, pool, scratch, x, rows, true, out);
    }

    /// 融合 `LayerNorm + 激活量化 + 线性投影`（消除中间 `h_buf` 二次读写）。
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine::neural::backend::native) fn forward_after_layernorm(
        &self,
        arch: Arch,
        pool: Option<&HybridSpinPool>,
        scratch: &mut GemmScratch,
        x: &[f32],
        ln_w: &[f32],
        ln_b: &[f32],
        eps: f32,
        rows: usize,
        out: &mut [f32],
    ) {
        let k = self.in_dim();
        let n_out = self.out_dim();
        if rows == 0 || n_out == 0 {
            return;
        }
        match self {
            Self::W8(w8) => {
                Self::ensure_w8_quant_scratch(scratch, rows, k);
                let qmax_f = if scratch.may_saturate { 127.0 } else { 255.0 };
                layer_norm_and_quantize_u8(
                    arch,
                    x,
                    ln_w,
                    ln_b,
                    rows,
                    k,
                    eps,
                    qmax_f,
                    &mut scratch.ln_tmp,
                    &mut scratch.q_u8[..rows * k],
                    &mut scratch.row_scales[..rows],
                    &mut scratch.row_zps[..rows],
                );
                w8.forward_quantized(arch, pool, scratch, rows, false, out);
            }
            Self::W4G32(w4) => {
                layer_norm_and_quantize_g32_i8(
                    arch,
                    x,
                    ln_w,
                    ln_b,
                    rows,
                    k,
                    eps,
                    &mut scratch.ln_tmp,
                    &mut scratch.w4,
                );
                w4.forward_quantized(arch, pool, &scratch.w4, rows, false, out);
            }
            Self::F32(f32_lin) => {
                if scratch.ln_tmp.len() < rows * k {
                    scratch.ln_tmp.resize(rows * k, 0.0);
                }
                layer_norm_rows(arch, x, ln_w, ln_b, rows, k, eps, &mut scratch.ln_tmp[..rows * k]);
                f32_lin.forward_f32(&scratch.ln_tmp[..rows * k], rows, false, out);
            }
        }
    }

    /// 融合 `LayerNorm + 量化 + FFN GateUp + SwiGLU`（单分片 W8 时直接融合反量化与 SwiGLU）。
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine::neural::backend::native) fn forward_swiglu_after_layernorm(
        &self,
        arch: Arch,
        pool: Option<&HybridSpinPool>,
        scratch: &mut GemmScratch,
        x: &[f32],
        ln_w: &[f32],
        ln_b: &[f32],
        eps: f32,
        rows: usize,
        ffn_dim: usize,
        gu_buf: &mut [f32],
        out_act: &mut [f32],
    ) {
        let k = self.in_dim();
        if rows == 0 {
            return;
        }
        // 单分片 W8（或单线程小批量）直接走融合 `dequantize_swiglu_rows`，跳过 `gu_buf`。
        if let Self::W8(w8) = self
            && w8.shards.len() == 1
        {
            Self::ensure_w8_quant_scratch(scratch, rows, k);
            let qmax_f = if scratch.may_saturate { 127.0 } else { 255.0 };
            layer_norm_and_quantize_u8(
                arch,
                x,
                ln_w,
                ln_b,
                rows,
                k,
                eps,
                qmax_f,
                &mut scratch.ln_tmp,
                &mut scratch.q_u8[..rows * k],
                &mut scratch.row_scales[..rows],
                &mut scratch.row_zps[..rows],
            );
            let out_len = rows * w8.out_dim;
            if scratch.acc_i32.len() < out_len {
                scratch.acc_i32.resize(out_len, 0);
            }
            let a_mat = Matrix::from_data([rows, k], &scratch.q_u8[..rows * k]);
            with_int8_gemm_executor(|exec| {
                exec.gemm(
                    &mut scratch.acc_i32[..out_len],
                    GemmInputA::Unpacked(a_mat),
                    GemmInputB::Packed(&w8.shards[0].packed_b),
                    GemmOptions {
                        alpha: 1.0,
                        beta: 0,
                        bias: None,
                        a_quant: Some(QuantParams {
                            zero_point: &scratch.row_zps[..rows],
                        }),
                        b_quant: None,
                    },
                )
                .expect("rten-gemm INT8 FFN 矩阵乘维度不匹配");
            });
            dequantize_swiglu_rows(
                arch,
                &scratch.acc_i32[..out_len],
                &scratch.row_scales[..rows],
                &w8.scales,
                w8.bias.as_deref(),
                rows,
                ffn_dim,
                out_act,
            );
            return;
        }
        self.forward_after_layernorm(arch, pool, scratch, x, ln_w, ln_b, eps, rows, gu_buf);
        swiglu_rows(arch, gu_buf, rows, ffn_dim, out_act);
    }
}

