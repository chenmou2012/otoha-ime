//! ONNX Runtime 推理后端适配器：实现统一 `Seq2SeqBackend` 与 `ContextEncoderBackend`。
//!
//! 许可证：GPL-3.0-or-later

mod loader;

pub use loader::{OrtLoadedInfo, loaded_ort_info, ort_dylib_candidates, probe_ort_info};

use super::{
    BackendLoadRequest, ContextEncoderBackend, LoadedBackends, Seq2SeqBackend, read_verified_bytes,
};
use crate::engine::neural::engram::gather_rows;
use anyhow::{Context, Result, ensure};
use loader::ensure_ort_initialized;
use ort::{
    session::{Session, SessionInputValue},
    value::{DynValue, Tensor, TensorRef},
};
use pulp::Arch;
use std::{borrow::Cow, collections::BTreeSet, path::Path};
use zeroize::Zeroize;

/// ONNX Runtime Seq2Seq 后端（封装所有 ORT 会话、输入张量名与跨步 KV 缓存状态）。
struct OrtSeq2SeqBackend {
    encoder: Session,
    decoder: Session,
    cross_names: Vec<String>,
    past_names: Vec<String>,
    present_names: Vec<String>,
    enc_ctx_names: Vec<String>,
    dec_ctx_names: Vec<String>,
    /// 步 0 复用的空 KV 张量（形状 `[1, heads, 0, head_dim]`），避免每次推理重复分配。
    empty_kv: Tensor<f32>,
    heads: usize,
    head_dim: usize,
    hidden: usize,
    max_length: usize,
    engram_cols: usize,
    enc_engram_cols: usize,
    aligned_b1: Vec<f32>,
    cross_vals: Option<Vec<DynValue>>,
    live_past_kv: Option<Vec<DynValue>>,
    last_present_kv: Option<Vec<DynValue>>,
    cache: Vec<Vec<f32>>,
    hidden_out: Vec<f32>,
}

