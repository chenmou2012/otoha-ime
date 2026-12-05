//! 纯 Rust SIMD 原生推理后端适配器：实现统一 `Seq2SeqBackend` 与 `ContextEncoderBackend`。
//!
//! 许可证：GPL-3.0-or-later

mod engine;
mod onnx_loader;
mod ops;
mod pool;
mod safetensors;
mod w4a8;

use super::{
    BackendLoadRequest, ContextEncoderBackend, LoadedBackends, LoadedV2Assets, Seq2SeqBackend,
    read_verified_bytes,
};
use crate::{engine::neural::scratch::LmHead, package::manifest::OmpManifest};
use anyhow::{Context, Result, ensure};
use engine::{
    NativeContextEncoder, NativeDecoder, NativeDecoderCache, NativeEncoder, NativeEncoderOutput,
};
use ops::zeroize_thread_local_w8_acc;
use pool::HybridSpinPool;
use pulp::Arch;
use safetensors::SafeTensorsFile;
use std::{path::Path, sync::Arc};
use zeroize::Zeroize;

/// 纯 Rust SIMD 原生 Seq2Seq 后端。
struct NativeSeq2SeqBackend {
    pool: Arc<HybridSpinPool>,
    encoder: Box<NativeEncoder>,
    decoder: Box<NativeDecoder>,
    enc_out: NativeEncoderOutput,
    dec_cache: NativeDecoderCache,
    hidden_out: Vec<f32>,
    hidden: usize,
}

impl Seq2SeqBackend for NativeSeq2SeqBackend {
    fn name(&self) -> &'static str {
        "native"
    }

    fn begin_inference_burst(&mut self) {
        self.pool.begin_burst();
    }

    fn end_inference_burst(&mut self) {
        self.pool.end_burst();
    }

    fn encode(
        &mut self,
        arch: Arch,
        source_ids: &[i64],
        encoder_hashes: &[i64],
        enc_ctx: Option<(&[Vec<f32>], usize)>,
    ) -> Result<()> {
        self.encoder.run(
            arch,
            Some(&self.pool),
            source_ids,
            encoder_hashes,
            enc_ctx,
            &mut self.enc_out,
        )
    }

    fn aligned_step(&self, step: usize, hidden: usize) -> &[f32] {
        &self.enc_out.aligned_proj[step * hidden..(step + 1) * hidden]
    }

    fn decode_step(
        &mut self,
        arch: Arch,
        x_buf: &[f32],
        width: usize,
        step: usize,
        shared_prefix_len: usize,
        hash_ids: &[i64],
        seq_len: usize,
        dec_ctx: Option<(&[Vec<f32>], usize)>,
        skip_hidden: bool,
    ) -> Result<&[f32]> {
        if step == 0 {
            self.dec_cache.reset_shared_prefix();
        }
        self.decoder.run_step(
            arch,
            Some(&self.pool),
            x_buf,
            width,
            step,
            shared_prefix_len,
            hash_ids,
            &self.enc_out,
            seq_len,
            dec_ctx,
            skip_hidden,
            &mut self.dec_cache,
            &mut self.hidden_out,
        )?;
        Ok(&self.hidden_out[..width * self.hidden])
    }

    fn reorder_decode_cache(
        &mut self,
        parents: &[usize],
        prev_width: usize,
        next_step: usize,
        next_shared_prefix_len: usize,
    ) -> Result<()> {
        self.dec_cache
            .reorder(parents, prev_width, next_step, next_shared_prefix_len);
        Ok(())
    }

    fn ensure_beam_capacity(&mut self, beam_width: usize) {
        self.dec_cache.ensure_beam_capacity(beam_width);
    }

    fn clear_caches_zeroize(&mut self) {
        self.encoder.clear_scratch_zeroize();
        self.decoder.clear_scratch_zeroize();
        self.enc_out.aligned_proj.zeroize();
        for k in &mut self.enc_out.cross_k {
            k.zeroize();
        }
        for v in &mut self.enc_out.cross_v {
            v.zeroize();
        }
        self.dec_cache.zeroize_all();
        self.hidden_out.zeroize();
        self.hidden_out.clear();
        // 广播至全部工作线程，物理擦除各线程私有的 W8 分片累加临时缓冲。
        self.pool.run_all(|_, _| zeroize_thread_local_w8_acc());
    }
}

