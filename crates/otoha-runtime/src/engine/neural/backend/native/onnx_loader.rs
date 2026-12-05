//! 轻量纯 Rust ONNX Protobuf 线格式解析与多格式量化权重提取器。
//!
//! 仅解析 `ModelProto -> GraphProto -> {NodeProto, TensorProto}` 所需字段，
//! 不依赖额外 Protobuf 代码生成 crate，直接复用经 OMP v1.0 SHA-256 校验的 ONNX 文件：
//! - 线性层统一兼容 `MatMulInteger`（对称逐通道 INT8，支持按输出通道 `N` 预分片）与
//!   `com.microsoft::MatMulNBits`（Group-32 对称 4-bit）；
//! - Engram 查表统一兼容 `FP16`、`INT8-row` 与 `INT4-row` 三种标准 ONNX 压缩格式。
//!
//! 许可证：GPL-3.0-or-later

use super::w4a8::{RawW4G32Linear, W4G32Linear};
use anyhow::{Context, Result, bail, ensure};
use rten_gemm::{GemmExecutor, PackedBMatrix};
use rten_tensor::Matrix;
use std::collections::HashMap;

/// ONNX TensorProto 数据类型常量（对齐 `onnx.TensorProto.DataType`）。
pub(super) const DT_FLOAT: i32 = 1;
pub(super) const DT_UINT8: i32 = 2;
pub(super) const DT_INT8: i32 = 3;
pub(super) const DT_INT64: i32 = 7;
pub(super) const DT_FLOAT16: i32 = 10;

/// 触发 W8 输出通道预分片的最小元素量门槛。
const W8_SHARD_MIN_PARAMS: usize = 65_536;

/// 解析后的最小化 ONNX 计算图节点。
#[derive(Debug)]
pub(super) struct OnnxNode {
    pub(super) name: String,
    pub(super) op_type: String,
    pub(super) inputs: Vec<String>,
    pub(super) int_attrs: HashMap<String, i64>,
}

/// 解析后的最小化 ONNX 权重张量（零拷贝借用底层 ONNX 字节流）。
#[derive(Debug)]
pub(super) struct OnnxTensor<'a> {
    pub(super) name: String,
    pub(super) dims: Vec<usize>,
    pub(super) data_type: i32,
    pub(super) raw_data: &'a [u8],
    pub(super) float_data: Vec<f32>,
    pub(super) int32_data: Vec<i32>,
    pub(super) int64_data: Vec<i64>,
}

/// 解析后的 ONNX 图结构（按名称索引初始张量，同时保留节点拓扑序）。
pub(super) struct OnnxGraph<'a> {
    pub(super) nodes: Vec<OnnxNode>,
    pub(super) initializers: HashMap<String, OnnxTensor<'a>>,
}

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
        let want_shards = if num_shards > 1 && k.saturating_mul(n) >= W8_SHARD_MIN_PARAMS && n >= 32 {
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

/// 连续读取小端 Protobuf 变长无符号整数。
#[inline]
fn read_varint(buf: &[u8], pos: &mut usize) -> Result<u64> {
    let mut val = 0u64;
    let mut shift = 0u32;
    loop {
        ensure!(*pos < buf.len(), "ONNX Protobuf 变长整数意外截断");
        let b = buf[*pos];
        *pos += 1;
        ensure!(shift < 64, "ONNX Protobuf 变长整数位宽溢出");
        val |= ((b & 0x7f) as u64) << shift;
        if (b & 0x80) == 0 {
            return Ok(val);
        }
        shift += 7;
    }
}

/// 读取长度前缀字节切片。
#[inline]
fn read_bytes<'a>(buf: &'a [u8], pos: &mut usize) -> Result<&'a [u8]> {
    let len = usize::try_from(read_varint(buf, pos)?)
        .context("ONNX Protobuf 字段长度超出寻址上限")?;
    let end = pos
        .checked_add(len)
        .filter(|&e| e <= buf.len())
        .context("ONNX Protobuf 字段长度越界")?;
    let slice = &buf[*pos..end];
    *pos = end;
    Ok(slice)
}

