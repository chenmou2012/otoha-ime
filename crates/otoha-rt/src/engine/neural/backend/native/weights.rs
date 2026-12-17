//! 纯 Rust SIMD 原生量化线性层与 Engram 嵌入表权重结构（OMP v2.0 SafeTensors 专用，零 ONNX 依赖）。
//!
//! 许可证：GPL-3.0-or-later

use super::w4a8::{RawW4G32Linear, W4G32Linear};
use anyhow::{Result, bail, ensure};
use rten_gemm::{GemmExecutor, PackedBMatrix};
use rten_tensor::Matrix;

/// 触发 W8 输出通道预分片的最小元素量门槛。
const W8_SHARD_MIN_PARAMS: usize = 65_536;

/// 单个按输出通道 `N` 切片预打包的 W8 权重分片（列边界对齐 16 通道 = 64 字节缓存行）。
pub(super) struct W8Shard {
    pub(super) col_start: usize,
    pub(super) col_end: usize,
    pub(super) packed_b: PackedBMatrix<i8>,
}

/// 由 `rten-gemm` 预打包的对称逐通道 INT8 线性层权重（支持多核按列分片并行）。
pub(super) struct W8Linear {
    pub(super) in_dim: usize,
    pub(super) out_dim: usize,
    pub(super) shards: Vec<W8Shard>,
    pub(super) scales: Vec<f32>,
    pub(super) bias: Option<Vec<f32>>,
}

/// 未量化 FP32 线性层权重（OMP v2.0 方式 C，科研对照与极小敏感投影层）。
pub(super) struct F32Linear {
    pub(super) in_dim: usize,
    pub(super) out_dim: usize,
    /// 行主序 `[in_dim, out_dim]` 浮点权重。
    pub(super) weights_kn: Vec<f32>,
    pub(super) bias: Option<Vec<f32>>,
}

impl F32Linear {
    pub(super) fn fuse_vertical(first: Self, second: Self) -> Result<Self> {
        ensure!(
            first.in_dim == second.in_dim,
            "FP32 纵向融合线性层输入维度不匹配：{} vs {}",
            first.in_dim,
            second.in_dim
        );
        let k = first.in_dim;
        let n1 = first.out_dim;
        let n2 = second.out_dim;
        let n = n1 + n2;
        let mut weights_kn = Vec::with_capacity(k * n);
        for row in 0..k {
            weights_kn.extend_from_slice(&first.weights_kn[row * n1..(row + 1) * n1]);
            weights_kn.extend_from_slice(&second.weights_kn[row * n2..(row + 1) * n2]);
        }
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
            in_dim: k,
            out_dim: n,
            weights_kn,
            bias,
        })
    }

    pub(super) fn fold_output_gate(&mut self, gate: &[f32]) -> Result<()> {
        ensure!(
            gate.len() == self.out_dim,
            "FP32 输出门控维度不匹配：预期 {}，实际 {}",
            self.out_dim,
            gate.len()
        );
        for row in 0..self.in_dim {
            let base = row * self.out_dim;
            for (c, &g) in gate.iter().enumerate() {
                self.weights_kn[base + c] *= g;
            }
        }
        if let Some(ref mut bias) = self.bias {
            for (b, &g) in bias.iter_mut().zip(gate.iter()) {
                *b *= g;
            }
        }
        Ok(())
    }
}

/// 原生线性层互斥枚举：在 W8A8、Group-32 W4A8 与可选未量化 FP32 间三选一，零双重内存占用。
pub(super) enum QLinear {
    W8(W8Linear),
    W4G32(W4G32Linear),
    F32(F32Linear),
}

/// 加载期暂存的未打包对称逐通道 INT8 线性层。
pub(super) struct RawW8Linear {
    pub(super) in_dim: usize,
    pub(super) out_dim: usize,
    pub(super) weights_kn: Vec<i8>,
    pub(super) scales: Vec<f32>,
    pub(super) bias: Option<Vec<f32>>,
}

/// 加载期暂存的未打包线性层互斥枚举（支持同格式纵向融合后再一次性打包）。
pub(super) enum RawQLinear {
    W8(RawW8Linear),
    W4G32(RawW4G32Linear),
    F32(F32Linear),
}

/// 多格式 Engram 查表互斥枚举（原生支持 FP16、逐行 INT8 与逐行 INT4）。
pub(super) enum EngramTable {
    Fp16 {
        data: Vec<u16>,
        rows: usize,
        head_dim: usize,
    },
    Int8Row {
        data: Vec<i8>,
        scales_f16: Vec<u16>,
        rows: usize,
        head_dim: usize,
    },
    Int4Row {
        packed: Vec<u8>,
        scales_f16: Vec<u16>,
        rows: usize,
        head_dim: usize,
    },
}

impl EngramTable {
    #[inline]
    pub(super) fn rows(&self) -> usize {
        match self {
            Self::Fp16 { rows, .. }
            | Self::Int8Row { rows, .. }
            | Self::Int4Row { rows, .. } => *rows,
        }
    }

    #[inline]
    pub(super) fn head_dim(&self) -> usize {
        match self {
            Self::Fp16 { head_dim, .. }
            | Self::Int8Row { head_dim, .. }
            | Self::Int4Row { head_dim, .. } => *head_dim,
        }
    }
}