/// 纯 Rust SIMD 原生增量前文编码器后端。
struct NativeContextBackend {
    pool: Arc<HybridSpinPool>,
    engine: Box<NativeContextEncoder>,
}

impl ContextEncoderBackend for NativeContextBackend {
    fn run_incremental(
        &mut self,
        arch: Arch,
        emb_buf: &[f32],
        delta_ids: &[i64],
        lcp: usize,
        self_kv: &mut [Vec<f32>],
        kv_scratch: &mut Vec<f32>,
        out_enc_kvs: &mut [Vec<f32>],
        out_dec_kvs: &mut [Vec<f32>],
    ) -> Result<()> {
        self.engine.run_incremental(
            arch,
            Some(&self.pool),
            emb_buf,
            delta_ids,
            lcp,
            self_kv,
            kv_scratch,
            out_enc_kvs,
            out_dec_kvs,
        )
    }

    fn clear_scratch_zeroize(&mut self) {
        self.engine.clear_scratch_zeroize();
    }
}

/// 并行读取、校验 SHA-256 并构建三张原生推理图（每张图解析预打包完成后立即释放原始字节）。
pub(super) fn load_native_backends(req: &BackendLoadRequest<'_>) -> Result<LoadedBackends> {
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
    let ctx_spec_opt = req.context_asset.as_ref().map(|a| a.spec);
    let pool = Arc::new(HybridSpinPool::from_env_or_default());
    let num_shards = pool.num_threads();

    let (native_enc, native_dec, context_encoder) = std::thread::scope(|scope| -> Result<_> {
        let enc_handle = scope.spawn(|| -> Result<NativeEncoder> {
            let enc_raw = read_verified_bytes(
                req.encoder_path,
                enc_spec.size_bytes,
                &enc_spec.sha256,
                "编码器",
            )?;
            NativeEncoder::from_onnx_bytes(
                &enc_raw,
                &m.config,
                m.encoder_engram.as_ref(),
                ctx_spec_opt,
                num_shards,
            )
        });
        let dec_handle = scope.spawn(|| -> Result<NativeDecoder> {
            let dec_raw = read_verified_bytes(
                req.decoder_path,
                dec_spec.size_bytes,
                &dec_spec.sha256,
                "解码器",
            )?;
            NativeDecoder::from_onnx_bytes(
                &dec_raw,
                &m.config,
                &m.engram,
                ctx_spec_opt,
                req.beam_width,
                num_shards,
            )
        });
        let ctx_res: Option<Box<dyn ContextEncoderBackend>> =
            if let Some(ctx_asset) = req.context_asset.as_ref() {
                let ctx_raw = read_verified_bytes(
                    ctx_asset.path,
                    ctx_asset.size_bytes,
                    ctx_asset.sha256,
                    "前文编码器",
                )?;
                let native_ctx = NativeContextEncoder::from_onnx_bytes(
                    &ctx_raw,
                    ctx_asset.spec,
                    m.config.hidden,
                    m.config.heads,
                    num_shards,
                )?;
                Some(Box::new(NativeContextBackend {
                    pool: Arc::clone(&pool),
                    engine: Box::new(native_ctx),
                }))
            } else {
                None
            };

        let native_enc = enc_handle
            .join()
            .map_err(|_| anyhow::anyhow!("编码器并行加载线程异常中止"))??;
        let native_dec = dec_handle
            .join()
            .map_err(|_| anyhow::anyhow!("解码器并行加载线程异常中止"))??;
        Ok((native_enc, native_dec, ctx_res))
    })?;

    let head_dim = m.config.hidden / m.config.heads;
    let enc_out = NativeEncoderOutput::new(
        m.config.decoder_layers,
        m.config.max_length,
        m.config.hidden,
    );
    let dec_cache = NativeDecoderCache::new(
        m.config.decoder_layers,
        req.beam_width,
        m.config.heads,
        m.config.max_length + 1,
        head_dim,
    );

    Ok(LoadedBackends {
        seq2seq: Box::new(NativeSeq2SeqBackend {
            pool,
            encoder: Box::new(native_enc),
            decoder: Box::new(native_dec),
            enc_out,
            dec_cache,
            hidden_out: Vec::with_capacity(req.beam_width * m.config.hidden),
            hidden: m.config.hidden,
        }),
        context_encoder,
    })
}

