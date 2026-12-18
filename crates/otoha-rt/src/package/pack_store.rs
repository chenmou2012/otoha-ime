//! 本地官方扩展词库包（OLP v1.0）与规则包（ORP v1.0）受管仓库：
//! 安全解包、原子安装升级、目录枚举与安全卸载。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    engine::rules::OrpScriptHealth,
    package::{
        olp::{
            OlpLoadMode, OlpManifest, OlpRole, extract_olp_to_dir, is_valid_olp_id,
            read_and_verify_olp_dir,
        },
        orp::{
            OrpManifest, OrpPermission, OrpSettingDef, extract_orp_to_dir, read_and_verify_orp_dir,
        },
    },
    paths::default_data_dir,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static STAGE_SEQ: AtomicU64 = AtomicU64::new(1);

/// 返回用户可写 OLP 词库包受管目录（支持 `OTOHA_LEXICONS_DIR` 覆盖）。
pub fn user_lexicons_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("OTOHA_LEXICONS_DIR").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    default_data_dir().join("lexicons")
}

/// 返回用户可写 ORP 规则包受管目录（支持 `OTOHA_RULES_DIR` 覆盖）。
pub fn user_rules_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("OTOHA_RULES_DIR").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    default_data_dir().join("rules")
}

/// 已安装扩展词库包（OLP v1.0）摘要信息（面向 Studio / CLI）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledLexiconPack {
    pub lexicon_id: String,
    pub display_name: String,
    pub version: String,
    pub role: OlpRole,
    pub description: String,
    pub author: String,
    pub license: String,
    pub min_runtime_version: String,
    pub recommended_load_mode: OlpLoadMode,
    pub domain_tags: Vec<String>,
    pub size_bytes: u64,
    pub path: String,
    pub enabled: bool,
    pub order_index: Option<usize>,
    pub valid: bool,
    pub error: Option<String>,
}

/// 单个 ORP 脚本的健康状态摘要（可序列化供前端展示）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledRuleScriptHealth {
    pub script_id: String,
    pub enabled: bool,
    pub tripped: bool,
    pub trip_reason: Option<String>,
}

/// 已安装规则包（ORP v1.0）摘要信息（含参数定义、当前生效值与熔断健康态）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledRulePack {
    pub rule_id: String,
    pub display_name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub license: String,
    pub min_runtime_version: String,
    pub rhai_api_version: u32,
    pub permissions: Vec<OrpPermission>,
    pub settings: Vec<OrpSettingDef>,
    pub effective_settings: BTreeMap<String, Value>,
    pub script_count: usize,
    pub size_bytes: u64,
    pub path: String,
    pub enabled: bool,
    pub order_index: Option<usize>,
    pub valid: bool,
    pub error: Option<String>,
    pub health: Vec<InstalledRuleScriptHealth>,
}

fn make_staging_dir(parent: &Path, prefix: &str) -> Result<PathBuf> {
    fs::create_dir_all(parent).with_context(|| format!("创建仓库目录失败：{}", parent.display()))?;
    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = parent.join(format!(".staging-{prefix}-{pid}-{seq}"));
    if dir.exists() {
        let _ = fs::remove_dir_all(&dir);
    }
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

const MAX_COPY_DIR_DEPTH: usize = 32;
const MAX_COPY_DIR_ENTRIES: usize = 4096;

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    let src_canon = fs::canonicalize(src)
        .with_context(|| format!("解析源包目录规范路径失败：{}", src.display()))?;
    fs::create_dir_all(dst)?;
    let dst_canon = fs::canonicalize(dst)
        .with_context(|| format!("解析暂存目录规范路径失败：{}", dst.display()))?;
    ensure!(
        !dst_canon.starts_with(&src_canon),
        "源目录不能包含目标安装目录（{} -> {}）",
        src.display(),
        dst.display()
    );
    let mut copied_entries = 0usize;
    copy_dir_recursive_inner(&src_canon, &dst_canon, 0, &mut copied_entries)
}