/// 按 Protobuf 线类型跳过不需要的字段。
#[inline]
fn skip_field(buf: &[u8], pos: &mut usize, wire_type: u64) -> Result<()> {
    match wire_type {
        0 => {
            let _ = read_varint(buf, pos)?;
        }
        1 => {
            let end = pos
                .checked_add(8)
                .filter(|&e| e <= buf.len())
                .context("ONNX Protobuf 64 位字段越界")?;
            *pos = end;
        }
        2 => {
            let _ = read_bytes(buf, pos)?;
        }
        5 => {
            let end = pos
                .checked_add(4)
                .filter(|&e| e <= buf.len())
                .context("ONNX Protobuf 32 位字段越界")?;
            *pos = end;
        }
        other => bail!("不支持的 ONNX Protobuf 线类型：{other}"),
    }
    Ok(())
}

/// 解析 `AttributeProto`，仅提取整型属性（`field 1 = name`, `field 3 = i`）。
fn parse_int_attr(buf: &[u8]) -> Result<Option<(String, i64)>> {
    let mut pos = 0usize;
    let mut name = String::new();
    let mut int_val: Option<i64> = None;
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = tag >> 3;
        let wire = tag & 7;
        match (field, wire) {
            (1, 2) => {
                name = std::str::from_utf8(read_bytes(buf, &mut pos)?)
                    .context("ONNX AttributeProto.name 非法 UTF-8")?
                    .to_owned();
            }
            (3, 0) => {
                int_val = Some(read_varint(buf, &mut pos)? as i64);
            }
            _ => skip_field(buf, &mut pos, wire)?,
        }
    }
    Ok(int_val.filter(|_| !name.is_empty()).map(|v| (name, v)))
}

fn parse_node(buf: &[u8]) -> Result<OnnxNode> {
    let mut pos = 0usize;
    let mut name = String::new();
    let mut op_type = String::new();
    let mut inputs = Vec::new();
    let mut int_attrs = HashMap::new();
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = tag >> 3;
        let wire = tag & 7;
        match (field, wire) {
            (1, 2) => {
                let s = std::str::from_utf8(read_bytes(buf, &mut pos)?)
                    .context("ONNX NodeProto.input 非法 UTF-8")?;
                inputs.push(s.to_owned());
            }
            (3, 2) => {
                name = std::str::from_utf8(read_bytes(buf, &mut pos)?)
                    .context("ONNX NodeProto.name 非法 UTF-8")?
                    .to_owned();
            }
            (4, 2) => {
                op_type = std::str::from_utf8(read_bytes(buf, &mut pos)?)
                    .context("ONNX NodeProto.op_type 非法 UTF-8")?
                    .to_owned();
            }
            (5, 2) => {
                let raw = read_bytes(buf, &mut pos)?;
                if let Some((k, v)) = parse_int_attr(raw)? {
                    int_attrs.insert(k, v);
                }
            }
            _ => skip_field(buf, &mut pos, wire)?,
        }
    }
    Ok(OnnxNode {
        name,
        op_type,
        inputs,
        int_attrs,
    })
}