/// 从 OMP v2.0 单文件 `weights.safetensors` 一次校验并并行装载全部原生组件（编码器、解码器、前文编码器、`LmHead` 与 `context_null_k`）。
pub(super) fn load_native_v2_safetensors(
    m: &OmpManifest,
    weights_path: &Path,
    expected_size: u64,
    expected_sha: &str,
    beam_width: usize,
) -> Result<LoadedV2Assets> {
    let raw =
        read_verified_bytes(weights_path, expected_size, expected_sha, "weights.safetensors")?;
    let st = SafeTensorsFile::parse(&raw).context("解析 OMP v2.0 weights.safetensors 失败")?;
    let pool = Arc::new(HybridSpinPool::from_env_or_default());
    let num_shards = pool.num_threads();
    let ctx_spec_opt = m.context.as_ref();

    let (native_enc, native_dec, context_encoder, lm_head, context_null_k) =
        std::thread::scope(|scope| -> Result<_> {
            let enc_handle = scope.spawn(|| {
                NativeEncoder::from_safetensors(
                    &st,
                    &m.config,
                    m.encoder_engram.as_ref(),
                    ctx_spec_opt,
                    num_shards,
                )
            });
            let dec_handle = scope.spawn(|| {
                NativeDecoder::from_safetensors(
                    &st,
                    &m.config,
                    &m.engram,
                    ctx_spec_opt,
                    beam_width,
                    num_shards,
                )
            });
            let ctx_res: Option<Box<dyn ContextEncoderBackend>> =
                if let Some(ctx_spec) = ctx_spec_opt {
                    let native_ctx = NativeContextEncoder::from_safetensors(
                        &st,
                        ctx_spec,
                        m.config.hidden,
                        m.config.heads,
                        m.config.rope_base,
                        m.config.norm_eps,
                        num_shards,
                    )?;
                    Some(Box::new(NativeContextBackend {
                        pool: Arc::clone(&pool),
                        engine: Box::new(native_ctx),
                    }))
                } else {
                    None
                };

            let lm_w = st.get_f32("lm_head.weight", &[m.config.tokens, m.config.hidden])?;
            let lm_b = st.get_f32("lm_head.bias", &[m.config.tokens])?;
            let lm_head = LmHead {
                weights: lm_w,
                bias: lm_b,
            };

            let null_k = if let Some(ctx_spec) = ctx_spec_opt {
                let total_layers = ctx_spec.enc_ctx_layers.len() + ctx_spec.dec_ctx_layers.len();
                let hd = m.config.hidden / m.config.heads;
                let nk = st.get_f32("ctx_cenc.null_k", &[total_layers, m.config.heads, hd])?;
                ensure!(
                    nk.len() == total_layers * m.config.heads * hd,
                    "OMP v2.0 ctx_cenc.null_k 元素数不匹配"
                );
                Some(nk)
            } else {
                None
            };

            let native_enc = enc_handle
                .join()
                .map_err(|_| anyhow::anyhow!("OMP v2.0 编码器并行加载线程异常中止"))??;
            let native_dec = dec_handle
                .join()
                .map_err(|_| anyhow::anyhow!("OMP v2.0 解码器并行加载线程异常中止"))??;
            Ok((native_enc, native_dec, ctx_res, lm_head, null_k))
        })?;

    let head_dim = m.config.hidden / m.config.heads;
    let enc_out = NativeEncoderOutput::new(
        m.config.decoder_layers,
        m.config.max_length,
        m.config.hidden,
    );
    let dec_cache = NativeDecoderCache::new(
        m.config.decoder_layers,
        beam_width,
        m.config.heads,
        m.config.max_length + 1,
        head_dim,
    );

    Ok(LoadedV2Assets {
        backends: LoadedBackends {
            seq2seq: Box::new(NativeSeq2SeqBackend {
                pool,
                encoder: Box::new(native_enc),
                decoder: Box::new(native_dec),
                enc_out,
                dec_cache,
                hidden_out: Vec::with_capacity(beam_width * m.config.hidden),
                hidden: m.config.hidden,
            }),
            context_encoder,
        },
        lm_head,
        context_null_k,
    })
}
