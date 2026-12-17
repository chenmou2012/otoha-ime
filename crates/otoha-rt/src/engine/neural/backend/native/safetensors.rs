//! 零外部依赖标准 SafeTensors（`weights.safetensors`）安全解析器，供 OMP v2.0 纯原生加载使用。
//!
//! 规范遵循 HuggingFace SafeTensors 二进制格式：
//! `[u64_le header_len][UTF-8 JSON header][原始张量字节区]`。
//! 解析阶段严格校验头部上限、偏移单调非越界、长度与 `prod(shape) * dtype_size` 精确一致。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    w4a8::RawW4G32Linear,
    weights::{EngramTable, F32Linear, QLinear, RawQLinear, RawW8Linear},
};
use anyhow::{Context, Result, bail, ensure};
use rten_gemm::GemmExecutor;
use serde::Deserialize;
use std::collections::HashMap;

/// SafeTensors 元数据 JSON 头部安全上限（16 MiB，防畸形头部 OOM）。
const MAX_SAFETENSORS_HEADER_BYTES: usize = 16 * 1024 * 1024;

/// 张量数据类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StDtype {
    F32,
    F16,
    I8,
    U8,
}

impl StDtype {
    fn from_str_tag(s: &str) -> Result<Self> {
        match s {
            "F32" => Ok(Self::F32),
            "F16" => Ok(Self::F16),
            "I8" => Ok(Self::I8),
            "U8" => Ok(Self::U8),
            other => bail!("OMP v2.0 SafeTensors 暂不支持的数据类型：{other}"),
        }
    }

    const fn elem_bytes(self) -> usize {
        match self {
            Self::F32 => 4,
            Self::F16 => 2,
            Self::I8 | Self::U8 => 1,
        }
    }
}

#[derive(Deserialize)]
struct RawTensorMeta {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: [usize; 2],
}

/// 零拷贝张量视图。
#[derive(Debug, Clone, Copy)]
pub(super) struct StTensorView<'a> {
    pub(super) dtype: StDtype,
    pub(super) shape: &'a [usize],
    pub(super) data: &'a [u8],
}

struct StoredMeta {
    dtype: StDtype,
    shape: Vec<usize>,
    start: usize,
    end: usize,
}

/// 已校验边界与尺寸的零拷贝 SafeTensors 归档视图。
pub(super) struct SafeTensorsFile<'a> {
    tensors: HashMap<String, StoredMeta>,
    metadata: HashMap<String, String>,
    data_base: &'a [u8],
}