fn parse_tensor<'a>(buf: &'a [u8]) -> Result<OnnxTensor<'a>> {
    let mut pos = 0usize;
    let mut dims = Vec::new();
    let mut data_type = 0i32;
    let mut name = String::new();
    let mut raw_data: &'a [u8] = &[];
    let mut float_data = Vec::new();
    let mut int32_data = Vec::new();
    let mut int64_data = Vec::new();
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = tag >> 3;
        let wire = tag & 7;
        match (field, wire) {
            (1, 0) => {
                let d = read_varint(buf, &mut pos)? as i64;
                ensure!(d >= 0, "ONNX TensorProto.dims 出现负维度：{d}");
                dims.push(usize::try_from(d).context("ONNX TensorProto.dims 超出寻址上限")?);
            }
            (1, 2) => {
                let packed = read_bytes(buf, &mut pos)?;
                let mut p = 0usize;
                while p < packed.len() {
                    let d = read_varint(packed, &mut p)? as i64;
                    ensure!(d >= 0, "ONNX TensorProto.dims 出现负维度：{d}");
                    dims.push(usize::try_from(d).context("ONNX TensorProto.dims 超出寻址上限")?);
                }
            }
            (2, 0) => {
                data_type = read_varint(buf, &mut pos)? as i32;
            }
            (4, 5) => {
                let end = pos
                    .checked_add(4)
                    .filter(|&e| e <= buf.len())
                    .context("ONNX TensorProto.float_data 越界")?;
                let bytes: [u8; 4] = buf[pos..end].try_into().unwrap();
                float_data.push(f32::from_le_bytes(bytes));
                pos = end;
            }
            (4, 2) => {
                let packed = read_bytes(buf, &mut pos)?;
                ensure!(
                    packed.len().is_multiple_of(4),
                    "ONNX packed float_data 长度未按 4 字节对齐"
                );
                float_data.reserve(packed.len() / 4);
                for chunk in packed.as_chunks::<4>().0 {
                    float_data.push(f32::from_le_bytes(*chunk));
                }
            }
            (5, 0) => {
                int32_data.push(read_varint(buf, &mut pos)? as i32);
            }
            (5, 2) => {
                let packed = read_bytes(buf, &mut pos)?;
                let mut p = 0usize;
                while p < packed.len() {
                    int32_data.push(read_varint(packed, &mut p)? as i32);
                }
            }
            (7, 0) => {
                int64_data.push(read_varint(buf, &mut pos)? as i64);
            }
            (7, 2) => {
                let packed = read_bytes(buf, &mut pos)?;
                let mut p = 0usize;
                while p < packed.len() {
                    int64_data.push(read_varint(packed, &mut p)? as i64);
                }
            }
            (8, 2) => {
                name = std::str::from_utf8(read_bytes(buf, &mut pos)?)
                    .context("ONNX TensorProto.name 非法 UTF-8")?
                    .to_owned();
            }
            (9, 2) => {
                raw_data = read_bytes(buf, &mut pos)?;
            }
            _ => skip_field(buf, &mut pos, wire)?,
        }
    }
    Ok(OnnxTensor {
        name,
        dims,
        data_type,
        raw_data,
        float_data,
        int32_data,
        int64_data,
    })
}

fn parse_graph<'a>(buf: &'a [u8]) -> Result<OnnxGraph<'a>> {
    let mut pos = 0usize;
    let mut nodes = Vec::new();
    let mut initializers = HashMap::new();
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = tag >> 3;
        let wire = tag & 7;
        match (field, wire) {
            (1, 2) => {
                let raw = read_bytes(buf, &mut pos)?;
                nodes.push(parse_node(raw)?);
            }
            (5, 2) => {
                let raw = read_bytes(buf, &mut pos)?;
                let tensor = parse_tensor(raw)?;
                initializers.insert(tensor.name.clone(), tensor);
            }
            _ => skip_field(buf, &mut pos, wire)?,
        }
    }
    Ok(OnnxGraph {
        nodes,
        initializers,
    })
}

/// 从完整 ONNX 文件字节流解析 `ModelProto.graph`（零拷贝借用权重切片）。
pub(super) fn parse_onnx_model<'a>(bytes: &'a [u8]) -> Result<OnnxGraph<'a>> {
    let mut pos = 0usize;
    while pos < bytes.len() {
        let tag = read_varint(bytes, &mut pos)?;
        let field = tag >> 3;
        let wire = tag & 7;
        if field == 7 && wire == 2 {
            let graph_bytes = read_bytes(bytes, &mut pos)?;
            return parse_graph(graph_bytes);
        }
        skip_field(bytes, &mut pos, wire)?;
    }
    bail!("ONNX ModelProto 缺少 graph 字段")
}

impl<'a> OnnxTensor<'a> {
    pub(super) fn numel(&self) -> Result<usize> {
        let mut n = 1usize;
        for &d in &self.dims {
            n = n.checked_mul(d).context("ONNX 张量元素总数溢出")?;
        }
        Ok(n)
    }

    pub(super) fn to_f32_vec(&self) -> Result<Vec<f32>> {
        ensure!(
            self.data_type == DT_FLOAT,
            "张量 {} 预期 FLOAT 类型，实际为 {}",
            self.name,
            self.data_type
        );
        let expected = self.numel()?;
        if !self.raw_data.is_empty() {
            let expected_bytes = expected
                .checked_mul(4)
                .with_context(|| format!("FLOAT 张量 {} 字节长度溢出", self.name))?;
            ensure!(
                self.raw_data.len() == expected_bytes,
                "FLOAT 张量 {} 字节长度不匹配（预期 {}，实际 {}）",
                self.name,
                expected_bytes,
                self.raw_data.len()
            );
            return Ok(self
                .raw_data
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect());
        }
        ensure!(
            self.float_data.len() == expected,
            "FLOAT 张量 {} 元素数不匹配",
            self.name
        );
        Ok(self.float_data.clone())
    }

