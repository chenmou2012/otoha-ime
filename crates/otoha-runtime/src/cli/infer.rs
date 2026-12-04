//! `otoha-runtime infer`：标准输入/输出 JSONL 离线推理模式（供批量评测与回归脚本调用）。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    inference::{Model, merge_multi_path_hypotheses_with_penalty},
    omp_archive::StagedModelDir,
};
use anyhow::Result;
use serde_json::{Value, json};
use std::{io::BufRead, path::Path, time::Instant};

pub(super) fn run(model_arg: &Path) -> Result<()> {
    let staged = StagedModelDir::open_for_check(model_arg)?;
    let mut model = Model::load(staged.path())?;
    for line in std::io::stdin().lock().lines() {
        let v: Value = serde_json::from_str(&line?)?;
        let py: Vec<String> = serde_json::from_value(v["pinyin"].clone())?;
        let prefix: Option<String> = v
            .get("prefix")
            .and_then(|p| p.as_str())
            .map(ToOwned::to_owned);
        let alternatives: Vec<Vec<String>> = v
            .get("alternatives")
            .and_then(|a| serde_json::from_value(a.clone()).ok())
            .unwrap_or_default();
        let start = Instant::now();
        let output = if alternatives.is_empty() {
            match model.predict_with_prefix(&py, prefix.as_deref(), || false) {
                Ok(h) => {
                    json!({"hypotheses":h,"elapsed_ms":start.elapsed().as_secs_f64()*1000.})
                }
                Err(e) => json!({"error":e.to_string()}),
            }
        } else {
            match model.predict_with_prefix(&py, prefix.as_deref(), || false) {
                Ok(primary) => {
                    let primary_len = py.len();
                    let primary_score = primary.first().map(|h| h.score).unwrap_or(-100.0);
                    let mp_threshold = model.recommended_multipath_threshold();
                    let extra_penalty = model.recommended_extra_syllable_penalty();
                    let mut paths = vec![(0usize, primary_len, primary)];
                    for (i, alt) in alternatives.iter().enumerate() {
                        if alt.len() > primary_len && primary_score >= mp_threshold {
                            continue;
                        }
                        if let Ok(ah) = model.predict_with_prefix(alt, prefix.as_deref(), || false)
                        {
                            paths.push((i + 1, alt.len(), ah));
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
