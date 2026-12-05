//! Otoha 可编程规则包规范（ORP v1.0）归档解包、清单门禁、文件完整性与配置裁剪。
//!
//! 严格遵循 `docs/RULE_STANDARD_V1.md` §2–§3：
//! - 校验 `COMPLETE`（`spec=orp/1.0`）与 `manifest.json`（<= 1 MiB）；
//! - 强制目录白名单（`.rhai` 仅限 `scripts/` 且 <= 64 个，静态数据仅限 `data/` 且 <= 32 个）；
//! - 校验 `manifest.files` 全部 SHA-256，严禁加载磁盘上未登记的野生 `.rhai` 文件；
//! - 严格校验 `required_capabilities`、`permissions` 枚举及 `settings` 强类型默认值与边界裁剪。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    archive::{ORP_ARCHIVE_LIMITS, extract_zstd_tar_to_dir},
    manifest::{RUNTIME_VERSION, SemVer, is_valid_sha256_hex, validate_safe_rel_path},
    olp::is_valid_olp_id,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

pub const ORP_SPEC_VERSION: &str = "orp/1.0";
pub const ORP_COMPLETE_SPEC_LINE: &str = "spec=orp/1.0";
pub const MAX_ORP_MANIFEST_BYTES: usize = 1024 * 1024;
pub const MAX_ORP_SINGLE_FILE_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_ORP_SCRIPT_FILES: usize = 64;
pub const MAX_ORP_DATA_FILES: usize = 32;

/// ORP v1.0 标准能力集合（遇到任意未知能力必须拒收）。
pub const ORP_SUPPORTED_CAPABILITIES: &[&str] = &[
    "rhai_otoha_v1",
    "hook_segment",
    "hook_decode_bias",
    "hook_candidates",
    "hook_commit",
    "lexicon_query",
    "pack_data",
];

/// ORP v1.0 最小权限枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrpPermission {
    ReadAppContext,
    ReadSurroundingText,
    ReadClock,
    RewriteCommit,
}

