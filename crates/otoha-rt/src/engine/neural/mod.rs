//! Otoha 神经推理引擎：OMP v2.0 原子加载、纯 Rust SIMD 后端、可选 SAE JumpReLU 补丁、Engram 哈希与 Beam 搜索。
//!
//! 许可证：GPL-3.0-or-later

pub mod backend;
mod beam;
mod context;
mod engram;
pub mod profile;
mod scratch;

pub use crate::package::manifest::{
    EncoderEngramSpec as EncoderEngram, EngramSpec as Engram, ModelConfig as Config,
    OmpManifest as Manifest,
};
pub use backend::{
    CANONICAL_SAE_SITES, ContextEncoderBackend, MAX_SAE_FEATURES_PER_SITE, MAX_SAE_PATCH_BYTES,
    SAE_PATCH_FORMAT, SaePatchMetadata, SaePatchSet, Seq2SeqBackend, SiteJumpReluPatch,
};
pub use beam::Model;
pub use engram::{
    ALT_EQUAL_LEN_TIEBREAK, EXTRA_SYLLABLE_PENALTY, MULTIPATH_PRIMARY_SCORE_THRESHOLD, hashes,
    merge_multi_path_hypotheses, merge_multi_path_hypotheses_with_penalty,
};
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
use backend::load_v2_safetensors_pack;
use beam::configured_beam_width;
use context::ContextRuntime;
use scratch::Scratch;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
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

/// OMP v2.0 模型包加载产物：神经推理模型、内嵌基础词库句柄、叠加规则与词库策略。
pub struct LoadedPack {
    pub model: Model,
    pub lexicon: Arc<Lexicon>,
    pub rules: LexiconRulesOverlay,
    pub policy: LexiconPolicy,
}

impl LoadedPack {
    /// 严格按 OMP v2.0 规范校验并原子加载模型包（若目录内含内嵌 `sae_patch.safetensors` 则自动挂载）。
    pub fn load(dir: &Path) -> Result<Self> {
        Self::load_with_sae_patch(dir, None, true)
    }

    /// 严格按 OMP v2.0 规范校验并原子加载模型包，支持显式挂载外部 `SaePatchSet` 或控制是否加载内嵌补丁。
    pub fn load_with_sae_patch(
        dir: &Path,
        external_patch: Option<Arc<SaePatchSet>>,
        allow_embedded_patch: bool,
    ) -> Result<Self> {
        // 1. 校验 COMPLETE 锚点与 OMP v2.0 清单并执行运行时版本与能力校验。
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
            m.config.hidden > 0
                && m.config.heads > 0
                && m.config.hidden.is_multiple_of(m.config.heads)
                && m.config.decoder_layers > 0
                && m.config.encoder_layers <= 32
                && m.config.decoder_layers <= 32,
            "模型基础架构维度或层数不合法（编码器/解码器层数上限为 32）"
        );
        let checked_hd = m.config.hidden / m.config.heads;
        ensure!(
            (2..=128).contains(&checked_hd) && checked_hd.is_multiple_of(2),
            "注意力头维度必须在 2..=128 且为偶数（实际 {checked_hd}）"
        );
        if m.config.engram_layer >= 0 {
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
                    && m.engram.bucket_sizes.len() == expected_dec_cols,
                "模型 Decoder Engram 桶数或头数不匹配"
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
        }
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

        // 3. 校验并加载 OMP v2.0 必含的内嵌基础词库（lexicon.olex）。
        let lex_spec = m
            .lexicon
            .as_ref()
            .context("OMP v2.0 模型包缺少必填的内嵌基础词库声明 manifest.lexicon")?;
        let lex_rel = validate_safe_rel_path(&lex_spec.path)?;
        ensure!(
            is_valid_sha256_hex(&lex_spec.sha256),
            "lexicon.sha256 格式非法"
        );
        let lexicon = Lexicon::open_verified(
            &dir.join(lex_rel),
            lex_spec.size_bytes,
            &lex_spec.sha256,
        )?;
        lexicon.validate_spec(lex_spec)?;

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

        let rules = LexiconRulesOverlay::load_and_verify(dir, lex_spec)?;
        let policy = lex_spec.policy.clone();
        let lexicon_arc = Arc::new(lexicon);
        let lexicon = lexicon_arc.as_ref();