impl<'a> SafeTensorsFile<'a> {
    /// 解析并严格校验整块 `weights.safetensors` 字节流。
    pub(super) fn parse(bytes: &'a [u8]) -> Result<Self> {
        ensure!(bytes.len() >= 8, "SafeTensors 文件过短（不足 8 字节头长）");
        let header_len_u64 = u64::from_le_bytes(bytes[0..8].try_into().unwrap());
        let header_len =
            usize::try_from(header_len_u64).context("SafeTensors 头部长度超出当前平台寻址上限")?;
        ensure!(
            header_len > 0 && header_len <= MAX_SAFETENSORS_HEADER_BYTES,
            "SafeTensors 头部长度非法：{header_len}"
        );
        let data_start = 8usize
            .checked_add(header_len)
            .context("SafeTensors 头部长度溢出")?;
        ensure!(
            data_start <= bytes.len(),
            "SafeTensors 头部超出文件总长度"
        );
        let header_json: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(&bytes[8..data_start])
                .context("解析 SafeTensors JSON 头部失败")?;
        let data_base = &bytes[data_start..];
        let mut tensors = HashMap::with_capacity(header_json.len());
        let mut metadata = HashMap::new();

        for (name, val) in header_json {
            if name == "__metadata__" {
                if let Some(obj) = val.as_object() {
                    for (mk, mv) in obj {
                        if let Some(s) = mv.as_str() {
                            metadata.insert(mk.clone(), s.to_owned());
                        }
                    }
                }
                continue;
            }
            let raw: RawTensorMeta = serde_json::from_value(val)
                .with_context(|| format!("解析 SafeTensors 张量元数据失败：{name}"))?;
            let dtype = StDtype::from_str_tag(&raw.dtype)?;
            let [start, end] = raw.data_offsets;
            ensure!(
                start <= end && end <= data_base.len(),
                "SafeTensors 张量偏移越界：{name} [{start}, {end}) > {}",
                data_base.len()
            );
            let elem_count = raw.shape.iter().try_fold(1usize, |acc, &d| {
                acc.checked_mul(d)
            }).with_context(|| format!("SafeTensors 张量元素数溢出：{name}"))?;
            let expected_bytes = elem_count
                .checked_mul(dtype.elem_bytes())
                .with_context(|| format!("SafeTensors 张量字节数溢出：{name}"))?;
            ensure!(
                end - start == expected_bytes,
                "SafeTensors 张量字节长度与形状不匹配：{name}（声明 {expected_bytes}，实际 {}）",
                end - start
            );
            tensors.insert(
                name,
                StoredMeta {
                    dtype,
                    shape: raw.shape,
                    start,
                    end,
                },
            );
        }

        let mut intervals: Vec<(usize, usize)> = Vec::with_capacity(tensors.len());
        for m in tensors.values() {
            if m.end > m.start {
                intervals.push((m.start, m.end));
            }
        }
        intervals.sort_unstable_by_key(|&(s, _)| s);
        for w in intervals.windows(2) {
            ensure!(
                w[0].1 <= w[1].0,
                "SafeTensors 存在重叠张量字节区间：[{}, {}) 与 [{}, {})",
                w[0].0,
                w[0].1,
                w[1].0,
                w[1].1
            );
        }

        Ok(Self {
            tensors,
            metadata,
            data_base,
        })
    }

    pub(super) fn metadata(&self) -> &HashMap<String, String> {
        &self.metadata
    }

    pub(super) fn tensor_names(&self) -> impl Iterator<Item = &str> {
        self.tensors.keys().map(String::as_str)
    }

    pub(super) fn contains(&self, name: &str) -> bool {
        self.tensors.contains_key(name)
    }