impl Seq2SeqBackend for OrtSeq2SeqBackend {
    fn name(&self) -> &'static str {
        "ort"
    }

    fn encode(
        &mut self,
        _arch: Arch,
        source_ids: &[i64],
        encoder_hashes: &[i64],
        enc_ctx: Option<(&[Vec<f32>], usize)>,
    ) -> Result<()> {
        let seq_len = source_ids.len();
        let kv_count = self.cross_names.len();
        let src_view = TensorRef::from_array_view(([1usize, seq_len], source_ids))?;
        let enc_ctx_len = enc_ctx.map_or(0, |(kvs, _)| kvs.len());
        let mut enc_inputs: Vec<(Cow<'_, str>, SessionInputValue<'_>)> =
            Vec::with_capacity(2 + enc_ctx_len);
        enc_inputs.push((Cow::Borrowed("source"), src_view.into()));
        if self.enc_engram_cols > 0 {
            let hash_view = TensorRef::from_array_view((
                [1usize, seq_len, self.enc_engram_cols],
                encoder_hashes,
            ))?;
            enc_inputs.push((Cow::Borrowed("encoder_hashes"), hash_view.into()));
        }
        if let Some((kvs, ctx_slots)) = enc_ctx {
            for (i, cname) in self.enc_ctx_names.iter().enumerate() {
                let kv_view = TensorRef::from_array_view((
                    [1usize, self.heads, ctx_slots, self.head_dim],
                    &kvs[i][..],
                ))?;
                enc_inputs.push((Cow::Borrowed(cname.as_str()), kv_view.into()));
            }
        }
        let mut result = self.encoder.run(enc_inputs)?;
        let (_, aligned_data) = result["aligned_proj"].try_extract_tensor::<f32>()?;
        self.aligned_b1.clear();
        self.aligned_b1.extend_from_slice(aligned_data);
        let mut vals = Vec::with_capacity(kv_count);
        for cname in self.cross_names.iter() {
            vals.push(
                result
                    .remove(cname.as_str())
                    .with_context(|| format!("编码器缺少输出张量：{cname}"))?,
            );
        }
        self.cross_vals = Some(vals);
        self.live_past_kv = None;
        self.last_present_kv = None;
        for buf in &mut self.cache {
            buf.clear();
        }
        Ok(())
    }

    fn aligned_step(&self, step: usize, hidden: usize) -> &[f32] {
        &self.aligned_b1[step * hidden..(step + 1) * hidden]
    }

    fn decode_step(
        &mut self,
        _arch: Arch,
        x_buf: &[f32],
        width: usize,
        step: usize,
        _shared_prefix_len: usize,
        hash_ids: &[i64],
        seq_len: usize,
        dec_ctx: Option<(&[Vec<f32>], usize)>,
        skip_hidden: bool,
    ) -> Result<&[f32]> {
        let kv_count = self.cross_names.len();
        let pointer_scalar = [step as i64];
        let dec_ctx_len = dec_ctx.map_or(0, |(kvs, _)| kvs.len());
        let mut inputs: Vec<(Cow<'_, str>, SessionInputValue<'_>)> =
            Vec::with_capacity(3 + 2 * kv_count + dec_ctx_len);
        inputs.push((
            Cow::Borrowed("x"),
            TensorRef::from_array_view(([width, 1, self.hidden], x_buf))?.into(),
        ));
        inputs.push((
            Cow::Borrowed("pointer"),
            TensorRef::from_array_view(([1usize, 1], &pointer_scalar[..]))?.into(),
        ));
        inputs.push((
            Cow::Borrowed("hashes"),
            TensorRef::from_array_view(([width, 1, self.engram_cols], hash_ids))?.into(),
        ));
        let cvals = self
            .cross_vals
            .as_ref()
            .context("ORT 后端在编码前被调用 decode_step")?;
        for i in 0..kv_count {
            inputs.push((
                Cow::Borrowed(self.cross_names[i].as_str()),
                SessionInputValue::from(&cvals[i]),
            ));
            let past_val: SessionInputValue<'_> = if step == 0 {
                SessionInputValue::from(&self.empty_kv)
            } else if let Some(ref live) = self.live_past_kv {
                SessionInputValue::from(&live[i])
            } else {
                TensorRef::from_array_view((
                    [width, self.heads, step, self.head_dim],
                    &self.cache[i][..],
                ))?
                .into()
            };
            inputs.push((Cow::Borrowed(self.past_names[i].as_str()), past_val));
        }
        if let Some((kvs, ctx_slots)) = dec_ctx {
            for (i, dname) in self.dec_ctx_names.iter().enumerate() {
                let kv_view = TensorRef::from_array_view((
                    [1usize, self.heads, ctx_slots, self.head_dim],
                    &kvs[i][..],
                ))?;
                inputs.push((Cow::Borrowed(dname.as_str()), kv_view.into()));
            }
        }
        let mut result = self.decoder.run(inputs)?;
        self.hidden_out.clear();
        if !skip_hidden {
            let (_, hidden_data) = result["hidden"].try_extract_tensor::<f32>()?;
            self.hidden_out.extend_from_slice(hidden_data);
        }
        if step + 1 < seq_len {
            let mut present_vals = Vec::with_capacity(kv_count);
            for pname in self.present_names.iter() {
                present_vals.push(
                    result
                        .remove(pname.as_str())
                        .with_context(|| format!("解码器缺少输出张量：{pname}"))?,
                );
            }
            self.last_present_kv = Some(present_vals);
        } else {
            self.last_present_kv = None;
            self.live_past_kv = None;
        }
        if skip_hidden {
            Ok(&[])
        } else {
            Ok(&self.hidden_out[..width * self.hidden])
        }
    }

    fn reorder_decode_cache(
        &mut self,
        parents: &[usize],
        prev_width: usize,
        next_step: usize,
        _next_shared_prefix_len: usize,
    ) -> Result<()> {
        let Some(present_vals) = self.last_present_kv.take() else {
            return Ok(());
        };
        let is_identity =
            parents.len() == prev_width && parents.iter().enumerate().all(|(idx, &p)| idx == p);
        if is_identity {
            // 恒等父索引快路径：直接把上步 present KV 零拷贝移交下步。
            self.live_past_kv = Some(present_vals);
        } else {
            self.live_past_kv = None;
            let row_stride = self.heads * next_step * self.head_dim;
            for (i, val) in present_vals.iter().enumerate() {
                let (_, pdata) = val.try_extract_tensor::<f32>()?;
                gather_rows(pdata, row_stride, parents, &mut self.cache[i]);
            }
        }
        Ok(())
    }

    fn ensure_beam_capacity(&mut self, beam_width: usize) {
        let needed = beam_width * self.max_length * self.hidden;
        for buf in &mut self.cache {
            if buf.capacity() < needed {
                buf.reserve(needed - buf.len());
            }
        }
        let h_need = beam_width * self.hidden;
        if self.hidden_out.capacity() < h_need {
            self.hidden_out.reserve(h_need - self.hidden_out.len());
        }
    }

    fn clear_caches_zeroize(&mut self) {
        self.cross_vals = None;
        self.live_past_kv = None;
        self.last_present_kv = None;
        self.aligned_b1.zeroize();
        self.aligned_b1.clear();
        self.hidden_out.zeroize();
        self.hidden_out.clear();
        for buf in &mut self.cache {
            buf.zeroize();
            buf.clear();
        }
    }
}

