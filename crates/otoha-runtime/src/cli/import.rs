//! `otoha-runtime import` / `unpack-omp`：校验并原子导入或预解包 `.omp` 归档。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    package::{
        archive::StagedModelDir,
        manifest::read_and_verify_manifest,
        store::{install_omp_into, user_models_dir},
    },
    transport,
};
use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

/// 仅执行纯 Rust 安全解包与清单校验（不初始化 ONNX Runtime），供打包脚本与安装程序将 `.omp` 预解包至指定只读目录。
pub(super) fn run_unpack_omp(omp_path: &Path, dest_dir: &Path) -> Result<()> {
    let parent = dest_dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let staged = StagedModelDir::stage_for_import(omp_path, parent)?;
    let manifest = read_and_verify_manifest(staged.path())?;
    ensure!(
        staged.path().join("COMPLETE").is_file(),
        "OMP 模型包缺少 COMPLETE 锚点"
    );
    staged.persist_to(dest_dir)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "type": "unpack_omp",
            "ok": true,
            "model_id": manifest.metadata.model_id,
            "display_name": manifest.metadata.display_name,
            "spec_version": manifest.spec_version,
            "min_runtime_version": manifest.min_runtime_version,
            "path": dest_dir.display().to_string(),
        }))?
    );
    Ok(())
}

pub(super) fn run(model_arg: &Path, target_root_arg: Option<&str>) -> Result<()> {
    let target_root = target_root_arg
        .filter(|s| !s.is_empty() && !s.starts_with("\\\\.\\pipe\\"))
        .map(PathBuf::from)
        .unwrap_or_else(user_models_dir);
    let (pack, model_id, dst) = install_omp_into(model_arg, &target_root)?;

    // 若守护进程已在线且处于无模型待机态，顺手通知其热激活刚导入的模型包。
    let ep = transport::default_endpoint();
    let mut auto_activated = false;
    if let Ok(st) =
        transport::client_roundtrip(&ep, &json!({"type":"status"}), Duration::from_millis(500))
        && st.get("model_ready").and_then(|v| v.as_bool()) == Some(false)
        && let Ok(sw) = transport::client_roundtrip(
            &ep,
            &json!({"type":"switch_model","model_id":model_id}),
            Duration::from_secs(10),
        )
        && sw.get("ok").and_then(|v| v.as_bool()) == Some(true)
    {
        auto_activated = true;
    }

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "type": "import_model",
            "ok": true,
            "model_id": model_id,
            "display_name": pack.model.manifest.metadata.display_name,
            "spec_version": pack.model.manifest.spec_version,
            "min_runtime_version": pack.model.manifest.min_runtime_version,
            "path": dst.display().to_string(),
            "auto_activated": auto_activated,
        }))?
    );
    Ok(())
}