    pub(super) fn get(&self, name: &str) -> Option<StTensorView<'_>> {
        let m = self.tensors.get(name)?;
        Some(StTensorView {
            dtype: m.dtype,
            shape: &m.shape,
            data: &self.data_base[m.start..m.end],
        })
    }

    /// 读取必需的 `F32` 张量并校验精确形状。
    pub(super) fn get_f32(&self, name: &str, expected_shape: &[usize]) -> Result<Vec<f32>> {
        let t = self
            .get(name)
            .with_context(|| format!("SafeTensors 缺少 F32 张量：{name}"))?;
        ensure!(
            t.dtype == StDtype::F32,
            "SafeTensors 张量类型不匹配：{name} 预期 F32，实际 {:?}",
            t.dtype
        );
        ensure!(
            t.shape == expected_shape,
            "SafeTensors 张量形状不匹配：{name} 预期 {:?}，实际 {:?}",
            expected_shape,
            t.shape
        );
        Ok(t.data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| f32::from_le_bytes(c))
            .collect())
    }

    /// 读取可选的 `F32` 张量（不存在时返回 `Ok(None)`）。
    pub(super) fn get_opt_f32(
        &self,
        name: &str,
        expected_shape: &[usize],
    ) -> Result<Option<Vec<f32>>> {
        if !self.contains(name) {
            return Ok(None);
        }
        Ok(Some(self.get_f32(name, expected_shape)?))
    }

    /// 读取 `F16` 原始 `u16` 位模式向量。
    pub(super) fn get_f16_bits(&self, name: &str, expected_shape: &[usize]) -> Result<Vec<u16>> {
        let t = self
            .get(name)
            .with_context(|| format!("SafeTensors 缺少 F16 张量：{name}"))?;
        ensure!(
            t.dtype == StDtype::F16,
            "SafeTensors 张量类型不匹配：{name} 预期 F16，实际 {:?}",
            t.dtype
        );
        ensure!(
            t.shape == expected_shape,
            "SafeTensors 张量形状不匹配：{name} 预期 {:?}，实际 {:?}",
            expected_shape,
            t.shape
        );
        Ok(t.data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect())
    }

    /// 检查指定前缀是否存在规范线性层（W4G32、W8 或未量化 F32）。
    pub(super) fn has_linear(&self, prefix: &str) -> bool {
        self.contains(&format!("{prefix}.qweight_w4g32"))
            || self.contains(&format!("{prefix}.qweight"))
            || self.contains(&format!("{prefix}.weight"))
    }

    /// 推导指定规范线性层的输出通道数（不依赖偏置是否存在）。
    pub(super) fn linear_out_dim(&self, prefix: &str) -> Result<usize> {
        if let Some(t) = self.get(&format!("{prefix}.qweight_w4g32")) {
            ensure!(t.shape.len() == 3, "W4G32 线性层 {prefix} 维度非法");
            return Ok(t.shape[0]);
        }
        if let Some(t) = self.get(&format!("{prefix}.qweight")) {
            ensure!(t.shape.len() == 2, "W8 线性层 {prefix} 维度非法");
            return Ok(t.shape[1]);
        }
        let t = self
            .get(&format!("{prefix}.weight"))
            .with_context(|| format!("SafeTensors 缺少线性层权重：{prefix}.{{qweight,qweight_w4g32,weight}}"))?;
        ensure!(t.shape.len() == 2, "F32 线性层 {prefix} 维度非法");
        Ok(t.shape[1])
    }

    /// 按显式张量前缀读取未打包线性层（自动识别 W4G32、W8 或 F32，并读取可选 `.bias`）。
    pub(super) fn get_raw_qlinear(
        &self,
        prefix: &str,
        in_dim: usize,
        out_dim: usize,
    ) -> Result<RawQLinear> {
        let w4_name = format!("{prefix}.qweight_w4g32");
        let w8_name = format!("{prefix}.qweight");
        let f32_name = format!("{prefix}.weight");
        let present = usize::from(self.contains(&w4_name))
            + usize::from(self.contains(&w8_name))
            + usize::from(self.contains(&f32_name));
        ensure!(
            present == 1,
            "SafeTensors 线性层 {prefix} 必须且仅能提供一种权重表示（实际发现 {present} 种）"
        );

        let bias_name = format!("{prefix}.bias");
        let bias = self.get_opt_f32(&bias_name, &[out_dim])?;

        if let Some(t) = self.get(&w4_name) {
            ensure!(
                in_dim >= 64 && in_dim.is_multiple_of(32),
                "W4G32 线性层 {prefix} 输入维度 {in_dim} 必须 >= 64 且为 32 的倍数"
            );
            let k_grps = in_dim / 32;
            ensure!(
                t.dtype == StDtype::U8 && t.shape == [out_dim, k_grps, 16],
                "W4G32 张量 {w4_name} 形状或类型不匹配：{:?} {:?}",
                t.dtype,
                t.shape
            );
            let scales_ng = self.get_f32(&format!("{prefix}.scales_g32"), &[out_dim, k_grps])?;
            return Ok(RawQLinear::W4G32(RawW4G32Linear {
                in_dim,
                out_dim,
                b_pack_nk: t.data.to_vec(),
                scales_ng,
                bias,
            }));
        }

        if let Some(t) = self.get(&w8_name) {
            ensure!(
                t.dtype == StDtype::I8 && t.shape == [in_dim, out_dim],
                "W8 张量 {w8_name} 形状或类型不匹配：{:?} {:?}",
                t.dtype,
                t.shape
            );
            let weights_kn: Vec<i8> = t.data.iter().map(|&b| b as i8).collect();
            let scales = self.get_f32(&format!("{prefix}.scales"), &[out_dim])?;
            return Ok(RawQLinear::W8(RawW8Linear {
                in_dim,
                out_dim,
                weights_kn,
                scales,
                bias,
            }));
        }

        let weights_kn = self.get_f32(&f32_name, &[in_dim, out_dim])?;
        Ok(RawQLinear::F32(F32Linear {
            in_dim,
            out_dim,
            weights_kn,
            bias,
        }))
    }

    /// 读取并预打包规范量化线性层（单次调用完成解析与分片打包）。
    pub(super) fn get_qlinear(
        &self,
        prefix: &str,
        in_dim: usize,
        out_dim: usize,
        exec: &GemmExecutor<u8, i8, i32>,
        num_shards: usize,
    ) -> Result<QLinear> {
        self.get_raw_qlinear(prefix, in_dim, out_dim)?
            .into_packed(exec, num_shards)
    }

    /// 读取规范 Engram 查表（自动识别 `weight_f16`、`weight_i8 + scales_f16`、`weight_i4 + scales_f16`）。
    pub(super) fn get_engram_table(&self, prefix: &str) -> Result<EngramTable> {
        let i4_name = format!("{prefix}.weight_i4");
        if let Some(t) = self.get(&i4_name) {
            ensure!(
                t.dtype == StDtype::U8 && t.shape.len() == 2,
                "Engram INT4 张量 {i4_name} 类型或维度非法"
            );
            let rows = t.shape[0];
            let head_dim = t.shape[1]
                .checked_mul(2)
                .context("Engram INT4 嵌入表列数溢出")?;
            ensure!(
                rows > 0 && head_dim > 0,
                "Engram INT4 张量 {i4_name} 必须为非空二维张量"
            );
            let scales_f16 = self.get_f16_bits(&format!("{prefix}.scales_f16"), &[rows])?;
            return Ok(EngramTable::Int4Row {
                packed: t.data.to_vec(),
                scales_f16,
                rows,
                head_dim,
            });
        }

        let i8_name = format!("{prefix}.weight_i8");
        if let Some(t) = self.get(&i8_name) {
            ensure!(
                t.dtype == StDtype::I8 && t.shape.len() == 2,
                "Engram INT8 张量 {i8_name} 类型或维度非法"
            );
            let rows = t.shape[0];
            let head_dim = t.shape[1];
            ensure!(
                rows > 0 && head_dim > 0,
                "Engram INT8 张量 {i8_name} 必须为非空二维张量"
            );
            let scales_f16 = self.get_f16_bits(&format!("{prefix}.scales_f16"), &[rows])?;
            return Ok(EngramTable::Int8Row {
                data: t.data.iter().map(|&b| b as i8).collect(),
                scales_f16,
                rows,
                head_dim,
            });
        }

        let f16_name = format!("{prefix}.weight_f16");
        let t = self
            .get(&f16_name)
            .with_context(|| format!("SafeTensors 缺少 Engram 表：{prefix}.weight_{{f16,i8,i4}}"))?;
        ensure!(
            t.dtype == StDtype::F16 && t.shape.len() == 2,
            "Engram FP16 张量 {f16_name} 类型或维度非法"
        );
        let rows = t.shape[0];
        let head_dim = t.shape[1];
        ensure!(
            rows > 0 && head_dim > 0,
            "Engram FP16 张量 {f16_name} 必须为非空二维张量"
        );
        let data = t
            .data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        Ok(EngramTable::Fp16 {
            data,
            rows,
            head_dim,
        })
    }
}

