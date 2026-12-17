//! Otoha 独立词库包规范（OLP v1.0）清单校验、能力门禁与安全解包。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    archive::{OLP_ARCHIVE_LIMITS, extract_zstd_tar_to_dir},
    manifest::{
        LexiconPolicy, RUNTIME_VERSION, SemVer, is_valid_sha256_hex, validate_safe_rel_path,
    },
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

/// OLP v1.0 规范标识。
pub const OLP_SPEC_VERSION: &str = "olp/1.0";
/// `COMPLETE` 提交锚点中的 OLP 标识行。
pub const OLP_COMPLETE_SPEC_LINE: &str = "spec=olp/1.0";
/// `manifest.json` 体积上限（4 MiB）。
pub const MAX_OLP_MANIFEST_BYTES: usize = 4 * 1024 * 1024;
/// 非信任第三方词库 `relative_boost` 硬上限裁剪。
pub const OLP_MAX_BOOST_HARD_CAP: f64 = 4.0;

/// OLP v1.0 标准能力集合（严格拒收未知能力）。
pub const OLP_SUPPORTED_CAPABILITIES: &[&str] = &[
    "olex_v1",
    "olex_v2",
    "abbr_index",
    "phrase_block_index",
    "long_phrases",
    "entry_tags",
    "tombstones",
    "extra_legal",
    "s2t_map",
    "emoji_map",
];

/// 词库包角色分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OlpRole {
    Base,
    Domain,
    Patch,
    Mapping,
}

/// 词库包推荐加载模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OlpLoadMode {
    #[default]
    Resident,
    Paged,
}

/// 跨包权重归一化模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OlpNormMode {
    LogProb,
    RelativeBoost,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OlpCompatibility {
    pub min_runtime_version: String,
    pub syllable_normalization: String,
}