/// ONNX Runtime 增量前文编码器后端。
struct OrtContextBackend {
    session: Session,
    /// 冷预填（`lcp == 0`）复用的零长自注意力 KV 张量（形状 `[1, ctx_heads, 0, ctx_hd]`）。
    empty_ctx_kv: Tensor<f32>,
    base_hidden: usize,
    ctx_heads: usize,
    ctx_hd: usize,
    past_ctx_names: Vec<String>,
    present_ctx_names: Vec<String>,
    new_enc_names: Vec<String>,
    new_dec_names: Vec<String>,
}

impl ContextEncoderBackend for OrtContextBackend {
    fn run_incremental(
        &mut self,
        _arch: Arch,
        emb_buf: &[f32],
        delta_ids: &[i64],
        lcp: usize,
        self_kv: &mut [Vec<f32>],
        _kv_scratch: &mut Vec<f32>,
        out_enc_kvs: &mut [Vec<f32>],
        out_dec_kvs: &mut [Vec<f32>],
    ) -> Result<()> {
        let delta_len = delta_ids.len();
        let mut inputs: Vec<(Cow<'_, str>, SessionInputValue<'_>)> =
            Vec::with_capacity(2 + self.past_ctx_names.len());
        inputs.push((
            Cow::Borrowed("new_ctx_base_emb"),
            TensorRef::from_array_view(([1usize, delta_len, self.base_hidden], emb_buf))?.into(),
        ));
        inputs.push((
            Cow::Borrowed("new_ctx_ids"),
            TensorRef::from_array_view(([1usize, delta_len], delta_ids))?.into(),
        ));
        for (i, pname) in self.past_ctx_names.iter().enumerate() {
            let past_val: SessionInputValue<'_> = if lcp == 0 {
                SessionInputValue::from(&self.empty_ctx_kv)
            } else {
                TensorRef::from_array_view(([1usize, self.ctx_heads, lcp, self.ctx_hd], &self_kv[i][..]))?
                    .into()
            };
            inputs.push((Cow::Borrowed(pname.as_str()), past_val));
        }

        let result = self.session.run(inputs)?;
        for (i, pname) in self.present_ctx_names.iter().enumerate() {
            let (_, data) = result[pname.as_str()]
                .try_extract_tensor::<f32>()
                .with_context(|| format!("context_encoder 缺少输出：{pname}"))?;
            self_kv[i].clear();
            self_kv[i].extend_from_slice(data);
        }
        for (i, ename) in self.new_enc_names.iter().enumerate() {
            let (_, data) = result[ename.as_str()]
                .try_extract_tensor::<f32>()
                .with_context(|| format!("context_encoder 缺少输出：{ename}"))?;
            out_enc_kvs[i].clear();
            out_enc_kvs[i].extend_from_slice(data);
        }
        for (i, dname) in self.new_dec_names.iter().enumerate() {
            let (_, data) = result[dname.as_str()]
                .try_extract_tensor::<f32>()
                .with_context(|| format!("context_encoder 缺少输出：{dname}"))?;
            out_dec_kvs[i].clear();
            out_dec_kvs[i].extend_from_slice(data);
        }
        Ok(())
    }

    fn clear_scratch_zeroize(&mut self) {}
}

