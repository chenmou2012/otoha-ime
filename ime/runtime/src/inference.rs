use crate::protocol::Hypothesis;
use anyhow::{Context, Result, ensure};
use ort::{
    session::{Session, SessionInputValue},
    value::{Tensor, TensorRef},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Instant,
};

/// 已加载或探测到的 ONNX Runtime 动态库元信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrtLoadedInfo {
    pub path: String,
    pub version: String,
}

static ORT_INITIALIZED: OnceLock<OrtLoadedInfo> = OnceLock::new();

/// 返回当前进程已初始化的 ONNX Runtime 动态库路径与版本（尚未加载模型时返回 `None`）。
pub fn loaded_ort_info() -> Option<OrtLoadedInfo> {
    ORT_INITIALIZED.get().cloned()
}

/// 生成跨平台 ONNX Runtime 动态库候选搜索列表。
///
/// 优先级：显式 `ORT_DYLIB_PATH` → 可执行文件同目录 → 系统标准库路径 → 动态链接器默认搜索名。
pub fn ort_dylib_candidates(
    env_override: Option<PathBuf>,
    exe_dir: Option<&Path>,
) -> Vec<PathBuf> {
    if let Some(p) = env_override
        && !p.as_os_str().is_empty()
    {
        return vec![p];
    }
    let mut out = Vec::new();
    if let Some(dir) = exe_dir {
        #[cfg(windows)]
        {
            out.push(dir.join("onnxruntime.dll"));
        }
        #[cfg(target_os = "macos")]
        {
            out.push(dir.join("libonnxruntime.1.24.4.dylib"));
            out.push(dir.join("libonnxruntime.dylib"));
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            out.push(dir.join("libonnxruntime.so.1.24.4"));
            out.push(dir.join("libonnxruntime.so.1"));
            out.push(dir.join("libonnxruntime.so"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        out.push(PathBuf::from("/opt/homebrew/lib/libonnxruntime.dylib"));
        out.push(PathBuf::from("/usr/local/lib/libonnxruntime.dylib"));
        out.push(PathBuf::from("libonnxruntime.dylib"));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        out.push(PathBuf::from("/usr/lib/libonnxruntime.so"));
        out.push(PathBuf::from("/usr/lib/libonnxruntime.so.1"));
        out.push(PathBuf::from("/usr/lib64/libonnxruntime.so"));
        out.push(PathBuf::from("/usr/lib64/libonnxruntime.so.1"));
        out.push(PathBuf::from("/usr/lib/x86_64-linux-gnu/libonnxruntime.so"));
        out.push(PathBuf::from("/usr/lib/aarch64-linux-gnu/libonnxruntime.so"));
        out.push(PathBuf::from("/usr/local/lib/libonnxruntime.so"));
        out.push(PathBuf::from("libonnxruntime.so"));
    }
    #[cfg(windows)]
    {
        out.push(PathBuf::from("onnxruntime.dll"));
    }
    out
}

/// 预检单个动态库候选，要求支持 ONNX Runtime C API 版本 >= 24。
fn preflight_ort_candidate(candidate: &Path, require_file: bool) -> Result<OrtLoadedInfo> {
    let has_dir = candidate.components().count() > 1;
    if (require_file || has_dir) && !candidate.is_file() {
        anyhow::bail!("动态库文件不存在：{}", candidate.display());
    }
    let lib = unsafe { libloading::Library::new(candidate) }
        .with_context(|| format!("无法加载 ONNX Runtime 动态库：{}", candidate.display()))?;
    let version_str = unsafe {
        let get_base: libloading::Symbol<
            unsafe extern "system" fn() -> *const ort::sys::OrtApiBase,
        > = lib
            .get(b"OrtGetApiBase")
            .context("动态库缺少 OrtGetApiBase 导出符号")?;
        let base = get_base();
        ensure!(!base.is_null(), "OrtGetApiBase 返回空指针");
        let version = ((*base).GetVersionString)();
        ensure!(!version.is_null(), "缺少 ONNX Runtime 版本字符串");
        let ver = std::ffi::CStr::from_ptr(version)
            .to_string_lossy()
            .into_owned();
        ensure!(!ver.is_empty(), "ONNX Runtime 版本字符串为空");
        ensure!(
            !((*base).GetApi)(24).is_null(),
            "ONNX Runtime {} 不支持 API 24（需要 1.24+）",
            ver
        );
        ver
    };
    Ok(OrtLoadedInfo {
        path: candidate.display().to_string(),
        version: version_str,
    })
}

/// 探测当前环境中可用的 ONNX Runtime 动态库信息（已初始化时直接复用缓存）。
pub fn probe_ort_info() -> Result<OrtLoadedInfo> {
    if let Some(info) = loaded_ort_info() {
        return Ok(info);
    }
    let env_override = std::env::var_os("ORT_DYLIB_PATH")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from);
    let explicit = env_override.is_some();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let candidates = ort_dylib_candidates(env_override, exe_dir.as_deref());
    let mut last_err = anyhow::anyhow!("未配置任何 ONNX Runtime 候选路径");
    for cand in candidates {
        match preflight_ort_candidate(&cand, explicit) {
            Ok(info) => return Ok(info),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

fn ensure_ort_initialized() -> Result<()> {
    if ORT_INITIALIZED.get().is_some() {
        return Ok(());
    }
    let info = probe_ort_info().context(
        "未找到兼容的 ONNX Runtime 动态库（需要 API >= 24）；请安装系统 onnxruntime 包或设置 ORT_DYLIB_PATH",
    )?;
    ort::init_from(&info.path)?.commit();
    let _ = ORT_INITIALIZED.set(info);
    Ok(())
}

const DEFAULT_BEAM_WIDTH: usize = 5;

fn configured_beam_width() -> usize {
    std::env::var("OTOHA_BEAM_WIDTH")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .map(|w| w.clamp(1, 16))
        .unwrap_or(DEFAULT_BEAM_WIDTH)
}

#[derive(Deserialize)]
pub struct Config {
    pub decoder_layers: usize,
    pub hidden: usize,
    pub heads: usize,
    pub max_length: usize,
    pub tokens: usize,
    #[serde(default)]
    pub engram_mode: String,
    pub engram_max_ngram: usize,
    pub engram_heads: usize,
    pub pinyin_constrained_loss: bool,
}
#[derive(Deserialize)]
pub struct Engram {
    #[serde(default)]
    pub mode: String,
    pub bucket_sizes: Vec<i64>,
    pub offsets: Vec<i64>,
    pub coefficients: Vec<Vec<i64>>,
}
#[derive(Deserialize)]
pub struct EncoderEngram {
    pub windows: Vec<Vec<isize>>,
    pub heads: usize,
    pub syllables: usize,
    pub bucket_sizes: Vec<i64>,
    pub offsets: Vec<i64>,
    pub coefficients: Vec<Vec<i64>>,
}
#[derive(Deserialize)]
pub struct Manifest {
    pub format_version: u32,
    pub checkpoint_sha256: String,
    #[serde(default)]
    pub step: u64,
    pub config: Config,
    pub tokens: Vec<String>,
    pub syllables: Vec<String>,
    pub legal: HashMap<String, Vec<usize>>,
    pub engram: Engram,
    #[serde(default)]
    pub encoder_engram: Option<EncoderEngram>,
    pub files: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub path: String,
    pub format_version: u32,
    pub checkpoint_sha256: String,
    pub step: u64,
    pub size_bytes: u64,
    pub active: bool,
    pub valid: bool,
}

struct LmHead {
    weights: Vec<f32>, // [tokens * hidden], row-major
    bias: Vec<f32>,    // [tokens]
}

struct Scratch {
    ids: Vec<i64>,
    enc_hash_ids: Vec<i64>,
    aligned_b1: Vec<f32>,
    aligned_bw: Vec<f32>,
    cross_b1: Vec<Vec<f32>>,
    cross_bw: Vec<Vec<f32>>,
    cache: Vec<Vec<f32>>,
    allowed: Vec<bool>,
    x_buf: Vec<f32>,
    token_i64: Vec<i64>,
    pointer_i64: Vec<i64>,
    hash_ids: Vec<i64>,
    cand_logits: Vec<f32>,
    next_cands: Vec<(f32, usize, usize)>,
}

impl Scratch {
    fn new(
        beam_width: usize,
        decoder_layers: usize,
        max_length: usize,
        hidden: usize,
        engram_cols: usize,
        enc_engram_cols: usize,
    ) -> Self {
        let kv_count = 2 * decoder_layers;
        Self {
            ids: Vec::with_capacity(max_length),
            enc_hash_ids: Vec::with_capacity(max_length * enc_engram_cols),
            aligned_b1: Vec::with_capacity((max_length + 1) * hidden),
            aligned_bw: Vec::with_capacity(beam_width * (max_length + 1) * hidden),
            cross_b1: (0..kv_count)
                .map(|_| Vec::with_capacity(max_length * hidden))
                .collect(),
            cross_bw: (0..kv_count)
                .map(|_| Vec::with_capacity(beam_width * max_length * hidden))
                .collect(),
            cache: (0..kv_count)
                .map(|_| Vec::with_capacity(beam_width * max_length * hidden))
                .collect(),
            allowed: vec![true; beam_width * max_length],
            x_buf: Vec::with_capacity(beam_width * hidden),
            token_i64: Vec::with_capacity(beam_width),
            pointer_i64: Vec::with_capacity(beam_width),
            hash_ids: Vec::with_capacity(beam_width * engram_cols),
            cand_logits: Vec::with_capacity(256),
            next_cands: Vec::with_capacity(beam_width * 128),
        }
    }
}

/// 单次神经推理的输出（含候选序列与 E05-M9 自适应剪枝遥测计数）。
#[derive(Debug, Clone)]
pub struct PredictOutput {
    pub hypotheses: Vec<Hypothesis>,
    pub beam_steps_total: u64,
    pub beam_steps_pruned: u64,
}

pub struct Model {
    encoder: Session,
    decoder: Session,
    pub manifest: Manifest,
    beam_width: usize,
    beam_prune_gap: f32,
    syllables: HashMap<String, i64>,
    token_ids: HashMap<String, usize>,
    legal_by_id: Vec<Vec<usize>>,
    cross_names: Vec<String>,
    past_names: Vec<String>,
    present_names: Vec<String>,
    lm_head: Option<LmHead>,
    scratch: Scratch,
}

#[inline]
fn dot_f32(a: &[f32], b: &[f32]) -> f32 {
    debug_assert_eq!(a.len(), b.len());
    let mut s0 = 0.0f32;
    let mut s1 = 0.0f32;
    let mut s2 = 0.0f32;
    let mut s3 = 0.0f32;
    let mut a_chunks = a.chunks_exact(4);
    let mut b_chunks = b.chunks_exact(4);
    for (ac, bc) in a_chunks.by_ref().zip(b_chunks.by_ref()) {
        s0 += ac[0] * bc[0];
        s1 += ac[1] * bc[1];
        s2 += ac[2] * bc[2];
        s3 += ac[3] * bc[3];
    }
    let mut sum = (s0 + s1) + (s2 + s3);
    for (&x, &y) in a_chunks.remainder().iter().zip(b_chunks.remainder()) {
        sum += x * y;
    }
    sum
}

#[inline]
fn hashes_into(
    history: &[usize],
    step: usize,
    token: usize,
    e: &Engram,
    max: usize,
    heads: usize,
    out: &mut Vec<i64>,
) {
    let prev_len = if step == 0 {
        0
    } else {
        1 + history.len().saturating_sub(1)
    };
    let lag = |i: usize| -> i64 {
        if i == 0 {
            token as i64
        } else if i <= prev_len {
            let idx = prev_len - i;
            if idx == 0 {
                1
            } else {
                history[idx - 1] as i64
            }
        } else {
            0
        }
    };
    let l0 = lag(0);
    for order in 2..=max {
        let row_offset = (order - 2) * heads;
        for h in 0..heads {
            let coeffs = &e.coefficients[h];
            let mut hash = l0 * coeffs[0];
            for i in 1..order {
                hash ^= lag(i) * coeffs[i];
            }
            let col = row_offset + h;
            out.push(hash.rem_euclid(e.bucket_sizes[col]) + e.offsets[col]);
        }
    }
}

#[inline]
fn dual_modal_hashes_into(
    history: &[usize],
    step: usize,
    token: usize,
    curr_syl: i64,
    e: &Engram,
    heads: usize,
    out: &mut Vec<i64>,
) {
    let lag0 = token as i64;
    let lag1 = if step == 0 {
        0i64
    } else if history.len() < 2 {
        1i64
    } else {
        history[history.len() - 2] as i64
    };
    for h in 0..heads {
        let coeffs = &e.coefficients[h];
        let hash = (lag0 * coeffs[0]) ^ (lag1 * coeffs[1]);
        out.push(hash.rem_euclid(e.bucket_sizes[h]) + e.offsets[h]);
    }
    for h in 0..heads {
        let coeffs = &e.coefficients[h];
        let hash = (lag0 * coeffs[0]) ^ (curr_syl * coeffs[1]);
        let col = heads + h;
        out.push(hash.rem_euclid(e.bucket_sizes[col]) + e.offsets[col]);
    }
}

#[inline]
fn encoder_hashes_into(ids: &[i64], ee: &EncoderEngram, out: &mut Vec<i64>) {
    out.clear();
    let len = ids.len() as isize;
    let bos = ee.syllables as i64;
    let eos = (ee.syllables + 1) as i64;
    for pos in 0..len {
        for (w_idx, window) in ee.windows.iter().enumerate() {
            for h in 0..ee.heads {
                let coeffs = &ee.coefficients[h];
                let mut hash = 0i64;
                for (lag_i, &lag) in window.iter().enumerate() {
                    let idx = pos + lag;
                    let tok = if idx < 0 {
                        bos
                    } else if idx >= len {
                        eos
                    } else {
                        ids[idx as usize]
                    };
                    let term = tok * coeffs[lag_i];
                    hash = if lag_i == 0 { term } else { hash ^ term };
                }
                let col = w_idx * ee.heads + h;
                out.push(hash.rem_euclid(ee.bucket_sizes[col]) + ee.offsets[col]);
            }
        }
    }
}

pub fn hashes(history: &[usize], token: usize, e: &Engram, max: usize, heads: usize) -> Vec<i64> {
    let lag = |i: usize| -> i64 {
        if i == 0 {
            token as i64
        } else if i <= history.len() {
            history[history.len() - i] as i64
        } else {
            0
        }
    };
    let l0 = lag(0);
    let mut result = Vec::with_capacity((max - 1) * heads);
    for order in 2..=max {
        let row_offset = (order - 2) * heads;
        for h in 0..heads {
            let coeffs = &e.coefficients[h];
            let mut hash = l0 * coeffs[0];
            for i in 1..order {
                hash ^= lag(i) * coeffs[i];
            }
            let col = row_offset + h;
            result.push(hash.rem_euclid(e.bucket_sizes[col]) + e.offsets[col]);
        }
    }
    result
}

fn broadcast_rows(src: &[f32], width: usize, dst: &mut Vec<f32>) {
    dst.clear();
    dst.reserve(src.len() * width);
    for _ in 0..width {
        dst.extend_from_slice(src);
    }
}

fn gather_rows(src: &[f32], row_stride: usize, parents: &[usize], dst: &mut Vec<f32>) {
    dst.clear();
    dst.reserve(row_stride * parents.len());
    for &p in parents {
        let off = p * row_stride;
        dst.extend_from_slice(&src[off..off + row_stride]);
    }
}

fn load_lm_head(path: &Path, expected_sha: &str, tokens: usize, hidden: usize) -> Result<LmHead> {
    let bytes = fs::read(path)?;
    let hash = format!("{:x}", Sha256::digest(&bytes));
    ensure!(hash == expected_sha, "model checksum mismatch: lm_head.bin");
    let expected_floats = tokens * hidden + tokens;
    ensure!(
        bytes.len() == expected_floats * 4,
        "lm_head.bin size mismatch"
    );
    let w_bytes = tokens * hidden * 4;
    let weights: Vec<f32> = bytes[..w_bytes]
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    let bias: Vec<f32> = bytes[w_bytes..]
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    Ok(LmHead { weights, bias })
}

impl Model {
    pub fn load(dir: &Path) -> Result<Self> {
        ensure!(dir.join("COMPLETE").is_file(), "incomplete model pack");
        let manifest_bytes = fs::read(dir.join("manifest.json"))?;
        let expected = format!("manifest_sha256={:x}", Sha256::digest(&manifest_bytes));
        ensure!(
            fs::read_to_string(dir.join("COMPLETE"))?
                .lines()
                .any(|l| l == expected),
            "manifest checksum mismatch"
        );
        let m: Manifest = serde_json::from_slice(&manifest_bytes)?;
        ensure!(
            (m.format_version == 1 || m.format_version == 2)
                && m.config.tokens == m.tokens.len()
                && m.config.pinyin_constrained_loss,
            "unsupported model format"
        );
        ensure!(
            matches!(m.engram.mode.as_str(), "" | "hanzi" | "dual_modal")
                && matches!(m.config.engram_mode.as_str(), "" | "hanzi" | "dual_modal"),
            "unknown Engram mode"
        );
        let is_dual_modal =
            m.engram.mode == "dual_modal" || m.config.engram_mode == "dual_modal";
        ensure!(
            m.format_version == 2 || (!is_dual_modal && m.encoder_engram.is_none()),
            "dual-modal or encoder Engram requires format_version 2"
        );
        let expected_dec_cols = if is_dual_modal {
            2 * m.config.engram_heads
        } else {
            (m.config.engram_max_ngram - 1) * m.config.engram_heads
        };
        let min_dec_coeff_len = if is_dual_modal {
            2
        } else {
            m.config.engram_max_ngram
        };
        ensure!(
            m.config.tokens == 8004
                && (is_dual_modal
                    || (m.config.engram_max_ngram >= 2 && m.config.engram_max_ngram <= 8))
                && m.config.engram_heads > 0
                && m.config.hidden > 0
                && m.config.heads > 0
                && m.config.hidden % m.config.heads == 0
                && m.config.decoder_layers > 0
                && m.config.max_length == 64
                && m.engram.bucket_sizes.len() == expected_dec_cols,
            "vocabulary or Engram mismatch"
        );
        ensure!(
            m.engram.offsets.len() == m.engram.bucket_sizes.len()
                && m.engram.bucket_sizes.iter().all(|&n| n > 0)
                && m.engram.offsets.iter().all(|&n| n >= 0)
                && m.engram.coefficients.len() == m.config.engram_heads
                && m.engram.coefficients.iter().all(|v| {
                    v.len() >= min_dec_coeff_len
                        && v.iter().all(|&n| n >= 0 && n < i64::MAX / 8004)
                }),
            "invalid Engram hash contract"
        );
        if let Some(ee) = m.encoder_engram.as_ref() {
            let max_syl = (ee.syllables as i64) + 2;
            let max_win = ee.windows.iter().map(|w| w.len()).max().unwrap_or(0);
            ensure!(
                !ee.windows.is_empty()
                    && ee.windows.iter().all(|w| !w.is_empty())
                    && ee.heads > 0
                    && ee.syllables == m.syllables.len()
                    && ee.bucket_sizes.len() == ee.windows.len() * ee.heads
                    && ee.offsets.len() == ee.bucket_sizes.len()
                    && ee.bucket_sizes.iter().all(|&n| n > 0)
                    && ee.offsets.iter().all(|&n| n >= 0)
                    && ee.coefficients.len() == ee.heads
                    && ee.coefficients.iter().all(|v| {
                        v.len() >= max_win
                            && v.iter().all(|&n| n >= 0 && n < i64::MAX / max_syl)
                    }),
                "invalid Encoder Engram hash contract"
            );
        }
        ensure!(
            m.tokens[..4] == ["[PAD]", "[BOS]", "[EOS]", "[UNK]"]
                || m.tokens[..4] == ["<pad>", "<bos>", "<eos>", "<unk>"],
            "special token IDs mismatch"
        );
        ensure!(
            m.legal
                .values()
                .all(|v| !v.is_empty() && v.iter().all(|&t| t >= 4 && t < m.tokens.len())),
            "invalid legal character mapping"
        );
        for name in ["encoder.onnx", "decoder.onnx"] {
            let hash = format!("{:x}", Sha256::digest(fs::read(dir.join(name))?));
            ensure!(
                m.files.get(name) == Some(&hash),
                "model checksum mismatch: {name}"
            );
        }
        let lm_head = if m.format_version == 2 {
            let expected_sha = m
                .files
                .get("lm_head.bin")
                .context("missing lm_head.bin checksum in v2 manifest")?;
            Some(load_lm_head(
                &dir.join("lm_head.bin"),
                expected_sha,
                m.config.tokens,
                m.config.hidden,
            )?)
        } else {
            None
        };
        // 在调用 ort 全局初始化之前先预检动态库，避免缺失或不兼容动态库时触发递归初始化异常。
        ensure_ort_initialized()?;
        let make = |name: &str| -> Result<Session> {
            Ok(Session::builder()?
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
                .commit_from_file(dir.join(name))?)
        };
        let encoder = make("encoder.onnx")?;
        let decoder = make("decoder.onnx")?;
        let mut cross_names = Vec::with_capacity(2 * m.config.decoder_layers);
        let mut past_names = Vec::with_capacity(2 * m.config.decoder_layers);
        let mut present_names = Vec::with_capacity(2 * m.config.decoder_layers);
        let (mut enc_outputs, mut dec_inputs, mut dec_outputs) = if m.format_version == 2 {
            (
                vec!["aligned_proj".to_owned()],
                vec!["x".to_owned(), "pointer".to_owned(), "hashes".to_owned()],
                vec!["hidden".to_owned()],
            )
        } else {
            (
                vec!["aligned".to_owned(), "allowed".to_owned()],
                vec![
                    "token".to_owned(),
                    "pointer".to_owned(),
                    "hashes".to_owned(),
                    "aligned".to_owned(),
                    "allowed".to_owned(),
                ],
                vec!["logits".to_owned()],
            )
        };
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
                .collect::<std::collections::BTreeSet<_>>()
        };
        let expected_enc_inputs: std::collections::BTreeSet<String> =
            if m.encoder_engram.is_some() {
                ["source".to_owned(), "encoder_hashes".to_owned()]
                    .into_iter()
                    .collect()
            } else {
                ["source".to_owned()].into_iter().collect()
            };
        ensure!(
            names(encoder.inputs()) == expected_enc_inputs
                && names(encoder.outputs()) == enc_outputs.into_iter().collect()
                && names(decoder.inputs()) == dec_inputs.into_iter().collect()
                && names(decoder.outputs()) == dec_outputs.into_iter().collect(),
            "ONNX graph interface mismatch"
        );
        let syllables: HashMap<String, i64> = m
            .syllables
            .iter()
            .enumerate()
            .map(|(i, s)| (s.clone(), i as i64))
            .collect();
        let token_ids: HashMap<String, usize> = m
            .tokens
            .iter()
            .enumerate()
            .skip(4)
            .map(|(i, t)| (t.clone(), i))
            .collect();
        let mut legal_by_id = vec![Vec::new(); m.syllables.len()];
        for (k, v) in &m.legal {
            if let Ok(id) = k.parse::<usize>()
                && id < legal_by_id.len()
            {
                legal_by_id[id] = v.clone();
            }
        }
        let beam_width = configured_beam_width();
        let enc_engram_cols = m
            .encoder_engram
            .as_ref()
            .map(|ee| ee.bucket_sizes.len())
            .unwrap_or(0);
        let scratch = Scratch::new(
            beam_width,
            m.config.decoder_layers,
            m.config.max_length,
            m.config.hidden,
            m.engram.bucket_sizes.len(),
            enc_engram_cols,
        );
        Ok(Self {
            encoder,
            decoder,
            manifest: m,
            beam_width,
            beam_prune_gap: 5.5,
            syllables,
            token_ids,
            legal_by_id,
            cross_names,
            past_names,
            present_names,
            lm_head,
            scratch,
        })
    }

    pub fn predict(
        &mut self,
        py: &[String],
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<Hypothesis>> {
        self.predict_with_prefix(py, None, cancelled)
    }

    pub fn predict_with_prefix(
        &mut self,
        py: &[String],
        prefix: Option<&str>,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<Hypothesis>> {
        Ok(self
            .predict_with_options(py, None, prefix, cancelled)?
            .hypotheses)
    }

    /// 完整推理入口：支持模糊音并集汉字掩码、前缀条件解码与 E05-M9 自适应 Beam 剪枝。
    pub fn predict_with_options(
        &mut self,
        py: &[String],
        fuzzy_alts: Option<&[Vec<String>]>,
        prefix: Option<&str>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<PredictOutput> {
        let c = &self.manifest.config;
        let seq_len = py.len();
        ensure!(
            seq_len > 0 && seq_len <= c.max_length,
            "不支持的音节序列长度"
        );
        let mut prefix_tokens: Vec<usize> = Vec::new();
        if let Some(pref) = prefix {
            let mut buf = [0u8; 4];
            for ch in pref.chars() {
                let s = ch.encode_utf8(&mut buf);
                let tid = self
                    .token_ids
                    .get(s)
                    .copied()
                    .context("前缀汉字不在模型词表中")?;
                prefix_tokens.push(tid);
            }
            ensure!(
                !prefix_tokens.is_empty() && prefix_tokens.len() < seq_len,
                "前缀长度非法"
            );
        }
        self.scratch.ids.clear();
        for s in py {
            let id = self
                .syllables
                .get(s)
                .copied()
                .context("存在模型未知的拼音音节")?;
            let uid = id as usize;
            ensure!(
                uid < self.legal_by_id.len() && !self.legal_by_id[uid].is_empty(),
                "音节无对应合法汉字"
            );
            self.scratch.ids.push(id);
        }

        // 若启用模糊音且部分位置存在等价音节，提前构造该位置的合法汉字并集表。
        let fuzzy_unions: Option<Vec<Option<Vec<usize>>>> = fuzzy_alts.map(|alts| {
            (0..seq_len)
                .map(|step| {
                    let group = alts.get(step)?;
                    if group.len() <= 1 {
                        return None;
                    }
                    let mut union: Vec<usize> = Vec::new();
                    for alt_syl in group {
                        if let Some(&sid) = self.syllables.get(alt_syl) {
                            let uid = sid as usize;
                            if uid < self.legal_by_id.len() {
                                union.extend_from_slice(&self.legal_by_id[uid]);
                            }
                        }
                    }
                    if union.is_empty() {
                        return None;
                    }
                    union.sort_unstable();
                    union.dedup();
                    Some(union)
                })
                .collect()
        });

        let is_v2 = self.lm_head.is_some();
        let kv_count = 2 * c.decoder_layers;
        let head_dim = c.hidden / c.heads;
        let hidden = c.hidden;
        let engram_cols = self.manifest.engram.bucket_sizes.len();

        let (aligned_len, cross_len) = {
            let src_view = TensorRef::from_array_view(([1usize, seq_len], &self.scratch.ids[..]))?;
            let result = if let Some(ee) = self.manifest.encoder_engram.as_ref() {
                encoder_hashes_into(&self.scratch.ids, ee, &mut self.scratch.enc_hash_ids);
                let enc_cols = ee.bucket_sizes.len();
                let hash_view = TensorRef::from_array_view((
                    [1usize, seq_len, enc_cols],
                    &self.scratch.enc_hash_ids[..],
                ))?;
                self.encoder.run(ort::inputs![
                    "source" => src_view,
                    "encoder_hashes" => hash_view,
                ])?
            } else {
                self.encoder.run(ort::inputs![src_view])?
            };
            let aligned_name = if is_v2 { "aligned_proj" } else { "aligned" };
            let (aligned_shape, aligned_data) = result[aligned_name].try_extract_tensor::<f32>()?;
            let aligned_len = aligned_shape[1] as usize;
            self.scratch.aligned_b1.clear();
            self.scratch.aligned_b1.extend_from_slice(aligned_data);
            let mut cross_len = seq_len;
            for (i, cname) in self.cross_names.iter().enumerate() {
                let (cs, cd) = result[cname.as_str()].try_extract_tensor::<f32>()?;
                cross_len = cs[2] as usize;
                self.scratch.cross_b1[i].clear();
                self.scratch.cross_b1[i].extend_from_slice(cd);
            }
            (aligned_len, cross_len)
        };

        let mut broadcast_width = 1usize;
        for buf in &mut self.scratch.cache {
            buf.clear();
        }
        let beam_width = self.beam_width;
        let prune_gap = self.beam_prune_gap;
        let mut beam_steps_total = 0u64;
        let mut beam_steps_pruned = 0u64;
        let mut histories: Vec<Vec<usize>> = vec![Vec::with_capacity(seq_len)];
        let mut next_histories: Vec<Vec<usize>> = Vec::with_capacity(beam_width);
        let mut scores = vec![0f32];
        let mut tokens = vec![1usize];
        let mut parents = Vec::with_capacity(beam_width);

        // 末尾 <eos> 步仅有一个合法目标，受限 log-softmax 恒为 0，可直接省略。
        for step in 0..seq_len {
            ensure!(!cancelled(), "cancelled or timed out");
            let width = tokens.len();
            if !is_v2 && width > 1 && broadcast_width != width {
                broadcast_rows(&self.scratch.aligned_b1, width, &mut self.scratch.aligned_bw);
                for i in 0..kv_count {
                    broadcast_rows(&self.scratch.cross_b1[i], width, &mut self.scratch.cross_bw[i]);
                }
                broadcast_width = width;
            }

            let is_dual_modal =
                self.manifest.engram.mode == "dual_modal" || c.engram_mode == "dual_modal";
            let curr_syl = self.scratch.ids[step];
            self.scratch.hash_ids.clear();
            for (h, &t) in histories.iter().zip(&tokens) {
                if is_dual_modal {
                    dual_modal_hashes_into(
                        h,
                        step,
                        t,
                        curr_syl,
                        &self.manifest.engram,
                        c.engram_heads,
                        &mut self.scratch.hash_ids,
                    );
                } else {
                    hashes_into(
                        h,
                        step,
                        t,
                        &self.manifest.engram,
                        c.engram_max_ngram,
                        c.engram_heads,
                        &mut self.scratch.hash_ids,
                    );
                }
            }

            let pointer_scalar = [step as i64];
            let mut inputs: Vec<(Cow<'_, str>, SessionInputValue<'_>)> =
                Vec::with_capacity(5 + 2 * kv_count);

            if let Some(lm) = self.lm_head.as_ref() {
                let aligned_step = &self.scratch.aligned_b1[step * hidden..(step + 1) * hidden];
                self.scratch.x_buf.clear();
                self.scratch.x_buf.reserve(width * hidden);
                for &t in &tokens {
                    let tok_emb = &lm.weights[t * hidden..(t + 1) * hidden];
                    for k in 0..hidden {
                        self.scratch.x_buf.push(tok_emb[k] + aligned_step[k]);
                    }
                }
                inputs.push((
                    Cow::Borrowed("x"),
                    TensorRef::from_array_view(([width, 1, hidden], &self.scratch.x_buf[..]))?
                        .into(),
                ));
                inputs.push((
                    Cow::Borrowed("pointer"),
                    TensorRef::from_array_view(([1usize, 1], &pointer_scalar[..]))?.into(),
                ));
                inputs.push((
                    Cow::Borrowed("hashes"),
                    TensorRef::from_array_view((
                        [width, 1, engram_cols],
                        &self.scratch.hash_ids[..],
                    ))?
                    .into(),
                ));
                for i in 0..kv_count {
                    inputs.push((
                        Cow::Borrowed(self.cross_names[i].as_str()),
                        TensorRef::from_array_view((
                            [1usize, c.heads, cross_len, head_dim],
                            &self.scratch.cross_b1[i][..],
                        ))?
                        .into(),
                    ));
                    let past_val: SessionInputValue<'_> = if step == 0 {
                        Tensor::<f32>::new(
                            &ort::memory::Allocator::default(),
                            [width as i64, c.heads as i64, 0, head_dim as i64],
                        )?
                        .into()
                    } else {
                        TensorRef::from_array_view((
                            [width, c.heads, step, head_dim],
                            &self.scratch.cache[i][..],
                        ))?
                        .into()
                    };
                    inputs.push((Cow::Borrowed(self.past_names[i].as_str()), past_val));
                }
            } else {
                self.scratch.token_i64.clear();
                self.scratch.pointer_i64.clear();
                for &t in &tokens {
                    self.scratch.token_i64.push(t as i64);
                    self.scratch.pointer_i64.push(step as i64);
                }
                let aligned_slice: &[f32] = if width == 1 {
                    &self.scratch.aligned_b1
                } else {
                    &self.scratch.aligned_bw
                };
                let cross_slices: &[Vec<f32>] = if width == 1 {
                    &self.scratch.cross_b1
                } else {
                    &self.scratch.cross_bw
                };
                inputs.push((
                    Cow::Borrowed("token"),
                    TensorRef::from_array_view(([width, 1], &self.scratch.token_i64[..]))?.into(),
                ));
                inputs.push((
                    Cow::Borrowed("pointer"),
                    TensorRef::from_array_view(([width, 1], &self.scratch.pointer_i64[..]))?
                        .into(),
                ));
                inputs.push((
                    Cow::Borrowed("hashes"),
                    TensorRef::from_array_view((
                        [width, 1, engram_cols],
                        &self.scratch.hash_ids[..],
                    ))?
                    .into(),
                ));
                inputs.push((
                    Cow::Borrowed("aligned"),
                    TensorRef::from_array_view(([width, aligned_len, hidden], aligned_slice))?
                        .into(),
                ));
                inputs.push((
                    Cow::Borrowed("allowed"),
                    TensorRef::from_array_view((
                        [width, 1, 1, seq_len],
                        &self.scratch.allowed[..width * seq_len],
                    ))?
                    .into(),
                ));
                for i in 0..kv_count {
                    inputs.push((
                        Cow::Borrowed(self.cross_names[i].as_str()),
                        TensorRef::from_array_view((
                            [width, c.heads, cross_len, head_dim],
                            &cross_slices[i][..],
                        ))?
                        .into(),
                    ));
                    let past_val: SessionInputValue<'_> = if step == 0 {
                        Tensor::<f32>::new(
                            &ort::memory::Allocator::default(),
                            [width as i64, c.heads as i64, 0, head_dim as i64],
                        )?
                        .into()
                    } else {
                        TensorRef::from_array_view((
                            [width, c.heads, step, head_dim],
                            &self.scratch.cache[i][..],
                        ))?
                        .into()
                    };
                    inputs.push((Cow::Borrowed(self.past_names[i].as_str()), past_val));
                }
            }

            let result = self.decoder.run(inputs)?;
            if step < prefix_tokens.len() {
                let forced = prefix_tokens[step];
                parents.clear();
                parents.push(0);
                scores.clear();
                scores.push(0f32);
                tokens.clear();
                tokens.push(forced);
                histories[0].push(forced);
            } else {
                let candidates: &[usize] = fuzzy_unions
                    .as_ref()
                    .and_then(|u| u[step].as_deref())
                    .unwrap_or(&self.legal_by_id[self.scratch.ids[step] as usize]);
                ensure!(!candidates.is_empty(), "当前音节无合法汉字候选");

                self.scratch.next_cands.clear();
                self.scratch.next_cands.reserve(width * candidates.len());
                if let Some(lm) = self.lm_head.as_ref() {
                    let (_, hidden_out) = result["hidden"].try_extract_tensor::<f32>()?;
                    for (parent, &parent_score) in scores.iter().enumerate() {
                        let h_row = &hidden_out[parent * hidden..(parent + 1) * hidden];
                        self.scratch.cand_logits.clear();
                        self.scratch.cand_logits.reserve(candidates.len());
                        let mut max_v = f32::NEG_INFINITY;
                        for &t in candidates {
                            let w_row = &lm.weights[t * hidden..(t + 1) * hidden];
                            let v = dot_f32(h_row, w_row) + lm.bias[t];
                            if v > max_v {
                                max_v = v;
                            }
                            self.scratch.cand_logits.push(v);
                        }
                        let mut sum_exp = 0f32;
                        for &v in &self.scratch.cand_logits {
                            sum_exp += (v - max_v).exp();
                        }
                        let z = sum_exp.ln() + max_v;
                        let base = parent_score - z;
                        for (&t, &v) in candidates.iter().zip(&self.scratch.cand_logits) {
                            self.scratch.next_cands.push((base + v, parent, t));
                        }
                    }
                } else {
                    let (_, logits) = result["logits"].try_extract_tensor::<f32>()?;
                    for (parent, &parent_score) in scores.iter().enumerate() {
                        let row = &logits[parent * c.tokens..(parent + 1) * c.tokens];
                        let mut max_v = f32::NEG_INFINITY;
                        for &t in candidates {
                            let v = row[t];
                            if v > max_v {
                                max_v = v;
                            }
                        }
                        let mut sum_exp = 0f32;
                        for &t in candidates {
                            sum_exp += (row[t] - max_v).exp();
                        }
                        let z = sum_exp.ln() + max_v;
                        let base = parent_score - z;
                        for &t in candidates {
                            self.scratch.next_cands.push((base + row[t], parent, t));
                        }
                    }
                }

                let cmp = |a: &(f32, usize, usize), b: &(f32, usize, usize)| {
                    b.0.total_cmp(&a.0)
                        .then_with(|| a.1.cmp(&b.1))
                        .then_with(|| a.2.cmp(&b.2))
                };
                let keep = self.scratch.next_cands.len().min(beam_width);
                if self.scratch.next_cands.len() > keep {
                    self.scratch.next_cands.select_nth_unstable_by(keep - 1, cmp);
                    self.scratch.next_cands.truncate(keep);
                }
                self.scratch.next_cands.sort_unstable_by(cmp);

                // E05-M9 自适应 Beam 剪枝：非末步时裁掉落后最高分超过阈值的死路径，零损省算力。
                if step + 1 < seq_len {
                    let unpruned = self.scratch.next_cands.len();
                    beam_steps_total += unpruned as u64;
                    if prune_gap > 0.0 && unpruned > 1 {
                        let best_score = self.scratch.next_cands[0].0;
                        let floor = best_score - prune_gap;
                        let mut kept_n = 1usize;
                        while kept_n < unpruned && self.scratch.next_cands[kept_n].0 >= floor {
                            kept_n += 1;
                        }
                        beam_steps_pruned += (unpruned - kept_n) as u64;
                        self.scratch.next_cands.truncate(kept_n);
                    }
                }

                parents.clear();
                scores.clear();
                tokens.clear();
                next_histories.clear();
                for &(score, p, t) in &self.scratch.next_cands {
                    parents.push(p);
                    scores.push(score);
                    tokens.push(t);
                    let mut h = Vec::with_capacity(seq_len);
                    h.extend_from_slice(&histories[p]);
                    h.push(t);
                    next_histories.push(h);
                }
                std::mem::swap(&mut histories, &mut next_histories);
            }

            if step + 1 < seq_len {
                let row_stride = c.heads * (step + 1) * head_dim;
                for (i, pname) in self.present_names.iter().enumerate() {
                    let (_, pdata) = result[pname.as_str()].try_extract_tensor::<f32>()?;
                    gather_rows(pdata, row_stride, &parents, &mut self.scratch.cache[i]);
                }
            }
        }

        let hypotheses = histories
            .iter()
            .zip(scores)
            .map(|(h, score)| Hypothesis {
                text: h
                    .iter()
                    .filter(|&&t| t >= 4)
                    .map(|&t| self.manifest.tokens[t].as_str())
                    .collect(),
                score,
                path_index: 0,
            })
            .collect();

        Ok(PredictOutput {
            hypotheses,
            beam_steps_total,
            beam_steps_pruned,
        })
    }

    pub fn beam_width(&self) -> usize {
        self.beam_width
    }

    pub fn beam_prune_gap(&self) -> f32 {
        self.beam_prune_gap
    }

    pub fn set_beam_prune_gap(&mut self, gap: f32) {
        self.beam_prune_gap = if gap.is_finite() {
            gap.clamp(0.0, 12.0)
        } else {
            5.5
        };
    }

    pub fn set_beam_width(&mut self, width: usize) {
        let clamped = width.clamp(1, 16);
        if clamped == self.beam_width {
            return;
        }
        self.beam_width = clamped;
        let c = &self.manifest.config;
        let enc_engram_cols = self
            .manifest
            .encoder_engram
            .as_ref()
            .map(|ee| ee.bucket_sizes.len())
            .unwrap_or(0);
        self.scratch = Scratch::new(
            clamped,
            c.decoder_layers,
            c.max_length,
            c.hidden,
            self.manifest.engram.bucket_sizes.len(),
            enc_engram_cols,
        );
    }

    pub fn timed(&mut self, py: &[String]) -> Result<(Vec<Hypothesis>, f64)> {
        let start = Instant::now();
        let h = self.predict(py, || false)?;
        Ok((h, start.elapsed().as_secs_f64() * 1000.))
    }
}

/// 按优先级枚举多个模型目录（通常为用户可写目录优先、系统只读目录兜底），同名模型仅保留最先发现的一份。
pub fn list_models_multi(dirs: &[PathBuf], active_id: &str, active_sha: &str) -> Vec<ModelInfo> {
    let mut out = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    for models_dir in dirs {
        let Ok(entries) = fs::read_dir(models_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(id) = path.file_name().and_then(|s| s.to_str()).map(ToOwned::to_owned) else {
                continue;
            };
            if id.starts_with('.') || seen_ids.contains(&id) {
                continue;
            }
            let complete = path.join("COMPLETE");
            let manifest_path = path.join("manifest.json");
            if !complete.is_file() || !manifest_path.is_file() {
                continue;
            }
            let Ok(bytes) = fs::read(&manifest_path) else {
                continue;
            };
            let Ok(m) = serde_json::from_slice::<Manifest>(&bytes) else {
                continue;
            };
            let size_bytes = fs::read_dir(&path)
                .map(|it| {
                    it.flatten()
                        .filter_map(|e| e.metadata().ok())
                        .filter(|md| md.is_file())
                        .map(|md| md.len())
                        .sum::<u64>()
                })
                .unwrap_or(0);
            let valid = m.format_version == 1 || m.format_version == 2;
            let active = (!active_id.is_empty() && id == active_id)
                || (active_id.is_empty()
                    && !active_sha.is_empty()
                    && m.checkpoint_sha256 == active_sha);
            seen_ids.insert(id.clone());
            out.push(ModelInfo {
                id,
                path: path.display().to_string(),
                format_version: m.format_version,
                checkpoint_sha256: m.checkpoint_sha256,
                step: m.step,
                size_bytes,
                active,
                valid,
            });
        }
    }
    out.sort_by(|a, b| b.active.cmp(&a.active).then_with(|| a.id.cmp(&b.id)));
    out
}

/// 枚举单个模型目录内的合法 Otoha 模型包。
pub fn list_models(models_dir: &Path, active_id: &str, active_sha: &str) -> Vec<ModelInfo> {
    list_models_multi(&[models_dir.to_path_buf()], active_id, active_sha)
}

/// 主路径对数概率低于该阈值时才触发 +1 音节拆分路径；等长切分路径始终参与评估。
pub const MULTIPATH_PRIMARY_SCORE_THRESHOLD: f32 = -0.20;

/// 跨切分路径比较时的额外音节对数先验惩罚，避免同分时把合法短词错误拆细。
pub const EXTRA_SYLLABLE_PENALTY: f32 = 0.15;
pub const ALT_EQUAL_LEN_TIEBREAK: f32 = 0.002;

pub fn merge_multi_path_hypotheses(
    path_results: Vec<(usize, usize, Vec<Hypothesis>)>,
    max_keep: usize,
) -> Vec<Hypothesis> {
    let Some(min_len) = path_results.iter().map(|&(_, len, _)| len).min() else {
        return Vec::new();
    };
    let mut best_by_text: HashMap<String, Hypothesis> = HashMap::new();
    for (path_idx, path_len, hyps) in path_results {
        let extra = path_len.saturating_sub(min_len) as f32;
        let penalty = extra * EXTRA_SYLLABLE_PENALTY
            + if path_idx > 0 && extra == 0.0 {
                ALT_EQUAL_LEN_TIEBREAK
            } else {
                0.0
            };
        for mut h in hyps {
            h.score -= penalty;
            h.path_index = path_idx;
            match best_by_text.get(&h.text) {
                Some(prev)
                    if prev.score > h.score
                        || (prev.score == h.score && prev.path_index <= h.path_index) => {}
                _ => {
                    best_by_text.insert(h.text.clone(), h);
                }
            }
        }
    }
    let mut merged: Vec<Hypothesis> = best_by_text.into_values().collect();
    merged.sort_unstable_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.path_index.cmp(&b.path_index))
            .then_with(|| a.text.cmp(&b.text))
    });
    merged.truncate(max_keep);
    merged
}
