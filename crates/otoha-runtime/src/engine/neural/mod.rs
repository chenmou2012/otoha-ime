//! Otoha 神经推理引擎：OMP v1.0 原子加载、ONNX Runtime 初始化、Engram 哈希与 Beam 搜索。
//!
//! 许可证：GPL-3.0-or-later

mod beam;
mod engram;
mod ort_loader;
mod scratch;

pub use crate::package::manifest::{
    EncoderEngramSpec as EncoderEngram, EngramSpec as Engram, ModelConfig as Config,
    OmpManifest as Manifest,
};
pub use beam::{BEAM_FUZZY_LEARNED_SPAN_PENALTY, BEAM_FUZZY_SUBST_PENALTY, Model};
pub use engram::{
    ALT_EQUAL_LEN_TIEBREAK, EXTRA_SYLLABLE_PENALTY, MULTIPATH_PRIMARY_SCORE_THRESHOLD, hashes,
    merge_multi_path_hypotheses, merge_multi_path_hypotheses_with_penalty,
};
pub use ort_loader::{OrtLoadedInfo, loaded_ort_info, ort_dylib_candidates, probe_ort_info};
pub use scratch::PredictOutput;

use crate::{
    engine::lexicon::Lexicon,
    package::{
        manifest::{
            LexiconPolicy, is_valid_sha256_hex, read_and_verify_manifest,
            validate_for_current_runtime, validate_safe_rel_path,
        },
        rules::LexiconRulesOverlay,
    },
};
use anyhow::{Context, Result, ensure};
use beam::configured_beam_width;
use ort::session::Session;
use ort_loader::ensure_ort_initialized;
use scratch::{LmHead, Scratch};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

/// 本地模型包列表展示与兼容性门禁摘要。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub path: String,
    pub spec_version: String,
    pub display_name: String,
    pub min_runtime_version: String,
    pub compatible: bool,
    pub incompatibility_reason: Option<String>,
    pub required_capabilities: Vec<String>,
    pub license: String,
    pub lexicon_sha256_prefix: String,
    pub format_version: u32,
    pub checkpoint_sha256: String,
    pub step: u64,
    pub size_bytes: u64,
    pub active: bool,
    pub valid: bool,
    /// 模型来源标识：`"user"`（用户可写目录）或 `"bundled"`（随安装包内置只读目录）。
    #[serde(default)]
    pub source: String,
    /// 是否位于随安装包内置的只读目录。
    #[serde(default)]
    pub read_only: bool,
}


/// 自包含 OMP v1.0 模型包加载产物：神经推理模型、内置 OLEX v1 词库、叠加规则与词库策略。
pub struct LoadedPack {
    pub model: Model,
    pub lexicon: Arc<Lexicon>,
    pub rules: LexiconRulesOverlay,
    pub policy: LexiconPolicy,
}


fn sha256_file_and_len(path: &Path) -> Result<(String, u64)> {
    let f = fs::File::open(path)
        .with_context(|| format!("无法打开模型部件文件：{}", path.display()))?;
    let mut reader = BufReader::with_capacity(64 * 1024, f);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((format!("{:x}", hasher.finalize()), total))
}

fn load_lm_head(
    path: &Path,
    expected_size: u64,
    expected_sha: &str,
    tokens: usize,
    hidden: usize,
) -> Result<LmHead> {
    let bytes =
        fs::read(path).with_context(|| format!("无法读取语言模型输出头：{}", path.display()))?;
    ensure!(
        bytes.len() as u64 == expected_size,
        "lm_head.bin 体积与清单不一致（预期 {} 字节，实际 {} 字节）",
        expected_size,
        bytes.len()
    );
    let hash = format!("{:x}", Sha256::digest(&bytes));
    ensure!(hash == expected_sha, "模型部件 SHA-256 校验失败：lm_head.bin");
    let expected_floats = tokens
        .checked_mul(hidden)
        .and_then(|v| v.checked_add(tokens))
        .context("lm_head 矩阵尺寸溢出")?;
    ensure!(
        bytes.len() == expected_floats * 4,
        "lm_head.bin 字节长度与矩阵维度不一致"
    );
    let w_bytes = tokens * hidden * 4;
    let weights: Vec<f32> = bytes[..w_bytes]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&c| f32::from_le_bytes(c))
        .collect();
    let bias: Vec<f32> = bytes[w_bytes..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&c| f32::from_le_bytes(c))
        .collect();
    Ok(LmHead { weights, bias })
}

