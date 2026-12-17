//! 可选稀疏 JumpReLU SAE 特征补丁运行时钩子（`sae_patch.safetensors`）。
//!
//! 数学契约（与离线 `sae_customize_model.py build-patch` 逐位对齐）：
//! - 每个活跃位点仅含 `1 <= r <= 32` 条被编辑特征（全部 `F32` C-contiguous）；
//! - 严格以未修改的原始向量 `y` 计算全部 `r` 条预激活 `z[i] = dot(w_enc[i], y) + eff_bias[i]`，
//!   对所有满足 `z[i] > threshold[i]` 的特征累加 `dy += (scale[i] * z[i] + shift[i]) * w_dec[i]`，
//!   最后一次性叠加 `dy`（保证同位点多特征顺序无关，未触发句子严格 `0` 扰动）；
//! - 未挂载补丁时仅做一次 `Option` 判空，零运行时开销。
//!
//! 许可证：GPL-3.0-or-later

use super::safetensors::SafeTensorsFile;
use crate::package::manifest::{OmpManifest, is_valid_sha256_hex};
use anyhow::{Context, Result, bail, ensure};
use std::{collections::HashSet, fs, path::Path};

/// `sae_patch.safetensors` 的 `__metadata__.format` 规范版本号。
pub const SAE_PATCH_FORMAT: &str = "otoha_sae_patch/1.0";
/// 单站点允许编辑的特征数上限。
pub const MAX_SAE_FEATURES_PER_SITE: usize = 32;
/// 单个外部补丁文件体积上限（4 MiB，防畸形文件 OOM）。
pub const MAX_SAE_PATCH_BYTES: usize = 4 * 1024 * 1024;

/// 6 个规范因果位点名称。
pub const CANONICAL_SAE_SITES: [&str; 6] = [
    "ctx_enc_last",
    "enc_ctx_inj",
    "dec_ctx_1",
    "dec_ctx_3",
    "dec_ffn_last",
    "dec_engram",
];

/// 单个位点的稀疏 JumpReLU 补丁参数（`r <= 32`）。
#[derive(Debug, Clone)]
pub struct SiteJumpReluPatch {
    pub r: usize,
    pub d: usize,
    /// `[r, d]` 行优先 F32。
    pub w_enc: Vec<f32>,
    /// `[r]` F32（已离线合并 `b_enc - W_enc @ b_dec`）。
    pub eff_bias: Vec<f32>,
    /// `[r]` F32（标定 JumpReLU 阈值 + 可选 `threshold_offset`）。
    pub threshold: Vec<f32>,
    /// `[r, d]` 行优先 F32。
    pub w_dec: Vec<f32>,
    /// `[r]` F32。
    pub scale: Vec<f32>,
    /// `[r]` F32。
    pub shift: Vec<f32>,
}

impl SiteJumpReluPatch {
    #[inline]
    fn compute_coeffs(&self, y: &[f32], coeffs_out: &mut [f32; MAX_SAE_FEATURES_PER_SITE]) -> bool {
        debug_assert_eq!(y.len(), self.d);
        let mut any_fired = false;
        let d = self.d;
        for (i, coeff) in coeffs_out.iter_mut().enumerate().take(self.r) {
            let row = &self.w_enc[i * d..(i + 1) * d];
            let mut dot = 0.0f32;
            for k in 0..d {
                dot += row[k] * y[k];
            }
            let z = dot + self.eff_bias[i];
            if z > self.threshold[i] {
                *coeff = self.scale[i] * z + self.shift[i];
                any_fired = true;
            } else {
                *coeff = 0.0;
            }
        }
        any_fired
    }

    /// 对 `y_rows [rows, d]` 原地施加 JumpReLU 补丁（用于 `ctx_enc_last` 的 `h_buf`）。
    pub fn apply_rows_inplace(&self, y_rows: &mut [f32], rows: usize) {
        let d = self.d;
        debug_assert!(y_rows.len() >= rows * d);
        let mut coeffs = [0.0f32; MAX_SAE_FEATURES_PER_SITE];
        for t in 0..rows {
            let y = &mut y_rows[t * d..(t + 1) * d];
            if !self.compute_coeffs(y, &mut coeffs) {
                continue;
            }
            for (i, &c) in coeffs.iter().enumerate().take(self.r) {
                if c != 0.0 {
                    let dec = &self.w_dec[i * d..(i + 1) * d];
                    for k in 0..d {
                        y[k] += c * dec[k];
                    }
                }
            }
        }
    }