/// ORP v1.0 五大生命周期钩子标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrpHook {
    OnInit,
    OnSegment,
    OnDecodeBias,
    OnCandidates,
    OnCommit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrpSettingType {
    Bool,
    Int,
    Float,
    String,
    Enum,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrpSettingDef {
    pub key: String,
    #[serde(rename = "type")]
    pub kind: OrpSettingType,
    pub default: serde_json::Value,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub options: Vec<String>,
    pub label: String,
    #[serde(default)]
    pub description: String,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrpScriptEntry {
    pub id: String,
    pub path: String,
    #[serde(default = "default_true")]
    pub enabled_by_default: bool,
    #[serde(default)]
    pub priority: i32,
    pub hooks: Vec<OrpHook>,
    #[serde(default)]
    pub app_categories: Vec<String>,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrpCompatibility {
    pub min_runtime_version: String,
    pub rhai_api_version: u32,
    pub syllable_normalization: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrpMetadata {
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
}

/// ORP v1.0 清单结构（`manifest.json`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrpManifest {
    pub spec_version: String,
    pub rule_id: String,
    pub version: String,
    pub required_capabilities: Vec<String>,
    pub compatibility: OrpCompatibility,
    pub default_priority: i32,
    #[serde(default)]
    pub permissions: Vec<OrpPermission>,
    #[serde(default)]
    pub settings: Vec<OrpSettingDef>,
    pub scripts: Vec<OrpScriptEntry>,
    pub files: HashMap<String, String>,
    pub metadata: OrpMetadata,
}

impl OrpManifest {
    pub fn has_permission(&self, perm: OrpPermission) -> bool {
        self.permissions.contains(&perm)
    }

    pub fn has_capability(&self, cap: &str) -> bool {
        self.required_capabilities.iter().any(|c| c == cap)
    }

    /// 按 `manifest.settings` 校验并裁剪用户覆盖配置，缺失项回填默认值。
    pub fn resolve_settings(
        &self,
        overrides: &HashMap<String, serde_json::Value>,
    ) -> HashMap<String, serde_json::Value> {
        let mut out = HashMap::with_capacity(self.settings.len());
        for def in &self.settings {
            let raw = overrides.get(&def.key).unwrap_or(&def.default);
            let sanitized = sanitize_setting_value(def, raw);
            out.insert(def.key.clone(), sanitized);
        }
        out
    }
}

fn sanitize_setting_value(def: &OrpSettingDef, raw: &serde_json::Value) -> serde_json::Value {
    match def.kind {
        OrpSettingType::Bool => raw
            .as_bool()
            .or_else(|| def.default.as_bool())
            .map(serde_json::Value::Bool)
            .unwrap_or(serde_json::Value::Bool(false)),
        OrpSettingType::Int => {
            let mut v = raw
                .as_i64()
                .or_else(|| def.default.as_i64())
                .unwrap_or(0);
            if let Some(lo) = def.min {
                v = v.max(lo as i64);
            }
            if let Some(hi) = def.max {
                v = v.min(hi as i64);
            }
            serde_json::Value::from(v)
        }
        OrpSettingType::Float => {
            let mut v = raw
                .as_f64()
                .filter(|x| x.is_finite())
                .or_else(|| def.default.as_f64().filter(|x| x.is_finite()))
                .unwrap_or(0.0);
            if let Some(lo) = def.min {
                v = v.max(lo);
            }
            if let Some(hi) = def.max {
                v = v.min(hi);
            }
            serde_json::Value::from(v)
        }
        OrpSettingType::String => raw
            .as_str()
            .or_else(|| def.default.as_str())
            .map(|s| serde_json::Value::String(s.to_owned()))
            .unwrap_or_else(|| serde_json::Value::String(String::new())),
        OrpSettingType::Enum => {
            let cand = raw.as_str().or_else(|| def.default.as_str()).unwrap_or("");
            if def.options.iter().any(|o| o == cand) {
                serde_json::Value::String(cand.to_owned())
            } else {
                let fallback = def
                    .default
                    .as_str()
                    .filter(|d| def.options.iter().any(|o| o == d))
                    .or_else(|| def.options.first().map(String::as_str))
                    .unwrap_or("");
                serde_json::Value::String(fallback.to_owned())
            }
        }
    }
}

/// 校验脚本 `id` 或配置项 `key` 是否满足 `^[a-z][a-z0-9_]{0,31}$`。
pub fn is_valid_orp_ident(ident: &str) -> bool {
    let b = ident.as_bytes();
    if b.is_empty() || b.len() > 32 {
        return false;
    }
    if !b[0].is_ascii_lowercase() {
        return false;
    }
    b[1..]
        .iter()
        .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

/// 流式安全解包 `.orp`（`tar + zstd`）到目标空目录。
pub fn extract_orp_to_dir(orp_path: &Path, dest_dir: &Path) -> Result<()> {
    extract_zstd_tar_to_dir(orp_path, dest_dir, ORP_ARCHIVE_LIMITS, "ORP")
}

/// 递归扫描目录内所有相对路径（拒绝符号链接），校验目录白名单与未登记野生 `.rhai` 文件。
fn scan_and_validate_orp_tree(root: &Path, registered_files: &HashMap<String, String>) -> Result<()> {
    let mut stack = vec![(root.to_path_buf(), String::new())];
    let mut script_count = 0usize;
    let mut data_count = 0usize;

    while let Some((dir, prefix)) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let ft = entry.file_type()?;
            ensure!(!ft.is_symlink(), "ORP 包严禁包含符号链接：{}", entry.path().display());
            let name = entry
                .file_name()
                .to_str()
                .context("ORP 文件名包含非法 UTF-8")?
                .to_owned();
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };

            if ft.is_dir() {
                ensure!(
                    rel == "scripts"
                        || rel.starts_with("scripts/")
                        || rel == "data"
                        || rel.starts_with("data/"),
                    "ORP 目录超出白名单（仅允许 scripts/ 与 data/）：{rel}"
                );
                stack.push((entry.path(), rel));
                continue;
            }

            ensure!(ft.is_file(), "ORP 包仅允许普通文件与目录：{rel}");
            let meta = entry.metadata()?;
            ensure!(
                meta.len() <= MAX_ORP_SINGLE_FILE_BYTES,
                "ORP 单文件超过 4 MiB 上限：{rel}"
            );

            if !rel.contains('/') {
                ensure!(
                    matches!(
                        rel.as_str(),
                        "COMPLETE" | "manifest.json" | "LICENSE" | "NOTICE" | "README.md"
                    ),
                    "ORP 根目录存在白名单外文件：{rel}"
                );
                continue;
            }

            if rel.starts_with("scripts/") {
                ensure!(rel.ends_with(".rhai"), "scripts/ 下仅允许 .rhai 文件：{rel}");
                script_count += 1;
                ensure!(
                    script_count <= MAX_ORP_SCRIPT_FILES,
                    "ORP scripts/ 内脚本数超过 {MAX_ORP_SCRIPT_FILES} 上限"
                );
                ensure!(
                    registered_files.contains_key(&rel),
                    "检测到未登记在 manifest.files 中的野生脚本文件：{rel}"
                );
            } else if rel.starts_with("data/") {
                data_count += 1;
                ensure!(
                    data_count <= MAX_ORP_DATA_FILES,
                    "ORP data/ 内数据文件数超过 {MAX_ORP_DATA_FILES} 上限"
                );
                ensure!(
                    registered_files.contains_key(&rel),
                    "检测到未登记在 manifest.files 中的野生数据文件：{rel}"
                );
            } else {
                bail!("ORP 文件位于允许目录之外：{rel}");
            }
        }
    }
    Ok(())
}

/// 校验本地已安装 ORP v1.0 目录的 `COMPLETE`、`manifest.json`、门禁、目录白名单与全部文件 SHA-256。
pub fn read_and_verify_orp_dir(dir: &Path) -> Result<OrpManifest> {
    read_and_verify_orp_dir_for_version(dir, RUNTIME_VERSION)
}

/// 支持自定义运行时版本边界的 ORP 目录校验器（便于单元测试）。
pub fn read_and_verify_orp_dir_for_version(dir: &Path, runtime_ver: &str) -> Result<OrpManifest> {
    let complete_path = dir.join("COMPLETE");
    let manifest_path = dir.join("manifest.json");
    let complete_meta = fs::symlink_metadata(&complete_path)
        .context("缺少 ORP 提交锚点文件 COMPLETE")?;
    ensure!(
        complete_meta.file_type().is_file(),
        "ORP COMPLETE 必须是普通文件（禁止符号链接或目录）"
    );
    ensure!(
        complete_meta.len() <= 64 * 1024,
        "ORP COMPLETE 超过 64 KiB 上限"
    );
    let m_meta = fs::symlink_metadata(&manifest_path)
        .context("缺少 ORP 清单文件 manifest.json")?;
    ensure!(
        m_meta.file_type().is_file(),
        "ORP manifest.json 必须是普通文件（禁止符号链接或目录）"
    );
    ensure!(
        m_meta.len() <= MAX_ORP_MANIFEST_BYTES as u64,
        "ORP manifest.json 超过 1 MiB 上限"
    );
    let manifest_bytes = fs::read(&manifest_path)?;
    let manifest_sha = format!("{:x}", Sha256::digest(&manifest_bytes));
    let complete_text = fs::read_to_string(&complete_path)?;
    ensure!(
        complete_text.lines().any(|l| l.trim() == ORP_COMPLETE_SPEC_LINE),
        "ORP COMPLETE 缺少 {ORP_COMPLETE_SPEC_LINE}"
    );
    let expected_sha = format!("manifest_sha256={manifest_sha}");
    ensure!(
        complete_text.lines().any(|l| l.trim() == expected_sha),
        "ORP COMPLETE 中 manifest_sha256 校验失败"
    );

    let manifest: OrpManifest =
        serde_json::from_slice(&manifest_bytes).context("解析 ORP manifest.json 失败")?;
    ensure!(
        manifest.spec_version == ORP_SPEC_VERSION,
        "不支持的 ORP 规范版本：{}",
        manifest.spec_version
    );
    ensure!(
        is_valid_olp_id(&manifest.rule_id),
        "ORP rule_id 格式非法：{}",
        manifest.rule_id
    );
    ensure!(
        manifest.compatibility.rhai_api_version == 1,
        "不支持的 ORP rhai_api_version：{}",
        manifest.compatibility.rhai_api_version
    );
    ensure!(
        manifest.compatibility.syllable_normalization == "otoha_pinyin_v1",
        "不支持的 ORP 音节归一化方案：{}",
        manifest.compatibility.syllable_normalization
    );
    let rt_ver = SemVer::parse(runtime_ver)?;
    let min_ver = SemVer::parse(&manifest.compatibility.min_runtime_version)?;
    ensure!(
        rt_ver >= min_ver,
        "ORP 规则包 {} 要求运行时 >= {}（当前 {}）",
        manifest.rule_id,
        manifest.compatibility.min_runtime_version,
        runtime_ver
    );

    // 能力全集严格校验
    ensure!(
        manifest.has_capability("rhai_otoha_v1"),
        "ORP required_capabilities 必须包含 rhai_otoha_v1"
    );
    let supported: HashSet<&str> = ORP_SUPPORTED_CAPABILITIES.iter().copied().collect();
    for cap in &manifest.required_capabilities {
        ensure!(
            supported.contains(cap.as_str()),
            "当前运行时不支持 ORP 声明的能力：{cap}"
        );
    }

    // 校验 settings key 合法唯一与范围参数合法性
    let mut setting_keys = HashSet::new();
    for s in &manifest.settings {
        ensure!(is_valid_orp_ident(&s.key), "ORP 配置项 key 非法：{}", s.key);
        ensure!(setting_keys.insert(&s.key), "ORP 配置项 key 重复：{}", s.key);
        if let Some(lo) = s.min {
            ensure!(lo.is_finite(), "ORP 配置项 {} 的 min 必须为有限数", s.key);
        }
        if let Some(hi) = s.max {
            ensure!(hi.is_finite(), "ORP 配置项 {} 的 max 必须为有限数", s.key);
        }
        if let (Some(lo), Some(hi)) = (s.min, s.max) {
            ensure!(lo <= hi, "ORP 配置项 {} 的 min 不能大于 max", s.key);
        }
    }

    // 校验脚本声明与能力一致性
    ensure!(
        !manifest.scripts.is_empty() && manifest.scripts.len() <= MAX_ORP_SCRIPT_FILES,
        "ORP scripts 列表长度非法"
    );
    let mut script_ids = HashSet::new();
    for sc in &manifest.scripts {
        ensure!(is_valid_orp_ident(&sc.id), "ORP 脚本 id 非法：{}", sc.id);
        ensure!(script_ids.insert(&sc.id), "ORP 脚本 id 重复：{}", sc.id);
        ensure!(
            sc.path.starts_with("scripts/") && sc.path.ends_with(".rhai"),
            "ORP 脚本路径必须位于 scripts/*.rhai：{}",
            sc.path
        );
        let _ = validate_safe_rel_path(&sc.path)?;
        ensure!(
            manifest.files.contains_key(&sc.path),
            "ORP 入口脚本未登记在 manifest.files：{}",
            sc.path
        );
        for &h in &sc.hooks {
            let req_cap = match h {
                OrpHook::OnInit => None,
                OrpHook::OnSegment => Some("hook_segment"),
                OrpHook::OnDecodeBias => Some("hook_decode_bias"),
                OrpHook::OnCandidates => Some("hook_candidates"),
                OrpHook::OnCommit => Some("hook_commit"),
            };
            if let Some(cap) = req_cap {
                ensure!(
                    manifest.has_capability(cap),
                    "脚本 {} 订阅了 {:?} 但 required_capabilities 未声明 {cap}",
                    sc.id,
                    h
                );
            }
        }
    }

    // 校验 manifest.files 全部条目路径安全与 SHA-256 精确一致
    for (rel, exp_sha) in &manifest.files {
        let _ = validate_safe_rel_path(rel)?;
        ensure!(
            (rel.starts_with("scripts/") && rel.ends_with(".rhai")) || rel.starts_with("data/"),
            "manifest.files 包含非法目录路径：{rel}"
        );
        ensure!(
            is_valid_sha256_hex(exp_sha),
            "manifest.files[{rel}] 的 SHA-256 格式非法"
        );
        let full = dir.join(rel);
        let file_meta = fs::symlink_metadata(&full)
            .with_context(|| format!("manifest.files 声明的文件缺失：{rel}"))?;
        ensure!(
            file_meta.file_type().is_file(),
            "manifest.files 声明的条目必须是普通文件（禁止符号链接或目录）：{rel}"
        );
        ensure!(
            file_meta.len() <= MAX_ORP_SINGLE_FILE_BYTES,
            "ORP 文件超过 4 MiB 上限：{rel}"
        );
        let bytes = fs::read(&full)?;
        ensure!(
            bytes.len() as u64 <= MAX_ORP_SINGLE_FILE_BYTES,
            "ORP 文件超过 4 MiB 上限：{rel}"
        );
        let act_sha = format!("{:x}", Sha256::digest(&bytes));
        ensure!(act_sha == *exp_sha, "ORP 文件 SHA-256 校验失败：{rel}");
    }

    // 扫描目录树确保不存在未登记的野生 .rhai 或数据文件
    scan_and_validate_orp_tree(dir, &manifest.files)?;

    ensure!(
        !manifest.metadata.name.trim().is_empty() && !manifest.metadata.license.trim().is_empty(),
        "ORP metadata.name 与 metadata.license 不能为空"
    );

    Ok(manifest)
}

/// 校验并规范化 ORP 内部 `import` 模块路径（固定以 `<orp_root>/scripts/` 为根，禁止穿越与外部路径）。
pub fn resolve_intra_pack_module_rel_path(module_spec: &str) -> Result<String> {
    let trimmed = module_spec.trim();
    ensure!(!trimmed.is_empty(), "ORP import 模块路径不能为空");
    ensure!(
        !trimmed.starts_with('/')
            && !trimmed.contains("..")
            && !trimmed.contains('\\')
            && !trimmed.contains(':'),
        "ORP import 检测到非法路径穿越或外部路径：{trimmed}"
    );
    ensure!(
        trimmed.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'/' | b'.')
        }),
        "ORP import 模块路径包含非法字符：{trimmed}"
    );
    let with_ext = if trimmed.ends_with(".rhai") {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.rhai")
    };
    let rel = format!("scripts/{with_ext}");
    let _ = validate_safe_rel_path(&rel)?;
    Ok(rel)
}

