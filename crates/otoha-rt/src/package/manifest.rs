//! Otoha 模型包标准规范（OMP v1.0）清单结构、运行时版本门禁与经典词库叠加规则。
//!
//! 许可证：GPL-3.0-or-later

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    fs,
    path::{Component, Path},
};

/// 当前运行时实现的 OMP v2.0 纯原生 SafeTensors 规范版本。
pub const OMP_SPEC_VERSION_V2: &str = "2.0";
/// `COMPLETE` 提交锚点中的 OMP v2.0 规范标识行。
pub const OMP_COMPLETE_SPEC_LINE_V2: &str = "spec=omp/2.0";
/// 历史 OMP v1.0 规范标识（仅用于识别并给出明确升级提示）。
pub const OMP_SPEC_VERSION_V1_LEGACY: &str = "1.0";
pub const OMP_COMPLETE_SPEC_LINE_V1_LEGACY: &str = "spec=omp/1.0";
/// 当前编译期 `otoha-rt` 语义化版本号。
pub const RUNTIME_VERSION: &str = env!("CARGO_PKG_VERSION");

/// `manifest.json` 与 `lexicon_rules.json` 的读取体积上限，防止恶意超大文件耗尽内存。
pub const MAX_MANIFEST_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_RULES_BYTES: usize = 4 * 1024 * 1024;

/// 当前运行时具备的标准模型能力标识清单（纯 Rust SIMD OMP v2.0，不含 ORT/ONNX）。
pub const SUPPORTED_CAPABILITIES: &[&str] = &[
    "omp_v2_safetensors",
    "decoder_engram_hanzi",
    "decoder_engram_dual_modal",
    "encoder_engram",
    "context_v2",
    "olex_v1",
    "lexicon_rules_v1",
];

/// 轻量 SemVer 2.0.0 解析与比较结构（零外部依赖）。
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    pub pre: Option<String>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        let no_build = trimmed.split('+').next().unwrap_or(trimmed);
        let (core, pre) = match no_build.split_once('-') {
            Some((c, p)) => {
                ensure!(!p.is_empty(), "语义化版本号预发布段为空：{raw}");
                (c, Some(p.to_owned()))
            }
            None => (no_build, None),
        };
        let parts: Vec<&str> = core.split('.').collect();
        ensure!(parts.len() == 3, "非法语义化版本号（需为 MAJOR.MINOR.PATCH）：{raw}");
        let parse_num = |s: &str| -> Result<u32> {
            ensure!(
                !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()),
                "版本号包含非数字字符：{raw}"
            );
            ensure!(s.len() == 1 || !s.starts_with('0'), "版本号不允许前导零：{raw}");
            s.parse::<u32>()
                .with_context(|| format!("版本号数字溢出：{raw}"))
        };
        Ok(Self {
            major: parse_num(parts[0])?,
            minor: parse_num(parts[1])?,
            patch: parse_num(parts[2])?,
            pre,
        })
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => {
                    let mut ai = a.split('.');
                    let mut bi = b.split('.');
                    loop {
                        match (ai.next(), bi.next()) {
                            (None, None) => return Ordering::Equal,
                            (None, Some(_)) => return Ordering::Less,
                            (Some(_), None) => return Ordering::Greater,
                            (Some(x), Some(y)) => {
                                let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                                    (Ok(nx), Ok(ny)) => nx.cmp(&ny),
                                    (Ok(_), Err(_)) => Ordering::Less,
                                    (Err(_), Ok(_)) => Ordering::Greater,
                                    (Err(_), Err(_)) => x.cmp(y),
                                };
                                if ord != Ordering::Equal {
                                    return ord;
                                }
                            }
                        }
                    }
                }
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// 校验清单内引用的相对路径是否安全（禁止首尾空白、双斜杠、绝对路径、父目录穿越与驱动器前缀）。
pub fn validate_safe_rel_path(rel: &str) -> Result<&Path> {
    let trimmed = rel.trim();
    ensure!(!trimmed.is_empty(), "模型部件路径不能为空");
    ensure!(rel == trimmed, "模型部件路径不能包含首尾空白：{rel}");
    ensure!(
        !trimmed.contains('\\') && !trimmed.contains(':') && !trimmed.contains("//"),
        "模型部件路径必须使用规范 POSIX 相对路径：{rel}"
    );
    let path = Path::new(trimmed);
    let mut has_normal = false;
    for comp in path.components() {
        match comp {
            Component::Normal(_) => has_normal = true,
            _ => bail!("模型部件路径包含非法组件：{rel}"),
        }
    }
    ensure!(has_normal, "模型部件路径无效：{rel}");
    Ok(path)
}