    /// 对子层增量 `delta_rows [rows, d]` 施加补丁并将 `delta + dy(delta)` 叠加至 `x_rows`
    /// （用于 `enc_ctx_inj`、`dec_ctx_1`、`dec_ctx_3`、`dec_ffn_last`）。
    pub fn apply_delta_and_add_to(&self, delta_rows: &[f32], x_rows: &mut [f32], rows: usize) {
        let d = self.d;
        debug_assert!(delta_rows.len() >= rows * d && x_rows.len() >= rows * d);
        let mut coeffs = [0.0f32; MAX_SAE_FEATURES_PER_SITE];
        for t in 0..rows {
            let delta = &delta_rows[t * d..(t + 1) * d];
            let x = &mut x_rows[t * d..(t + 1) * d];
            for k in 0..d {
                x[k] += delta[k];
            }
            if !self.compute_coeffs(delta, &mut coeffs) {
                continue;
            }
            for (i, &c) in coeffs.iter().enumerate().take(self.r) {
                if c != 0.0 {
                    let dec = &self.w_dec[i * d..(i + 1) * d];
                    for k in 0..d {
                        x[k] += c * dec[k];
                    }
                }
            }
        }
    }

    /// 仅根据子层增量 `delta_rows` 计算 `dy(delta)` 并叠加至已包含 `delta` 的 `x_rows`
    /// （用于 `dec_engram`）。
    pub fn apply_delta_only_add_to(&self, delta_rows: &[f32], x_rows: &mut [f32], rows: usize) {
        let d = self.d;
        debug_assert!(delta_rows.len() >= rows * d && x_rows.len() >= rows * d);
        let mut coeffs = [0.0f32; MAX_SAE_FEATURES_PER_SITE];
        for t in 0..rows {
            let delta = &delta_rows[t * d..(t + 1) * d];
            if !self.compute_coeffs(delta, &mut coeffs) {
                continue;
            }
            let x = &mut x_rows[t * d..(t + 1) * d];
            for (i, &c) in coeffs.iter().enumerate().take(self.r) {
                if c != 0.0 {
                    let dec = &self.w_dec[i * d..(i + 1) * d];
                    for k in 0..d {
                        x[k] += c * dec[k];
                    }
                }
            }
        }
    }
}

/// 已解析并校验的补丁元数据摘要。
#[derive(Debug, Clone)]
pub struct SaePatchMetadata {
    pub patch_name: String,
    pub checkpoint_sha256: String,
    pub sites: Vec<String>,
    pub total_features: usize,
    pub edits_json: Option<String>,
}

/// 绑定到单个 OMP v2.0 模型的 6 位点稀疏 JumpReLU SAE 特征补丁集合。
#[derive(Debug, Clone)]
pub struct SaePatchSet {
    pub meta: SaePatchMetadata,
    pub ctx_enc_last: Option<SiteJumpReluPatch>,
    pub enc_ctx_inj: Option<SiteJumpReluPatch>,
    pub dec_ctx_1: Option<SiteJumpReluPatch>,
    pub dec_ctx_3: Option<SiteJumpReluPatch>,
    pub dec_ffn_last: Option<SiteJumpReluPatch>,
    pub dec_engram: Option<SiteJumpReluPatch>,
}