    pub(super) fn to_i8_vec(&self) -> Result<Vec<i8>> {
        ensure!(
            self.data_type == DT_INT8,
            "张量 {} 预期 INT8 类型，实际为 {}",
            self.name,
            self.data_type
        );
        let expected = self.numel()?;
        if !self.raw_data.is_empty() {
            ensure!(
                self.raw_data.len() == expected,
                "INT8 张量 {} 字节长度不匹配",
                self.name
            );
            return Ok(self.raw_data.iter().map(|&b| b as i8).collect());
        }
        ensure!(
            self.int32_data.len() == expected,
            "INT8 张量 {} 元素数不匹配",
            self.name
        );
        Ok(self.int32_data.iter().map(|&v| v as i8).collect())
    }

    pub(super) fn to_u8_vec(&self) -> Result<Vec<u8>> {
        ensure!(
            self.data_type == DT_UINT8,
            "张量 {} 预期 UINT8 类型，实际为 {}",
            self.name,
            self.data_type
        );
        let expected = self.numel()?;
        if !self.raw_data.is_empty() {
            ensure!(
                self.raw_data.len() == expected,
                "UINT8 张量 {} 字节长度不匹配（预期 {}，实际 {}）",
                self.name,
                expected,
                self.raw_data.len()
            );
            return Ok(self.raw_data.to_vec());
        }
        ensure!(
            self.int32_data.len() == expected,
            "UINT8 张量 {} 元素数不匹配",
            self.name
        );
        Ok(self.int32_data.iter().map(|&v| v as u8).collect())
    }

    pub(super) fn to_f16_bits_vec(&self) -> Result<Vec<u16>> {
        ensure!(
            self.data_type == DT_FLOAT16,
            "张量 {} 预期 FLOAT16 类型，实际为 {}",
            self.name,
            self.data_type
        );
        let expected = self.numel()?;
        if !self.raw_data.is_empty() {
            let expected_bytes = expected
                .checked_mul(2)
                .with_context(|| format!("FLOAT16 张量 {} 字节长度溢出", self.name))?;
            ensure!(
                self.raw_data.len() == expected_bytes,
                "FLOAT16 张量 {} 字节长度不匹配",
                self.name
            );
            return Ok(self
                .raw_data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect());
        }
        ensure!(
            self.int32_data.len() == expected,
            "FLOAT16 张量 {} 元素数不匹配",
            self.name
        );
        Ok(self.int32_data.iter().map(|&v| v as u16).collect())
    }

    /// 检查零点张量是否全为 0（覆盖 INT8/UINT8/INT64 与原始/重复字段表示，禁止空字段误判为全零）。
    pub(super) fn is_all_zero_int(&self) -> Result<bool> {
        let elem_bytes = match self.data_type {
            DT_INT8 | DT_UINT8 => 1usize,
            DT_INT64 => 8usize,
            other => bail!("零点张量 {} 类型不受支持：{other}", self.name),
        };
        let expected = self.numel()?;
        if !self.raw_data.is_empty() {
            let expected_bytes = expected
                .checked_mul(elem_bytes)
                .with_context(|| format!("零点张量 {} 字节长度溢出", self.name))?;
            ensure!(
                self.raw_data.len() == expected_bytes,
                "零点张量 {} 原始字节长度不匹配（预期 {}，实际 {}）",
                self.name,
                expected_bytes,
                self.raw_data.len()
            );
            return Ok(self.raw_data.iter().all(|&b| b == 0));
        }
        if self.data_type == DT_INT64 {
            ensure!(
                self.int64_data.len() == expected,
                "INT64 零点张量 {} 元素数不匹配（预期 {}，实际 {}）",
                self.name,
                expected,
                self.int64_data.len()
            );
            return Ok(self.int64_data.iter().all(|&v| v == 0));
        }
        ensure!(
            self.int32_data.len() == expected,
            "INT8/UINT8 零点张量 {} 元素数不匹配（预期 {}，实际 {}）",
            self.name,
            expected,
            self.int32_data.len()
        );
        Ok(self.int32_data.iter().all(|&v| v == 0))
    }
}