fn default_page_align() -> u32 {
    4096
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OlpStorage {
    pub file: String,
    pub olex_version: u32,
    pub size_bytes: u64,
    pub sha256: String,
    #[serde(default = "default_page_align")]
    pub page_align: u32,
    #[serde(default)]
    pub recommended_load_mode: OlpLoadMode,
    #[serde(default)]
    pub present_sections: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OlpWeightScale {
    pub norm_mode: OlpNormMode,
    pub default_priority: i32,
    pub log_bias: f64,
    pub max_boost: f64,
    #[serde(default)]
    pub domain_tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OlpSourceCredit {
    pub name: String,
    pub license: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OlpMetadata {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub homepage: String,
    pub license: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub sources: Vec<OlpSourceCredit>,
}

/// OLP v1.0 词库包清单（`manifest.json`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OlpManifest {
    pub spec_version: String,
    pub lexicon_id: String,
    pub version: String,
    pub role: OlpRole,
    pub required_capabilities: Vec<String>,
    pub compatibility: OlpCompatibility,
    pub storage: OlpStorage,
    pub weight_scale: OlpWeightScale,
    #[serde(default)]
    pub policy: Option<LexiconPolicy>,
    pub metadata: OlpMetadata,
}

/// 校验 `lexicon_id` / `rule_id` 是否满足 `^[a-z0-9][a-z0-9._-]{1,63}$`，
/// 并拦截尾随点与 Windows 保留设备名以确保跨平台目录落盘安全。
pub fn is_valid_olp_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() < 2 || bytes.len() > 64 {
        return false;
    }
    if !matches!(bytes[0], b'a'..=b'z' | b'0'..=b'9') {
        return false;
    }
    if !bytes[1..]
        .iter()
        .all(|&b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-'))
    {
        return false;
    }
    super::manifest::is_valid_model_id(id)
}

/// 流式安全解包 `.olp`（`tar + zstd`）到目标空目录。
pub fn extract_olp_to_dir(olp_path: &Path, dest_dir: &Path) -> Result<()> {
    extract_zstd_tar_to_dir(olp_path, dest_dir, OLP_ARCHIVE_LIMITS, "OLP")
}

/// 校验 OLP 角色声明的必需段集合是否满足规范 §3.3。
pub fn validate_role_sections(role: OlpRole, present_sections: &[u32]) -> Result<()> {
    let has = |k: u32| present_sections.contains(&k);
    match role {
        OlpRole::Base => {
            for req in [1u32, 2, 3, 4, 7] {
                ensure!(has(req), "OLP base 词库包缺少必需段 {req}");
            }
        }
        OlpRole::Domain => {
            ensure!(has(1) && has(7), "OLP domain 词库包缺少段 1（音节）或段 7（字符串池）");
            ensure!(
                has(4) || (has(10) && has(11)),
                "OLP domain 词库包必须至少包含段 4（2-4 字词）或段 10+11（长词）"
            );
        }
        OlpRole::Patch => {
            ensure!(has(7), "OLP patch 词库包缺少段 7（字符串池）");
            ensure!(
                has(4) || (has(10) && has(11)) || has(13) || has(14),
                "OLP patch 词库包必须至少包含词组、长词、墓碑或合法字增补段之一"
            );
        }
        OlpRole::Mapping => {
            ensure!(has(7), "OLP mapping 词库包缺少段 7（字符串池）");
            ensure!(
                has(5) || has(6),
                "OLP mapping 词库包必须至少包含段 5（简繁）或段 6（Emoji）"
            );
        }
    }
    Ok(())
}

/// 按给定运行时版本校验 OLP 清单版本门禁与能力全集。
pub fn validate_olp_manifest_gate(manifest: &OlpManifest, runtime_ver_str: &str) -> Result<()> {
    ensure!(
        manifest.spec_version == OLP_SPEC_VERSION,
        "不支持的 OLP 规范版本：{}",
        manifest.spec_version
    );
    ensure!(
        is_valid_olp_id(&manifest.lexicon_id),
        "OLP lexicon_id 格式非法：{}",
        manifest.lexicon_id
    );
    ensure!(
        manifest.compatibility.syllable_normalization == "otoha_pinyin_v1",
        "不支持的音节归一化方案：{}",
        manifest.compatibility.syllable_normalization
    );
    let rt_ver = SemVer::parse(runtime_ver_str)?;
    let min_ver = SemVer::parse(&manifest.compatibility.min_runtime_version)?;
    ensure!(
        rt_ver >= min_ver,
        "OLP 词库包 {} 要求运行时 >= {}（当前 {}）",
        manifest.lexicon_id,
        manifest.compatibility.min_runtime_version,
        runtime_ver_str
    );

    ensure!(
        !manifest.required_capabilities.is_empty(),
        "OLP required_capabilities 不能为空"
    );
    let supported: HashSet<&str> = OLP_SUPPORTED_CAPABILITIES.iter().copied().collect();
    for cap in &manifest.required_capabilities {
        if !supported.contains(cap.as_str()) {
            bail!(
                "当前运行时不支持 OLP 词库包 {} 声明的能力：{cap}",
                manifest.lexicon_id
            );
        }
    }

    let _ = validate_safe_rel_path(&manifest.storage.file)?;
    ensure!(
        matches!(manifest.storage.olex_version, 1 | 2),
        "不支持的 OLEX 文件版本：{}",
        manifest.storage.olex_version
    );
    ensure!(
        is_valid_sha256_hex(&manifest.storage.sha256),
        "OLP storage.sha256 格式非法"
    );
    ensure!(
        manifest.storage.page_align >= 8 && manifest.storage.page_align.is_power_of_two(),
        "OLP storage.page_align 必须为 >= 8 的 2 的幂"
    );
    ensure!(
        manifest.weight_scale.log_bias.is_finite()
            && manifest.weight_scale.max_boost.is_finite()
            && manifest.weight_scale.max_boost >= 0.0,
        "OLP weight_scale 数值参数非法"
    );
    ensure!(
        !manifest.metadata.name.trim().is_empty() && !manifest.metadata.license.trim().is_empty(),
        "OLP metadata.name 与 metadata.license 不能为空"
    );
    if !manifest.storage.present_sections.is_empty() {
        validate_role_sections(manifest.role, &manifest.storage.present_sections)?;
    }
    Ok(())
}

/// 校验目录中的 `COMPLETE` 与 `manifest.json`，返回解析并门禁通过的 OLP 清单及词库文件路径。
pub fn read_and_verify_olp_dir(dir: &Path) -> Result<(OlpManifest, PathBuf)> {
    read_and_verify_olp_dir_for_version(dir, RUNTIME_VERSION)
}

/// 支持自定义运行时版本（便于单元测试门禁边界）的 OLP 目录读取校验器。
pub fn read_and_verify_olp_dir_for_version(
    dir: &Path,
    runtime_ver: &str,
) -> Result<(OlpManifest, PathBuf)> {
    let complete_path = dir.join("COMPLETE");
    let manifest_path = dir.join("manifest.json");
    let complete_meta = fs::symlink_metadata(&complete_path)
        .context("缺少 OLP 提交锚点文件 COMPLETE")?;
    ensure!(
        complete_meta.file_type().is_file(),
        "OLP COMPLETE 必须是普通文件（禁止符号链接或目录）"
    );
    ensure!(
        complete_meta.len() <= 64 * 1024,
        "OLP COMPLETE 超过 64 KiB 上限"
    );
    let meta = fs::symlink_metadata(&manifest_path)
        .context("缺少 OLP 清单文件 manifest.json")?;
    ensure!(
        meta.file_type().is_file(),
        "OLP manifest.json 必须是普通文件（禁止符号链接或目录）"
    );
    ensure!(
        meta.len() <= MAX_OLP_MANIFEST_BYTES as u64,
        "OLP manifest.json 超过 4 MiB 上限"
    );
    let manifest_bytes = fs::read(&manifest_path)?;
    let manifest_sha = format!("{:x}", Sha256::digest(&manifest_bytes));
    let complete_text = fs::read_to_string(&complete_path)?;
    ensure!(
        complete_text.lines().any(|l| l.trim() == OLP_COMPLETE_SPEC_LINE),
        "OLP COMPLETE 缺少 {OLP_COMPLETE_SPEC_LINE}"
    );
    let expected_sha_line = format!("manifest_sha256={manifest_sha}");
    ensure!(
        complete_text.lines().any(|l| l.trim() == expected_sha_line),
        "OLP COMPLETE 中 manifest_sha256 校验失败"
    );

    let manifest: OlpManifest =
        serde_json::from_slice(&manifest_bytes).context("解析 OLP manifest.json 失败")?;
    validate_olp_manifest_gate(&manifest, runtime_ver)?;
    let olex_rel = validate_safe_rel_path(&manifest.storage.file)?;
    let olex_path = dir.join(olex_rel);
    let olex_meta = fs::symlink_metadata(&olex_path)
        .with_context(|| format!("OLP 词库文件不存在：{}", olex_path.display()))?;
    ensure!(
        olex_meta.file_type().is_file(),
        "OLP 词库文件必须是普通文件（禁止符号链接或目录）：{}",
        olex_path.display()
    );
    ensure!(
        olex_meta.len() == manifest.storage.size_bytes,
        "OLP 词库文件长度与清单不一致（预期 {}，实际 {}）",
        manifest.storage.size_bytes,
        olex_meta.len()
    );
    Ok((manifest, olex_path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn olp_id_rejects_windows_reserved_and_trailing_dot() {
        assert!(is_valid_olp_id("otoha-base-zh"));
        assert!(is_valid_olp_id("acg_pack.v1"));
        assert!(is_valid_olp_id("ab"));
        assert!(is_valid_olp_id(&"a".repeat(64)));
        assert!(!is_valid_olp_id("a"));
        assert!(!is_valid_olp_id(&"a".repeat(65)));
        assert!(!is_valid_olp_id("-abc"));
        assert!(!is_valid_olp_id("abc!d"));
        assert!(!is_valid_olp_id("con"));
        assert!(!is_valid_olp_id("nul.pack"));
        assert!(!is_valid_olp_id("com1"));
        assert!(!is_valid_olp_id("pack."));
    }

    #[test]
    fn olp_role_sections_and_manifest_gate_enforce_all_boundaries() {
        // 1. 各角色必需段校验
        assert!(validate_role_sections(OlpRole::Base, &[1, 2, 3, 4, 7]).is_ok());
        assert!(validate_role_sections(OlpRole::Base, &[1, 2, 3, 7]).is_err());

        assert!(validate_role_sections(OlpRole::Domain, &[1, 4, 7]).is_ok());
        assert!(validate_role_sections(OlpRole::Domain, &[1, 7, 10, 11]).is_ok());
        assert!(validate_role_sections(OlpRole::Domain, &[1, 7, 10]).is_err());
        assert!(validate_role_sections(OlpRole::Domain, &[4, 7]).is_err());
        assert!(validate_role_sections(OlpRole::Domain, &[1, 4]).is_err());

        assert!(validate_role_sections(OlpRole::Patch, &[7, 13]).is_ok());
        assert!(validate_role_sections(OlpRole::Patch, &[7, 14]).is_ok());
        assert!(validate_role_sections(OlpRole::Patch, &[7, 10, 11]).is_ok());
        assert!(validate_role_sections(OlpRole::Patch, &[7, 10]).is_err());
        assert!(validate_role_sections(OlpRole::Patch, &[7]).is_err());

        assert!(validate_role_sections(OlpRole::Mapping, &[5, 7]).is_ok());
        assert!(validate_role_sections(OlpRole::Mapping, &[6, 7]).is_ok());
        assert!(validate_role_sections(OlpRole::Mapping, &[7]).is_err());

        // 2. 清单门禁边界：page_align、weight_scale、metadata 与运行时版本
        let base_manifest = || OlpManifest {
            spec_version: OLP_SPEC_VERSION.into(),
            lexicon_id: "otoha-domain-tech".into(),
            version: "1.0.0".into(),
            role: OlpRole::Domain,
            required_capabilities: vec!["olex_v2".into()],
            compatibility: OlpCompatibility {
                min_runtime_version: "0.4.2-rc.1".into(),
                syllable_normalization: "otoha_pinyin_v1".into(),
            },
            storage: OlpStorage {
                file: "lexicon.olex".into(),
                olex_version: 2,
                size_bytes: 256,
                sha256: "a".repeat(64),
                page_align: 8,
                recommended_load_mode: OlpLoadMode::Resident,
                present_sections: vec![1, 4, 7],
            },
            weight_scale: OlpWeightScale {
                norm_mode: OlpNormMode::RelativeBoost,
                default_priority: 10,
                log_bias: 0.0,
                max_boost: 0.0,
                domain_tags: vec![],
            },
            policy: None,
            metadata: OlpMetadata {
                name: "Tech Pack".into(),
                description: String::new(),
                author: String::new(),
                homepage: String::new(),
                license: "MIT".into(),
                created_at: String::new(),
                sources: vec![],
            },
        };

        assert!(validate_olp_manifest_gate(&base_manifest(), "0.4.2-rc.1").is_ok());
        assert!(validate_olp_manifest_gate(&base_manifest(), "0.4.1").is_err());

        let mut m = base_manifest();
        m.storage.page_align = 4;
        assert!(validate_olp_manifest_gate(&m, "0.4.2-rc.1").is_err());
        m.storage.page_align = 12;
        assert!(validate_olp_manifest_gate(&m, "0.4.2-rc.1").is_err());

        let mut m = base_manifest();
        m.weight_scale.max_boost = -0.1;
        assert!(validate_olp_manifest_gate(&m, "0.4.2-rc.1").is_err());
        m.weight_scale.max_boost = f64::NAN;
        assert!(validate_olp_manifest_gate(&m, "0.4.2-rc.1").is_err());
        m.weight_scale.max_boost = 1.0;
        m.weight_scale.log_bias = f64::INFINITY;
        assert!(validate_olp_manifest_gate(&m, "0.4.2-rc.1").is_err());

        let mut m = base_manifest();
        m.metadata.name = "   ".into();
        assert!(validate_olp_manifest_gate(&m, "0.4.2-rc.1").is_err());
        let mut m = base_manifest();
        m.metadata.license = "  ".into();
        assert!(validate_olp_manifest_gate(&m, "0.4.2-rc.1").is_err());

        // 3. COMPLETE 缺少 spec=olp/1.0 必须拒收
        let tmp = std::env::temp_dir().join(format!("otoha-olp-gate-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();
        let m_bytes = serde_json::to_vec(&base_manifest()).unwrap();
        let m_sha = format!("{:x}", Sha256::digest(&m_bytes));
        fs::write(tmp.join("manifest.json"), &m_bytes).unwrap();
        fs::write(tmp.join("lexicon.olex"), vec![0u8; 256]).unwrap();
        fs::write(tmp.join("COMPLETE"), format!("spec=omp/1.0\nmanifest_sha256={m_sha}\n")).unwrap();
        assert!(read_and_verify_olp_dir_for_version(&tmp, "0.4.2-rc.1").is_err());
        fs::write(
            tmp.join("COMPLETE"),
            format!("{OLP_COMPLETE_SPEC_LINE}\nmanifest_sha256={}\n", "0".repeat(64)),
        )
        .unwrap();
        assert!(read_and_verify_olp_dir_for_version(&tmp, "0.4.2-rc.1").is_err());
        fs::write(tmp.join("COMPLETE"), format!("{OLP_COMPLETE_SPEC_LINE}\nmanifest_sha256={m_sha}\n")).unwrap();
        assert!(read_and_verify_olp_dir_for_version(&tmp, "0.4.2-rc.1").is_ok());
        let _ = fs::remove_dir_all(&tmp);
    }
}