impl RawW8Linear {
    /// 将 `[in_dim, out_dim]` 行优先权重按 `num_shards` 预打包为 16 通道对齐分片。
    pub(super) fn into_packed(
        self,
        exec: &GemmExecutor<u8, i8, i32>,
        num_shards: usize,
    ) -> W8Linear {
        let k = self.in_dim;
        let n = self.out_dim;
        let want_shards =
            if num_shards > 1 && k.saturating_mul(n) >= W8_SHARD_MIN_PARAMS && n >= 32 {
                num_shards.min(n / 16)
            } else {
                1
            };

        let mut shards = Vec::with_capacity(want_shards);
        if want_shards <= 1 {
            let b_mat = Matrix::from_data([k, n], self.weights_kn.as_slice());
            shards.push(W8Shard {
                col_start: 0,
                col_end: n,
                packed_b: exec.prepack_b(b_mat),
            });
        } else {
            let n_blks = n / 16;
            let blk_chunk = n_blks.div_ceil(want_shards);
            let mut tmp_sub = Vec::with_capacity(k * (blk_chunk * 16 + 16));
            for s in 0..want_shards {
                let b_start = s * blk_chunk;
                if b_start >= n_blks {
                    break;
                }
                let col_start = b_start * 16;
                let col_end = if s + 1 == want_shards || (b_start + blk_chunk) >= n_blks {
                    n
                } else {
                    (b_start + blk_chunk) * 16
                };
                let sn = col_end - col_start;
                tmp_sub.clear();
                for row in 0..k {
                    tmp_sub.extend_from_slice(
                        &self.weights_kn[row * n + col_start..row * n + col_end],
                    );
                }
                let b_mat = Matrix::from_data([k, sn], tmp_sub.as_slice());
                shards.push(W8Shard {
                    col_start,
                    col_end,
                    packed_b: exec.prepack_b(b_mat),
                });
            }
        }

        W8Linear {
            in_dim: k,
            out_dim: n,
            shards,
            scales: self.scales,
            bias: self.bias,
        }
    }

    pub(super) fn fuse_vertical(first: Self, second: Self) -> Result<Self> {
        ensure!(
            first.in_dim == second.in_dim,
            "纵向融合线性层输入维度不匹配：{} vs {}",
            first.in_dim,
            second.in_dim
        );
        let k = first.in_dim;
        let n1 = first.out_dim;
        let n2 = second.out_dim;
        let n = n1 + n2;
        let mut weights_kn = Vec::with_capacity(k * n);
        for row in 0..k {
            weights_kn.extend_from_slice(&first.weights_kn[row * n1..(row + 1) * n1]);
            weights_kn.extend_from_slice(&second.weights_kn[row * n2..(row + 1) * n2]);
        }
        let mut scales = Vec::with_capacity(n);
        scales.extend_from_slice(&first.scales);
        scales.extend_from_slice(&second.scales);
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
            in_dim: k,
            out_dim: n,
            weights_kn,
            scales,
            bias,
        })
    }
}

impl RawQLinear {
    pub(super) fn into_packed(
        self,
        exec: &GemmExecutor<u8, i8, i32>,
        num_shards: usize,
    ) -> Result<QLinear> {
        match self {
            Self::W8(raw) => Ok(QLinear::W8(raw.into_packed(exec, num_shards))),
            Self::W4G32(raw) => Ok(QLinear::W4G32(raw.into_packed()?)),
            Self::F32(raw) => Ok(QLinear::F32(raw)),
        }
    }

    pub(super) fn fuse_vertical(first: Self, second: Self) -> Result<Self> {
        match (first, second) {
            (Self::W8(a), Self::W8(b)) => Ok(Self::W8(RawW8Linear::fuse_vertical(a, b)?)),
            (Self::W4G32(a), Self::W4G32(b)) => {
                Ok(Self::W4G32(RawW4G32Linear::fuse_vertical(a, b)?))
            }
            (Self::F32(a), Self::F32(b)) => Ok(Self::F32(F32Linear::fuse_vertical(a, b)?)),
            _ => bail!("纵向融合线性层量化格式不一致（禁止混合不同精度权重融合）"),
        }
    }
}

impl QLinear {
    #[inline]
    pub(super) fn in_dim(&self) -> usize {
        match self {
            Self::W8(l) => l.in_dim,
            Self::W4G32(l) => l.in_dim,
            Self::F32(l) => l.in_dim,
        }
    }

    #[inline]
    pub(super) fn out_dim(&self) -> usize {
        match self {
            Self::W8(l) => l.out_dim,
            Self::W4G32(l) => l.out_dim,
            Self::F32(l) => l.out_dim,
        }
    }

    #[inline]
    pub(super) fn has_bias(&self) -> bool {
        match self {
            Self::W8(l) => l.bias.is_some(),
            Self::W4G32(l) => l.bias.is_some(),
            Self::F32(l) => l.bias.is_some(),
        }
    }

    /// 将固定的逐通道输出门控系数离线折叠进反量化缩放因子与偏置中。
    pub(super) fn fold_output_gate(&mut self, gate: &[f32]) -> Result<()> {
        match self {
            Self::W8(l) => {
                ensure!(
                    gate.len() == l.out_dim,
                    "输出门控维度不匹配：预期 {}，实际 {}",
                    l.out_dim,
                    gate.len()
                );
                for (s, &g) in l.scales.iter_mut().zip(gate.iter()) {
                    *s *= g;
                }
                if let Some(ref mut bias) = l.bias {
                    for (b, &g) in bias.iter_mut().zip(gate.iter()) {
                        *b *= g;
                    }
                }
                Ok(())
            }
            Self::W4G32(l) => l.fold_output_gate(gate),
            Self::F32(l) => l.fold_output_gate(gate),
        }
    }
}