/// 校验并定位 `<orp_root>/data/<rel_path>` 静态数据文件（禁止 `..` 与未登记文件）。
pub fn resolve_pack_data_file(
    orp_root: &Path,
    registered_files: &HashMap<String, String>,
    rel_path: &str,
) -> Result<PathBuf> {
    let trimmed = rel_path.trim();
    ensure!(!trimmed.is_empty(), "pack_read 路径不能为空");
    let _ = validate_safe_rel_path(trimmed)?;
    let full_rel = format!("data/{trimmed}");
    ensure!(
        registered_files.contains_key(&full_rel),
        "pack_read 拒绝读取未登记在 manifest.files 中的文件：{full_rel}"
    );
    Ok(orp_root.join(full_rel))
}

#[cfg(test)]
mod orp_security_tests {
    use super::*;

    #[test]
    fn orp_ident_settings_and_module_import_path_boundaries() {
        // 1. is_valid_orp_ident 边界
        assert!(is_valid_orp_ident("a"));
        assert!(is_valid_orp_ident(&"a".repeat(32)));
        assert!(!is_valid_orp_ident(""));
        assert!(!is_valid_orp_ident(&"a".repeat(33)));
        assert!(!is_valid_orp_ident("1abc"));
        assert!(!is_valid_orp_ident("Abc"));
        assert!(!is_valid_orp_ident("a-b"));

        // 2. resolve_intra_pack_module_rel_path 必须拦截所有穿越与外部路径
        assert_eq!(
            resolve_intra_pack_module_rel_path("helpers/math").unwrap(),
            "scripts/helpers/math.rhai"
        );
        assert_eq!(
            resolve_intra_pack_module_rel_path("helpers/math.rhai").unwrap(),
            "scripts/helpers/math.rhai"
        );
        for evil in [
            "",
            "/etc/passwd",
            "../escape",
            "a/../escape",
            "a\\b",
            "C:evil",
            "bad space",
            "bad$name",
        ] {
            assert!(
                resolve_intra_pack_module_rel_path(evil).is_err(),
                "must reject evil import path: {evil}"
            );
        }

        // 3. sanitize_setting_value 覆盖 Bool/Int/Float/String/Enum 异常覆盖与回退
        let b_def = OrpSettingDef {
            key: "flag".into(),
            kind: OrpSettingType::Bool,
            default: serde_json::json!("not-a-bool"),
            min: None,
            max: None,
            options: vec![],
            label: "Flag".into(),
            description: String::new(),
        };
        assert_eq!(
            sanitize_setting_value(&b_def, &serde_json::json!(123)),
            serde_json::Value::Bool(false)
        );
        let e_def = OrpSettingDef {
            key: "mode".into(),
            kind: OrpSettingType::Enum,
            default: serde_json::json!("fast"),
            min: None,
            max: None,
            options: vec!["fast".into(), "accurate".into()],
            label: "Mode".into(),
            description: String::new(),
        };
        assert_eq!(
            sanitize_setting_value(&e_def, &serde_json::json!("accurate")),
            serde_json::json!("accurate")
        );
        assert_eq!(
            sanitize_setting_value(&e_def, &serde_json::json!("invalid")),
            serde_json::json!("fast")
        );
        let e_bad_default = OrpSettingDef {
            default: serde_json::json!("missing"),
            ..e_def
        };
        assert_eq!(
            sanitize_setting_value(&e_bad_default, &serde_json::json!("invalid")),
            serde_json::json!("fast")
        );
    }

