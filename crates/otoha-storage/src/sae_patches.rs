//! 每 OMP 模型独立绑定的稀疏 JumpReLU SAE 特征补丁受管仓库。
//!
//! 安全与隔离不变式：
//! - 外部补丁严格按 `<sae_patches_dir>/<model_id>/<patch_id>.sae_patch.safetensors` 分模型存放；
//! - 导入与激活前严格校验 `format == "otoha_sae_patch/1.0"`、目标 OMP v2.0 `arch` 维度及精确
//!   `checkpoint_sha256 == manifest.checkpoint_sha256`，绝不允许跨模型混用或向 V1 模型挂载；
//! - 活跃选择持久化于 `config.json::active_sae_patches`（`model_id -> patch_id`，支持 `"__none__"` 禁用、
//!   `"__embedded__"` 使用模型内嵌补丁或外部 `patch_id`），切换模型时自动加载该模型专属补丁。
//!
//! 许可证：GPL-3.0-or-later

use crate::paths::{ensure_private_dir, set_private_file_permissions};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use otoha_protocol::types::InstalledSaePatch;
use otoha_rt::{
    inference::{SaePatchSet, list_models_multi},
    package::{
        manifest::{OmpManifest, is_valid_model_id, read_and_verify_manifest},
        store::find_model_dir_by_id,
    },
};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

static SAE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 显式禁用某 OMP 模型的 SAE 补丁（包括忽略模型内嵌 `sae_patch.safetensors`）。
pub const SAE_PATCH_DISABLED: &str = "__none__";
/// 选中模型包内嵌的 `sae_patch.safetensors`。
pub const SAE_PATCH_EMBEDDED: &str = "__embedded__";
/// 外部管理目录中补丁文件的固定后缀。
pub const SAE_PATCH_FILE_SUFFIX: &str = ".sae_patch.safetensors";

/// 校验外部补丁 ID 合法性（禁止路径穿越、控制字符与保留哨兵值）。
pub fn is_valid_external_patch_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 96 || id == SAE_PATCH_DISABLED || id == SAE_PATCH_EMBEDDED {
        return false;
    }
    if id.starts_with('.') || id.ends_with('.') || id.contains("..") {
        return false;
    }
    id.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// 将用户补丁名归一化为安全稳定的外部 `patch_id`。
pub fn sanitize_patch_id(raw: &str) -> String {
    let raw_trimmed = raw.trim();
    if raw_trimmed == SAE_PATCH_DISABLED || raw_trimmed == SAE_PATCH_EMBEDDED {
        return "custom-patch".to_owned();
    }
    let mut out = String::with_capacity(raw_trimmed.len().min(64));
    for ch in raw_trimmed.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
            out.push(c);
        } else if matches!(c, ' ' | '.' | '/') && !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= 64 {
            break;
        }
    }
    let trimmed = out.trim_matches(|c| c == '-' || c == '_').to_owned();
    if trimmed.is_empty() || trimmed == SAE_PATCH_DISABLED || trimmed == SAE_PATCH_EMBEDDED {
        "custom-patch".to_owned()
    } else {
        trimmed
    }
}

/// 返回指定模型和补丁 ID 对应的外部补丁文件路径。
pub fn external_patch_path(sae_patches_dir: &Path, model_id: &str, patch_id: &str) -> PathBuf {
    sae_patches_dir
        .join(model_id)
        .join(format!("{patch_id}{SAE_PATCH_FILE_SUFFIX}"))
}

fn file_mtime_rfc3339(path: &Path) -> Option<String> {
    let st = fs::metadata(path).ok()?.modified().ok()?;
    let dt: DateTime<Utc> = st.into();
    Some(dt.to_rfc3339())
}

fn resolve_effective_selected_id<'a>(
    model_id: &str,
    has_embedded: bool,
    active_sae_patches: &'a BTreeMap<String, String>,
) -> Option<&'a str> {
    match active_sae_patches.get(model_id).map(String::as_str) {
        Some(SAE_PATCH_DISABLED) => None,
        Some(other) if !other.is_empty() => Some(other),
        _ => has_embedded.then_some(SAE_PATCH_EMBEDDED),
    }
}