impl LoadedPack {
    /// 严格按 OMP v1.0 规范校验并原子加载自包含模型包（3 神经部件 + 内嵌 OLEX v1 词库 + 叠加规则）。
    pub fn load(dir: &Path) -> Result<Self> {
        // 1. 校验 COMPLETE 锚点与 OMP v1.0 清单并执行运行时版本/能力门禁。
        let m = read_and_verify_manifest(dir)?;
        let compat = validate_for_current_runtime(&m);
        ensure!(
            compat.compatible,
            "{}",
            compat
                .incompatibility_reason
                .unwrap_or_else(|| "模型包不兼容当前 OtohaRuntime 版本".to_owned())
        );

        // 2. 校验架构配置、词表范围与 Engram 哈希契约。
        ensure!(
            m.config.tokens == m.tokens.len()
                && (16..=65536).contains(&m.config.tokens)
                && (8..=256).contains(&m.config.max_length)
                && m.config.syllables == m.syllables.len()
                && m.config.pinyin_constrained_loss,
            "模型词表维度或配置超出安全边界"
        );
        ensure!(
            matches!(m.engram.mode.as_str(), "" | "hanzi" | "dual_modal")
                && matches!(m.config.engram_mode.as_str(), "" | "hanzi" | "dual_modal"),
            "未知的 Decoder Engram 模式"
        );
        let is_dual_modal =
            m.engram.mode == "dual_modal" || m.config.engram_mode == "dual_modal";
        let expected_dec_cols = if is_dual_modal {
            2 * m.config.engram_heads
        } else {
            (m.config.engram_max_ngram.saturating_sub(1)) * m.config.engram_heads
        };
        let min_dec_coeff_len = if is_dual_modal {
            2
        } else {
            m.config.engram_max_ngram
        };
        let max_dec_coeff = i64::MAX / (m.config.tokens as i64).max(1);
        ensure!(
            (is_dual_modal
                || (m.config.engram_max_ngram >= 2 && m.config.engram_max_ngram <= 8))
                && m.config.engram_heads > 0
                && m.config.hidden > 0
                && m.config.heads > 0
                && m.config.hidden % m.config.heads == 0
                && m.config.decoder_layers > 0
                && m.engram.bucket_sizes.len() == expected_dec_cols,
            "模型架构维度或 Engram 桶数不匹配"
        );
        ensure!(
            m.engram.offsets.len() == m.engram.bucket_sizes.len()
                && m.engram.bucket_sizes.iter().all(|&n| n > 0)
                && m.engram.offsets.iter().all(|&n| n >= 0)
                && m.engram.coefficients.len() == m.config.engram_heads
                && m.engram.coefficients.iter().all(|v| {
                    v.len() >= min_dec_coeff_len
                        && v.iter().all(|&n| n >= 0 && n < max_dec_coeff)
                }),
            "Decoder Engram 哈希参数不合法"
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
                "Encoder Engram 哈希参数不合法"
            );
        }
        ensure!(
            m.tokens[..4] == ["[PAD]", "[BOS]", "[EOS]", "[UNK]"]
                || m.tokens[..4] == ["<pad>", "<bos>", "<eos>", "<unk>"],
            "特殊词元槽位顺序不匹配"
        );
        ensure!(
            m.legal
                .values()
                .all(|v| !v.is_empty() && v.iter().all(|&t| t >= 4 && t < m.tokens.len())),
            "音节到合法汉字索引映射越界"
        );

        // 3. 校验三个核心神经部件（encoder.onnx / decoder.onnx / lm_head.bin）路径、体积与 SHA-256。
        let enc_spec = &m.components.encoder;
        let dec_spec = &m.components.decoder;
        let lm_spec = &m.components.lm_head;
        let enc_rel = validate_safe_rel_path(&enc_spec.path)?;
        let dec_rel = validate_safe_rel_path(&dec_spec.path)?;
        let lm_rel = validate_safe_rel_path(&lm_spec.path)?;
        ensure!(enc_spec.format == "onnx", "编码器部件格式必须为 onnx");
        ensure!(dec_spec.format == "onnx", "解码器部件格式必须为 onnx");
        ensure!(
            is_valid_sha256_hex(&enc_spec.sha256)
                && is_valid_sha256_hex(&dec_spec.sha256)
                && is_valid_sha256_hex(&lm_spec.sha256),
            "神经部件 SHA-256 字段格式非法"
        );
        ensure!(
            lm_spec.format == "raw_f32_le"
                && lm_spec.layout == "weights_row_major_then_bias"
                && lm_spec.rows == m.config.tokens
                && lm_spec.cols == m.config.hidden
                && lm_spec.has_bias,
            "lm_head 部件格式或维度声明与 OMP v1.0 规范不符"
        );