impl SaePatchSet {
    /// 从磁盘读取、解析并严格校验绑定到指定 OMP v2.0 清单的 `sae_patch.safetensors`。
    pub fn load_for_manifest(path: &Path, manifest: &OmpManifest) -> Result<Self> {
        let md = fs::symlink_metadata(path)
            .with_context(|| format!("无法读取 SAE 补丁文件：{}", path.display()))?;
        ensure!(
            md.file_type().is_file(),
            "SAE 补丁路径必须是普通文件（禁止目录或符号链接）：{}",
            path.display()
        );
        ensure!(
            md.len() <= MAX_SAE_PATCH_BYTES as u64,
            "SAE 补丁文件超过上限（最大 {} 字节）",
            MAX_SAE_PATCH_BYTES
        );
        let bytes = fs::read(path)
            .with_context(|| format!("读取 SAE 补丁字节失败：{}", path.display()))?;
        let fallback_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("sae_patch")
            .trim_end_matches(".sae_patch")
            .to_owned();
        let ctx_hidden = manifest.context.as_ref().map(|c| c.ctx_hidden);
        Self::from_bytes(
            &bytes,
            &manifest.checkpoint_sha256,
            manifest.config.hidden,
            ctx_hidden,
            &fallback_name,
        )
    }

    /// 仅解析并校验 SafeTensors 头部、格式与元数据（供列表枚举展示，不绑定特定模型维度）。
    pub fn inspect_file(path: &Path) -> Result<(SaePatchMetadata, u64)> {
        let md = fs::symlink_metadata(path)
            .with_context(|| format!("无法读取 SAE 补丁文件：{}", path.display()))?;
        ensure!(
            md.file_type().is_file(),
            "SAE 补丁路径必须是普通文件：{}",
            path.display()
        );
        let size_bytes = md.len();
        ensure!(
            size_bytes <= MAX_SAE_PATCH_BYTES as u64,
            "SAE 补丁文件超过上限"
        );
        let bytes = fs::read(path)?;
        let st = SafeTensorsFile::parse(&bytes).context("解析 SAE 补丁 SafeTensors 失败")?;
        let (patch_name, checkpoint_sha256, edits_json) =
            parse_and_validate_metadata(&st, path.file_stem().and_then(|s| s.to_str()))?;
        let active_sites = collect_and_validate_site_keys(&st)?;
        let mut total_features = 0usize;
        for site in &active_sites {
            let w_enc = st
                .get(&format!("{site}.w_enc"))
                .with_context(|| format!("SAE 补丁缺少 {site}.w_enc"))?;
            ensure!(
                w_enc.shape.len() == 2 && (1..=MAX_SAE_FEATURES_PER_SITE).contains(&w_enc.shape[0]),
                "SAE 补丁 {site}.w_enc 形状非法：{:?}",
                w_enc.shape
            );
            total_features += w_enc.shape[0];
        }
        Ok((
            SaePatchMetadata {
                patch_name,
                checkpoint_sha256,
                sites: active_sites,
                total_features,
                edits_json,
            },
            size_bytes,
        ))
    }

    /// 从内存字节流解析并校验绑定 `checkpoint_sha256`、`hidden` 与可选 `ctx_hidden` 的补丁集合。
    pub fn from_bytes(
        bytes: &[u8],
        expected_checkpoint_sha256: &str,
        hidden: usize,
        ctx_hidden: Option<usize>,
        fallback_name: &str,
    ) -> Result<Self> {
        ensure!(
            bytes.len() <= MAX_SAE_PATCH_BYTES,
            "SAE 补丁体积超过上限（最大 {} 字节）",
            MAX_SAE_PATCH_BYTES
        );
        let st = SafeTensorsFile::parse(bytes).context("解析 sae_patch.safetensors 失败")?;
        let (patch_name, checkpoint_sha256, edits_json) =
            parse_and_validate_metadata(&st, Some(fallback_name))?;
        ensure!(
            checkpoint_sha256 == expected_checkpoint_sha256,
            "SAE 补丁与目标模型权重不匹配：补丁绑定 checkpoint_sha256={}，目标模型为 {}",
            &checkpoint_sha256[..12.min(checkpoint_sha256.len())],
            &expected_checkpoint_sha256[..12.min(expected_checkpoint_sha256.len())]
        );

        let active_sites = collect_and_validate_site_keys(&st)?;
        let mut ctx_enc_last = None;
        let mut enc_ctx_inj = None;
        let mut dec_ctx_1 = None;
        let mut dec_ctx_3 = None;
        let mut dec_ffn_last = None;
        let mut dec_engram = None;
        let mut total_features = 0usize;

        for site in &active_sites {
            let expected_d = if site == "ctx_enc_last" {
                ctx_hidden.context("目标模型未启用 context_v2，无法挂载 ctx_enc_last 补丁")?
            } else {
                hidden
            };
            let patch = load_site_patch(&st, site, expected_d)?;
            total_features += patch.r;
            match site.as_str() {
                "ctx_enc_last" => ctx_enc_last = Some(patch),
                "enc_ctx_inj" => enc_ctx_inj = Some(patch),
                "dec_ctx_1" => dec_ctx_1 = Some(patch),
                "dec_ctx_3" => dec_ctx_3 = Some(patch),
                "dec_ffn_last" => dec_ffn_last = Some(patch),
                "dec_engram" => dec_engram = Some(patch),
                other => bail!("不支持的 SAE 补丁位点：{other}"),
            }
        }

        Ok(Self {
            meta: SaePatchMetadata {
                patch_name,
                checkpoint_sha256,
                sites: active_sites,
                total_features,
                edits_json,
            },
            ctx_enc_last,
            enc_ctx_inj,
            dec_ctx_1,
            dec_ctx_3,
            dec_ffn_last,
            dec_engram,
        })
    }
}

