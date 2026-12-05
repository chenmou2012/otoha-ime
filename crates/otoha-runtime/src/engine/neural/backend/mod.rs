//! 神经推理后端统一抽象层。
//!
//! 将底层计算实现（纯 Rust SIMD 原生后端、ONNX Runtime 后端）收敛到统一 Trait 之后，
//! 使上层束搜索（`beam.rs`）、上下文缓存状态机（`context.rs`）与模型装载器（`neural/mod.rs`）
//! 完全与具体推理框架解耦。
//!
//! 许可证：GPL-3.0-or-later

mod native;
mod ort;

pub use self::ort::{OrtLoadedInfo, loaded_ort_info, ort_dylib_candidates, probe_ort_info};

use crate::{engine::neural::scratch::LmHead, package::manifest::{ContextSpec, OmpManifest}};
use anyhow::{Context, Result, ensure};
use pulp::Arch;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

/// 神经推理后端选择策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendMode {
    /// 优先使用纯 Rust SIMD 原生后端，仅在不兼容模型包上自动回落至 ONNX Runtime。
    Auto,
    /// 强制使用纯 Rust SIMD 原生后端（不兼容时直接报错，不静默回退）。
    Native,
    /// 强制使用 ONNX Runtime 后端（作为数值参考或兼容性回退）。
    Ort,
}

impl BackendMode {
    /// 返回配置持久化与展示使用的规范名称。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Native => "native",
            Self::Ort => "ort",
        }
    }

    /// 解析配置字符串（未知值统一回落至 `Native`）。
    pub fn from_config_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ort" => Self::Ort,
            "auto" => Self::Auto,
            _ => Self::Native,
        }
    }
}

/// 解析环境变量 `OTOHA_BACKEND`（未设置或为空时返回 `None`）。
pub fn env_backend_override() -> Option<BackendMode> {
    let val = std::env::var("OTOHA_BACKEND").ok()?;
    let trimmed = val.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.as_str() {
        "native" => Some(BackendMode::Native),
        "ort" => Some(BackendMode::Ort),
        "auto" => Some(BackendMode::Auto),
        _ => None,
    }
}

/// 解析默认加载后端策略（优先尊重 `OTOHA_BACKEND`，缺省采用 `Auto` 优先原生并兼容旧模型包）。
pub fn configured_backend_mode() -> BackendMode {
    env_backend_override().unwrap_or(BackendMode::Auto)
}

/// 按「环境变量 `OTOHA_BACKEND` → 持久化配置 `inference_backend` → 默认 `Native`」解析生效后端模式。
pub fn resolve_backend_mode(config_backend: Option<&str>) -> BackendMode {
    if let Some(env_mode) = env_backend_override() {
        return env_mode;
    }
    match config_backend {
        Some(raw) => BackendMode::from_config_str(raw),
        None => BackendMode::Native,
    }
}

/// Seq2Seq 编码器 + 自回归 KV-Cache 解码器统一抽象接口。
pub trait Seq2SeqBackend: Send {
    /// 当前激活后端的规范标识（`"native"` 或 `"ort"`）。
    fn name(&self) -> &'static str;

    /// 运行拼音编码器前向，并在后端内部缓存对齐投影与编码端跨注意力 KV。
    fn encode(
        &mut self,
        arch: Arch,
        source_ids: &[i64],
        encoder_hashes: &[i64],
        enc_ctx: Option<(&[Vec<f32>], usize)>,
    ) -> Result<()>;

    /// 读取最近一次 `encode` 产出的第 `step` 步对齐投影切片（长度为 `hidden`）。
    fn aligned_step(&self, step: usize, hidden: usize) -> &[f32];

    /// 通知后端进入单次整句推理突发窗（用于原生后端唤醒混合自旋多核池；ORT 后端为空操作）。
    fn begin_inference_burst(&mut self) {}

    /// 通知后端离开单次整句推理突发窗（工作线程在短尾窗后自动退回 0% CPU 休眠）。
    fn end_inference_burst(&mut self) {}

    /// 运行单步自回归解码，返回形状 `[width * hidden]` 的隐状态切片（`skip_hidden` 为真时返回空切片）。
    #[allow(clippy::too_many_arguments)]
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
    ) -> Result<&[f32]>;

    /// 按束搜索存活父索引重排解码器自注意力 KV 缓存。
    fn reorder_decode_cache(
        &mut self,
        parents: &[usize],
        prev_width: usize,
        next_step: usize,
        next_shared_prefix_len: usize,
    ) -> Result<()>;

    /// 束宽调整时确保后端内部缓存容量满足 `beam_width`。
    fn ensure_beam_capacity(&mut self, beam_width: usize);

    /// 隐私模式激活或热切换时立即擦除后端内部中间缓冲与解码缓存。
    fn clear_caches_zeroize(&mut self);
}

/// `context_v2` 增量因果前文编码器统一抽象接口。
pub trait ContextEncoderBackend: Send {
    /// 对新增前文片段执行一次增量编码，就地更新 `self_kv` 并写入新增的编码/解码跨注意力 KV。
    #[allow(clippy::too_many_arguments)]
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
    ) -> Result<()>;

    /// 物理清零后端内部临时工作缓冲区。
    fn clear_scratch_zeroize(&mut self);
}