        let enc_path = dir.join(enc_rel);
        let dec_path = dir.join(dec_rel);
        let lm_path = dir.join(lm_rel);
        let (enc_sha, enc_len) = sha256_file_and_len(&enc_path)?;
        ensure!(
            enc_len == enc_spec.size_bytes && enc_sha == enc_spec.sha256,
            "编码器文件体积或 SHA-256 校验失败：{}",
            enc_spec.path
        );
        let (dec_sha, dec_len) = sha256_file_and_len(&dec_path)?;
        ensure!(
            dec_len == dec_spec.size_bytes && dec_sha == dec_spec.sha256,
            "解码器文件体积或 SHA-256 校验失败：{}",
            dec_spec.path
        );
        let lm_head = load_lm_head(
            &lm_path,
            lm_spec.size_bytes,
            &lm_spec.sha256,
            m.config.tokens,
            m.config.hidden,
        )?;

        // 4. 校验并加载模型包内嵌经典词库（OLEX v1）与可选叠加规则。
        let lex_rel = validate_safe_rel_path(&m.lexicon.path)?;
        ensure!(
            is_valid_sha256_hex(&m.lexicon.sha256),
            "lexicon.sha256 格式非法"
        );
        let lexicon = Lexicon::open_verified(
            &dir.join(lex_rel),
            m.lexicon.size_bytes,
            &m.lexicon.sha256,
        )?;
        lexicon.validate_spec(&m.lexicon)?;

        // 核验模型声明的 ASCII 拼音音节与内嵌词库主干一致，防止误打包跨语种或错配词库。
        let mut total_ascii = 0usize;
        let mut matched_ascii = 0usize;
        for s in &m.syllables {
            if !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase()) {
                total_ascii += 1;
                if lexicon.syllable_id(s).is_some() {
                    matched_ascii += 1;
                }
            }
        }
        ensure!(
            total_ascii > 0 && matched_ascii * 100 >= total_ascii * 90,
            "内嵌词库音节表与模型音节表严重失配（命中 {matched_ascii}/{total_ascii}）"
        );

        let rules = LexiconRulesOverlay::load_and_verify(dir, &m.lexicon)?;
        let policy = m.lexicon.policy.clone();

        // 5. 初始化 ONNX Runtime 并校验 ONNX v2 计算图张量接口。
        ensure_ort_initialized()?;
        let make = |file_path: &Path| -> Result<Session> {
            // ort 2.0-rc 在 api-22+ 下默认将自动设备策略设为 MaxEfficiency（偏好 NPU/CoreML），
            // 动态形状自回归解码若路由至 CoreML 会触发频繁重编译与显著延迟抖动；
            // 显式指定 PreferCPU 以确保始终走单核 MLAS CPU 路径。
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
                .commit_from_file(file_path)?)
        };
        let encoder = make(&enc_path)?;
        let decoder = make(&dec_path)?;

        let mut cross_names = Vec::with_capacity(2 * m.config.decoder_layers);
        let mut past_names = Vec::with_capacity(2 * m.config.decoder_layers);
        let mut present_names = Vec::with_capacity(2 * m.config.decoder_layers);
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
            "ONNX v2 图张量接口与 OMP v1.0 规范不匹配"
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
        // 合并模型规则文件中的 extra_legal 异读字映射。
        for (syl, chars) in &rules.extra_legal {
            if let Some(&sid) = syllables.get(syl) {
                let slot = &mut legal_by_id[sid as usize];
                for ch in chars {
                    if let Some(&tid) = token_ids.get(ch)
                        && tid >= 4
                        && !slot.contains(&tid)
                    {
                        slot.push(tid);
                    }
                }
            }
        }

        let rec = m.recommended_decoding.as_ref();
        let beam_width = std::env::var("OTOHA_BEAM_WIDTH")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&w| w > 0)
            .or_else(|| rec.and_then(|r| r.beam_width))
            .map(|w| w.clamp(1, 16))
            .unwrap_or(configured_beam_width());
        let beam_prune_gap = rec
            .and_then(|r| r.beam_prune_gap)
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 12.0))
            .unwrap_or(5.5);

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
        let head_dim = m.config.hidden / m.config.heads;
        let empty_kv = ort::value::Tensor::<f32>::new(
            &ort::memory::Allocator::default(),
            [1i64, m.config.heads as i64, 0, head_dim as i64],
        )?;
        let model = Model {
            encoder,
            decoder,
            manifest: m,
            beam_width,
            beam_prune_gap,
            syllables,
            token_ids,
            legal_by_id,
            cross_names,
            past_names,
            present_names,
            empty_kv,
            lm_head,
            simd_arch: pulp::Arch::new(),
            scratch,
        };
        Ok(Self {
            model,
            lexicon: Arc::new(lexicon),
            rules,
            policy,
        })
    }
}