/// 将调用方传入的线性节点名统一归一化为逻辑基名（去掉尾部 `_quant`）。
fn canonical_linear_base(node_name: &str) -> &str {
    node_name.strip_suffix("_quant").unwrap_or(node_name)
}

impl<'a> OnnxGraph<'a> {
    pub(super) fn get_f32(&self, name: &str, expected_dims: &[usize]) -> Result<Vec<f32>> {
        let t = self
            .initializers
            .get(name)
            .with_context(|| format!("ONNX 缺少 FLOAT 权重：{name}"))?;
        ensure!(
            t.dims == expected_dims,
            "权重 {name} 形状不匹配：预期 {:?}，实际 {:?}",
            expected_dims,
            t.dims
        );
        t.to_f32_vec()
    }

    pub(super) fn get_f32_opt(&self, name: &str, expected_dims: &[usize]) -> Result<Option<Vec<f32>>> {
        let Some(t) = self.initializers.get(name) else {
            return Ok(None);
        };
        ensure!(
            t.dims == expected_dims,
            "权重 {name} 形状不匹配：预期 {:?}，实际 {:?}",
            expected_dims,
            t.dims
        );
        Ok(Some(t.to_f32_vec()?))
    }

    /// 自动识别并加载 `FP16` / `INT8-row` / `INT4-row` 三种格式的 Engram 嵌入表。
    pub(super) fn get_engram_table(&self, name: &str) -> Result<EngramTable> {
        let t = self
            .initializers
            .get(name)
            .with_context(|| format!("ONNX 缺少 Engram 嵌入表：{name}"))?;
        ensure!(
            t.dims.len() == 2 && t.dims[0] > 0 && t.dims[1] > 0,
            "Engram 嵌入表 {name} 必须为非空二维张量，实际 {:?}",
            t.dims
        );
        let rows = t.dims[0];
        match t.data_type {
            DT_FLOAT16 => Ok(EngramTable::Fp16 {
                data: t.to_f16_bits_vec()?,
                rows,
                head_dim: t.dims[1],
            }),
            DT_INT8 => {
                let scale_name = format!("{name}_row_scale_fp16");
                let st = self
                    .initializers
                    .get(&scale_name)
                    .with_context(|| format!("INT8-row 嵌入表 {name} 缺少行缩放张量：{scale_name}"))?;
                ensure!(
                    st.numel()? == rows,
                    "行缩放张量 {scale_name} 元素数不匹配：预期 {rows}，实际 {}",
                    st.numel()?
                );
                Ok(EngramTable::Int8Row {
                    data: t.to_i8_vec()?,
                    scales_f16: st.to_f16_bits_vec()?,
                    rows,
                    head_dim: t.dims[1],
                })
            }
            DT_UINT8 => {
                let scale_name = format!("{name}_row_scale_fp16");
                let st = self
                    .initializers
                    .get(&scale_name)
                    .with_context(|| format!("INT4-row 嵌入表 {name} 缺少行缩放张量：{scale_name}"))?;
                ensure!(
                    st.numel()? == rows,
                    "行缩放张量 {scale_name} 元素数不匹配：预期 {rows}，实际 {}",
                    st.numel()?
                );
                let head_dim = t
                    .dims[1]
                    .checked_mul(2)
                    .with_context(|| format!("INT4-row 嵌入表 {name} 维度溢出"))?;
                Ok(EngramTable::Int4Row {
                    packed: t.to_u8_vec()?,
                    scales_f16: st.to_f16_bits_vec()?,
                    rows,
                    head_dim,
                })
            }
            other => bail!("Engram 嵌入表 {name} 数据类型不受支持：{other}"),
        }
    }

    /// 判断计算图中是否存在对应基名的 `MatMulInteger` 或 `MatMulNBits` 节点。
    pub(super) fn has_linear_node(&self, node_name: &str) -> bool {
        self.find_linear_node(node_name).is_some()
    }

