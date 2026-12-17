//! `otoha-runtime infer`：标准输入/输出 JSONL 离线推理模式（支持 `--sae-patch <path>` 与上下文）。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    inference::{Model, SaePatchSet, merge_multi_path_hypotheses_with_penalty},
    omp_archive::StagedModelDir,
};
use anyhow::Result;
use serde_json::{Value, json};
use std::{io::BufRead, path::Path, sync::Arc, time::Instant};

pub(super) fn run(model_arg: &Path, sae_patch_path: Option<&Path>) -> Result<()> {
    let staged = StagedModelDir::open_for_check(model_arg)?;
    let mut model = Model::load(staged.path())?;
    if let Some(patch_file) = sae_patch_path {
        let patch = SaePatchSet::load_for_manifest(patch_file, &model.manifest)?;
        model.set_sae_patch(Some(Arc::new(patch)));
    }
    for line in std::io::stdin().lock().lines() {
        let raw_line = line?;
        if raw_line.trim().is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(&raw_line)?;
        let py: Vec<String> = serde_json::from_value(v["pinyin"].clone())?;
        let prefix: Option<String> = v
            .get("prefix")
            .and_then(|p| p.as_str())
            .map(ToOwned::to_owned);
        let context: Option<String> = v
            .get("context")
            .and_then(|c| c.as_str())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let session_id: u64 = v.get("session").and_then(|s| s.as_u64()).unwrap_or(0);
        let reset_ctx: bool = v
            .get("reset_context")
            .and_then(|b| b.as_bool())
            .unwrap_or(false);
        if reset_ctx {
            model.clear_context_session(session_id);
        }
        let alternatives: Vec<Vec<String>> = v
            .get("alternatives")
            .and_then(|a| serde_json::from_value(a.clone()).ok())
            .unwrap_or_default();
        let start = Instant::now();
        let output = if alternatives.is_empty() {
            match model.predict_with_context(
                session_id,
                context.as_deref(),
                &py,
                prefix.as_deref(),
                None,
                || false,
            ) {
                Ok(out) => {
                    json!({"hypotheses":out.hypotheses,"elapsed_ms":start.elapsed().as_secs_f64()*1000.})
                }
                Err(e) => json!({"error":e.to_string()}),
            }
        } else {
            match model.predict_with_context(
                session_id,
                context.as_deref(),
                &py,
                prefix.as_deref(),
                None,
                || false,
            ) {
                Ok(primary_out) => {
                    let primary = primary_out.hypotheses;
                    let primary_len = py.len();
                    let primary_score = primary.first().map(|h| h.score).unwrap_or(-100.0);
                    let mp_threshold = model.recommended_multipath_threshold();
                    let extra_penalty = model.recommended_extra_syllable_penalty();
                    let mut paths = vec![(0usize, primary_len, primary)];
                    for (i, alt) in alternatives.iter().enumerate() {
                        if alt.len() > primary_len && primary_score >= mp_threshold {
                            continue;
                        }
                        if let Ok(ah) = model.predict_with_context(
                            session_id,
                            context.as_deref(),
                            alt,
                            prefix.as_deref(),
                            None,
                            || false,
                        ) {
                            paths.push((i + 1, alt.len(), ah.hypotheses));
                        }
                    }
                    let merged = if paths.len() == 1 {
                        paths.pop().unwrap().2
                    } else {
                        merge_multi_path_hypotheses_with_penalty(
                            paths,
                            model.beam_width() + alternatives.len(),
                            extra_penalty,
                        )
                    };
                    json!({"hypotheses":merged,"elapsed_ms":start.elapsed().as_secs_f64()*1000.})
                }
                Err(e) => json!({"error":e.to_string()}),
            }
        };
        println!("{output}");
    }
    Ok(())
}