/// 初始化 ONNX Runtime 并校验构建主干与前文推理会话。
pub(super) fn load_ort_backends(req: &BackendLoadRequest<'_>) -> Result<LoadedBackends> {
    ensure_ort_initialized()?;
    let m = req.manifest;
    let enc_spec = m
        .components
        .encoder
        .as_ref()
        .context("OMP v1.0 缺少 components.encoder")?;
    let dec_spec = m
        .components
        .decoder
        .as_ref()
        .context("OMP v1.0 缺少 components.decoder")?;
    let make = |file_path: &Path, expected_size: u64, expected_sha: &str, label: &str| -> Result<Session> {
        // ort 2.0-rc 在 api-22+ 下默认将自动设备策略设为 MaxEfficiency（偏好 NPU/CoreML），
        // 动态形状自回归解码若路由至 CoreML 会触发频繁重编译与延迟抖动；
        // 显式指定 PreferCPU 以确保始终走单核 MLAS CPU 路径。
        // 先经 SHA-256 与体积校验读入内存再构建 ORT 会话，兼顾完整性校验与 Windows 热替换安全。
        let onnx_bytes = read_verified_bytes(file_path, expected_size, expected_sha, label)?;
        Ok(Session::builder()?
            .with_auto_device(ort::session::builder::AutoDevicePolicy::PreferCPU)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?
            .with_execution_providers([ort::ep::CPU::default()
                .with_arena_allocator(true)
                .build()])
            .map_err(|e| anyhow::anyhow!(e.to_string()))?
            .with_memory_pattern(true)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?
            .with_intra_threads(1)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?
            .with_inter_threads(1)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?
            .with_config_entry("session.intra_op.allow_spinning", "0")
            .map_err(|e| anyhow::anyhow!(e.to_string()))?
            .with_config_entry("session.inter_op.allow_spinning", "0")
            .map_err(|e| anyhow::anyhow!(e.to_string()))?
            .with_config_entry("session.set_denormal_as_zero", "1")
            .map_err(|e| anyhow::anyhow!(e.to_string()))?
            .commit_from_memory(&onnx_bytes)?)
    };

    let encoder = make(req.encoder_path, enc_spec.size_bytes, &enc_spec.sha256, "编码器")?;
    let decoder = make(req.decoder_path, dec_spec.size_bytes, &dec_spec.sha256, "解码器")?;

    let kv_count = 2 * m.config.decoder_layers;
    let mut cross_names = Vec::with_capacity(kv_count);
    let mut past_names = Vec::with_capacity(kv_count);
    let mut present_names = Vec::with_capacity(kv_count);
    let mut enc_outputs = vec!["aligned_proj".to_owned()];
    let mut dec_inputs = vec!["x".to_owned(), "pointer".to_owned(), "hashes".to_owned()];
    let mut dec_outputs = vec!["hidden".to_owned()];
    for j in 0..m.config.decoder_layers {
        for kind in ["k", "v"] {
            let cn = format!("cross_{j}_{kind}");
            let pn = format!("past_{j}_{kind}");
            let rn = format!("present_{j}_{kind}");
            enc_outputs.push(cn.clone());
            dec_inputs.push(cn.clone());
            dec_inputs.push(pn.clone());
            dec_outputs.push(rn.clone());
            cross_names.push(cn);
            past_names.push(pn);
            present_names.push(rn);
        }
    }
    let names = |v: &[ort::value::Outlet]| {
        v.iter()
            .map(|o| o.name().to_owned())
            .collect::<BTreeSet<_>>()
    };
    let mut expected_enc_inputs: BTreeSet<String> = if m.encoder_engram.is_some() {
        ["source".to_owned(), "encoder_hashes".to_owned()]
            .into_iter()
            .collect()
    } else {
        ["source".to_owned()].into_iter().collect()
    };

    let mut enc_ctx_names = Vec::new();
    let mut dec_ctx_names = Vec::new();
    let context_encoder: Option<Box<dyn ContextEncoderBackend>> =
        if let Some(ctx_asset) = req.context_asset.as_ref() {
            let ctx_spec = ctx_asset.spec;
            let ctx_sess = make(
                ctx_asset.path,
                ctx_asset.size_bytes,
                ctx_asset.sha256,
                "前文编码器",
            )?;
            let mut expected_ctx_in: BTreeSet<String> =
                ["new_ctx_base_emb".to_owned(), "new_ctx_ids".to_owned()]
                    .into_iter()
                    .collect();
            let mut expected_ctx_out: BTreeSet<String> = BTreeSet::new();
            let mut past_ctx_names = Vec::with_capacity(2 * ctx_spec.ctx_layers);
            let mut present_ctx_names = Vec::with_capacity(2 * ctx_spec.ctx_layers);
            for i in 0..ctx_spec.ctx_layers {
                for kind in ["k", "v"] {
                    let pin = format!("past_ctx_{i}_{kind}");
                    let pout = format!("present_ctx_{i}_{kind}");
                    expected_ctx_in.insert(pin.clone());
                    expected_ctx_out.insert(pout.clone());
                    past_ctx_names.push(pin);
                    present_ctx_names.push(pout);
                }
            }
            let mut new_enc_names = Vec::with_capacity(2 * ctx_spec.enc_ctx_layers.len());
            for &l in &ctx_spec.enc_ctx_layers {
                for kind in ["k", "v"] {
                    let nm = format!("enc_ctx_{l}_{kind}");
                    let new_nm = format!("new_enc_ctx_{l}_{kind}");
                    expected_enc_inputs.insert(nm.clone());
                    expected_ctx_out.insert(new_nm.clone());
                    enc_ctx_names.push(nm);
                    new_enc_names.push(new_nm);
                }
            }
            let mut new_dec_names = Vec::with_capacity(2 * ctx_spec.dec_ctx_layers.len());
            for &l in &ctx_spec.dec_ctx_layers {
                for kind in ["k", "v"] {
                    let nm = format!("dec_ctx_{l}_{kind}");
                    let new_nm = format!("new_dec_ctx_{l}_{kind}");
                    dec_inputs.push(nm.clone());
                    expected_ctx_out.insert(new_nm.clone());
                    dec_ctx_names.push(nm);
                    new_dec_names.push(new_nm);
                }
            }
            ensure!(
                names(ctx_sess.inputs()) == expected_ctx_in
                    && names(ctx_sess.outputs()) == expected_ctx_out,
                "context_encoder.onnx 张量接口与 context_v2 规范不匹配"
            );
            let ctx_hd = ctx_spec.ctx_hidden / ctx_spec.ctx_heads.max(1);
            let empty_ctx_kv = Tensor::<f32>::new(
                &ort::memory::Allocator::default(),
                [1i64, ctx_spec.ctx_heads as i64, 0, ctx_hd as i64],
            )?;
            Some(Box::new(OrtContextBackend {
                session: ctx_sess,
                empty_ctx_kv,
                base_hidden: m.config.hidden,
                ctx_heads: ctx_spec.ctx_heads,
                ctx_hd,
                past_ctx_names,
                present_ctx_names,
                new_enc_names,
                new_dec_names,
            }))
        } else {
            None
        };

    ensure!(
        names(encoder.inputs()) == expected_enc_inputs
            && names(encoder.outputs()) == enc_outputs.into_iter().collect()
            && names(decoder.inputs()) == dec_inputs.into_iter().collect()
            && names(decoder.outputs()) == dec_outputs.into_iter().collect(),
        "ONNX v2 图张量接口与 OMP v1.0 规范不匹配"
    );

    let head_dim = m.config.hidden / m.config.heads;
    let empty_kv = Tensor::<f32>::new(
        &ort::memory::Allocator::default(),
        [1i64, m.config.heads as i64, 0, head_dim as i64],
    )?;
    let enc_engram_cols = m
        .encoder_engram
        .as_ref()
        .map(|ee| ee.bucket_sizes.len())
        .unwrap_or(0);
    let cache = (0..kv_count)
        .map(|_| Vec::with_capacity(req.beam_width * m.config.max_length * m.config.hidden))
        .collect();

    Ok(LoadedBackends {
        seq2seq: Box::new(OrtSeq2SeqBackend {
            encoder,
            decoder,
            cross_names,
            past_names,
            present_names,
            enc_ctx_names,
            dec_ctx_names,
            empty_kv,
            heads: m.config.heads,
            head_dim,
            hidden: m.config.hidden,
            max_length: m.config.max_length,
            engram_cols: m.engram.bucket_sizes.len(),
            enc_engram_cols,
            aligned_b1: Vec::with_capacity((m.config.max_length + 1) * m.config.hidden),
            cross_vals: None,
            live_past_kv: None,
            last_present_kv: None,
            cache,
            hidden_out: Vec::with_capacity(req.beam_width * m.config.hidden),
        }),
        context_encoder,
    })
}