fn parse_and_validate_metadata(
    st: &SafeTensorsFile<'_>,
    fallback_name: Option<&str>,
) -> Result<(String, String, Option<String>)> {
    let md = st.metadata();
    let fmt = md
        .get("format")
        .map(String::as_str)
        .context("SAE 补丁缺少 __metadata__.format 字段")?;
    ensure!(
        fmt == SAE_PATCH_FORMAT,
        "不支持的 SAE 补丁格式：{fmt}（需要 {SAE_PATCH_FORMAT}）"
    );
    let sha = md
        .get("checkpoint_sha256")
        .map(|s| s.trim().to_ascii_lowercase())
        .context("SAE 补丁缺少 __metadata__.checkpoint_sha256 字段")?;
    ensure!(
        is_valid_sha256_hex(&sha),
        "SAE 补丁 __metadata__.checkpoint_sha256 必须为 64 位小写十六进制 SHA-256"
    );
    let patch_name = md
        .get("patch_name")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback_name.unwrap_or("sae_patch").to_owned());
    let edits_json = md
        .get("edits_json")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    Ok((patch_name, sha, edits_json))
}

fn collect_and_validate_site_keys(st: &SafeTensorsFile<'_>) -> Result<Vec<String>> {
    let mut sites_set: HashSet<&str> = HashSet::new();
    for name in st.tensor_names() {
        let Some((site, field)) = name.split_once('.') else {
            bail!("SAE 补丁包含非法张量名（缺少 <site>.<field> 分隔）：{name}");
        };
        ensure!(
            CANONICAL_SAE_SITES.contains(&site),
            "SAE 补丁包含未知位点：{site}"
        );
        ensure!(
            matches!(
                field,
                "w_enc" | "eff_bias" | "threshold" | "w_dec" | "scale" | "shift"
            ),
            "SAE 补丁包含未知张量字段：{name}"
        );
        sites_set.insert(site);
    }
    ensure!(!sites_set.is_empty(), "SAE 补丁不包含任何活跃位点张量");
    let ordered: Vec<String> = CANONICAL_SAE_SITES
        .iter()
        .copied()
        .filter(|s| sites_set.contains(s))
        .map(ToOwned::to_owned)
        .collect();
    Ok(ordered)
}

fn ensure_all_finite(vals: &[f32], label: &str) -> Result<()> {
    ensure!(
        vals.iter().all(|v| v.is_finite()),
        "SAE 补丁张量 {label} 包含 NaN 或 Inf"
    );
    Ok(())
}