fn copy_dir_recursive_inner(
    src: &Path,
    dst: &Path,
    depth: usize,
    copied_entries: &mut usize,
) -> Result<()> {
    ensure!(
        depth <= MAX_COPY_DIR_DEPTH,
        "源包目录层级超过安全上限（{MAX_COPY_DIR_DEPTH}）"
    );
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(s) = name.to_str()
            && (s.starts_with(".staging-") || s.starts_with(".bak-"))
        {
            continue;
        }
        *copied_entries += 1;
        ensure!(
            *copied_entries <= MAX_COPY_DIR_ENTRIES,
            "源包目录条目数超过安全上限（{MAX_COPY_DIR_ENTRIES}）"
        );
        let ft = entry.file_type()?;
        ensure!(
            !ft.is_symlink(),
            "拒绝复制包含符号链接的目录条目：{}",
            entry.path().display()
        );
        let to = dst.join(&name);
        if ft.is_dir() {
            copy_dir_recursive_inner(&entry.path(), &to, depth + 1, copied_entries)?;
        } else if ft.is_file() {
            fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

/// 原子替换目标目录（若旧目录存在则先移至同级临时备份，替换失败时自动回滚）。
fn swap_staged_dir(staged: &Path, target: &Path) -> Result<()> {
    let parent = target
        .parent()
        .ok_or_else(|| anyhow::anyhow!("目标目录缺少父路径"))?;
    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    let backup = parent.join(format!(".bak-{}-{seq}", std::process::id()));
    let had_old = target.exists();
    if had_old {
        fs::rename(target, &backup)
            .with_context(|| format!("备份旧包目录失败：{}", target.display()))?;
    }
    match fs::rename(staged, target) {
        Ok(()) => {
            if had_old {
                let _ = fs::remove_dir_all(&backup);
            }
            Ok(())
        }
        Err(e) => {
            if had_old {
                let _ = fs::rename(&backup, target);
            }
            Err(e).with_context(|| format!("原子切换包目录失败：{}", target.display()))
        }
    }
}

fn dir_total_size(dir: &Path) -> u64 {
    let mut sum = 0u64;
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            sum = sum.saturating_add(dir_total_size(&entry.path()));
        } else if ft.is_file()
            && let Ok(meta) = entry.metadata()
        {
            sum = sum.saturating_add(meta.len());
        }
    }
    sum
}

/// 若归档解压后含单一顶层包裹目录，自动拆包返回实际逻辑根目录。
fn unwrap_single_root(staged: &Path) -> PathBuf {
    if staged.join("COMPLETE").is_file() && staged.join("manifest.json").is_file() {
        return staged.to_path_buf();
    }
    let Ok(entries) = fs::read_dir(staged) else {
        return staged.to_path_buf();
    };
    let children: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    if children.len() == 1
        && children[0].is_dir()
        && children[0].join("COMPLETE").is_file()
        && children[0].join("manifest.json").is_file()
    {
        return children[0].clone();
    }
    staged.to_path_buf()
}

fn build_olp_summary(
    manifest: &OlpManifest,
    dir: &Path,
    enabled_ids: &[String],
) -> InstalledLexiconPack {
    let order_index = enabled_ids.iter().position(|id| id == &manifest.lexicon_id);
    InstalledLexiconPack {
        lexicon_id: manifest.lexicon_id.clone(),
        display_name: if manifest.metadata.name.trim().is_empty() {
            manifest.lexicon_id.clone()
        } else {
            manifest.metadata.name.clone()
        },
        version: manifest.version.clone(),
        role: manifest.role,
        description: manifest.metadata.description.clone(),
        author: manifest.metadata.author.clone(),
        license: manifest.metadata.license.clone(),
        min_runtime_version: manifest.compatibility.min_runtime_version.clone(),
        recommended_load_mode: manifest.storage.recommended_load_mode,
        domain_tags: manifest.weight_scale.domain_tags.clone(),
        size_bytes: dir_total_size(dir),
        path: dir.to_string_lossy().to_string(),
        enabled: order_index.is_some(),
        order_index,
        valid: true,
        error: None,
    }
}