    #[test]
    fn orp_dir_verification_enforces_complete_scripts_files_and_metadata() {
        let tmp = std::env::temp_dir().join(format!("otoha-orp-sec-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(tmp.join("scripts")).unwrap();
        let script_bytes = b"fn on_candidates(ctx) { [] }\n";
        let script_sha = format!("{:x}", Sha256::digest(script_bytes));
        fs::write(tmp.join("scripts/main.rhai"), script_bytes).unwrap();

        let make_manifest = || OrpManifest {
            spec_version: ORP_SPEC_VERSION.into(),
            rule_id: "otoha-rule-test".into(),
            version: "1.0.0".into(),
            required_capabilities: vec!["rhai_otoha_v1".into(), "hook_candidates".into()],
            compatibility: OrpCompatibility {
                min_runtime_version: "0.4.2-rc.1".into(),
                rhai_api_version: 1,
                syllable_normalization: "otoha_pinyin_v1".into(),
            },
            default_priority: 10,
            permissions: vec![],
            settings: vec![OrpSettingDef {
                key: "threshold".into(),
                kind: OrpSettingType::Int,
                default: serde_json::json!(5),
                min: Some(5.0),
                max: Some(5.0),
                options: vec![],
                label: "T".into(),
                description: String::new(),
            }],
            scripts: vec![OrpScriptEntry {
                id: "main".into(),
                path: "scripts/main.rhai".into(),
                enabled_by_default: true,
                priority: 0,
                hooks: vec![OrpHook::OnCandidates],
                app_categories: vec![],
                description: String::new(),
            }],
            files: HashMap::from([("scripts/main.rhai".into(), script_sha.clone())]),
            metadata: OrpMetadata {
                name: "Rule Test".into(),
                description: String::new(),
                author: String::new(),
                homepage: String::new(),
                license: "MIT".into(),
                created_at: String::new(),
            },
        };

        let write_pkg = |m: &OrpManifest, spec_line: &str, bad_sha: bool| {
            let bytes = serde_json::to_vec(m).unwrap();
            let sha = if bad_sha {
                "0".repeat(64)
            } else {
                format!("{:x}", Sha256::digest(&bytes))
            };
            fs::write(tmp.join("manifest.json"), &bytes).unwrap();
            fs::write(tmp.join("COMPLETE"), format!("{spec_line}\nmanifest_sha256={sha}\n")).unwrap();
        };

        // 1. 合法包（含 min == max 边界）通过
        let m_ok = make_manifest();
        assert!(m_ok.has_capability("rhai_otoha_v1"));
        assert!(!m_ok.has_capability("hook_commit"));
        write_pkg(&m_ok, ORP_COMPLETE_SPEC_LINE, false);
        assert!(read_and_verify_orp_dir_for_version(&tmp, "0.4.2-rc.1").is_ok());

        // 2. COMPLETE 错误 spec 行与错误 manifest_sha256 必须拒收
        write_pkg(&m_ok, "spec=omp/1.0", false);
        assert!(read_and_verify_orp_dir_for_version(&tmp, "0.4.2-rc.1").is_err());
        write_pkg(&m_ok, ORP_COMPLETE_SPEC_LINE, true);
        assert!(read_and_verify_orp_dir_for_version(&tmp, "0.4.2-rc.1").is_err());

        // 3. 空 scripts 列表、非 scripts/*.rhai 路径、空 metadata.name / license 必须拒收
        let mut m_empty_scripts = make_manifest();
        m_empty_scripts.scripts.clear();
        write_pkg(&m_empty_scripts, ORP_COMPLETE_SPEC_LINE, false);
        assert!(read_and_verify_orp_dir_for_version(&tmp, "0.4.2-rc.1").is_err());

        let mut m_bad_script_ext = make_manifest();
        m_bad_script_ext.scripts[0].path = "scripts/main.txt".into();
        m_bad_script_ext.files.insert("scripts/main.txt".into(), script_sha.clone());
        write_pkg(&m_bad_script_ext, ORP_COMPLETE_SPEC_LINE, false);
        assert!(read_and_verify_orp_dir_for_version(&tmp, "0.4.2-rc.1").is_err());

        let mut m_bad_script_dir = make_manifest();
        m_bad_script_dir.scripts[0].path = "other/main.rhai".into();
        m_bad_script_dir.files.insert("other/main.rhai".into(), script_sha.clone());
        write_pkg(&m_bad_script_dir, ORP_COMPLETE_SPEC_LINE, false);
        assert!(read_and_verify_orp_dir_for_version(&tmp, "0.4.2-rc.1").is_err());

        let mut m_no_name = make_manifest();
        m_no_name.metadata.name = "  ".into();
        write_pkg(&m_no_name, ORP_COMPLETE_SPEC_LINE, false);
        assert!(read_and_verify_orp_dir_for_version(&tmp, "0.4.2-rc.1").is_err());

        let mut m_no_lic = make_manifest();
        m_no_lic.metadata.license = "  ".into();
        write_pkg(&m_no_lic, ORP_COMPLETE_SPEC_LINE, false);
        assert!(read_and_verify_orp_dir_for_version(&tmp, "0.4.2-rc.1").is_err());

        // 4. 合法 data/ 静态数据文件可校验通过并经 resolve_pack_data_file 解析，越界与未登记文件均拒收
        fs::create_dir_all(tmp.join("data")).unwrap();
        let data_bytes = br#"{"k":"v"}"#;
        let data_sha = format!("{:x}", Sha256::digest(data_bytes));
        fs::write(tmp.join("data/dict.json"), data_bytes).unwrap();
        let mut m_with_data = make_manifest();
        m_with_data.files.insert("data/dict.json".into(), data_sha);
        write_pkg(&m_with_data, ORP_COMPLETE_SPEC_LINE, false);
        assert!(read_and_verify_orp_dir_for_version(&tmp, "0.4.2-rc.1").is_ok());
        assert_eq!(
            resolve_pack_data_file(&tmp, &m_with_data.files, "dict.json").unwrap(),
            tmp.join("data/dict.json")
        );
        assert!(resolve_pack_data_file(&tmp, &m_with_data.files, "../scripts/main.rhai").is_err());
        assert!(resolve_pack_data_file(&tmp, &m_with_data.files, "unregistered.json").is_err());

        let _ = fs::remove_dir_all(&tmp);
    }
}