/// 后端工厂所需的已校验部件路径与清单元数据。
pub(super) struct ContextAssetSpec<'a> {
    pub(super) spec: &'a ContextSpec,
    pub(super) path: &'a Path,
    pub(super) size_bytes: u64,
    pub(super) sha256: &'a str,
}

/// 神经后端装载请求（路径、体积与 SHA-256 均已通过清单安全校验）。
pub(super) struct BackendLoadRequest<'a> {
    pub(super) manifest: &'a OmpManifest,
    pub(super) encoder_path: &'a Path,
    pub(super) decoder_path: &'a Path,
    pub(super) context_asset: Option<ContextAssetSpec<'a>>,
    pub(super) beam_width: usize,
}

/// 统一装载产物：主干 Seq2Seq 后端与可选前文编码器后端。
pub(super) struct LoadedBackends {
    pub(super) seq2seq: Box<dyn Seq2SeqBackend>,
    pub(super) context_encoder: Option<Box<dyn ContextEncoderBackend>>,
}

/// OMP v2.0 单文件 SafeTensors 一次装载的全部原生资产。
pub(super) struct LoadedV2Assets {
    pub(super) backends: LoadedBackends,
    pub(super) lm_head: LmHead,
    pub(super) context_null_k: Option<Vec<f32>>,
}

/// 读取并严格校验单个模型部件文件的字节长度与 SHA-256 摘要。
pub(super) fn read_verified_bytes(
    path: &Path,
    expected_size: u64,
    expected_sha: &str,
    label: &str,
) -> Result<Vec<u8>> {
    let bytes =
        fs::read(path).with_context(|| format!("无法打开模型部件文件：{}", path.display()))?;
    ensure!(
        bytes.len() as u64 == expected_size,
        "{label} 文件体积校验失败：{}",
        path.display()
    );
    let hash = format!("{:x}", Sha256::digest(&bytes));
    ensure!(hash == expected_sha, "{label} SHA-256 校验失败：{}", path.display());
    Ok(bytes)
}

fn verify_onnx_files_for_ort(req: &BackendLoadRequest<'_>) -> Result<()> {
    let enc_spec = req
        .manifest
        .components
        .encoder
        .as_ref()
        .context("OMP v1.0 缺少 components.encoder")?;
    let dec_spec = req
        .manifest
        .components
        .decoder
        .as_ref()
        .context("OMP v1.0 缺少 components.decoder")?;
    let _ = read_verified_bytes(
        req.encoder_path,
        enc_spec.size_bytes,
        &enc_spec.sha256,
        "编码器",
    )?;
    let _ = read_verified_bytes(
        req.decoder_path,
        dec_spec.size_bytes,
        &dec_spec.sha256,
        "解码器",
    )?;
    if let Some(ctx) = req.context_asset.as_ref() {
        let _ = read_verified_bytes(ctx.path, ctx.size_bytes, ctx.sha256, "前文编码器")?;
    }
    Ok(())
}

/// 按 OMP v2.0 规范装载纯原生 SafeTensors 权重包（不依赖 ONNX Runtime）。
pub(super) fn load_v2_safetensors_pack(
    mode: BackendMode,
    manifest: &OmpManifest,
    weights_path: &Path,
    expected_size: u64,
    expected_sha: &str,
    beam_width: usize,
) -> Result<LoadedV2Assets> {
    ensure!(
        mode != BackendMode::Ort,
        "OMP v2.0 纯原生 SafeTensors 模型包不支持强制 OTOHA_BACKEND=ort，请切换至 native 或 auto 后端"
    );
    native::load_native_v2_safetensors(
        manifest,
        weights_path,
        expected_size,
        expected_sha,
        beam_width,
    )
}

/// 按指定策略装载主干与前文推理后端，返回 trait object 集合。
pub(super) fn load_backends(
    mode: BackendMode,
    req: &BackendLoadRequest<'_>,
) -> Result<LoadedBackends> {
    match mode {
        BackendMode::Native => native::load_native_backends(req),
        BackendMode::Auto => match native::load_native_backends(req) {
            Ok(backends) => Ok(backends),
            Err(_) => {
                // 不兼容原生后端的旧模型或 FP32 导出包先校验 SHA-256，再回落 ONNX Runtime。
                verify_onnx_files_for_ort(req)?;
                ort::load_ort_backends(req)
            }
        },
        BackendMode::Ort => {
            verify_onnx_files_for_ort(req)?;
            ort::load_ort_backends(req)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_mode_from_config_str_defaults_to_native() {
        assert_eq!(BackendMode::from_config_str("native"), BackendMode::Native);
        assert_eq!(BackendMode::from_config_str("NATIVE"), BackendMode::Native);
        assert_eq!(BackendMode::from_config_str("ort"), BackendMode::Ort);
        assert_eq!(BackendMode::from_config_str("Ort"), BackendMode::Ort);
        assert_eq!(BackendMode::from_config_str("auto"), BackendMode::Auto);
        assert_eq!(BackendMode::from_config_str(""), BackendMode::Native);
        assert_eq!(BackendMode::from_config_str("invalid"), BackendMode::Native);
    }
}