fn build_orp_summary(
    manifest: &OrpManifest,
    dir: &Path,
    enabled_ids: &[String],
    settings_map: &BTreeMap<String, BTreeMap<String, Value>>,
    health: &[OrpScriptHealth],
) -> InstalledRulePack {
    let order_index = enabled_ids.iter().position(|id| id == &manifest.rule_id);
    let overrides_hm: HashMap<String, Value> = settings_map
        .get(&manifest.rule_id)
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    let effective_settings: BTreeMap<String, Value> = manifest
        .resolve_settings(&overrides_hm)
        .into_iter()
        .collect();
    let pack_health: Vec<InstalledRuleScriptHealth> = health
        .iter()
        .filter(|h| h.pack_id == manifest.rule_id)
        .map(|h| InstalledRuleScriptHealth {
            script_id: h.script_id.clone(),
            enabled: h.enabled,
            tripped: h.tripped,
            trip_reason: h.trip_reason.clone(),
        })
        .collect();
    InstalledRulePack {
        rule_id: manifest.rule_id.clone(),
        display_name: if manifest.metadata.name.trim().is_empty() {
            manifest.rule_id.clone()
        } else {
            manifest.metadata.name.clone()
        },
        version: manifest.version.clone(),
        description: manifest.metadata.description.clone(),
        author: manifest.metadata.author.clone(),
        license: manifest.metadata.license.clone(),
        min_runtime_version: manifest.compatibility.min_runtime_version.clone(),
        rhai_api_version: manifest.compatibility.rhai_api_version,
        permissions: manifest.permissions.clone(),
        settings: manifest.settings.clone(),
        effective_settings,
        script_count: manifest.scripts.len(),
        size_bytes: dir_total_size(dir),
        path: dir.to_string_lossy().to_string(),
        enabled: order_index.is_some(),
        order_index,
        valid: true,
        error: None,
        health: pack_health,
    }
}

/// 将 `.olp` 归档或本地 OLP 目录校验并原子安装到受管词库仓库。
pub fn install_olp_into(src: &Path, lexicons_dir: &Path) -> Result<(OlpManifest, PathBuf)> {
    ensure!(src.exists(), "未找到待导入的 OLP 路径：{}", src.display());
    let staged = make_staging_dir(lexicons_dir, "olp")?;
    let res = (|| -> Result<(OlpManifest, PathBuf)> {
        if src.is_dir() {
            copy_dir_recursive(src, &staged)?;
        } else {
            extract_olp_to_dir(src, &staged)?;
        }
        let root = unwrap_single_root(&staged);
        let (manifest, _olex_path) = read_and_verify_olp_dir(&root)?;
        ensure!(
            is_valid_olp_id(&manifest.lexicon_id),
            "非法 lexicon_id：{}",
            manifest.lexicon_id
        );
        let target = lexicons_dir.join(&manifest.lexicon_id);
        swap_staged_dir(&root, &target)?;
        Ok((manifest, target))
    })();
    let _ = fs::remove_dir_all(&staged);
    res
}

/// 将 `.orp` 归档或本地 ORP 目录校验并原子安装到受管规则仓库。
pub fn install_orp_into(src: &Path, rules_dir: &Path) -> Result<(OrpManifest, PathBuf)> {
    ensure!(src.exists(), "未找到待导入的 ORP 路径：{}", src.display());
    let staged = make_staging_dir(rules_dir, "orp")?;
    let res = (|| -> Result<(OrpManifest, PathBuf)> {
        if src.is_dir() {
            copy_dir_recursive(src, &staged)?;
        } else {
            extract_orp_to_dir(src, &staged)?;
        }
        let root = unwrap_single_root(&staged);
        let manifest = read_and_verify_orp_dir(&root)?;
        ensure!(
            is_valid_olp_id(&manifest.rule_id),
            "非法 rule_id：{}",
            manifest.rule_id
        );
        let target = rules_dir.join(&manifest.rule_id);
        swap_staged_dir(&root, &target)?;
        Ok((manifest, target))
    })();
    let _ = fs::remove_dir_all(&staged);
    res
}

