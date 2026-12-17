//! `otoha-runtime pack-olp` 与 `otoha-runtime check-olp`：
//! 复用 `otoha-rt` 原生 `OlexV2Builder` 离线编译并端到端体检 `OLP v1.0`（`OLEX v2`）词库包。
//!
//! 许可证：GPL-3.0-or-later

use anyhow::{Context, Result, bail, ensure};
use otoha_rt::{
    engine::lexicon::{
        LexiconStack,
        olex_v2::{
            BuilderPhraseEntry, BuilderSingleEntry, BuilderTombstoneEntry, OlexV2, OlexV2Builder,
            SEC_EMOJI_MAP, SEC_EXTRA_LEGAL, SEC_LONG_PHRASES, SEC_PHRASE_ABBR_INDEX,
            SEC_PHRASE_BLOCK_INDEX, SEC_S2T_MAP, SEC_TAG_VOCAB, SEC_TOMBSTONES,
        },
    },
    package::{
        manifest::RUNTIME_VERSION,
        olp::{
            OLP_COMPLETE_SPEC_LINE, OlpManifest, extract_olp_to_dir, read_and_verify_olp_dir,
            validate_role_sections,
        },
    },
};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum InputRecord {
    Single {
        syl: String,
        text: String,
        weight: u32,
        #[serde(default)]
        flags: u16,
        #[serde(default)]
        tags: Vec<String>,
    },
    Phrase {
        syls: Vec<String>,
        text: String,
        weight: u32,
        #[serde(default)]
        flags: u16,
        #[serde(default)]
        tags: Vec<String>,
    },
    S2t {
        k: String,
        v: String,
    },
    Emoji {
        k: String,
        v: String,
    },
    Tombstone {
        text: String,
        #[serde(default)]
        syls: Option<Vec<String>>,
    },
    ExtraLegal {
        syl: String,
        ch: String,
    },
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    let digest = h.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub(super) fn run_pack(input_jsonl: &Path, manifest_tpl: &Path, out_dir: &Path) -> Result<()> {
    let t0 = Instant::now();
    let tpl_raw = fs::read_to_string(manifest_tpl)
        .with_context(|| format!("读取 OLP manifest 模板失败：{}", manifest_tpl.display()))?;
    let mut manifest: OlpManifest = serde_json::from_str(&tpl_raw)
        .with_context(|| format!("解析 OLP manifest 模板失败：{}", manifest_tpl.display()))?;

    let mut builder = OlexV2Builder::new();
    builder.page_align = manifest.storage.page_align.max(4096);
    builder.build_abbr_index = manifest
        .required_capabilities
        .iter()
        .any(|c| c == "abbr_index");
    builder.build_block_index = true;

    let file = File::open(input_jsonl)
        .with_context(|| format!("打开输入 JSONL 失败：{}", input_jsonl.display()))?;
    let reader = BufReader::with_capacity(1024 * 1024, file);

    for (line_no, line_res) in reader.lines().enumerate() {
        let line = line_res.with_context(|| format!("读取第 {} 行失败", line_no + 1))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let rec: InputRecord = serde_json::from_str(trimmed)
            .with_context(|| format!("解析 JSONL 第 {} 行失败", line_no + 1))?;
        match rec {
            InputRecord::Single {
                syl,
                text,
                weight,
                flags,
                tags,
            } => {
                builder.singles.push(BuilderSingleEntry {
                    syllable: syl,
                    text,
                    weight: weight.max(1),
                    entry_flags: flags,
                    tags,
                });
            }
            InputRecord::Phrase {
                syls,
                text,
                weight,
                flags,
                tags,
            } => {
                let n = syls.len();
                let entry = BuilderPhraseEntry {
                    syllables: syls,
                    text,
                    weight: weight.max(1),
                    entry_flags: flags,
                    tags,
                };
                if (2..=4).contains(&n) {
                    builder.phrases_2_4.push(entry);
                } else if (5..=32).contains(&n) {
                    builder.long_phrases.push(entry);
                } else {
                    bail!("第 {} 行词组音节数 {n} 不在 2..=32 范围内", line_no + 1);
                }
            }
            InputRecord::S2t { k, v } => builder.s2t_map.push((k, v)),
            InputRecord::Emoji { k, v } => builder.emoji_map.push((k, v)),
            InputRecord::Tombstone { text, syls } => {
                builder
                    .tombstones
                    .push(BuilderTombstoneEntry { text, syllables: syls });
            }
            InputRecord::ExtraLegal { syl, ch } => builder.extra_legal.push((syl, ch)),
        }
    }

    let singles_n = builder.singles.len();
    let phrases_2_4_n = builder.phrases_2_4.len();
    let long_phrases_n = builder.long_phrases.len();
    let s2t_n = builder.s2t_map.len();
    let emoji_n = builder.emoji_map.len();

    let olex_bytes = builder.build_bytes().context("编译 OLEX v2 二进制失败")?;
    let olex_sha = sha256_hex(&olex_bytes);

    fs::create_dir_all(out_dir)
        .with_context(|| format!("创建输出目录失败：{}", out_dir.display()))?;
    let olex_rel = if manifest.storage.file.trim().is_empty() {
        "lexicon.olex".to_owned()
    } else {
        manifest.storage.file.clone()
    };
    let olex_path = out_dir.join(&olex_rel);
    fs::write(&olex_path, &olex_bytes)
        .with_context(|| format!("写入 {} 失败", olex_path.display()))?;

    // 立即打开自检并提取实际段集合
    let opened = OlexV2::open(
        &olex_path,
        manifest.storage.recommended_load_mode,
        Some(&olex_sha),
        true,
    )
    .context("编译后自检 OlexV2::open 失败")?;
    let present_sections = opened.present_sections();
    validate_role_sections(manifest.role, &present_sections)?;

    // 根据实际存在的段刷新 required_capabilities
    let mut caps: Vec<String> = vec!["olex_v2".to_owned()];
    if present_sections.contains(&SEC_PHRASE_ABBR_INDEX) {
        caps.push("abbr_index".to_owned());
    }
    if present_sections.contains(&SEC_PHRASE_BLOCK_INDEX) {
        caps.push("phrase_block_index".to_owned());
    }
    if present_sections.contains(&SEC_LONG_PHRASES) {
        caps.push("long_phrases".to_owned());
    }
    if present_sections.contains(&SEC_TAG_VOCAB) {
        caps.push("entry_tags".to_owned());
    }
    if present_sections.contains(&SEC_TOMBSTONES) {
        caps.push("tombstones".to_owned());
    }
    if present_sections.contains(&SEC_EXTRA_LEGAL) {
        caps.push("extra_legal".to_owned());
    }
    if present_sections.contains(&SEC_S2T_MAP) {
        caps.push("s2t_map".to_owned());
    }
    if present_sections.contains(&SEC_EMOJI_MAP) {
        caps.push("emoji_map".to_owned());
    }

    manifest.required_capabilities = caps;
    manifest.storage.file = olex_rel;
    manifest.storage.olex_version = 2;
    manifest.storage.size_bytes = olex_bytes.len() as u64;
    manifest.storage.sha256 = olex_sha.clone();
    manifest.storage.page_align = opened.header().page_align;
    manifest.storage.present_sections = present_sections.clone();

    let manifest_bytes = format!("{}\n", serde_json::to_string_pretty(&manifest)?);
    let manifest_sha = sha256_hex(manifest_bytes.as_bytes());
    fs::write(out_dir.join("manifest.json"), manifest_bytes.as_bytes())?;
    let complete_body = format!("{OLP_COMPLETE_SPEC_LINE}\nmanifest_sha256={manifest_sha}\n");
    fs::write(out_dir.join("COMPLETE"), complete_body.as_bytes())?;

    // 通过完整 OLP 目录校验函数做最终闭环复核
    let _ = read_and_verify_olp_dir(out_dir)?;

    let report = json!({
        "ok": true,
        "runtime_version": RUNTIME_VERSION,
        "lexicon_id": manifest.lexicon_id,
        "role": manifest.role,
        "olex_size_bytes": olex_bytes.len(),
        "olex_sha256": olex_sha,
        "manifest_sha256": manifest_sha,
        "present_sections": present_sections,
        "required_capabilities": manifest.required_capabilities,
        "recommended_load_mode": manifest.storage.recommended_load_mode,
        "counts": {
            "singles": singles_n,
            "phrases_2_4": phrases_2_4_n,
            "long_phrases": long_phrases_n,
            "s2t": s2t_n,
            "emoji": emoji_n,
            "total_entries": singles_n + phrases_2_4_n + long_phrases_n,
        },
        "elapsed_ms": t0.elapsed().as_secs_f64() * 1000.0,
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn run_check(target: &Path, queries: &[String]) -> Result<()> {
    let t0 = Instant::now();
    let mut _guard: Option<TempDirGuard> = None;
    let dir = if target.is_dir() {
        target.to_path_buf()
    } else {
        ensure!(target.is_file(), "目标 OLP 路径不存在：{}", target.display());
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let tmp = std::env::temp_dir().join(format!(
            "otoha-check-olp-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&tmp)?;
        extract_olp_to_dir(target, &tmp)?;
        _guard = Some(TempDirGuard(tmp.clone()));
        tmp
    };

    let (manifest, olex_path) = read_and_verify_olp_dir(&dir)?;
    let t_open = Instant::now();
    let v2 = OlexV2::open(
        &olex_path,
        manifest.storage.recommended_load_mode,
        Some(&manifest.storage.sha256),
        true,
    )?;
    let full_verify_ms = t_open.elapsed().as_secs_f64() * 1000.0;
    validate_role_sections(manifest.role, &v2.present_sections())?;

    // 额外测量一次冷启动（不扫描全文件 SHA）耗时
    let t_cold = Instant::now();
    let _cold = OlexV2::open(&olex_path, manifest.storage.recommended_load_mode, None, false)?;
    let cold_open_ms = t_cold.elapsed().as_secs_f64() * 1000.0;

    let mut stack = LexiconStack::empty();
    stack.mount_olp_dir(&dir, None, None, 0.0, true, false)?;

    let mut query_results = Vec::new();
    for q in queries {
        let syls: Vec<&str> = q.split_whitespace().collect();
        let tq = Instant::now();
        let hits = stack.query_words(&syls, 8);
        let q_ms = tq.elapsed().as_secs_f64() * 1000.0;
        let items: Vec<serde_json::Value> = hits
            .into_iter()
            .map(|h| {
                json!({
                    "text": h.text,
                    "score": (h.score * 10000.0).round() / 10000.0,
                    "tags": h.tags,
                    "pin_top_hint": h.pin_top_hint,
                    "source_role": h.source_role,
                })
            })
            .collect();
        query_results.push(json!({
            "query": q,
            "elapsed_ms": q_ms,
            "hits": items,
        }));
    }

    let report = json!({
        "ok": true,
        "runtime_version": RUNTIME_VERSION,
        "lexicon_id": manifest.lexicon_id,
        "version": manifest.version,
        "role": manifest.role,
        "load_mode": manifest.storage.recommended_load_mode,
        "olex_size_bytes": manifest.storage.size_bytes,
        "olex_sha256": manifest.storage.sha256,
        "present_sections": v2.present_sections(),
        "tags": v2.tags(),
        "max_phrase_len": v2.max_phrase_len(),
        "has_abbr_index": v2.has_abbr_index(),
        "cold_open_ms": cold_open_ms,
        "full_verify_ms": full_verify_ms,
        "total_elapsed_ms": t0.elapsed().as_secs_f64() * 1000.0,
        "queries": query_results,
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