/// 枚举单个或多个已安装 OMP 模型的全部 SAE 补丁（含内嵌与外挂，且只返回与该模型 `checkpoint_sha256` 匹配的合法补丁）。
pub fn list_sae_patches(
    sae_patches_dir: &Path,
    model_search_dirs: &[PathBuf],
    active_sae_patches: &BTreeMap<String, String>,
    filter_model_id: Option<&str>,
) -> Vec<InstalledSaePatch> {
    let models = list_models_multi(model_search_dirs, "", "");
    let mut out = Vec::new();
    for m_info in models {
        if let Some(target) = filter_model_id
            && m_info.id != target
        {
            continue;
        }
        if m_info.spec_version != "2.0" || !m_info.compatible {
            continue;
        }
        let model_dir = PathBuf::from(&m_info.path);
        let embedded_path = model_dir.join("sae_patch.safetensors");
        let embedded_meta = if embedded_path.is_file() {
            SaePatchSet::inspect_file(&embedded_path)
                .ok()
                .filter(|(meta, _)| meta.checkpoint_sha256 == m_info.checkpoint_sha256)
        } else {
            None
        };
        let has_embedded = embedded_meta.is_some();
        let active_id =
            resolve_effective_selected_id(&m_info.id, has_embedded, active_sae_patches);

        if let Some((meta, size_bytes)) = embedded_meta {
            out.push(InstalledSaePatch {
                patch_id: SAE_PATCH_EMBEDDED.to_owned(),
                model_id: m_info.id.clone(),
                patch_name: meta.patch_name,
                checkpoint_sha256: meta.checkpoint_sha256,
                source: "embedded".to_owned(),
                active: active_id == Some(SAE_PATCH_EMBEDDED),
                sites: meta.sites,
                total_features: meta.total_features,
                size_bytes,
                edits_json: meta.edits_json,
                imported_at: file_mtime_rfc3339(&embedded_path),
            });
        }

        let ext_dir = sae_patches_dir.join(&m_info.id);
        let Ok(entries) = fs::read_dir(&ext_dir) else {
            continue;
        };
        let mut ext_items = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some(patch_id) = fname.strip_suffix(SAE_PATCH_FILE_SUFFIX) else {
                continue;
            };
            if !is_valid_external_patch_id(patch_id) {
                continue;
            }
            if let Ok((meta, size_bytes)) = SaePatchSet::inspect_file(&path)
                && meta.checkpoint_sha256 == m_info.checkpoint_sha256
            {
                ext_items.push(InstalledSaePatch {
                    patch_id: patch_id.to_owned(),
                    model_id: m_info.id.clone(),
                    patch_name: meta.patch_name,
                    checkpoint_sha256: meta.checkpoint_sha256,
                    source: "external".to_owned(),
                    active: active_id == Some(patch_id),
                    sites: meta.sites,
                    total_features: meta.total_features,
                    size_bytes,
                    edits_json: meta.edits_json,
                    imported_at: file_mtime_rfc3339(&path),
                });
            }
        }
        ext_items.sort_by(|a, b| b.active.cmp(&a.active).then_with(|| a.patch_id.cmp(&b.patch_id)));
        out.extend(ext_items);
    }
    out
}

/// 严格校验目标 OMP v2.0 模型与源补丁文件（含 `checkpoint_sha256` 与 `arch` 维度），原子导入至每模型受管目录。
pub fn import_sae_patch(
    sae_patches_dir: &Path,
    model_search_dirs: &[PathBuf],
    model_id: &str,
    source_path: &Path,
) -> Result<(InstalledSaePatch, Arc<SaePatchSet>)> {
    ensure!(is_valid_model_id(model_id), "非法的模型标识：{model_id}");
    let model_dir = find_model_dir_by_id(model_search_dirs, model_id)
        .with_context(|| format!("未找到已安装的模型包：{model_id}"))?;
    let manifest = read_and_verify_manifest(&model_dir)
        .with_context(|| format!("目标模型 {model_id} 不是有效的 OMP v2.0 模型包（仅 OMP v2.0 支持 SAE 特征补丁）"))?;
    ensure!(
        manifest.is_omp_v2(),
        "仅 OMP v2.0 模型包支持 SAE 特征补丁（目标模型 {model_id} 规范版本为 {}）",
        manifest.spec_version
    );

    let patch_set = SaePatchSet::load_for_manifest(source_path, &manifest)?;
    let patch_id = sanitize_patch_id(&patch_set.meta.patch_name);
    ensure!(
        is_valid_external_patch_id(&patch_id),
        "无法为补丁生成合法标识：{patch_id}"
    );

    let raw_bytes = fs::read(source_path)
        .with_context(|| format!("读取 SAE 补丁源文件失败：{}", source_path.display()))?;
    let size_bytes = raw_bytes.len() as u64;

    let model_patch_dir = sae_patches_dir.join(model_id);
    ensure_private_dir(&model_patch_dir)?;
    let dest = external_patch_path(sae_patches_dir, model_id, &patch_id);
    let seq = SAE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = model_patch_dir.join(format!(".{patch_id}.tmp.{}.{seq}", std::process::id()));
    let write_res: Result<()> = (|| {
        {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&tmp)?;
            f.write_all(&raw_bytes)?;
            f.sync_all()?;
        }
        let _ = set_private_file_permissions(&tmp);
        fs::rename(&tmp, &dest)?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }

    let installed = InstalledSaePatch {
        patch_id,
        model_id: model_id.to_owned(),
        patch_name: patch_set.meta.patch_name.clone(),
        checkpoint_sha256: patch_set.meta.checkpoint_sha256.clone(),
        source: "external".to_owned(),
        active: false,
        sites: patch_set.meta.sites.clone(),
        total_features: patch_set.meta.total_features,
        size_bytes,
        edits_json: patch_set.meta.edits_json.clone(),
        imported_at: file_mtime_rfc3339(&dest),
    };
    Ok((installed, Arc::new(patch_set)))
}