fn load_site_patch(
    st: &SafeTensorsFile<'_>,
    site: &str,
    expected_d: usize,
) -> Result<SiteJumpReluPatch> {
    let w_enc_view = st
        .get(&format!("{site}.w_enc"))
        .with_context(|| format!("SAE 补丁位点 {site} 缺少 w_enc"))?;
    ensure!(
        w_enc_view.shape.len() == 2,
        "SAE 补丁 {site}.w_enc 必须为二维张量 [r, d]"
    );
    let r = w_enc_view.shape[0];
    let d = w_enc_view.shape[1];
    ensure!(
        (1..=MAX_SAE_FEATURES_PER_SITE).contains(&r),
        "SAE 补丁位点 {site} 特征数 r={r} 超出允许范围（1..={MAX_SAE_FEATURES_PER_SITE}）"
    );
    ensure!(
        d == expected_d,
        "SAE 补丁位点 {site} 维度不匹配：补丁 d={d}，模型要求 d={expected_d}"
    );

    let w_enc = st.get_f32(&format!("{site}.w_enc"), &[r, d])?;
    let eff_bias = st.get_f32(&format!("{site}.eff_bias"), &[r])?;
    let threshold = st.get_f32(&format!("{site}.threshold"), &[r])?;
    let w_dec = st.get_f32(&format!("{site}.w_dec"), &[r, d])?;
    let scale = st.get_f32(&format!("{site}.scale"), &[r])?;
    let shift = st.get_f32(&format!("{site}.shift"), &[r])?;

    ensure_all_finite(&w_enc, &format!("{site}.w_enc"))?;
    ensure_all_finite(&eff_bias, &format!("{site}.eff_bias"))?;
    ensure_all_finite(&threshold, &format!("{site}.threshold"))?;
    ensure!(
        threshold.iter().all(|&t| t >= 0.0),
        "SAE 补丁 {site}.threshold 必须非负"
    );
    ensure_all_finite(&w_dec, &format!("{site}.w_dec"))?;
    ensure_all_finite(&scale, &format!("{site}.scale"))?;
    ensure_all_finite(&shift, &format!("{site}.shift"))?;

    Ok(SiteJumpReluPatch {
        r,
        d,
        w_enc,
        eff_bias,
        threshold,
        w_dec,
        scale,
        shift,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32_bytes(vals: &[f32]) -> Vec<u8> {
        vals.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn build_patch_bytes(
        metadata: serde_json::Value,
        entries: &[(&str, &[usize], &[f32])],
    ) -> Vec<u8> {
        let mut header = serde_json::Map::new();
        header.insert("__metadata__".to_owned(), metadata);
        let mut payload = Vec::new();
        for &(name, shape, vals) in entries {
            let bytes = f32_bytes(vals);
            let start = payload.len();
            payload.extend_from_slice(&bytes);
            let end = payload.len();
            header.insert(
                name.to_owned(),
                serde_json::json!({
                    "dtype": "F32",
                    "shape": shape,
                    "data_offsets": [start, end],
                }),
            );
        }
        let hb = serde_json::to_vec(&header).unwrap();
        let mut out = Vec::with_capacity(8 + hb.len() + payload.len());
        out.extend_from_slice(&(hb.len() as u64).to_le_bytes());
        out.extend_from_slice(&hb);
        out.extend_from_slice(&payload);
        out
    }

    #[test]
    fn jumprelu_patch_zero_below_threshold_and_exact_delta_above_threshold() {
        let sha = "a".repeat(64);
        let blob = build_patch_bytes(
            serde_json::json!({
                "format": SAE_PATCH_FORMAT,
                "checkpoint_sha256": sha,
                "patch_name": "unit-test-patch",
                "edits_json": "[{\"site\":\"dec_ctx_3\",\"feature_id\":7}]"
            }),
            &[
                ("dec_ctx_3.w_enc", &[2, 4], &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
                ("dec_ctx_3.eff_bias", &[2], &[0.1, -0.5]),
                ("dec_ctx_3.threshold", &[2], &[1.0, 0.5]),
                ("dec_ctx_3.w_dec", &[2, 4], &[0.5, 0.5, 0.0, 0.0, 0.0, 0.0, 2.0, -1.0]),
                ("dec_ctx_3.scale", &[2], &[0.4, -0.5]),
                ("dec_ctx_3.shift", &[2], &[0.2, 0.1]),
            ],
        );

        let set = SaePatchSet::from_bytes(&blob, &sha, 4, Some(4), "fallback").unwrap();
        assert_eq!(set.meta.patch_name, "unit-test-patch");
        assert_eq!(set.meta.sites, vec!["dec_ctx_3"]);
        assert_eq!(set.meta.total_features, 2);
        let site = set.dec_ctx_3.as_ref().unwrap();

        // Row 0: z0 = 0.9 + 0.1 = 1.0 (NOT > 1.0), z1 = 1.0 - 0.5 = 0.5 (NOT > 0.5) => strictly ZERO delta
        // Row 1: z0 = 2.0 + 0.1 = 2.1 (> 1.0 -> coeff0 = 0.4*2.1 + 0.2 = 1.04),
        //        z1 = 2.0 - 0.5 = 1.5 (> 0.5 -> coeff1 = -0.5*1.5 + 0.1 = -0.65)
        //        Note: z1 MUST be computed from original y[1]=2.0, NOT mutated y[1]=2.0 + 1.04*0.5!
        let mut y = vec![0.9, 1.0, 0.25, -0.75, 2.0, 2.0, 0.0, 1.0];
        let orig_row0 = y[0..4].to_vec();
        site.apply_rows_inplace(&mut y, 2);

        // Strictly bit-identical below/at threshold
        assert_eq!(&y[0..4], &orig_row0[..]);

        // Exact order-independent delta above threshold
        let c0 = 0.4 * 2.1 + 0.2;
        let c1 = -0.5 * 1.5 + 0.1;
        assert!((y[4] - (2.0 + c0 * 0.5)).abs() < 1e-6);
        assert!((y[5] - (2.0 + c0 * 0.5)).abs() < 1e-6);
        assert!((y[6] - (0.0 + c1 * 2.0)).abs() < 1e-6);
        assert!((y[7] - (1.0 - c1)).abs() < 1e-6);

        // Verify delta + add_to path matches x + delta + dy(delta)
        let delta = vec![0.9, 1.0, 0.25, -0.75, 2.0, 2.0, 0.0, 1.0];
        let mut x = vec![10.0; 8];
        site.apply_delta_and_add_to(&delta, &mut x, 2);
        for k in 0..8 {
            assert!((x[k] - (10.0 + y[k])).abs() < 1e-5);
        }
    }

    #[test]
    fn sae_patch_rejects_mismatched_checkpoint_sha_and_unknown_sites() {
        let sha = "b".repeat(64);
        let wrong_sha = "c".repeat(64);
        let blob = build_patch_bytes(
            serde_json::json!({
                "format": SAE_PATCH_FORMAT,
                "checkpoint_sha256": sha,
                "patch_name": "p1"
            }),
            &[
                ("dec_engram.w_enc", &[1, 4], &[1.0, 0.0, 0.0, 0.0]),
                ("dec_engram.eff_bias", &[1], &[0.0]),
                ("dec_engram.threshold", &[1], &[0.5]),
                ("dec_engram.w_dec", &[1, 4], &[0.0, 1.0, 0.0, 0.0]),
                ("dec_engram.scale", &[1], &[0.2]),
                ("dec_engram.shift", &[1], &[0.0]),
            ],
        );
        assert!(SaePatchSet::from_bytes(&blob, &wrong_sha, 4, None, "p1").is_err());
        assert!(SaePatchSet::from_bytes(&blob, &sha, 8, None, "p1").is_err());
        assert!(SaePatchSet::from_bytes(&blob, &sha, 4, None, "p1").is_ok());

        let bad_site = build_patch_bytes(
            serde_json::json!({
                "format": SAE_PATCH_FORMAT,
                "checkpoint_sha256": sha,
                "patch_name": "p2"
            }),
            &[("unknown_site.w_enc", &[1, 4], &[1.0, 0.0, 0.0, 0.0])],
        );
        assert!(SaePatchSet::from_bytes(&bad_site, &sha, 4, None, "p2").is_err());
    }
}