/// 按标准解析公式生成偶奇交错 RoPE 查表（`[max_pos, head_dim / 2]`），与 PyTorch 导出逐位对齐。
pub(super) fn build_rope_tables(head_dim: usize, rope_base: f32, max_pos: usize) -> (Vec<f32>, Vec<f32>) {
    let half = head_dim / 2;
    let mut inv_freq = Vec::with_capacity(half);
    for i in 0..half {
        let exp = -((2 * i) as f64) / (head_dim as f64);
        inv_freq.push((rope_base as f64).powf(exp));
    }
    let mut cos = Vec::with_capacity(max_pos * half);
    let mut sin = Vec::with_capacity(max_pos * half);
    for pos in 0..max_pos {
        let p = pos as f64;
        for &freq in &inv_freq {
            let ang = p * freq;
            cos.push(ang.cos() as f32);
            sin.push(ang.sin() as f32);
        }
    }
    (cos, sin)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack_safetensors(entries: &[(&str, &str, &[usize], &[u8])]) -> Vec<u8> {
        let mut header = serde_json::Map::new();
        let mut payload = Vec::new();
        for &(name, dtype, shape, data) in entries {
            let start = payload.len();
            payload.extend_from_slice(data);
            let end = payload.len();
            header.insert(
                name.to_owned(),
                serde_json::json!({
                    "dtype": dtype,
                    "shape": shape,
                    "data_offsets": [start, end],
                }),
            );
        }
        let header_bytes = serde_json::to_vec(&header).unwrap();
        let mut out = Vec::with_capacity(8 + header_bytes.len() + payload.len());
        out.extend_from_slice(&(header_bytes.len() as u64).to_le_bytes());
        out.extend_from_slice(&header_bytes);
        out.extend_from_slice(&payload);
        out
    }

    #[test]
    fn safetensors_parses_tensors_and_rejects_malformed_bounds() {
        let f32_vals: Vec<u8> = [1.5f32, -2.25f32]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let i4_bytes = vec![0x95u8; 4];
        let f16_sc: Vec<u8> = [0x3c00u16, 0x3c00u16]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let blob = pack_safetensors(&[
            ("a.bias", "F32", &[2], &f32_vals),
            ("tbl.weight_i4", "U8", &[2, 2], &i4_bytes),
            ("tbl.scales_f16", "F16", &[2], &f16_sc),
        ]);
        let st = SafeTensorsFile::parse(&blob).unwrap();
        assert_eq!(st.get_f32("a.bias", &[2]).unwrap(), vec![1.5, -2.25]);
        assert!(st.get_opt_f32("missing", &[2]).unwrap().is_none());
        match st.get_engram_table("tbl").unwrap() {
            EngramTable::Int4Row { rows, head_dim, .. } => {
                assert_eq!((rows, head_dim), (2, 4));
            }
            _ => panic!("expected Int4Row"),
        }

        // 截断文件必须被拒绝
        assert!(SafeTensorsFile::parse(&blob[..blob.len() - 1]).is_err());
        // 超长头部必须被拒绝
        let mut bad_hdr = vec![0u8; 16];
        bad_hdr[0..8].copy_from_slice(&((MAX_SAFETENSORS_HEADER_BYTES as u64) + 1).to_le_bytes());
        assert!(SafeTensorsFile::parse(&bad_hdr).is_err());

        // 空 Engram 表（rows == 0）必须被拒绝，防止后续取模除零
        let empty_engram = pack_safetensors(&[
            ("bad.weight_f16", "F16", &[0, 4], &[]),
        ]);
        let st_empty = SafeTensorsFile::parse(&empty_engram).unwrap();
        assert!(st_empty.get_engram_table("bad").is_err());

        // 重叠张量区间必须被拒绝
        let overlap_hdr = serde_json::json!({
            "t1": { "dtype": "U8", "shape": [4], "data_offsets": [0, 4] },
            "t2": { "dtype": "U8", "shape": [4], "data_offsets": [2, 6] }
        });
        let oh_bytes = serde_json::to_vec(&overlap_hdr).unwrap();
        let mut overlap_blob = Vec::new();
        overlap_blob.extend_from_slice(&(oh_bytes.len() as u64).to_le_bytes());
        overlap_blob.extend_from_slice(&oh_bytes);
        overlap_blob.extend_from_slice(&[0u8; 6]);
        assert!(SafeTensorsFile::parse(&overlap_blob).is_err());

        // 确定性畸形字节流模糊测试：永不 panic
        let mut rng: u64 = 0xA5A5_5A5A_1234_5678;
        for _ in 0..100 {
            let mut m = blob.clone();
            for _ in 0..4 {
                rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                let idx = (rng as usize) % m.len();
                m[idx] ^= ((rng >> 24) as u8).max(1);
            }
            let _ = SafeTensorsFile::parse(&m);
        }
    }
}