    fn find_linear_node(&self, node_name: &str) -> Option<&OnnxNode> {
        let base = canonical_linear_base(node_name);
        let mmi_name = format!("{base}_quant");
        let nbits_name = format!("{base}_MatMulNBits");
        let nbits_flat = format!("{}_MatMulNBits", base.replace('/', "_"));
        self.nodes.iter().find(|n| {
            (n.op_type == "MatMulInteger" && n.name == mmi_name)
                || (n.op_type == "MatMulNBits" && (n.name == nbits_name || n.name == nbits_flat))
        })
    }

    /// 按节点名统一提取 `MatMulInteger`（W8）或 `MatMulNBits`（W4G32）未打包线性层。
    pub(super) fn get_raw_qlinear(
        &self,
        node_name: &str,
        expected_in: usize,
        expected_out: usize,
        bias_name: Option<&str>,
    ) -> Result<RawQLinear> {
        let node = self
            .find_linear_node(node_name)
            .with_context(|| format!("ONNX 缺少量化线性节点（MatMulInteger/MatMulNBits）：{node_name}"))?;
        let bias = if let Some(bname) = bias_name {
            Some(self.get_f32(bname, &[expected_out])?)
        } else {
            None
        };

        if node.op_type == "MatMulNBits" {
            ensure!(
                node.inputs.len() >= 3,
                "MatMulNBits 节点 {} 输入数不足",
                node.name
            );
            let k_attr = node
                .int_attrs
                .get("K")
                .copied()
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(0);
            let n_attr = node
                .int_attrs
                .get("N")
                .copied()
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(0);
            let bits = node.int_attrs.get("bits").copied().unwrap_or(0);
            let block_size = node.int_attrs.get("block_size").copied().unwrap_or(0);
            ensure!(
                k_attr == expected_in && n_attr == expected_out,
                "MatMulNBits 节点 {} 维度不匹配：预期 [{expected_in}, {expected_out}]，实际 [{k_attr}, {n_attr}]",
                node.name
            );
            ensure!(
                expected_in > 0 && expected_in.is_multiple_of(32),
                "MatMulNBits 节点 {} 输入维度 {expected_in} 必须为 32 的正倍数",
                node.name
            );
            ensure!(
                bits == 4 && block_size == 32,
                "MatMulNBits 节点 {} 仅支持 bits=4, block_size=32（实际 bits={bits}, block_size={block_size}）",
                node.name
            );
            ensure!(
                node.inputs.len() < 4 || node.inputs[3].is_empty(),
                "MatMulNBits 节点 {} 仅支持对称量化（不带非默认 zero_points）",
                node.name
            );
            let b_tensor = self
                .initializers
                .get(&node.inputs[1])
                .with_context(|| format!("MatMulNBits 节点 {} 缺少权重：{}", node.name, node.inputs[1]))?;
            let s_tensor = self
                .initializers
                .get(&node.inputs[2])
                .with_context(|| format!("MatMulNBits 节点 {} 缺少缩放因子：{}", node.name, node.inputs[2]))?;
            let k_grps = expected_in / 32;
            ensure!(
                b_tensor.dims == [expected_out, k_grps, 16],
                "MatMulNBits 节点 {} 打包权重形状不匹配：{:?}",
                node.name,
                b_tensor.dims
            );
            let b_pack_nk = b_tensor.to_u8_vec()?;
            let scales_ng = s_tensor.to_f32_vec()?;
            ensure!(
                scales_ng.len() == expected_out * k_grps,
                "MatMulNBits 节点 {} 缩放因子长度不匹配",
                node.name
            );
            return Ok(RawQLinear::W4G32(RawW4G32Linear {
                in_dim: expected_in,
                out_dim: expected_out,
                b_pack_nk,
                scales_ng,
                bias,
            }));
        }

        ensure!(
            node.inputs.len() >= 2,
            "MatMulInteger 节点 {node_name} 输入数不足"
        );
        let w_name = &node.inputs[1];
        let w_tensor = self
            .initializers
            .get(w_name)
            .with_context(|| format!("MatMulInteger 节点 {node_name} 缺少权重张量：{w_name}"))?;
        ensure!(
            w_tensor.dims == [expected_in, expected_out],
            "节点 {node_name} 权重 {w_name} 形状不匹配：预期 [{expected_in}, {expected_out}]，实际 {:?}",
            w_tensor.dims
        );
        if let Some(zp_name) = node.inputs.get(3)
            && !zp_name.is_empty()
            && let Some(zp_tensor) = self.initializers.get(zp_name)
        {
            ensure!(
                zp_tensor.is_all_zero_int()?,
                "节点 {node_name} 权重零点 {zp_name} 非对称（非零），当前原生后端仅支持对称逐通道 INT8"
            );
        }
        let scale_name = w_name
            .strip_suffix("_quantized")
            .map(|prefix| format!("{prefix}_scale"))
            .with_context(|| format!("无法从权重名 {w_name} 推导缩放因子名称"))?;
        let scale_tensor = self
            .initializers
            .get(&scale_name)
            .with_context(|| format!("节点 {node_name} 缺少逐通道缩放因子：{scale_name}"))?;
        let raw_scales = scale_tensor.to_f32_vec()?;
        let scales = if raw_scales.len() == expected_out {
            raw_scales
        } else if raw_scales.len() == 1 {
            vec![raw_scales[0]; expected_out]
        } else {
            bail!(
                "节点 {node_name} 缩放因子长度不匹配：预期 {expected_out} 或 1，实际 {}",
                raw_scales.len()
            );
        };

        Ok(RawQLinear::W8(RawW8Linear {
            in_dim: expected_in,
            out_dim: expected_out,
            weights_kn: w_tensor.to_i8_vec()?,
            scales,
            bias,
        }))
    }

