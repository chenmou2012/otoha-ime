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

/// 当前运行时实现的 OMP 规范版本。
pub const OMP_SPEC_VERSION: &str = "1.0";
/// `COMPLETE` 提交锚点中的规范标识行。
pub const OMP_COMPLETE_SPEC_LINE: &str = "spec=omp/1.0";
/// 当前编译期 `otoha-runtime` 语义化版本号。
pub const RUNTIME_VERSION: &str = env!("CARGO_PKG_VERSION");
/// 当前运行时支持的最高 ONNX Runtime C API 门禁基线。
pub const RUNTIME_ORT_API: u32 = 24;

/// `manifest.json` 与 `lexicon_rules.json` 的读取体积上限，防止恶意超大文件耗尽内存。
pub const MAX_MANIFEST_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_RULES_BYTES: usize = 4 * 1024 * 1024;

/// 当前运行时具备的标准模型能力标识清单。
pub const SUPPORTED_CAPABILITIES: &[&str] = &[
    "onnx_v2",
    "lm_head_f32",
    "decoder_engram_hanzi",
    "decoder_engram_dual_modal",
    "encoder_engram",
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

/// 校验清单内引用的相对路径是否安全（禁止绝对路径、父目录穿越与驱动器前缀）。
pub fn validate_safe_rel_path(rel: &str) -> Result<&Path> {
    let trimmed = rel.trim();
    ensure!(!trimmed.is_empty(), "模型部件路径不能为空");
    ensure!(
        !trimmed.contains('\\') && !trimmed.contains(':'),
        "模型部件路径必须使用 POSIX 相对路径：{rel}"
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
pub struct ModelComponents {
    pub neural_license: String,
    pub encoder: OnnxComponentSpec,
    pub decoder: OnnxComponentSpec,
    pub lm_head: LmHeadComponentSpec,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelConfig {
    pub syllables: usize,
    pub tokens: usize,
    pub hidden: usize,
    pub heads: usize,
    pub decoder_layers: usize,
    pub max_length: usize,
    #[serde(default)]
    pub engram_mode: String,
    pub engram_max_ngram: usize,
    pub engram_heads: usize,
    pub pinyin_constrained_loss: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
pub struct OmpManifest {
    pub spec_version: String,
    pub min_runtime_version: String,
    #[serde(default)]
    pub max_runtime_version: Option<String>,
    pub min_ort_api: u32,
    pub required_capabilities: Vec<String>,
    pub metadata: ModelMetadata,
    pub checkpoint_sha256: String,
    #[serde(default)]
    pub step: u64,
    pub components: ModelComponents,
    pub lexicon: LexiconBundleSpec,
    #[serde(default)]
    pub recommended_decoding: Option<RecommendedDecoding>,
    pub config: ModelConfig,
    pub tokens: Vec<String>,
    pub syllables: Vec<String>,
    pub legal: HashMap<String, Vec<usize>>,
    pub engram: EngramSpec,
    #[serde(default)]
    pub encoder_engram: Option<EncoderEngramSpec>,
    #[serde(default)]
    pub quantization: Option<serde_json::Value>,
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

/// 按指定运行时版本与 ONNX Runtime API 上限校验 OMP 清单门禁。
pub fn validate_manifest_gate(
    manifest: &OmpManifest,
    runtime_ver_str: &str,
    supported_ort_api: u32,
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

    if manifest.spec_version != OMP_SPEC_VERSION {
        report.incompatibility_reason = Some(format!(
            "不支持的模型包规范版本 OMP {}（当前运行时仅支持 OMP {}）",
            manifest.spec_version, OMP_SPEC_VERSION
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

    if manifest.min_ort_api > supported_ort_api {
        report.incompatibility_reason = Some(format!(
            "该模型包要求 ONNX Runtime C API >= {}，当前运行时支持上限为 {}",
            manifest.min_ort_api, supported_ort_api
        ));
        return report;
    }

    if manifest.required_capabilities.is_empty() {
        report.incompatibility_reason =
            Some("manifest.required_capabilities 不能为空".to_owned());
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

/// 按当前编译的 `otoha-runtime` 版本与能力表校验清单门禁。
pub fn validate_for_current_runtime(manifest: &OmpManifest) -> CompatibilityReport {
    validate_manifest_gate(manifest, RUNTIME_VERSION, RUNTIME_ORT_API)
}

/// 校验 `COMPLETE` 锚点并读取解析 `manifest.json`。
pub fn read_and_verify_manifest(dir: &Path) -> Result<OmpManifest> {
    let complete_path = dir.join("COMPLETE");
    let manifest_path = dir.join("manifest.json");
    ensure!(complete_path.is_file(), "缺少 OMP 提交锚点文件 COMPLETE");
    ensure!(manifest_path.is_file(), "缺少 OMP 清单文件 manifest.json");

    let meta = fs::metadata(&manifest_path)?;
    ensure!(
        meta.len() as usize <= MAX_MANIFEST_BYTES,
        "manifest.json 体积超过上限（{} 字节）",
        MAX_MANIFEST_BYTES
    );
    let manifest_bytes = fs::read(&manifest_path)?;
    let manifest_sha = format!("{:x}", Sha256::digest(&manifest_bytes));
    let complete_meta = fs::metadata(&complete_path)?;
    ensure!(
        complete_meta.len() <= 64 * 1024,
        "COMPLETE 锚点文件体积异常过大"
    );
    let complete_text = fs::read_to_string(&complete_path)?;
    let has_spec = complete_text
        .lines()
        .any(|l| l.trim() == OMP_COMPLETE_SPEC_LINE);
    let expected_sha_line = format!("manifest_sha256={manifest_sha}");
    let has_sha = complete_text
        .lines()
        .any(|l| l.trim() == expected_sha_line);
    ensure!(
        has_spec,
        "COMPLETE 缺少 OMP v1.0 规范标识（需要 {OMP_COMPLETE_SPEC_LINE}）"
    );
    ensure!(has_sha, "COMPLETE 中的 manifest_sha256 校验不匹配");

    let manifest: OmpManifest =
        serde_json::from_slice(&manifest_bytes).context("解析 OMP v1.0 manifest.json 失败")?;
    ensure!(
        !manifest.metadata.model_id.is_empty()
            && !manifest.metadata.model_id.contains('/')
            && !manifest.metadata.model_id.contains('\\')
            && !manifest.metadata.model_id.contains(".."),
        "manifest.metadata.model_id 不合法"
    );
    Ok(manifest)
}


#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest(min_rt: &str, max_rt: Option<&str>, caps: Vec<&str>) -> OmpManifest {
        OmpManifest {
            spec_version: "1.0".into(),
            min_runtime_version: min_rt.into(),
            max_runtime_version: max_rt.map(ToOwned::to_owned),
            min_ort_api: 24,
            required_capabilities: caps.into_iter().map(ToOwned::to_owned).collect(),
            metadata: ModelMetadata {
                model_id: "otoha-test-pack".into(),
                display_name: "Test Pack".into(),
                version: "1".into(),
                license: "Apache-2.0".into(),
                architecture: "8E3D".into(),
                created_at: String::new(),
                homepage: String::new(),
            },
            checkpoint_sha256: "0".repeat(64),
            step: 100,
            components: ModelComponents {
                neural_license: "Apache-2.0".into(),
                encoder: OnnxComponentSpec {
                    path: "encoder.onnx".into(),
                    sha256: "1".repeat(64),
                    size_bytes: 10,
                    format: "onnx".into(),
                    inputs: vec![],
                    outputs: vec![],
                },
                decoder: OnnxComponentSpec {
                    path: "decoder.onnx".into(),
                    sha256: "2".repeat(64),
                    size_bytes: 10,
                    format: "onnx".into(),
                    inputs: vec![],
                    outputs: vec![],
                },
                lm_head: LmHeadComponentSpec {
                    path: "lm_head.bin".into(),
                    sha256: "3".repeat(64),
                    size_bytes: 10,
                    format: "raw_f32_le".into(),
                    layout: "weights_row_major_then_bias".into(),
                    rows: 16,
                    cols: 16,
                    has_bias: true,
                },
            },
            lexicon: LexiconBundleSpec {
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
            },
            recommended_decoding: None,
            config: ModelConfig {
                syllables: 10,
                tokens: 16,
                hidden: 16,
                heads: 2,
                decoder_layers: 1,
                max_length: 32,
                engram_mode: "hanzi".into(),
                engram_max_ngram: 2,
                engram_heads: 1,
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
            quantization: None,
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
    fn runtime_version_and_capability_gate_enforces_bounds() {
        let ok_m = sample_manifest("0.4.0", None, vec!["onnx_v2", "lm_head_f32", "olex_v1"]);
        assert!(validate_manifest_gate(&ok_m, "0.4.0", 24).compatible);
        assert!(validate_manifest_gate(&ok_m, "0.5.0", 24).compatible);

        let too_new = sample_manifest("0.5.0", None, vec!["onnx_v2", "olex_v1"]);
        let rep = validate_manifest_gate(&too_new, "0.4.0", 24);
        assert!(!rep.compatible);
        assert!(
            rep.incompatibility_reason
                .as_deref()
                .unwrap_or("")
                .contains("0.5.0")
        );

        let capped = sample_manifest("0.4.0", Some("0.4.9"), vec!["onnx_v2"]);
        assert!(!validate_manifest_gate(&capped, "0.5.0", 24).compatible);

        let unknown_cap = sample_manifest("0.4.0", None, vec!["onnx_v2", "future_int4_lm_head"]);
        let rep_cap = validate_manifest_gate(&unknown_cap, "0.4.0", 24);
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
    }

}