/// 校验 64 位小写十六进制 SHA-256 字符串格式。
pub fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelMetadata {
    pub model_id: String,
    pub display_name: String,
    #[serde(default)]
    pub version: String,
    pub license: String,
    #[serde(default)]
    pub architecture: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub homepage: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnnxComponentSpec {
    pub path: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub format: String,
    #[serde(default)]
    pub inputs: Vec<String>,
    #[serde(default)]
    pub outputs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LmHeadComponentSpec {
    pub path: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub format: String,
    pub layout: String,
    pub rows: usize,
    pub cols: usize,
    pub has_bias: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextNullKComponentSpec {
    pub path: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub format: String,
    pub layers: usize,
    #[serde(default)]
    pub layer_order: Vec<String>,
    pub heads: usize,
    pub head_dim: usize,
}

/// OMP v2.0 单文件 SafeTensors 神经权重部件描述。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeightsComponentSpec {
    pub path: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub format: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelComponents {
    pub neural_license: String,
    /// OMP v1.0 ONNX 编码器部件（OMP v2.0 省略）。
    #[serde(default)]
    pub encoder: Option<OnnxComponentSpec>,
    /// OMP v1.0 ONNX 解码器部件（OMP v2.0 省略）。
    #[serde(default)]
    pub decoder: Option<OnnxComponentSpec>,
    #[serde(default)]
    pub context_encoder: Option<OnnxComponentSpec>,
    #[serde(default)]
    pub context_null_k: Option<ContextNullKComponentSpec>,
    /// OMP v1.0 外部词表输出头（OMP v2.0 内嵌于 `weights.safetensors`）。
    #[serde(default)]
    pub lm_head: Option<LmHeadComponentSpec>,
    /// OMP v2.0 单文件 SafeTensors 权重包（OMP v1.0 省略）。
    #[serde(default)]
    pub weights: Option<WeightsComponentSpec>,
}

fn default_true() -> bool {
    true
}

fn default_max_classic_prefix_words() -> usize {
    4
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LexiconPolicy {
    #[serde(default = "default_true")]
    pub single_syllable_classic_first: bool,
    #[serde(default = "default_true")]
    pub enable_abbr_lattice: bool,
    #[serde(default = "default_true")]
    pub enable_partial_tail: bool,
    #[serde(default = "default_max_classic_prefix_words")]
    pub max_classic_prefix_words: usize,
}

impl Default for LexiconPolicy {
    fn default() -> Self {
        Self {
            single_syllable_classic_first: true,
            enable_abbr_lattice: true,
            enable_partial_tail: true,
            max_classic_prefix_words: 4,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LexiconBundleSpec {
    pub path: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub olex_version: u32,
    pub required_sections: Vec<u32>,
    pub syllable_normalization: String,
    pub license: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub rules_path: Option<String>,
    #[serde(default)]
    pub rules_sha256: Option<String>,
    #[serde(default)]
    pub policy: LexiconPolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecommendedDecoding {
    #[serde(default)]
    pub beam_width: Option<usize>,
    #[serde(default)]
    pub beam_prune_gap: Option<f32>,
    #[serde(default)]
    pub second_sentence_margin: Option<f32>,
    #[serde(default)]
    pub multipath_primary_score_threshold: Option<f32>,
    #[serde(default)]
    pub extra_syllable_penalty: Option<f32>,
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> std::result::Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn default_neg_one() -> i32 {
    -1
}

fn default_rope_base() -> f32 {
    10_000.0
}

fn default_norm_eps() -> f32 {
    1e-5
}

fn default_rms_eps() -> f32 {
    1e-6
}

fn default_layernorm() -> String {
    "layernorm".to_owned()
}

fn default_swiglu() -> String {
    "swiglu".to_owned()
}

/// OMP v2.0 编码器显式拓扑声明（`arch.encoder`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncoderArchSpec {
    pub layers: usize,
    pub heads: usize,
    #[serde(default)]
    pub kv_heads: Option<usize>,
    pub ffn_dim: usize,
    #[serde(default = "default_layernorm")]
    pub norm: String,
    #[serde(default = "default_swiglu")]
    pub activation: String,
    #[serde(default)]
    pub qk_norm: bool,
    #[serde(default = "default_true")]
    pub gated_attention: bool,
    #[serde(default = "default_true")]
    pub value_residual: bool,
    #[serde(default)]
    pub conv_kernel: usize,
    #[serde(default)]
    pub layer_mix: bool,
    #[serde(default = "default_neg_one")]
    pub engram_layer: i32,
}

/// OMP v2.0 解码器显式拓扑声明（`arch.decoder`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecoderArchSpec {
    pub layers: usize,
    pub heads: usize,
    #[serde(default)]
    pub kv_heads: Option<usize>,
    pub ffn_dim: usize,
    #[serde(default = "default_layernorm")]
    pub norm: String,
    #[serde(default = "default_swiglu")]
    pub activation: String,
    #[serde(default)]
    pub qk_norm: bool,
    #[serde(default = "default_true")]
    pub gated_attention: bool,
    #[serde(default = "default_true")]
    pub value_residual: bool,
    #[serde(default)]
    pub cross_alignment_radius: usize,
    #[serde(default = "default_neg_one")]
    pub engram_layer: i32,
    #[serde(default)]
    pub engram_mode: String,
    #[serde(default)]
    pub engram_max_ngram: usize,
    #[serde(default)]
    pub engram_heads: usize,
}

/// OMP v2.0 显式架构描述块（`manifest.arch`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OmpV2Arch {
    pub family: String,
    pub hidden: usize,
    pub vocab_size: usize,
    pub syllable_vocab_size: usize,
    pub max_length: usize,
    #[serde(default = "default_rope_base")]
    pub rope_base: f32,
    #[serde(default = "default_norm_eps")]
    pub norm_eps: f32,
    #[serde(default = "default_rms_eps")]
    pub rms_eps: f32,
    pub encoder: EncoderArchSpec,
    pub decoder: DecoderArchSpec,
}

impl OmpV2Arch {
    /// 将 OMP v2.0 显式 `arch` 折叠为运行时内部统一的 `ModelConfig` 视图。
    pub fn to_model_config(&self) -> ModelConfig {
        ModelConfig {
            syllables: self.syllable_vocab_size,
            tokens: self.vocab_size,
            hidden: self.hidden,
            heads: self.encoder.heads,
            encoder_layers: self.encoder.layers,
            decoder_layers: self.decoder.layers,
            max_length: self.max_length,
            rope_base: self.rope_base,
            norm_eps: self.norm_eps,
            rms_eps: self.rms_eps,
            engram_mode: self.decoder.engram_mode.clone(),
            engram_layer: self.decoder.engram_layer,
            engram_max_ngram: self.decoder.engram_max_ngram,
            engram_heads: self.decoder.engram_heads,
            encoder_engram_layer: self.encoder.engram_layer,
            encoder_conv_kernel: self.encoder.conv_kernel,
            encoder_layer_mix: self.encoder.layer_mix,
            qk_norm: self.encoder.qk_norm || self.decoder.qk_norm,
            cross_alignment_radius: self.decoder.cross_alignment_radius,
            pinyin_constrained_loss: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelConfig {
    pub syllables: usize,
    pub tokens: usize,
    pub hidden: usize,
    pub heads: usize,
    #[serde(default)]
    pub encoder_layers: usize,
    pub decoder_layers: usize,
    pub max_length: usize,
    #[serde(default = "default_rope_base")]
    pub rope_base: f32,
    #[serde(default = "default_norm_eps")]
    pub norm_eps: f32,
    #[serde(default = "default_rms_eps")]
    pub rms_eps: f32,
    #[serde(default)]
    pub engram_mode: String,
    #[serde(default = "default_neg_one")]
    pub engram_layer: i32,
    pub engram_max_ngram: usize,
    pub engram_heads: usize,
    #[serde(default = "default_neg_one")]
    pub encoder_engram_layer: i32,
    #[serde(default)]
    pub encoder_conv_kernel: usize,
    #[serde(default)]
    pub encoder_layer_mix: bool,
    #[serde(default)]
    pub qk_norm: bool,
    #[serde(default)]
    pub cross_alignment_radius: usize,
    pub pinyin_constrained_loss: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EngramSpec {
    #[serde(default)]
    pub mode: String,
    pub bucket_sizes: Vec<i64>,
    pub offsets: Vec<i64>,
    pub coefficients: Vec<Vec<i64>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncoderEngramSpec {
    pub windows: Vec<Vec<isize>>,
    pub heads: usize,
    pub syllables: usize,
    pub bucket_sizes: Vec<i64>,
    pub offsets: Vec<i64>,
    pub coefficients: Vec<Vec<i64>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextSpec {
    pub ctx_layers: usize,
    pub ctx_hidden: usize,
    pub ctx_heads: usize,
    pub max_ctx_len: usize,
    pub enc_ctx_layers: Vec<usize>,
    pub dec_ctx_layers: Vec<usize>,
    pub cross_attn_null_kv: bool,
    pub base_vocab_size: usize,
    pub extra_tokens: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OmpManifest {
    pub spec_version: String,
    #[serde(default)]
    pub package_kind: Option<String>,
    pub min_runtime_version: String,
    #[serde(default)]
    pub max_runtime_version: Option<String>,
    #[serde(default)]
    pub min_ort_api: u32,
    pub required_capabilities: Vec<String>,
    #[serde(default)]
    pub syllable_scheme: Option<String>,
    pub metadata: ModelMetadata,
    pub checkpoint_sha256: String,
    #[serde(default)]
    pub step: u64,
    pub components: ModelComponents,
    /// OMP v1.0 必需内置词库；OMP v2.0 可选（省略时与外部 OLP v1.0 词库栈解耦）。
    #[serde(default)]
    pub lexicon: Option<LexiconBundleSpec>,
    #[serde(default)]
    pub recommended_decoding: Option<RecommendedDecoding>,
    /// OMP v2.0 显式架构描述块（v2.0 必需，加载后自动合成 `config`）。
    #[serde(default)]
    pub arch: Option<OmpV2Arch>,
    /// OMP v1.0 扁平架构配置（v2.0 由 `arch` 合成填充，允许显式省略或为 `null`）。
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub config: ModelConfig,
    pub tokens: Vec<String>,
    pub syllables: Vec<String>,
    pub legal: HashMap<String, Vec<usize>>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub engram: EngramSpec,
    #[serde(default)]
    pub encoder_engram: Option<EncoderEngramSpec>,
    #[serde(default)]
    pub context: Option<ContextSpec>,
    #[serde(default)]
    pub quantization: Option<serde_json::Value>,
    #[serde(default)]
    pub extensions: Option<serde_json::Value>,
}

impl OmpManifest {
    /// 判断是否为 OMP v2.0 纯原生 SafeTensors 模型包。
    pub fn is_omp_v2(&self) -> bool {
        self.spec_version == OMP_SPEC_VERSION_V2
    }
}

/// 兼容性与版本门禁体检报告。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompatibilityReport {
    pub compatible: bool,
    pub spec_version: String,
    pub min_runtime_version: String,
    pub max_runtime_version: Option<String>,
    pub runtime_version: String,
    pub missing_capabilities: Vec<String>,
    pub incompatibility_reason: Option<String>,
}

/// 按指定运行时版本校验 OMP v2.0 清单门禁（显式拒绝历史 OMP v1.0 并给出升级提示）。
pub fn validate_manifest_gate(
    manifest: &OmpManifest,
    runtime_ver_str: &str,
) -> CompatibilityReport {
    let mut report = CompatibilityReport {
        compatible: false,
        spec_version: manifest.spec_version.clone(),
        min_runtime_version: manifest.min_runtime_version.clone(),
        max_runtime_version: manifest.max_runtime_version.clone(),
        runtime_version: runtime_ver_str.to_owned(),
        missing_capabilities: Vec::new(),
        incompatibility_reason: None,
    };

    if manifest.spec_version == OMP_SPEC_VERSION_V1_LEGACY {
        report.incompatibility_reason = Some(
            "不再支持 OMP v1.0 模型包，请升级至 OMP v2.0（.omp）模型包".to_owned(),
        );
        return report;
    }
    if manifest.spec_version != OMP_SPEC_VERSION_V2 {
        report.incompatibility_reason = Some(format!(
            "不支持的模型包规范版本 OMP {}（当前运行时仅支持 OMP {}）",
            manifest.spec_version, OMP_SPEC_VERSION_V2
        ));
        return report;
    }

    let rt_ver = match SemVer::parse(runtime_ver_str) {
        Ok(v) => v,
        Err(e) => {
            report.incompatibility_reason = Some(format!("运行时版本号格式异常：{e}"));
            return report;
        }
    };
    let min_ver = match SemVer::parse(&manifest.min_runtime_version) {
        Ok(v) => v,
        Err(e) => {
            report.incompatibility_reason = Some(format!("manifest.min_runtime_version 非法：{e}"));
            return report;
        }
    };
    if rt_ver < min_ver {
        report.incompatibility_reason = Some(format!(
            "该模型包要求 OtohaRuntime >= {}，当前版本为 {}，请先升级运行时",
            manifest.min_runtime_version, runtime_ver_str
        ));
        return report;
    }
    if let Some(ref max_str) = manifest.max_runtime_version {
        let max_ver = match SemVer::parse(max_str) {
            Ok(v) => v,
            Err(e) => {
                report.incompatibility_reason =
                    Some(format!("manifest.max_runtime_version 非法：{e}"));
                return report;
            }
        };
        if rt_ver > max_ver {
            report.incompatibility_reason = Some(format!(
                "该模型包最高仅兼容 OtohaRuntime <= {}，当前版本为 {}",
                max_str, runtime_ver_str
            ));
            return report;
        }
    }

    if manifest.required_capabilities.is_empty() {
        report.incompatibility_reason =
            Some("manifest.required_capabilities 不能为空".to_owned());
        return report;
    }
    if !manifest
        .required_capabilities
        .iter()
        .any(|c| c == "omp_v2_safetensors")
    {
        report.incompatibility_reason = Some(
            "OMP v2.0 清单必须在 required_capabilities 中声明 omp_v2_safetensors".to_owned(),
        );
        return report;
    }
    if !manifest
        .required_capabilities
        .iter()
        .any(|c| c == "olex_v1")
    {
        report.incompatibility_reason = Some(
            "OMP v2.0 清单必须在 required_capabilities 中声明 olex_v1 并包含基础词库 lexicon.olex"
                .to_owned(),
        );
        return report;
    }
    if manifest.lexicon.is_none() {
        report.incompatibility_reason = Some(
            "OMP v2.0 模型包必须包含内嵌基础词库（manifest.lexicon 与 lexicon.olex 为必填）"
                .to_owned(),
        );
        return report;
    }

    let supported: HashSet<&str> = SUPPORTED_CAPABILITIES.iter().copied().collect();
    let missing: Vec<String> = manifest
        .required_capabilities
        .iter()
        .filter(|cap| !supported.contains(cap.as_str()))
        .cloned()
        .collect();
    if !missing.is_empty() {
        report.incompatibility_reason = Some(format!(
            "当前 OtohaRuntime {} 缺少模型所需能力：{}",
            runtime_ver_str,
            missing.join(", ")
        ));
        report.missing_capabilities = missing;
        return report;
    }

    report.compatible = true;
    report
}

/// 按当前编译的 `otoha-rt` 版本与能力表校验清单门禁。
pub fn validate_for_current_runtime(manifest: &OmpManifest) -> CompatibilityReport {
    validate_manifest_gate(manifest, RUNTIME_VERSION)
}

/// 严格校验模型 ID 合法性（禁止路径分隔符、盘符冒号、相对路径、控制字符及 Windows 保留设备名）。
pub fn is_valid_model_id(id: &str) -> bool {
    use std::path::Component;
    if id.is_empty() || id.len() > 128 {
        return false;
    }
    if id.starts_with('.') || id.ends_with('.') || id.starts_with(' ') || id.ends_with(' ') {
        return false;
    }
    if id
        .bytes()
        .any(|b| b < 0x20 || b == 0x7f || matches!(b, b'/' | b'\\' | b':' | b'*' | b'?' | b'"' | b'<' | b'>' | b'|'))
    {
        return false;
    }
    let mut comps = Path::new(id).components();
    if !matches!(comps.next(), Some(Component::Normal(_))) || comps.next().is_some() {
        return false;
    }
    let stem = id.split('.').next().unwrap_or(id).to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn validate_engram_specs(manifest: &OmpManifest) -> Result<()> {
    let cfg = &manifest.config;
    if cfg.engram_layer >= 0 {
        let e = &manifest.engram;
        let heads = cfg.engram_heads;
        ensure!(heads > 0, "manifest.config.engram_heads 必须大于 0");
        ensure!(
            e.coefficients.len() >= heads,
            "manifest.engram.coefficients 长度不足"
        );
        let is_dual = e.mode == "dual_modal" || cfg.engram_mode == "dual_modal";
        let req_cols = if is_dual {
            heads * 2
        } else {
            ensure!(cfg.engram_max_ngram >= 2, "manifest.config.engram_max_ngram 必须 >= 2");
            (cfg.engram_max_ngram - 1) * heads
        };
        let min_coeffs = if is_dual { 2 } else { cfg.engram_max_ngram };
        ensure!(
            e.coefficients.iter().take(heads).all(|c| c.len() >= min_coeffs),
            "manifest.engram.coefficients 阶数不足"
        );
        ensure!(
            e.bucket_sizes.len() >= req_cols && e.offsets.len() >= req_cols,
            "manifest.engram.bucket_sizes 或 offsets 长度不足"
        );
        ensure!(
            e.bucket_sizes.iter().take(req_cols).all(|&b| b > 0),
            "manifest.engram.bucket_sizes 必须全部大于 0"
        );
    }
    if let Some(ee) = &manifest.encoder_engram {
        ensure!(ee.heads > 0, "manifest.encoder_engram.heads 必须大于 0");
        ensure!(
            ee.coefficients.len() >= ee.heads,
            "manifest.encoder_engram.coefficients 长度不足"
        );
        let max_win = ee.windows.iter().map(Vec::len).max().unwrap_or(0);
        ensure!(
            ee.coefficients.iter().take(ee.heads).all(|c| c.len() >= max_win),
            "manifest.encoder_engram.coefficients 窗口长度不足"
        );
        let req_cols = ee.windows.len() * ee.heads;
        ensure!(
            ee.bucket_sizes.len() >= req_cols && ee.offsets.len() >= req_cols,
            "manifest.encoder_engram.bucket_sizes 或 offsets 长度不足"
        );
        ensure!(
            ee.bucket_sizes.iter().take(req_cols).all(|&b| b > 0),
            "manifest.encoder_engram.bucket_sizes 必须全部大于 0"
        );
    }
    Ok(())
}

fn validate_omp_v2_arch(manifest: &OmpManifest) -> Result<()> {
    let arch = manifest
        .arch
        .as_ref()
        .context("OMP v2.0 清单缺少必需的 arch 显式架构块")?;
    ensure!(
        arch.family == "otoha_seq2seq_v2",
        "不支持的 OMP v2.0 架构家族：{}",
        arch.family
    );
    ensure!(
        manifest.components.encoder.is_none()
            && manifest.components.decoder.is_none()
            && manifest.components.context_encoder.is_none(),
        "OMP v2.0 严禁在 components 中声明 .onnx 部件"
    );
    ensure!(
        arch.vocab_size == manifest.tokens.len() && (16..=65536).contains(&arch.vocab_size),
        "arch.vocab_size 与 tokens 长度不匹配或越界"
    );
    ensure!(
        arch.syllable_vocab_size == manifest.syllables.len() && arch.syllable_vocab_size >= 3,
        "arch.syllable_vocab_size 与 syllables 长度不匹配或越界"
    );
    ensure!(
        (8..=256).contains(&arch.max_length),
        "arch.max_length 必须位于 8..=256"
    );
    ensure!(
        arch.rope_base.is_finite()
            && arch.rope_base > 0.0
            && arch.norm_eps.is_finite()
            && arch.norm_eps > 0.0
            && arch.rms_eps.is_finite()
            && arch.rms_eps > 0.0,
        "arch 浮点超参（rope_base/norm_eps/rms_eps）必须为有限正数"
    );
    ensure!(
        (1..=32).contains(&arch.encoder.layers) && (1..=32).contains(&arch.decoder.layers),
        "encoder/decoder 层数必须位于 1..=32"
    );
    ensure!(
        arch.hidden > 0
            && arch.encoder.heads > 0
            && arch.decoder.heads > 0
            && arch.encoder.heads == arch.decoder.heads
            && arch.hidden.is_multiple_of(arch.encoder.heads)
            && arch.hidden.is_multiple_of(arch.decoder.heads),
        "arch.hidden 与注意力头数不整除，或编码器/解码器头数不一致"
    );
    let enc_hd = arch.hidden / arch.encoder.heads;
    let dec_hd = arch.hidden / arch.decoder.heads;
    ensure!(
        enc_hd.is_multiple_of(2) && enc_hd <= 128 && dec_hd.is_multiple_of(2) && dec_hd <= 128,
        "单头维度必须为 <= 128 的正偶数"
    );
    let enc_kv = arch.encoder.kv_heads.unwrap_or(arch.encoder.heads);
    let dec_kv = arch.decoder.kv_heads.unwrap_or(arch.decoder.heads);
    ensure!(
        enc_kv > 0
            && arch.encoder.heads.is_multiple_of(enc_kv)
            && dec_kv > 0
            && arch.decoder.heads.is_multiple_of(dec_kv),
        "kv_heads 必须整除 heads"
    );
    let has_cap = |cap: &str| manifest.required_capabilities.iter().any(|c| c == cap);
    if enc_kv < arch.encoder.heads || dec_kv < arch.decoder.heads {
        ensure!(has_cap("gqa"), "启用 GQA 时 required_capabilities 必须包含 gqa");
    }
    ensure!(
        matches!(arch.encoder.norm.as_str(), "layernorm" | "rmsnorm")
            && matches!(arch.decoder.norm.as_str(), "layernorm" | "rmsnorm"),
        "arch norm 仅支持 layernorm 或 rmsnorm"
    );
    if arch.encoder.norm == "rmsnorm" || arch.decoder.norm == "rmsnorm" {
        ensure!(
            has_cap("rmsnorm"),
            "启用 rmsnorm 时 required_capabilities 必须包含 rmsnorm"
        );
    }
    ensure!(
        arch.encoder.ffn_dim > 0 && arch.decoder.ffn_dim > 0,
        "encoder/decoder ffn_dim 必须大于 0"
    );
    ensure!(
        arch.encoder.activation == "swiglu" && arch.decoder.activation == "swiglu",
        "arch activation 当前仅支持 swiglu"
    );
    ensure!(
        arch.encoder.conv_kernel == 0 || arch.encoder.conv_kernel % 2 == 1,
        "encoder.conv_kernel 为非零时必须为奇数"
    );
    ensure!(
        arch.encoder.engram_layer == -1
            || (arch.encoder.engram_layer >= 0
                && (arch.encoder.engram_layer as usize) < arch.encoder.layers),
        "encoder.engram_layer 越界"
    );
    ensure!(
        arch.decoder.engram_layer == -1
            || (arch.decoder.engram_layer >= 0
                && (arch.decoder.engram_layer as usize) < arch.decoder.layers),
        "decoder.engram_layer 越界"
    );
    if let Some(ref scheme) = manifest.syllable_scheme {
        ensure!(
            scheme == "otoha_pinyin_v1",
            "不支持的 syllable_scheme：{scheme}"
        );
    }
    if let Some(ref kind) = manifest.package_kind {
        ensure!(kind == "model", "OMP 清单 package_kind 必须为 model");
    }
    Ok(())
}

/// 校验 `COMPLETE` 锚点并读取解析 `manifest.json`。
pub fn read_and_verify_manifest(dir: &Path) -> Result<OmpManifest> {
    let complete_path = dir.join("COMPLETE");
    let manifest_path = dir.join("manifest.json");
    let complete_meta = fs::symlink_metadata(&complete_path)
        .context("缺少 OMP 提交锚点文件 COMPLETE")?;
    ensure!(
        complete_meta.file_type().is_file(),
        "OMP COMPLETE 必须是普通文件（禁止符号链接或目录）"
    );
    ensure!(
        complete_meta.len() <= 64 * 1024,
        "COMPLETE 锚点文件体积异常过大"
    );
    let meta = fs::symlink_metadata(&manifest_path)
        .context("缺少 OMP 清单文件 manifest.json")?;
    ensure!(
        meta.file_type().is_file(),
        "OMP manifest.json 必须是普通文件（禁止符号链接或目录）"
    );
    ensure!(
        meta.len() <= MAX_MANIFEST_BYTES as u64,
        "manifest.json 体积超过上限（{} 字节）",
        MAX_MANIFEST_BYTES
    );
    let manifest_bytes = fs::read(&manifest_path)?;
    ensure!(
        manifest_bytes.len() <= MAX_MANIFEST_BYTES,
        "manifest.json 体积超过上限（{} 字节）",
        MAX_MANIFEST_BYTES
    );
    let manifest_sha = format!("{:x}", Sha256::digest(&manifest_bytes));
    let complete_text = fs::read_to_string(&complete_path)?;
    let has_spec_v1 = complete_text
        .lines()
        .any(|l| l.trim() == OMP_COMPLETE_SPEC_LINE_V1_LEGACY);
    let has_spec_v2 = complete_text
        .lines()
        .any(|l| l.trim() == OMP_COMPLETE_SPEC_LINE_V2);
    let expected_sha_line = format!("manifest_sha256={manifest_sha}");
    let has_sha = complete_text
        .lines()
        .any(|l| l.trim() == expected_sha_line);
    if has_spec_v1 && !has_spec_v2 {
        bail!("不再支持 OMP v1.0 模型包，请升级至 OMP v2.0（.omp）模型包");
    }
    ensure!(
        has_spec_v2,
        "COMPLETE 缺少 OMP v2.0 规范标识（需要 {OMP_COMPLETE_SPEC_LINE_V2}）"
    );
    ensure!(has_sha, "COMPLETE 中的 manifest_sha256 校验不匹配");

    let mut manifest: OmpManifest =
        serde_json::from_slice(&manifest_bytes).context("解析 OMP manifest.json 失败")?;
    if manifest.spec_version == OMP_SPEC_VERSION_V1_LEGACY {
        bail!("不再支持 OMP v1.0 模型包，请升级至 OMP v2.0（.omp）模型包");
    }
    ensure!(
        manifest.spec_version == OMP_SPEC_VERSION_V2,
        "COMPLETE 规范版本与 manifest.spec_version（{}）不一致（仅支持 OMP {OMP_SPEC_VERSION_V2}）",
        manifest.spec_version
    );
    ensure!(
        is_valid_model_id(&manifest.metadata.model_id),
        "manifest.metadata.model_id 不合法"
    );
    ensure!(
        manifest.lexicon.is_some(),
        "OMP v2.0 清单必须包含必填的基础词库字段 manifest.lexicon（及 lexicon.olex）"
    );
    ensure!(
        manifest
            .required_capabilities
            .iter()
            .any(|c| c == "olex_v1"),
        "OMP v2.0 清单必须在 required_capabilities 中声明 olex_v1"
    );
    validate_omp_v2_arch(&manifest)?;
    if let Some(ref arch) = manifest.arch {
        manifest.config = arch.to_model_config();
    }
    validate_engram_specs(&manifest)?;
    Ok(manifest)
}


#[cfg(test)]
mod tests {
    use super::*;

    fn sample_v2_manifest(min_rt: &str, max_rt: Option<&str>, caps: Vec<&str>) -> OmpManifest {
        OmpManifest {
            spec_version: "2.0".into(),
            package_kind: Some("model".into()),
            min_runtime_version: min_rt.into(),
            max_runtime_version: max_rt.map(ToOwned::to_owned),
            min_ort_api: 0,
            required_capabilities: caps.into_iter().map(ToOwned::to_owned).collect(),
            syllable_scheme: Some("otoha_pinyin_v1".into()),
            metadata: ModelMetadata {
                model_id: "otoha-test-v2-pack".into(),
                display_name: "Test V2 Pack".into(),
                version: "2.0".into(),
                license: "Apache-2.0 AND GPL-3.0-or-later".into(),
                architecture: "7E5D".into(),
                created_at: String::new(),
                homepage: String::new(),
            },
            checkpoint_sha256: "0".repeat(64),
            step: 100,
            components: ModelComponents {
                neural_license: "Apache-2.0".into(),
                encoder: None,
                decoder: None,
                context_encoder: None,
                context_null_k: None,
                lm_head: None,
                weights: Some(WeightsComponentSpec {
                    path: "weights.safetensors".into(),
                    sha256: "1".repeat(64),
                    size_bytes: 64,
                    format: "safetensors".into(),
                }),
            },
            lexicon: Some(LexiconBundleSpec {
                path: "lexicon.olex".into(),
                sha256: "4".repeat(64),
                size_bytes: 64,
                olex_version: 1,
                required_sections: vec![1, 2, 3, 4, 7],
                syllable_normalization: "otoha_pinyin_v1".into(),
                license: "GPL-3.0-or-later".into(),
                source: "test".into(),
                rules_path: None,
                rules_sha256: None,
                policy: LexiconPolicy::default(),
            }),
            recommended_decoding: None,
            arch: None,
            config: ModelConfig {
                syllables: 10,
                tokens: 16,
                hidden: 16,
                heads: 2,
                encoder_layers: 1,
                decoder_layers: 1,
                max_length: 32,
                rope_base: 10_000.0,
                norm_eps: 1e-5,
                rms_eps: 1e-6,
                engram_mode: "hanzi".into(),
                engram_layer: -1,
                engram_max_ngram: 2,
                engram_heads: 1,
                encoder_engram_layer: -1,
                encoder_conv_kernel: 0,
                encoder_layer_mix: false,
                qk_norm: false,
                cross_alignment_radius: 0,
                pinyin_constrained_loss: true,
            },
            tokens: vec!["<pad>".into(); 16],
            syllables: vec!["<pad>".into(); 10],
            legal: HashMap::new(),
            engram: EngramSpec {
                mode: "hanzi".into(),
                bucket_sizes: vec![17],
                offsets: vec![0],
                coefficients: vec![vec![1, 2]],
            },
            encoder_engram: None,
            context: None,
            quantization: None,
            extensions: None,
        }
    }

    #[test]
    fn semver_ordering_handles_prerelease_and_numeric_parts() {
        assert!(SemVer::parse("0.4.0").unwrap() > SemVer::parse("0.3.9").unwrap());
        assert!(SemVer::parse("0.10.0").unwrap() > SemVer::parse("0.4.0").unwrap());
        assert!(SemVer::parse("0.4.0").unwrap() > SemVer::parse("0.4.0-rc.1").unwrap());
        assert!(SemVer::parse("0.4.0-rc.10").unwrap() > SemVer::parse("0.4.0-rc.2").unwrap());
        assert!(SemVer::parse("0.4").is_err());
        assert!(SemVer::parse("01.0.0").is_err());
    }

    #[test]
    fn runtime_version_and_capability_gate_enforces_omp_v2_and_mandatory_lexicon() {
        let ok_v2 = sample_v2_manifest("0.5.0-rc.1", None, vec!["omp_v2_safetensors", "olex_v1"]);
        assert!(validate_manifest_gate(&ok_v2, "0.5.0-rc.1").compatible);
        assert!(validate_manifest_gate(&ok_v2, "0.5.0").compatible);
        assert!(!validate_manifest_gate(&ok_v2, "0.4.2-rc.1").compatible);

        // OMP v1.0 必须被显式拒绝并给出升级提示
        let mut legacy_v1 = ok_v2.clone();
        legacy_v1.spec_version = "1.0".into();
        let rep_v1 = validate_manifest_gate(&legacy_v1, "0.5.0-rc.1");
        assert!(!rep_v1.compatible);
        assert!(
            rep_v1
                .incompatibility_reason
                .as_deref()
                .unwrap_or("")
                .contains("OMP v1.0")
        );

        // OMP v2.0 缺失 manifest.lexicon 必须被拒绝
        let mut no_lex = ok_v2.clone();
        no_lex.lexicon = None;
        let rep_no_lex = validate_manifest_gate(&no_lex, "0.5.0-rc.1");
        assert!(!rep_no_lex.compatible);
        assert!(
            rep_no_lex
                .incompatibility_reason
                .as_deref()
                .unwrap_or("")
                .contains("lexicon")
        );

        // OMP v2.0 缺失 olex_v1 能力必须被拒绝
        let no_olex_cap = sample_v2_manifest("0.5.0-rc.1", None, vec!["omp_v2_safetensors"]);
        assert!(!validate_manifest_gate(&no_olex_cap, "0.5.0-rc.1").compatible);

        let capped = sample_v2_manifest(
            "0.4.0",
            Some("0.4.9"),
            vec!["omp_v2_safetensors", "olex_v1"],
        );
        assert!(!validate_manifest_gate(&capped, "0.5.0-rc.1").compatible);

        let unknown_cap = sample_v2_manifest(
            "0.5.0-rc.1",
            None,
            vec!["omp_v2_safetensors", "olex_v1", "future_int4_lm_head"],
        );
        let rep_cap = validate_manifest_gate(&unknown_cap, "0.5.0-rc.1");
        assert!(!rep_cap.compatible);
        assert_eq!(rep_cap.missing_capabilities, vec!["future_int4_lm_head"]);
    }

    #[test]
    fn safe_rel_path_rejects_traversal() {
        assert!(validate_safe_rel_path("encoder.onnx").is_ok());
        assert!(validate_safe_rel_path("sub/lexicon.olex").is_ok());
        assert!(validate_safe_rel_path("../evil.onnx").is_err());
        assert!(validate_safe_rel_path("/etc/passwd").is_err());
        assert!(validate_safe_rel_path("C:\\evil").is_err());
        assert!(validate_safe_rel_path("scripts/a.rhai ").is_err());
        assert!(validate_safe_rel_path("scripts//a.rhai").is_err());
    }

    #[test]
    fn model_id_validation_rejects_traversal_and_windows_reserved_names() {
        assert!(is_valid_model_id("otoha-20261205h-fix.1"));
        assert!(is_valid_model_id("custom_model_v2"));
        assert!(!is_valid_model_id(""));
        assert!(!is_valid_model_id("."));
        assert!(!is_valid_model_id(".."));
        assert!(!is_valid_model_id("a/b"));
        assert!(!is_valid_model_id("a\\b"));
        assert!(!is_valid_model_id("C:evil"));
        assert!(!is_valid_model_id("CON"));
        assert!(!is_valid_model_id("nul.txt"));
        assert!(!is_valid_model_id("COM1"));
        assert!(!is_valid_model_id("foo."));
        assert!(!is_valid_model_id("foo "));
    }

    #[test]
    fn omp_v2_manifest_accepts_null_engram_and_validates_head_parity() {
        let mut raw = serde_json::json!({
            "spec_version": "2.0",
            "package_kind": "model",
            "min_runtime_version": "0.4.2-rc.1",
            "required_capabilities": ["omp_v2_safetensors"],
            "syllable_scheme": "otoha_pinyin_v1",
            "metadata": {
                "model_id": "otoha-v2-null-engram",
                "display_name": "V2 Null Engram",
                "license": "Apache-2.0"
            },
            "checkpoint_sha256": "0".repeat(64),
            "components": {
                "neural_license": "Apache-2.0",
                "weights": {
                    "path": "weights.safetensors",
                    "sha256": "1".repeat(64),
                    "size_bytes": 16,
                    "format": "safetensors"
                }
            },
            "arch": {
                "family": "otoha_seq2seq_v2",
                "hidden": 64,
                "vocab_size": 16,
                "syllable_vocab_size": 4,
                "max_length": 32,
                "norm_eps": 2e-5,
                "rms_eps": 5e-6,
                "encoder": {
                    "layers": 2,
                    "heads": 4,
                    "ffn_dim": 128
                },
                "decoder": {
                    "layers": 2,
                    "heads": 4,
                    "ffn_dim": 128,
                    "engram_layer": -1
                }
            },
            "config": null,
            "engram": null,
            "tokens": vec!["<pad>"; 16],
            "syllables": vec!["<pad>", "<eos>", "ni", "hao"],
            "legal": { "2": [4], "3": [5] }
        });
        let m: OmpManifest = serde_json::from_value(raw.clone()).unwrap();
        validate_omp_v2_arch(&m).unwrap();
        let cfg = m.arch.as_ref().unwrap().to_model_config();
        assert_eq!(cfg.engram_layer, -1);
        assert!((cfg.norm_eps - 2e-5).abs() < 1e-9);
        assert!((cfg.rms_eps - 5e-6).abs() < 1e-9);
        assert!(m.engram.bucket_sizes.is_empty());

        // 编码器与解码器头数不一致时应被显式拦截
        raw["arch"]["decoder"]["heads"] = serde_json::json!(2);
        let mismatch: OmpManifest = serde_json::from_value(raw).unwrap();
        assert!(validate_omp_v2_arch(&mismatch).is_err());
    }
}