    /// 按节点名提取量化线性层并立即预打包（W8 按 `num_shards` 分片）。
    pub(super) fn get_qlinear(
        &self,
        node_name: &str,
        expected_in: usize,
        expected_out: usize,
        bias_name: Option<&str>,
        exec: &GemmExecutor<u8, i8, i32>,
        num_shards: usize,
    ) -> Result<QLinear> {
        self.get_raw_qlinear(node_name, expected_in, expected_out, bias_name)?
            .into_packed(exec, num_shards)
    }

    /// 按计算图节点出现顺序提取全部形状为 `[n_enc, 1, 1, 1]` 的编码器层融合权重向量。
    pub(super) fn get_encoder_mix_weights(
        &self,
        n_enc: usize,
        expected_count: usize,
    ) -> Result<Vec<Vec<f32>>> {
        let mut out = Vec::with_capacity(expected_count);
        for node in &self.nodes {
            if node.op_type != "Mul" {
                continue;
            }
            for inp in &node.inputs {
                if let Some(t) = self.initializers.get(inp)
                    && t.data_type == DT_FLOAT
                    && t.dims == [n_enc, 1, 1, 1]
                {
                    out.push(t.to_f32_vec()?);
                }
            }
        }
        ensure!(
            out.len() == expected_count,
            "编码器层融合权重数量不匹配：预期 {expected_count}，实际 {}",
            out.len()
        );
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_tensor(data_type: i32, dims: Vec<usize>) -> OnnxTensor<'static> {
        OnnxTensor {
            name: "zp".to_owned(),
            dims,
            data_type,
            raw_data: &[],
            float_data: Vec::new(),
            int32_data: Vec::new(),
            int64_data: Vec::new(),
        }
    }

    #[test]
    fn is_all_zero_int_checks_int64_and_rejects_empty_truncated_payloads() {
        let mut t_i64_nonzero = dummy_tensor(DT_INT64, vec![2]);
        t_i64_nonzero.int64_data = vec![0, 5];
        assert!(!t_i64_nonzero.is_all_zero_int().unwrap());

        let mut t_i64_zero = dummy_tensor(DT_INT64, vec![2]);
        t_i64_zero.int64_data = vec![0, 0];
        assert!(t_i64_zero.is_all_zero_int().unwrap());

        // 空载荷但非零维度不得被误判为全零
        let t_i8_empty = dummy_tensor(DT_INT8, vec![4]);
        assert!(t_i8_empty.is_all_zero_int().is_err());

        let t_i64_empty = dummy_tensor(DT_INT64, vec![1]);
        assert!(t_i64_empty.is_all_zero_int().is_err());

        // 截断的 raw_data 必须报错
        let mut t_i8_short = dummy_tensor(DT_INT8, vec![4]);
        t_i8_short.raw_data = &[0, 0];
        assert!(t_i8_short.is_all_zero_int().is_err());
    }
}