/// 列出受管词库目录中的全部 OLP 包（已启用包按配置优先级靠前排序）。
pub fn list_installed_lexicon_packs(
    lexicons_dir: &Path,
    enabled_ids: &[String],
) -> Vec<InstalledLexiconPack> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(lexicons_dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || !is_valid_olp_id(&name) {
            continue;
        }
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        match read_and_verify_olp_dir(&path) {
            Ok((manifest, _)) if manifest.lexicon_id == name => {
                out.push(build_olp_summary(&manifest, &path, enabled_ids));
            }
            Ok((manifest, _)) => {
                out.push(InstalledLexiconPack {
                    lexicon_id: name.clone(),
                    display_name: name,
                    version: manifest.version,
                    role: manifest.role,
                    description: String::new(),
                    author: String::new(),
                    license: manifest.metadata.license,
                    min_runtime_version: manifest.compatibility.min_runtime_version,
                    recommended_load_mode: manifest.storage.recommended_load_mode,
                    domain_tags: Vec::new(),
                    size_bytes: dir_total_size(&path),
                    path: path.to_string_lossy().to_string(),
                    enabled: false,
                    order_index: None,
                    valid: false,
                    error: Some(format!(
                        "目录名与 manifest.lexicon_id ({}) 不一致",
                        manifest.lexicon_id
                    )),
                });
            }
            Err(e) => {
                out.push(InstalledLexiconPack {
                    lexicon_id: name.clone(),
                    display_name: name,
                    version: String::new(),
                    role: OlpRole::Domain,
                    description: String::new(),
                    author: String::new(),
                    license: String::new(),
                    min_runtime_version: String::new(),
                    recommended_load_mode: OlpLoadMode::Resident,
                    domain_tags: Vec::new(),
                    size_bytes: dir_total_size(&path),
                    path: path.to_string_lossy().to_string(),
                    enabled: false,
                    order_index: None,
                    valid: false,
                    error: Some(e.to_string()),
                });
            }
        }
    }
    out.sort_by(|a, b| {
        a.order_index
            .unwrap_or(usize::MAX)
            .cmp(&b.order_index.unwrap_or(usize::MAX))
            .then_with(|| a.lexicon_id.cmp(&b.lexicon_id))
    });
    out
}

/// 列出受管规则目录中的全部 ORP 包（已启用包按配置优先级靠前排序）。
pub fn list_installed_rule_packs(
    rules_dir: &Path,
    enabled_ids: &[String],
    settings_map: &BTreeMap<String, BTreeMap<String, Value>>,
    health: &[OrpScriptHealth],
) -> Vec<InstalledRulePack> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(rules_dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || !is_valid_olp_id(&name) {
            continue;
        }
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        match read_and_verify_orp_dir(&path) {
            Ok(manifest) if manifest.rule_id == name => {
                out.push(build_orp_summary(
                    &manifest,
                    &path,
                    enabled_ids,
                    settings_map,
                    health,
                ));
            }
            Ok(manifest) => {
                out.push(InstalledRulePack {
                    rule_id: name.clone(),
                    display_name: name,
                    version: manifest.version,
                    description: String::new(),
                    author: String::new(),
                    license: manifest.metadata.license,
                    min_runtime_version: manifest.compatibility.min_runtime_version,
                    rhai_api_version: manifest.compatibility.rhai_api_version,
                    permissions: manifest.permissions,
                    settings: Vec::new(),
                    effective_settings: BTreeMap::new(),
                    script_count: manifest.scripts.len(),
                    size_bytes: dir_total_size(&path),
                    path: path.to_string_lossy().to_string(),
                    enabled: false,
                    order_index: None,
                    valid: false,
                    error: Some(format!(
                        "目录名与 manifest.rule_id ({}) 不一致",
                        manifest.rule_id
                    )),
                    health: Vec::new(),
                });
            }
            Err(e) => {
                out.push(InstalledRulePack {
                    rule_id: name.clone(),
                    display_name: name,
                    version: String::new(),
                    description: String::new(),
                    author: String::new(),
                    license: String::new(),
                    min_runtime_version: String::new(),
                    rhai_api_version: 1,
                    permissions: Vec::new(),
                    settings: Vec::new(),
                    effective_settings: BTreeMap::new(),
                    script_count: 0,
                    size_bytes: dir_total_size(&path),
                    path: path.to_string_lossy().to_string(),
                    enabled: false,
                    order_index: None,
                    valid: false,
                    error: Some(e.to_string()),
                    health: Vec::new(),
                });
            }
        }
    }
    out.sort_by(|a, b| {
        a.order_index
            .unwrap_or(usize::MAX)
            .cmp(&b.order_index.unwrap_or(usize::MAX))
            .then_with(|| a.rule_id.cmp(&b.rule_id))
    });
    out
}

/// 安全移除受管目录中的指定 OLP 词库包。
pub fn remove_lexicon_pack(lexicons_dir: &Path, lexicon_id: &str) -> Result<bool> {
    if !is_valid_olp_id(lexicon_id) {
        bail!("非法 lexicon_id：{lexicon_id}");
    }
    let target = lexicons_dir.join(lexicon_id);
    if !target.exists() {
        return Ok(false);
    }
    let meta = fs::symlink_metadata(&target)?;
    ensure!(!meta.file_type().is_symlink(), "拒绝删除符号链接目录");
    fs::remove_dir_all(&target)?;
    Ok(true)
}

