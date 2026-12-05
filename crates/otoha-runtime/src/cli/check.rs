//! `otoha-runtime check`：离线校验 OMP（v1.0 / v2.0）模型目录或 `.omp` 归档并输出结构化体检报告。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    inference::LoadedPack,
    model_spec::{RUNTIME_VERSION, read_and_verify_manifest, validate_for_current_runtime},
    omp_archive::StagedModelDir,
};
use anyhow::Result;
use serde_json::json;
use std::path::Path;

pub(super) fn run(model_arg: &Path) -> Result<()> {
    let staged = StagedModelDir::open_for_check(model_arg)?;
    let manifest = read_and_verify_manifest(staged.path())?;
    let compat = validate_for_current_runtime(&manifest);
    if !compat.compatible {
        let report = json!({
            "ok": false,
            "runtime_version": RUNTIME_VERSION,
            "compatibility": compat,
            "metadata": manifest.metadata,
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
        anyhow::bail!(
            "{}",
            compat
                .incompatibility_reason
                .unwrap_or_else(|| "模型包不兼容当前 OtohaRuntime 版本".to_owned())
        );
    }
    let pack = LoadedPack::load(staged.path())?;
    let report = json!({
        "ok": true,
        "runtime_version": RUNTIME_VERSION,
        "spec_version": pack.model.manifest.spec_version,
        "compatibility": compat,
        "metadata": pack.model.manifest.metadata,
        "lexicon": pack.lexicon.info(),
        "rules_loaded": !pack.rules.is_empty(),
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