        let has_ctx_cap = m
            .required_capabilities
            .iter()
            .any(|cap| cap == "context_v2");
        ensure!(
            has_ctx_cap == m.context.is_some(),
            "required_capabilities 中的 context_v2 与 manifest.context 声明必须成对出现"
        );

        let rec = m.recommended_decoding.as_ref();
        let beam_width = std::env::var("OTOHA_BEAM_WIDTH")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&w| w > 0)
            .or_else(|| rec.and_then(|r| r.beam_width))
            .map(|w| w.clamp(1, 16))
            .unwrap_or(configured_beam_width());
        let beam_prune_gap = std::env::var("OTOHA_BEAM_PRUNE_GAP")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .or_else(|| rec.and_then(|r| r.beam_prune_gap).filter(|v| v.is_finite()))
            .map(|v| v.clamp(0.0, 12.0))
            .unwrap_or(5.5);
        let step0_fast_margin = std::env::var("OTOHA_STEP0_FAST_MARGIN")
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| v.clamp(0.0, 12.0))
            .unwrap_or(0.0);

        let simd_arch = pulp::Arch::new();

        // 4. 校验并装载 OMP v2.0 单文件 SafeTensors 神经权重。
        let w_spec = m
            .components
            .weights
            .as_ref()
            .context("OMP v2.0 模型包缺少 components.weights")?;
        let w_rel = validate_safe_rel_path(&w_spec.path)?;
        ensure!(
            w_spec.format == "safetensors" && is_valid_sha256_hex(&w_spec.sha256),
            "OMP v2.0 components.weights 格式或 SHA-256 非法"
        );
        let v2 = load_v2_safetensors_pack(
            &m,
            &dir.join(w_rel),
            w_spec.size_bytes,
            &w_spec.sha256,
            beam_width,
        )?;
        let context_runtime = match (
            v2.backends.context_encoder,
            m.context.as_ref(),
            v2.context_null_k.as_ref(),
        ) {
            (Some(ctx_backend), Some(ctx_spec), Some(null_k_floats)) => {
                Some(ContextRuntime::new(
                    ctx_backend,
                    simd_arch,
                    ctx_spec.clone(),
                    &m.tokens,
                    lexicon.build_single_char_t2s_map(),
                    m.config.hidden,
                    m.config.heads,
                    null_k_floats,
                )?)
            }
            _ => None,
        };

        // 5. 解析可选 SAE 补丁（优先外部挂载，其次检查模型目录内嵌 sae_patch.safetensors）。
        let effective_patch = if let Some(ext) = external_patch {
            ensure!(
                ext.meta.checkpoint_sha256 == m.checkpoint_sha256,
                "外部 SAE 补丁与当前模型 checkpoint_sha256 不匹配"
            );
            Some(ext)
        } else if allow_embedded_patch {
            let embedded_path = dir.join("sae_patch.safetensors");
            if embedded_path.is_file() {
                Some(Arc::new(SaePatchSet::load_for_manifest(&embedded_path, &m)?))
            } else {
                None
            }
        } else {
            None
        };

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

        let enc_engram_cols = m
            .encoder_engram
            .as_ref()
            .map(|ee| ee.bucket_sizes.len())
            .unwrap_or(0);
        let scratch = Scratch::new(
            beam_width,
            m.config.max_length,
            m.config.hidden,
            m.engram.bucket_sizes.len(),
            enc_engram_cols,
        );
        let mut model = Model {
            backend: v2.backends.seq2seq,
            context_runtime,
            manifest: m,
            beam_width,
            beam_prune_gap,
            step0_fast_margin,
            syllables,
            token_ids,
            legal_by_id,
            lm_head: v2.lm_head,
            simd_arch,
            scratch,
        };
        if effective_patch.is_some() {
            model.set_sae_patch(effective_patch);
        }
        Ok(Self {
            model,
            lexicon: lexicon_arc,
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
                        lexicon_sha256_prefix: m
                            .lexicon
                            .as_ref()
                            .map(|l| l.sha256.chars().take(12).collect())
                            .unwrap_or_default(),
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
                        incompatibility_reason: Some(format!("{e}")),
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
