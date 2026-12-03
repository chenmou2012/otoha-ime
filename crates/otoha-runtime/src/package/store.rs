//! 本地模型仓库路径解析、多目录发现、自动 `.omp` 解包与原子安装。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    engine::neural::LoadedPack,
    package::{
        archive::{StagedModelDir, is_omp_archive},
        manifest::read_and_verify_manifest,
    },
    storage::{default_data_dir, system_models_dirs},
};
use anyhow::{Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

pub use crate::storage::update_model_symlink;

/// 返回用户可写模型仓库目录（支持 `OTOHA_MODELS_DIR` 覆盖）。
pub fn user_models_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("OTOHA_MODELS_DIR").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    default_data_dir().join("models")
}

/// 构造按优先级去重后的模型搜索目录列表：用户可写目录最先，随后可选附加目录与系统只读目录。
pub fn build_model_search_dirs(user_dir: &Path, extra_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push_unique = |cand: PathBuf| {
        let key = fs::canonicalize(&cand).unwrap_or_else(|_| cand.clone());
        let dup = out.iter().any(|existing| {
            fs::canonicalize(existing).unwrap_or_else(|_| existing.clone()) == key
        });
        if !dup {
            out.push(cand);
        }
    };
    push_unique(user_dir.to_path_buf());
    if let Some(extra) = extra_dir {
        push_unique(extra.to_path_buf());
    }
    for sys in system_models_dirs() {
        push_unique(sys);
    }
    out
}

/// 在多目录模型列表中按优先级定位指定模型包目录。
pub fn find_model_dir_by_id(search_dirs: &[PathBuf], model_id: &str) -> Option<PathBuf> {
    for dir in search_dirs {
        let cand = dir.join(model_id);
        if cand.join("COMPLETE").is_file() && cand.join("manifest.json").is_file() {
            return Some(cand);
        }
    }
    None
}

/// 校验路径是否包含完整模型包锚点与清单。
pub fn is_valid_model_dir(dir: &Path) -> bool {
    dir.is_dir() && dir.join("COMPLETE").is_file() && dir.join("manifest.json").is_file()
}

/// 解析命令行传入的模型目录路径、所属父目录与可选软链信息。
pub fn resolve_model_id_and_dir(model_arg: &Path) -> (String, PathBuf, Option<PathBuf>) {
    let resolved = fs::canonicalize(model_arg).unwrap_or_else(|_| model_arg.to_path_buf());
    let model_id = resolved
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("default")
        .to_owned();
    let extra_dir = resolved
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(user_models_dir);
    let symlink_path = if fs::symlink_metadata(model_arg)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        Some(model_arg.to_path_buf())
    } else {
        None
    };
    (model_id, extra_dir, symlink_path)
}

/// 将 `.omp` 归档或本地 OMP 模型目录校验后原子安装到用户受管模型仓库。
pub fn install_omp_into(src: &Path, user_models_dir: &Path) -> Result<(LoadedPack, String, PathBuf)> {
    fs::create_dir_all(user_models_dir)?;
    if src.is_dir()
        && src.join("COMPLETE").is_file()
        && src.join("manifest.json").is_file()
        && let Ok(m) = read_and_verify_manifest(src)
    {
        let dst = user_models_dir.join(&m.metadata.model_id);
        if let (Ok(src_canon), Ok(dst_canon)) = (fs::canonicalize(src), fs::canonicalize(&dst))
            && src_canon == dst_canon
        {
            let pack = LoadedPack::load(&dst)?;
            return Ok((pack, m.metadata.model_id, dst));
        }
    }
    let staged = StagedModelDir::stage_for_import(src, user_models_dir)?;
    let mut pack = LoadedPack::load(staged.path())?;
    let model_id = pack.model.manifest.metadata.model_id.clone();
    ensure!(
        !model_id.is_empty() && !model_id.starts_with('.'),
        "模型标识不合法：{model_id}"
    );
    let dst = user_models_dir.join(&model_id);
    staged.persist_to(&dst)?;
    if let Some(lex_mut) = Arc::get_mut(&mut pack.lexicon) {
        lex_mut.set_path(dst.join(&pack.model.manifest.lexicon.path));
    }
    Ok((pack, model_id, dst))
}

/// 扫描用户模型目录下新放入的 `.omp` 归档文件并自动解包校验到对应目录。
pub fn unpack_pending_omp_in_dir(user_models_dir: &Path) {
    let Ok(entries) = fs::read_dir(user_models_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_omp_archive(&path) {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .trim_end_matches(".tar");
        if !stem.is_empty() && user_models_dir.join(stem).join("COMPLETE").is_file() {
            continue;
        }
        match install_omp_into(&path, user_models_dir) {
            Ok((_, id, dst)) => {
                eprintln!(
                    "已自动解包并校验模型归档 {} -> {} ({id})",
                    path.display(),
                    dst.display()
                );
            }
            Err(e) => {
                eprintln!("警告：自动解包模型归档 {} 失败：{e}", path.display());
            }
        }
    }
}