/// 加载指定 OMP 模型当前选中的活跃 SAE 补丁（绝不跨模型复用；若配置指向已删除外挂则优雅回落 `None`）。
pub fn resolve_active_sae_patch_for_model(
    sae_patches_dir: &Path,
    model_dir: &Path,
    model_id: &str,
    manifest: &OmpManifest,
    active_sae_patches: &BTreeMap<String, String>,
) -> Result<(Option<String>, Option<Arc<SaePatchSet>>)> {
    let embedded_path = model_dir.join("sae_patch.safetensors");
    let has_embedded = embedded_path.is_file();
    let Some(selected) = resolve_effective_selected_id(model_id, has_embedded, active_sae_patches)
    else {
        return Ok((None, None));
    };

    if selected == SAE_PATCH_EMBEDDED {
        if !has_embedded {
            return Ok((None, None));
        }
        let set = SaePatchSet::load_for_manifest(&embedded_path, manifest)?;
        return Ok((Some(SAE_PATCH_EMBEDDED.to_owned()), Some(Arc::new(set))));
    }

    if !is_valid_external_patch_id(selected) {
        return Ok((None, None));
    }
    let path = external_patch_path(sae_patches_dir, model_id, selected);
    if !path.is_file() {
        return Ok((None, None));
    }
    let set = SaePatchSet::load_for_manifest(&path, manifest)?;
    Ok((Some(selected.to_owned()), Some(Arc::new(set))))
}

/// 校验并加载指定 OMP 模型的指定补丁 ID（供 `ActivateSaePatch` 精确校验使用）。
pub fn load_sae_patch_by_id(
    sae_patches_dir: &Path,
    model_search_dirs: &[PathBuf],
    model_id: &str,
    patch_id: &str,
) -> Result<Arc<SaePatchSet>> {
    ensure!(is_valid_model_id(model_id), "非法的模型标识：{model_id}");
    let model_dir = find_model_dir_by_id(model_search_dirs, model_id)
        .with_context(|| format!("未找到已安装的模型包：{model_id}"))?;
    let manifest = read_and_verify_manifest(&model_dir)?;
    if patch_id == SAE_PATCH_EMBEDDED {
        let embedded = model_dir.join("sae_patch.safetensors");
        ensure!(
            embedded.is_file(),
            "模型 {model_id} 不包含内嵌的 sae_patch.safetensors"
        );
        return Ok(Arc::new(SaePatchSet::load_for_manifest(
            &embedded, &manifest,
        )?));
    }
    ensure!(
        is_valid_external_patch_id(patch_id),
        "非法的 SAE 补丁标识：{patch_id}"
    );
    let path = external_patch_path(sae_patches_dir, model_id, patch_id);
    ensure!(
        path.is_file(),
        "模型 {model_id} 下未找到已安装的 SAE 补丁：{patch_id}"
    );
    Ok(Arc::new(SaePatchSet::load_for_manifest(&path, &manifest)?))
}

/// 删除指定 OMP 模型受管目录内的外部 SAE 补丁（拒绝删除 `"__embedded__"`）。
pub fn remove_sae_patch(sae_patches_dir: &Path, model_id: &str, patch_id: &str) -> Result<bool> {
    ensure!(is_valid_model_id(model_id), "非法的模型标识：{model_id}");
    if patch_id == SAE_PATCH_EMBEDDED {
        bail!("模型包内嵌的 SAE 补丁不可删除；如需关闭，请直接停用该补丁");
    }
    ensure!(
        is_valid_external_patch_id(patch_id),
        "非法的 SAE 补丁标识：{patch_id}"
    );
    let path = external_patch_path(sae_patches_dir, model_id, patch_id);
    if !path.is_file() {
        return Ok(false);
    }
    fs::remove_file(&path)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_and_validate_patch_ids() {
        assert_eq!(sanitize_patch_id("Flash 1217 Custom!"), "flash-1217-custom");
        assert_eq!(sanitize_patch_id("__embedded__"), "custom-patch");
        assert_eq!(sanitize_patch_id("__none__"), "custom-patch");
        assert!(is_valid_external_patch_id("flash-1217-custom"));
        assert!(!is_valid_external_patch_id(SAE_PATCH_EMBEDDED));
        assert!(!is_valid_external_patch_id(SAE_PATCH_DISABLED));
        assert!(!is_valid_external_patch_id("../evil"));
    }

    #[test]
    fn remove_rejects_embedded_sentinel() {
        let dir = std::env::temp_dir().join("otoha-sae-remove-test");
        assert!(remove_sae_patch(&dir, "otoha-v2-flash", SAE_PATCH_EMBEDDED).is_err());
    }
}