/// 安全移除受管目录中的指定 ORP 规则包。
pub fn remove_rule_pack(rules_dir: &Path, rule_id: &str) -> Result<bool> {
    if !is_valid_olp_id(rule_id) {
        bail!("非法 rule_id：{rule_id}");
    }
    let target = rules_dir.join(rule_id);
    if !target.exists() {
        return Ok(false);
    }
    let meta = fs::symlink_metadata(&target)?;
    ensure!(!meta.file_type().is_symlink(), "拒绝删除符号链接目录");
    fs::remove_dir_all(&target)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn sha256_hex(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    fn make_orp_source_dir(root: &Path, rule_id: &str, version: &str) {
        fs::create_dir_all(root.join("scripts")).unwrap();
        let script = b"fn on_candidates(ctx, cands) { #{ candidates: cands } }\n";
        fs::write(root.join("scripts/main.rhai"), script).unwrap();
        let manifest = serde_json::json!({
            "spec_version": "orp/1.0",
            "rule_id": rule_id,
            "version": version,
            "required_capabilities": ["rhai_otoha_v1", "hook_candidates"],
            "compatibility": {
                "min_runtime_version": "0.4.2-rc.1",
                "rhai_api_version": 1,
                "syllable_normalization": "otoha_pinyin_v1"
            },
            "default_priority": 200,
            "permissions": ["read_app_context"],
            "settings": [{
                "key": "strength",
                "type": "float",
                "default": 1.5,
                "min": 0.0,
                "max": 5.0,
                "label": "偏置强度"
            }],
            "scripts": [{
                "id": "main_rule",
                "path": "scripts/main.rhai",
                "enabled_by_default": true,
                "priority": 100,
                "hooks": ["on_candidates"]
            }],
            "files": {
                "scripts/main.rhai": sha256_hex(script)
            },
            "metadata": {
                "name": "测试规则包",
                "license": "GPL-3.0-or-later"
            }
        });
        let m_bytes = serde_json::to_vec_pretty(&manifest).unwrap();
        fs::write(root.join("manifest.json"), &m_bytes).unwrap();
        fs::write(
            root.join("COMPLETE"),
            format!("spec=orp/1.0\nmanifest_sha256={}\n", sha256_hex(&m_bytes)),
        )
        .unwrap();
    }

    #[test]
    fn orp_pack_store_install_upgrade_list_and_remove_work() {
        let base = std::env::temp_dir().join(format!(
            "otoha-pack-store-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let src_v1 = base.join("src_v1");
        let src_v2 = base.join("src_v2");
        let store_dir = base.join("rules");

        make_orp_source_dir(&src_v1, "demo-rule", "1.0.0");
        let (m1, dst1) = install_orp_into(&src_v1, &store_dir).unwrap();
        assert_eq!(m1.rule_id, "demo-rule");
        assert_eq!(m1.version, "1.0.0");
        assert!(dst1.join("COMPLETE").is_file());

        // 原子覆盖升级至 1.1.0
        make_orp_source_dir(&src_v2, "demo-rule", "1.1.0");
        let (m2, _) = install_orp_into(&src_v2, &store_dir).unwrap();
        assert_eq!(m2.version, "1.1.0");

        let mut settings_map = BTreeMap::new();
        let mut inner = BTreeMap::new();
        inner.insert("strength".to_owned(), serde_json::json!(2.5));
        settings_map.insert("demo-rule".to_owned(), inner);

        let listed = list_installed_rule_packs(
            &store_dir,
            &["demo-rule".to_owned()],
            &settings_map,
            &[],
        );
        assert_eq!(listed.len(), 1);
        assert!(listed[0].enabled);
        assert_eq!(listed[0].version, "1.1.0");
        assert_eq!(
            listed[0].effective_settings.get("strength"),
            Some(&serde_json::json!(2.5))
        );

        // 非法路径穿越 ID 必拒
        assert!(remove_rule_pack(&store_dir, "../escape").is_err());
        assert!(remove_rule_pack(&store_dir, "demo-rule").unwrap());
        assert!(
            list_installed_rule_packs(&store_dir, &[], &BTreeMap::new(), &[]).is_empty()
        );

        // 源目录包含目标安装目录时必须立即拒绝，禁止自包含无限递归复制
        assert!(install_orp_into(&store_dir, &store_dir).is_err());
        assert!(install_olp_into(&base, &store_dir).is_err());

        let _ = fs::remove_dir_all(&base);
    }
}