fn dir_size_bytes(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut sum = 0u64;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        // 跳过符号链接，避免目录递归或外部文件体积计入模型包大小。
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        if ft.is_file() {
            if let Ok(md) = entry.metadata() {
                sum = sum.saturating_add(md.len());
            }
        } else if ft.is_dir() {
            sum = sum.saturating_add(dir_size_bytes(&p));
        }
    }
    sum
}

/// 按优先级枚举多个模型目录（`dirs[0]` 为用户可写目录，其余为随包内置只读目录），同名模型仅保留最先发现的一份。
///
/// 不兼容当前运行时版本或不符合 OMP v1.0 规范的模型目录仍会展示并标注 `compatible: false` 及中文原因，
/// 便于用户在 Otoha Studio 中清晰排查。
pub fn list_models_multi(dirs: &[PathBuf], active_id: &str, active_sha: &str) -> Vec<ModelInfo> {
    let mut out = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    for (dir_idx, models_dir) in dirs.iter().enumerate() {
        let is_bundled = dir_idx > 0;
        let source = if is_bundled { "bundled" } else { "user" };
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
            let size_bytes = dir_size_bytes(&path);
            seen_ids.insert(id.clone());
            match read_and_verify_manifest(&path) {
                Ok(m) => {
                    let compat = validate_for_current_runtime(&m);
                    let active = (!active_id.is_empty() && id == active_id)
                        || (active_id.is_empty()
                            && !active_sha.is_empty()
                            && m.checkpoint_sha256 == active_sha);
                    out.push(ModelInfo {
                        id,
                        path: path.display().to_string(),
                        spec_version: m.spec_version,
                        display_name: m.metadata.display_name,
                        min_runtime_version: m.min_runtime_version,
                        compatible: compat.compatible,
                        incompatibility_reason: compat.incompatibility_reason,
                        required_capabilities: m.required_capabilities,
                        license: m.metadata.license,
                        lexicon_sha256_prefix: m.lexicon.sha256.chars().take(12).collect(),
                        format_version: 2,
                        checkpoint_sha256: m.checkpoint_sha256,
                        step: m.step,
                        size_bytes,
                        active,
                        valid: compat.compatible,
                        source: source.to_owned(),
                        read_only: is_bundled,
                    });
                }
                Err(e) => {
                    out.push(ModelInfo {
                        id: id.clone(),
                        path: path.display().to_string(),
                        spec_version: "unsupported".into(),
                        display_name: id,
                        min_runtime_version: String::new(),
                        compatible: false,
                        incompatibility_reason: Some(format!(
                            "不符合 OMP v1.0 模型包规范（{e}），请重新获取 .omp 模型包"
                        )),
                        required_capabilities: Vec::new(),
                        license: String::new(),
                        lexicon_sha256_prefix: String::new(),
                        format_version: 0,
                        checkpoint_sha256: String::new(),
                        step: 0,
                        size_bytes,
                        active: false,
                        valid: false,
                        source: source.to_owned(),
                        read_only: is_bundled,
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| {
        b.active
            .cmp(&a.active)
            .then_with(|| b.compatible.cmp(&a.compatible))
            .then_with(|| a.read_only.cmp(&b.read_only))
            .then_with(|| b.id.cmp(&a.id))
    });
    out
}

/// 枚举单个模型目录内的合法 Otoha 模型包。
pub fn list_models(models_dir: &Path, active_id: &str, active_sha: &str) -> Vec<ModelInfo> {
    list_models_multi(&[models_dir.to_path_buf()], active_id, active_sha)
}

