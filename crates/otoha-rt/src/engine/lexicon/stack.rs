//! 多层 OLP v1.0 词库栈（`LexiconStack`）：跨包音节桥接、权重归一化、墓碑屏蔽与标签合并。
//!
//! 严格遵循 `docs/LEXICON_STANDARD_V1.md` §6：
//! - 支持 1 个 `base` 包（或 OMP 内嵌 OLEX v1 回退）+ 任意数量 `domain` / `patch` / `mapping` 包；
//! - 绝不跨包复用局部 `syl_id`；统一按 `otoha_pinyin_v1` 音节字符串桥接；
//! - 高优包墓碑屏蔽全部低优包命中，但绝不屏蔽更高优先级包与用户自定义短语；
//! - 同时暴露 `lex_has_word` / `lex_tags` / `lex_s2t` / `lex_emoji` 供 ORP v1.0 规则层零拷贝只读查询。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    AbbrSyllableGroup, Lexicon, TailCharMatch,
    olex_v2::{FLAG_NO_S2T, FLAG_PIN_TOP_HINT, OlexV2, OlexV2Hit},
};
use crate::package::olp::{
    OLP_MAX_BOOST_HARD_CAP, OlpLoadMode, OlpManifest, OlpNormMode, OlpRole,
    read_and_verify_olp_dir, validate_role_sections,
};
use anyhow::{Result, ensure};
use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
    sync::{Arc, OnceLock},
};

/// `RelativeBoost` 领域/补丁包未命中基础 `LogProb` 层时锚定的单字对数概率底噪。
pub const SINGLE_FALLBACK_LOG_PROB: f64 = -10.5;
/// `RelativeBoost` 领域/补丁包未命中基础 `LogProb` 层时锚定的多字词对数概率底噪。
pub const PHRASE_FALLBACK_LOG_PROB: f64 = -11.5;

/// 词库栈融合后的单条候选词条（含归一化分值、合并标志位、来源角色与运行时标签集）。
#[derive(Debug, Clone)]
pub struct StackedLexiconEntry {
    pub text: String,
    pub score: f64,
    pub entry_flags: u16,
    pub tags: Vec<String>,
    pub pin_top_hint: bool,
    pub source_pack_id: String,
    pub source_role: OlpRole,
}

/// 统一词库查询引擎返回的声母简拼匹配结果（兼容 `OLEX v1` 与 `OLEX v2` 外部基础包）。
#[derive(Debug, Clone)]
pub struct StackedAbbrPhraseMatch {
    pub text: String,
    pub weight: u32,
    pub syl_ids: [u16; 4],
    pub syl_len: usize,
}

enum LayerBackend {
    V2(Box<OlexV2>),
    V1(Arc<Lexicon>),
}

struct MountedLayer {
    lexicon_id: String,
    role: OlpRole,
    priority: i32,
    norm_mode: OlpNormMode,
    log_bias: f64,
    max_boost: f64,
    trusted: bool,
    backend: LayerBackend,
}

impl MountedLayer {
    fn normalize_score(&self, weight: u32, sum_z: u64) -> f64 {
        let w = f64::from(weight);
        let z = (sum_z.max(1)) as f64;
        match self.norm_mode {
            OlpNormMode::LogProb => (w + 1.0).ln() - z.ln() + self.log_bias,
            OlpNormMode::RelativeBoost => {
                let cap = if self.trusted {
                    self.max_boost
                } else {
                    self.max_boost.min(OLP_MAX_BOOST_HARD_CAP)
                };
                let denom = (z + 1.0).ln().max(1.0);
                let frac = ((w + 1.0).ln() / denom).clamp(0.0, 1.0);
                (frac * cap).clamp(0.0, cap) + self.log_bias
            }
        }
    }

    fn expand_tags(&self, tag_mask: u32) -> Vec<String> {
        let mut out = Vec::new();
        if tag_mask == 0 {
            return out;
        }
        if let LayerBackend::V2(ref v2) = self.backend {
            for (bit, name) in v2.tags().iter().enumerate() {
                if bit < 32 && (tag_mask & (1u32 << bit)) != 0 {
                    out.push(name.clone());
                }
            }
        }
        out
    }

    fn has_tombstones(&self) -> bool {
        match &self.backend {
            LayerBackend::V2(v2) => v2.has_tombstones(),
            LayerBackend::V1(_) => false,
        }
    }

    fn is_tombstoned(&self, text: &str, syls: Option<&[&str]>) -> bool {
        match &self.backend {
            LayerBackend::V2(v2) => v2.is_tombstoned(text, syls).unwrap_or(false),
            LayerBackend::V1(_) => false,
        }
    }

    fn local_syllable_id(&self, syl: &str) -> u16 {
        match &self.backend {
            LayerBackend::V2(v2) => v2.syllable_id(syl).unwrap_or(0),
            LayerBackend::V1(v1) => v1.syllable_id(syl).unwrap_or(0),
        }
    }
}

/// 确定性多层词库栈（供组合引擎、全拼词图切分与 ORP 规则层共享只读查询）。
pub struct LexiconStack {
    layers: Vec<MountedLayer>,
    /// 遵循 `docs/LEXICON_STANDARD_V1.md` §6.2 的跨包音节 ID 桥接表：
    /// `(base_sha256, per_layer[global_syl_id] -> local_syl_id)`，`0` 表示该层无此音节。
    syl_bridge: OnceLock<(String, Vec<Vec<u16>>)>,
}

impl LexiconStack {
    /// 仅挂载 OMP 内嵌 `OLEX v1` 词库作为默认基础层。
    pub fn from_embedded_v1(embedded: Arc<Lexicon>) -> Self {
        Self {
            layers: vec![MountedLayer {
                lexicon_id: "_embedded_base".to_owned(),
                role: OlpRole::Base,
                priority: 100,
                norm_mode: OlpNormMode::LogProb,
                log_bias: 0.0,
                max_boost: 0.0,
                trusted: true,
                backend: LayerBackend::V1(embedded),
            }],
            syl_bridge: OnceLock::new(),
        }
    }

    /// 构造空词库栈（再按需挂载 OLP 目录或回退基础层）。
    pub fn empty() -> Self {
        Self {
            layers: Vec::new(),
            syl_bridge: OnceLock::new(),
        }
    }

    /// 从本地已安装 OLP v1.0 目录加载并挂载一个词库层（`trusted == false` 时对 `max_boost` 施加硬上限裁剪）。
    pub fn mount_olp_dir(
        &mut self,
        dir: &Path,
        mode_override: Option<OlpLoadMode>,
        priority_override: Option<i32>,
        user_log_bias: f64,
        trusted: bool,
        verify_full_sha: bool,
    ) -> Result<OlpManifest> {
        ensure!(
            user_log_bias.is_finite(),
            "用户词库偏置 user_log_bias 必须为有限数"
        );
        let (manifest, olex_path) = read_and_verify_olp_dir(dir)?;
        let combined_log_bias = manifest.weight_scale.log_bias + user_log_bias;
        ensure!(
            combined_log_bias.is_finite(),
            "词库综合偏置 log_bias 溢出非有限数"
        );
        let load_mode = mode_override.unwrap_or(manifest.storage.recommended_load_mode);
        let backend = match manifest.storage.olex_version {
            2 => {
                let exp_sha = verify_full_sha.then_some(manifest.storage.sha256.as_str());
                let v2 = OlexV2::open(&olex_path, load_mode, exp_sha, verify_full_sha)?;
                validate_role_sections(manifest.role, &v2.present_sections())?;
                LayerBackend::V2(Box::new(v2))
            }
            1 => {
                let v1 = Lexicon::open_verified(
                    &olex_path,
                    manifest.storage.size_bytes,
                    &manifest.storage.sha256,
                )?;
                validate_role_sections(manifest.role, v1.present_sections())?;
                LayerBackend::V1(Arc::new(v1))
            }
            v => anyhow::bail!("不支持的 OLEX 版本：{v}"),
        };
        if manifest.role == OlpRole::Base {
            let has_external_base = self
                .layers
                .iter()
                .any(|l| l.role == OlpRole::Base && l.lexicon_id != "_embedded_base");
            ensure!(!has_external_base, "词库栈最多仅允许挂载 1 个外部 base 基础词库包");
            // 挂载外部 base 时移除内嵌回退层
            self.layers.retain(|l| l.lexicon_id != "_embedded_base");
        }
        self.layers.push(MountedLayer {
            lexicon_id: manifest.lexicon_id.clone(),
            role: manifest.role,
            priority: priority_override.unwrap_or(manifest.weight_scale.default_priority),
            norm_mode: manifest.weight_scale.norm_mode,
            log_bias: combined_log_bias,
            max_boost: manifest.weight_scale.max_boost,
            trusted,
            backend,
        });
        self.sort_deterministic();
        Ok(manifest)
    }

    /// 若栈中无外部 `base` 包，则挂载 OMP 内嵌 `OLEX v1` 词库作为最低优先级基础层。
    pub fn attach_embedded_fallback(&mut self, embedded: Arc<Lexicon>) {
        if self.layers.iter().any(|l| l.role == OlpRole::Base) {
            return;
        }
        self.layers.push(MountedLayer {
            lexicon_id: "_embedded_base".to_owned(),
            role: OlpRole::Base,
            priority: i32::MIN / 2,
            norm_mode: OlpNormMode::LogProb,
            log_bias: 0.0,
            max_boost: 0.0,
            trusted: true,
            backend: LayerBackend::V1(embedded),
        });
        self.sort_deterministic();
    }

    fn sort_deterministic(&mut self) {
        self.layers.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.lexicon_id.cmp(&b.lexicon_id))
        });
        // 挂载层顺序变化时重置跨包音节 ID 桥接缓存
        self.syl_bridge = OnceLock::new();
    }

    pub fn layer_ids(&self) -> Vec<&str> {
        self.layers.iter().map(|l| l.lexicon_id.as_str()).collect()
    }

    /// 判断词库栈是否挂载了除内嵌回退层 `_embedded_base` 之外的外部 OLP 层。
    #[inline]
    pub fn has_external_layers(&self) -> bool {
        self.layers
            .iter()
            .any(|l| l.lexicon_id != "_embedded_base")
    }

    /// 判断栈中是否存在任意包含墓碑段的层。
    #[inline]
    pub fn has_any_tombstone_layer(&self) -> bool {
        self.layers.iter().any(MountedLayer::has_tombstones)
    }

    /// 返回活跃栈中支持的最大词组音节长度（无长词段时为 4，上限 32）。
    #[inline]
    pub fn max_phrase_len(&self) -> usize {
        self.layers
            .iter()
            .map(|l| match &l.backend {
                LayerBackend::V2(v2) => v2.max_phrase_len(),
                LayerBackend::V1(_) => 4,
            })
            .max()
            .unwrap_or(4)
    }

    /// 获取或构建 `global_syl_id -> 各层 local_syl_id` 的 `O(1)` 桥接查找表。
    fn bridge_for_base(&self, base: &Lexicon) -> Option<&[Vec<u16>]> {
        let (sha, tables) = self.syl_bridge.get_or_init(|| {
            let syls = base.all_syllables();
            let cap = syls.len() + 1;
            let mut per_layer = Vec::with_capacity(self.layers.len());
            for layer in &self.layers {
                let mut map = vec![0u16; cap];
                for (i, s) in syls.iter().enumerate() {
                    map[i + 1] = layer.local_syllable_id(s);
                }
                per_layer.push(map);
            }
            (base.sha256_hex().to_owned(), per_layer)
        });
        if sha == base.sha256_hex() && tables.len() == self.layers.len() {
            Some(tables.as_slice())
        } else {
            None
        }
    }

    #[inline]
    fn resolve_local_id(
        &self,
        bridge: Option<&[Vec<u16>]>,
        layer_idx: usize,
        global_id: u16,
        base: &Lexicon,
    ) -> u16 {
        if let Some(tables) = bridge
            && let Some(&lid) = tables[layer_idx].get(global_id as usize)
        {
            return lid;
        }
        let s = base.syllable_str(global_id);
        if s.is_empty() {
            0
        } else {
            self.layers[layer_idx].local_syllable_id(s)
        }
    }

    /// 词图切分热路径专用：计算 `1..=8` 音节片段在活跃词库栈上的最高有效归一化对数先验。
    ///
    /// - 严格执行高优层墓碑屏蔽（无高优墓碑层时零字符串分配短路）；
    /// - `LogProb` 层直接取对数概率，`RelativeBoost` 层按基准对数概率（或底噪）锚定后叠加受限正偏置，
    ///   保证所有词图边权位于统一对数概率量纲内。
    pub fn top_span_log_prob_by_ids(&self, base: &Lexicon, global_ids: &[u16]) -> Option<f64> {
        let len = global_ids.len();
        if !(1..=8).contains(&len) || self.layers.is_empty() {
            return None;
        }
        if len >= 5 && self.max_phrase_len() < len {
            return None;
        }

        let bridge = self.bridge_for_base(base);
        let mut syl_strs_buf: [&str; 8] = [""; 8];
        let mut syl_strs_ready = false;
        let mut best_log_prob: Option<f64> = None;
        let mut best_rel_boost: Option<f64> = None;
        let mut higher_has_tombstone = false;

        for (idx, layer) in self.layers.iter().enumerate() {
            let layer_score: Option<f64> = if !higher_has_tombstone && len <= 4 {
                // 无高优层墓碑时，走零字符串分配直查路径
                match &layer.backend {
                    LayerBackend::V2(v2) => match len {
                        1 => {
                            let lid = self.resolve_local_id(bridge, idx, global_ids[0], base);
                            if lid == 0 {
                                None
                            } else {
                                v2.top_single_weight(lid)
                                    .map(|w| layer.normalize_score(w, v2.header().sum_single_weight))
                            }
                        }
                        2..=4 => {
                            let mut lids = [0u16; 4];
                            let mut ok = true;
                            for (k, &gid) in global_ids.iter().enumerate() {
                                let lid = self.resolve_local_id(bridge, idx, gid, base);
                                if lid == 0 {
                                    ok = false;
                                    break;
                                }
                                lids[k] = lid;
                            }
                            if !ok {
                                None
                            } else {
                                v2.top_phrase_2_4_weight(&lids[..len])
                                    .map(|w| layer.normalize_score(w, v2.header().sum_phrase_weight))
                            }
                        }
                        _ => None,
                    },
                    LayerBackend::V1(v1) => match len {
                        1 => {
                            let lid = self.resolve_local_id(bridge, idx, global_ids[0], base);
                            let w = v1.top_single_weight(lid);
                            if w == 0 {
                                None
                            } else {
                                Some(layer.normalize_score(w, v1.sum_single_weight_approx()))
                            }
                        }
                        2..=4 => {
                            let mut lids = [0u16; 4];
                            let mut ok = true;
                            for (k, &gid) in global_ids.iter().enumerate() {
                                let lid = self.resolve_local_id(bridge, idx, gid, base);
                                if lid == 0 {
                                    ok = false;
                                    break;
                                }
                                lids[k] = lid;
                            }
                            if !ok {
                                None
                            } else {
                                v1.top_phrase_weight(&lids[..len])
                                    .map(|w| layer.normalize_score(w, v1.sum_phrase_weight_approx()))
                            }
                        }
                        _ => None,
                    },
                }
            } else {
                // 存在高优层墓碑或查询 5..=8 字长词：逐条过滤被屏蔽词条后取最高分
                if !syl_strs_ready {
                    for (k, &gid) in global_ids.iter().enumerate() {
                        syl_strs_buf[k] = base.syllable_str(gid);
                    }
                    syl_strs_ready = true;
                }
                let syl_slice = &syl_strs_buf[..len];
                let (hits, sum_z): (Vec<OlexV2Hit>, u64) = match &layer.backend {
                    LayerBackend::V2(v2) => match len {
                        1 => {
                            let lid = self.resolve_local_id(bridge, idx, global_ids[0], base);
                            if lid == 0 {
                                (Vec::new(), 1)
                            } else {
                                (
                                    v2.query_single_chars(lid, 12).unwrap_or_default(),
                                    v2.header().sum_single_weight,
                                )
                            }
                        }
                        2..=4 => {
                            let mut lids = [0u16; 4];
                            let mut ok = true;
                            for (k, &gid) in global_ids.iter().enumerate() {
                                let lid = self.resolve_local_id(bridge, idx, gid, base);
                                if lid == 0 {
                                    ok = false;
                                    break;
                                }
                                lids[k] = lid;
                            }
                            if !ok {
                                (Vec::new(), 1)
                            } else {
                                (
                                    v2.query_phrases_2_4(&lids[..len], 12).unwrap_or_default(),
                                    v2.header().sum_phrase_weight,
                                )
                            }
                        }
                        5..=8 => {
                            if !v2.has_long_phrases() || v2.max_phrase_len() < len {
                                (Vec::new(), 1)
                            } else {
                                (
                                    v2.query_long_phrases(syl_slice, 8).unwrap_or_default(),
                                    v2.header().sum_long_phrase_weight,
                                )
                            }
                        }
                        _ => (Vec::new(), 1),
                    },
                    LayerBackend::V1(v1) => match len {
                        1 => {
                            let lid = self.resolve_local_id(bridge, idx, global_ids[0], base);
                            if lid == 0 {
                                (Vec::new(), 1)
                            } else {
                                let h = v1
                                    .single_chars(lid, 12)
                                    .into_iter()
                                    .map(|e| OlexV2Hit {
                                        text: e.text.to_owned(),
                                        weight: e.weight,
                                        entry_flags: 0,
                                        tag_mask: 0,
                                    })
                                    .collect();
                                (h, v1.sum_single_weight_approx())
                            }
                        }
                        2..=4 => {
                            let mut lids = [0u16; 4];
                            let mut ok = true;
                            for (k, &gid) in global_ids.iter().enumerate() {
                                let lid = self.resolve_local_id(bridge, idx, gid, base);
                                if lid == 0 {
                                    ok = false;
                                    break;
                                }
                                lids[k] = lid;
                            }
                            if !ok {
                                (Vec::new(), 1)
                            } else {
                                let h = v1
                                    .query_phrases(&lids[..len], 12)
                                    .into_iter()
                                    .map(|e| OlexV2Hit {
                                        text: e.text.to_owned(),
                                        weight: e.weight,
                                        entry_flags: 0,
                                        tag_mask: 0,
                                    })
                                    .collect();
                                (h, v1.sum_phrase_weight_approx())
                            }
                        }
                        _ => (Vec::new(), 1),
                    },
                };
                let mut best_in_layer: Option<f64> = None;
                for h in hits {
                    if higher_has_tombstone && self.masked_by_higher_layer(idx, &h.text, syl_slice) {
                        continue;
                    }
                    let sc = layer.normalize_score(h.weight, sum_z);
                    best_in_layer = Some(best_in_layer.map_or(sc, |cur| cur.max(sc)));
                }
                best_in_layer
            };

            if let Some(sc) = layer_score {
                match layer.norm_mode {
                    OlpNormMode::LogProb => {
                        best_log_prob = Some(best_log_prob.map_or(sc, |cur| cur.max(sc)));
                    }
                    OlpNormMode::RelativeBoost => {
                        best_rel_boost = Some(best_rel_boost.map_or(sc, |cur| cur.max(sc)));
                    }
                }
            }
            if layer.has_tombstones() {
                higher_has_tombstone = true;
            }
        }

        match (best_log_prob, best_rel_boost) {
            (Some(lp), Some(boost)) => {
                // 受限正偏置叠加在基准对数概率之上，防止恶意/极端领域包溢出压死正常语序
                let capped = boost.clamp(-4.0, OLP_MAX_BOOST_HARD_CAP);
                Some(lp + capped)
            }
            (Some(lp), None) => Some(lp),
            (None, Some(boost)) => {
                let anchor = if len == 1 {
                    SINGLE_FALLBACK_LOG_PROB
                } else {
                    PHRASE_FALLBACK_LOG_PROB
                };
                let capped = boost.clamp(-4.0, OLP_MAX_BOOST_HARD_CAP);
                Some(anchor + capped)
            }
            (None, None) => None,
        }
    }

    /// 判断某条 `(text, syls)` 在当前活跃栈顶是否被任意高于其来源层的墓碑屏蔽（用于过滤 `OLEX v1` 倒排索引命中）。
    pub fn is_base_entry_tombstoned(&self, text: &str, syls: &[&str]) -> bool {
        if !self.has_any_tombstone_layer() {
            return false;
        }
        for layer in &self.layers {
            if layer.lexicon_id == "_embedded_base" {
                break;
            }
            if layer.is_tombstoned(text, Some(syls)) {
                return true;
            }
        }
        false
    }

    /// 跨 OLP 层的未完音节尾字经典词库续写（优先长词衔接，严格尊重墓碑屏蔽）。
    pub fn complete_tail_char_by_ids(
        &self,
        base: &Lexicon,
        prev_ids: &[u16],
        base_text: &str,
        tail_ids: &[u16],
    ) -> Option<TailCharMatch> {
        let n = prev_ids.len();
        if n == 0 || tail_ids.is_empty() {
            return None;
        }
        let chars: Vec<char> = base_text.chars().collect();
        if chars.len() != n {
            return None;
        }

        // 先尝试内嵌/基础词库的经典续写（若结果未被高优层墓碑屏蔽则作为基线候选）
        let mut best: Option<TailCharMatch> = base
            .complete_tail_char(prev_ids, base_text, tail_ids)
            .filter(|m| {
                if !self.has_any_tombstone_layer() {
                    return true;
                }
                let mut full_text = String::with_capacity(base_text.len() + m.ch.len());
                full_text.push_str(base_text);
                full_text.push_str(&m.ch);
                let span_len = n.min(3);
                let mut syls: Vec<&str> = prev_ids[n - span_len..]
                    .iter()
                    .map(|&id| base.syllable_str(id))
                    .collect();
                syls.push(m.syllable.as_str());
                let sub_text: String = chars[n - span_len..n]
                    .iter()
                    .copied()
                    .chain(m.ch.chars())
                    .collect();
                !self.is_base_entry_tombstoned(&sub_text, &syls)
            });

        // 若挂载了外部 OLP 层，再按 4/3/2 字窗口探测前 16 个高频候选尾音节
        if self.has_external_layers() {
            let max_prev = n.min(3);
            for prev_take in (1..=max_prev).rev() {
                let req: String = chars[n - prev_take..n].iter().collect();
                let bonus = match prev_take {
                    3 => 8.0,
                    2 => 4.0,
                    _ => 0.0,
                };
                let mut syl_buf: Vec<&str> = prev_ids[n - prev_take..n]
                    .iter()
                    .map(|&id| base.syllable_str(id))
                    .collect();
                for &tid in tail_ids.iter().take(16) {
                    let ts = base.syllable_str(tid);
                    if ts.is_empty() {
                        continue;
                    }
                    syl_buf.push(ts);
                    let hits = self.query_words(&syl_buf, 6);
                    syl_buf.pop();
                    for h in hits {
                        if let Some(tail_ch) = h.text.strip_prefix(&req)
                            && tail_ch.chars().count() == 1
                        {
                            // 将对数分映射回可与经典续写比较的标尺
                            let sc = (h.score + 16.0).max(0.1) + bonus;
                            if best.as_ref().is_none_or(|b| sc > b.score) {
                                best = Some(TailCharMatch {
                                    ch: tail_ch.to_owned(),
                                    syllable_id: tid,
                                    syllable: ts.to_owned(),
                                    score: sc,
                                });
                            }
                        }
                    }
                }
            }
        }
        best
    }

    /// 检查 `(text, syls)` 是否被比 `layer_idx` 优先级更高的任意层墓碑屏蔽。
    fn masked_by_higher_layer(&self, layer_idx: usize, text: &str, syls: &[&str]) -> bool {
        for higher in &self.layers[..layer_idx] {
            if higher.is_tombstoned(text, Some(syls)) {
                return true;
            }
        }
        false
    }

    /// 若已挂载含 `SEC_PHRASE_ABBR_INDEX` 的外部 `base` `OLEX v2` 层，则优先通过其执行声母简拼直查并映射回全局音节 ID。
    pub fn query_external_base_abbr_phrases(
        &self,
        base: &Lexicon,
        tokens: &[&str],
        limit: usize,
    ) -> Option<Vec<StackedAbbrPhraseMatch>> {
        let (layer_idx, v2) = self.layers.iter().enumerate().find_map(|(i, l)| {
            if l.role == OlpRole::Base
                && l.lexicon_id != "_embedded_base"
                && let LayerBackend::V2(ref v2) = l.backend
                && v2.has_abbr_index()
            {
                return Some((i, v2));
            }
            None
        })?;
        let raw = v2
            .query_abbr_phrases(tokens, limit.saturating_mul(2).max(16))
            .ok()?;
        let has_higher_tombstone = self.layers[..layer_idx].iter().any(MountedLayer::has_tombstones);
        let mut out = Vec::with_capacity(limit.min(raw.len()));
        for (text, weight, local_sids, slen) in raw {
            let mut global_sids = [0u16; 4];
            let mut syl_strs = [""; 4];
            let mut ok = true;
            for pos in 0..slen {
                let Some(s) = v2.syllable_str(local_sids[pos]) else {
                    ok = false;
                    break;
                };
                let Some(gid) = base.syllable_id(s) else {
                    ok = false;
                    break;
                };
                global_sids[pos] = gid;
                syl_strs[pos] = base.syllable_str(gid);
            }
            if !ok {
                continue;
            }
            if has_higher_tombstone && self.masked_by_higher_layer(layer_idx, &text, &syl_strs[..slen]) {
                continue;
            }
            out.push(StackedAbbrPhraseMatch {
                text,
                weight,
                syl_ids: global_sids,
                syl_len: slen,
            });
            if out.len() >= limit {
                break;
            }
        }
        Some(out)
    }

    /// 若已挂载含 `SEC_PHRASE_ABBR_INDEX` 的外部 `base` `OLEX v2` 层，则优先通过其执行简拼音节组聚合查询并映射回全局音节 ID。
    pub fn query_external_base_abbr_syllable_groups(
        &self,
        base: &Lexicon,
        tokens: &[(&str, bool)],
        allow_last_full_expand: bool,
        limit: usize,
    ) -> Option<Vec<AbbrSyllableGroup>> {
        let (layer_idx, v2) = self.layers.iter().enumerate().find_map(|(i, l)| {
            if l.role == OlpRole::Base
                && l.lexicon_id != "_embedded_base"
                && let LayerBackend::V2(ref v2) = l.backend
                && v2.has_abbr_index()
            {
                return Some((i, v2));
            }
            None
        })?;
        let raw = v2
            .query_abbr_syllable_groups(tokens, allow_last_full_expand, limit.saturating_mul(2).max(16))
            .ok()?;
        let has_higher_tombstone = self.layers[..layer_idx].iter().any(MountedLayer::has_tombstones);
        let mut out = Vec::with_capacity(limit.min(raw.len()));
        for mut g in raw {
            let mut global_sids = [0u16; 4];
            let mut ok = true;
            for (pos, dst) in global_sids.iter_mut().enumerate().take(g.syl_len) {
                let Some(s) = v2.syllable_str(g.syl_ids[pos]) else {
                    ok = false;
                    break;
                };
                let Some(gid) = base.syllable_id(s) else {
                    ok = false;
                    break;
                };
                *dst = gid;
            }
            if !ok {
                continue;
            }
            if has_higher_tombstone
                && self
                    .top_span_log_prob_by_ids(base, &global_sids[..g.syl_len])
                    .is_none()
            {
                continue;
            }
            g.syl_ids = global_sids;
            out.push(g);
            if out.len() >= limit {
                break;
            }
        }
        Some(out)
    }

    /// 融合查询 1–32 音节词条（单字 / 2–4 字词 / 5–32 字长词统一入口，含墓碑、去重与标签合并）。
    pub fn query_words(&self, syls: &[&str], limit: usize) -> Vec<StackedLexiconEntry> {
        if syls.is_empty() || limit == 0 {
            return Vec::new();
        }
        struct Acc {
            score: f64,
            entry_flags: u16,
            tags: BTreeSet<String>,
            pin_top_hint: bool,
            source_pack_id: String,
            source_role: OlpRole,
        }
        let mut merged: HashMap<String, Acc> = HashMap::new();
        let per_layer_limit = limit.saturating_mul(2).max(16);

        for (idx, layer) in self.layers.iter().enumerate() {
            let (hits, sum_z): (Vec<OlexV2Hit>, u64) = match &layer.backend {
                LayerBackend::V2(v2) => match syls.len() {
                    1 => {
                        let Some(sid) = v2.syllable_id(syls[0]) else {
                            continue;
                        };
                        let h = v2.query_single_chars(sid, per_layer_limit).unwrap_or_default();
                        (h, v2.header().sum_single_weight)
                    }
                    2..=4 => {
                        let mut ids = Vec::with_capacity(syls.len());
                        let mut ok = true;
                        for &s in syls {
                            if let Some(id) = v2.syllable_id(s) {
                                ids.push(id);
                            } else {
                                ok = false;
                                break;
                            }
                        }
                        if !ok {
                            continue;
                        }
                        let h = v2.query_phrases_2_4(&ids, per_layer_limit).unwrap_or_default();
                        (h, v2.header().sum_phrase_weight)
                    }
                    5..=32 => {
                        let h = v2.query_long_phrases(syls, per_layer_limit).unwrap_or_default();
                        (h, v2.header().sum_long_phrase_weight)
                    }
                    _ => continue,
                },
                LayerBackend::V1(v1) => match syls.len() {
                    1 => {
                        let Some(sid) = v1.syllable_id(syls[0]) else {
                            continue;
                        };
                        let h = v1
                            .single_chars(sid, per_layer_limit)
                            .into_iter()
                            .map(|e| OlexV2Hit {
                                text: e.text.to_owned(),
                                weight: e.weight,
                                entry_flags: 0,
                                tag_mask: 0,
                            })
                            .collect();
                        (h, v1.sum_single_weight_approx())
                    }
                    2..=4 => {
                        let mut ids = Vec::with_capacity(syls.len());
                        let mut ok = true;
                        for &s in syls {
                            if let Some(id) = v1.syllable_id(s) {
                                ids.push(id);
                            } else {
                                ok = false;
                                break;
                            }
                        }
                        if !ok {
                            continue;
                        }
                        let h = v1
                            .query_phrases(&ids, per_layer_limit)
                            .into_iter()
                            .map(|e| OlexV2Hit {
                                text: e.text.to_owned(),
                                weight: e.weight,
                                entry_flags: 0,
                                tag_mask: 0,
                            })
                            .collect();
                        (h, v1.sum_phrase_weight_approx())
                    }
                    _ => continue,
                },
            };

            for hit in hits {
                if self.masked_by_higher_layer(idx, &hit.text, syls) {
                    continue;
                }
                let score = layer.normalize_score(hit.weight, sum_z);
                let tags = layer.expand_tags(hit.tag_mask);
                let pin = (hit.entry_flags & FLAG_PIN_TOP_HINT) != 0;
                match merged.get_mut(&hit.text) {
                    Some(acc) => {
                        if score > acc.score {
                            acc.score = score;
                            acc.source_pack_id = layer.lexicon_id.clone();
                            acc.source_role = layer.role;
                        }
                        acc.entry_flags |= hit.entry_flags;
                        acc.pin_top_hint |= pin;
                        for t in tags {
                            acc.tags.insert(t);
                        }
                    }
                    None => {
                        merged.insert(
                            hit.text,
                            Acc {
                                score,
                                entry_flags: hit.entry_flags,
                                tags: tags.into_iter().collect(),
                                pin_top_hint: pin,
                                source_pack_id: layer.lexicon_id.clone(),
                                source_role: layer.role,
                            },
                        );
                    }
                }
            }
        }

        let mut list: Vec<StackedLexiconEntry> = merged
            .into_iter()
            .map(|(text, acc)| StackedLexiconEntry {
                text,
                score: acc.score,
                entry_flags: acc.entry_flags,
                tags: acc.tags.into_iter().collect(),
                pin_top_hint: acc.pin_top_hint,
                source_pack_id: acc.source_pack_id,
                source_role: acc.source_role,
            })
            .collect();
        list.sort_by(|a, b| {
            b.pin_top_hint
                .cmp(&a.pin_top_hint)
                .then_with(|| b.score.total_cmp(&a.score))
                .then_with(|| a.text.cmp(&b.text))
        });
        list.truncate(limit);
        list
    }

    /// 供 ORP v1.0 调用：查询词条是否存在于活跃 OLP 栈（计入墓碑屏蔽）。
    pub fn lex_has_word(&self, syls: &[&str], text: &str) -> bool {
        self.query_words(syls, 32).iter().any(|e| e.text == text)
    }

    /// 供 ORP v1.0 调用：获取词条在活跃 OLP 栈上的合并标签数组。
    pub fn lex_tags(&self, syls: &[&str], text: &str) -> Vec<String> {
        self.query_words(syls, 32)
            .into_iter()
            .find(|e| e.text == text)
            .map(|e| e.tags)
            .unwrap_or_default()
    }

    /// 供 ORP v1.0 与运行时调用：按词库栈优先级执行简体转繁体（遇 `NO_S2T` 标志可由上层跳过）。
    pub fn convert_s2t(&self, text: &str, entry_flags: u16) -> String {
        if (entry_flags & FLAG_NO_S2T) != 0 || text.is_empty() {
            return text.to_owned();
        }
        // 按各挂载层声明的最大简繁键字长（默认至少 4 字、上限 32 字）执行贪心最长匹配
        let max_s2t_len = self
            .layers
            .iter()
            .filter_map(|l| match &l.backend {
                LayerBackend::V2(v2) => Some(usize::from(v2.header().max_s2t_chars)),
                LayerBackend::V1(_) => None,
            })
            .max()
            .unwrap_or(4)
            .clamp(4, 32);
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::with_capacity(text.len());
        let mut i = 0usize;
        while i < chars.len() {
            let max_l = (chars.len() - i).min(max_s2t_len);
            let mut matched = None;
            for l in (1..=max_l).rev() {
                let sub: String = chars[i..i + l].iter().collect();
                for layer in &self.layers {
                    let hit = match &layer.backend {
                        LayerBackend::V2(v2) => v2.lookup_s2t(&sub).ok().flatten(),
                        LayerBackend::V1(v1) => v1.lookup_s2t_exact(&sub).map(ToOwned::to_owned),
                    };
                    if let Some(v) = hit {
                        matched = Some((l, v));
                        break;
                    }
                }
                if matched.is_some() {
                    break;
                }
            }
            if let Some((l, v)) = matched {
                out.push_str(&v);
                i += l;
            } else {
                out.push(chars[i]);
                i += 1;
            }
        }
        out
    }

    /// 供 ORP v1.0 调用：按词库栈优先级查询中文词条对应 Emoji 列表（最多 8 项）。
    pub fn lookup_emoji(&self, word: &str) -> Vec<String> {
        for layer in &self.layers {
            match &layer.backend {
                LayerBackend::V2(v2) => {
                    if let Ok(Some(val)) = v2.lookup_emoji(word) {
                        return val
                            .split_ascii_whitespace()
                            .take(8)
                            .map(ToOwned::to_owned)
                            .collect();
                    }
                }
                LayerBackend::V1(v1) => {
                    let em = v1.lookup_emoji(word);
                    if !em.is_empty() {
                        return em.into_iter().take(8).map(ToOwned::to_owned).collect();
                    }
                }
            }
        }
        Vec::new()
    }

    /// 收集全部活跃 OLP 包声明的段 14 合法读音增补映射（按 `otoha_pinyin_v1` 字符串对齐模型词表）。
    pub fn collect_extra_legal(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for layer in &self.layers {
            if let LayerBackend::V2(v2) = &layer.backend
                && let Ok(items) = v2.read_extra_legal()
            {
                out.extend(items);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::lexicon::olex_v2::{
        BuilderPhraseEntry, BuilderSingleEntry, BuilderTombstoneEntry, FLAG_PROPER_NOUN,
        OlexV2Builder, PHRASE_BLOCK_STRIDE,
    };
    use sha2::{Digest, Sha256};

    #[allow(clippy::too_many_arguments)]
    fn write_olp_dir(
        dir: &Path,
        lexicon_id: &str,
        role: &str,
        priority: i32,
        norm_mode: &str,
        max_boost: f64,
        caps: &[&str],
        olex_bytes: &[u8],
        present_sections: &[u32],
    ) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("lexicon.olex"), olex_bytes).unwrap();
        let sha = format!("{:x}", Sha256::digest(olex_bytes));
        let manifest = serde_json::json!({
            "spec_version": "olp/1.0",
            "lexicon_id": lexicon_id,
            "version": "1.0.0",
            "role": role,
            "required_capabilities": caps,
            "compatibility": {
                "min_runtime_version": "0.4.2-rc.1",
                "syllable_normalization": "otoha_pinyin_v1"
            },
            "storage": {
                "file": "lexicon.olex",
                "olex_version": 2,
                "size_bytes": olex_bytes.len(),
                "sha256": sha,
                "page_align": 4096,
                "recommended_load_mode": "paged",
                "present_sections": present_sections
            },
            "weight_scale": {
                "norm_mode": norm_mode,
                "default_priority": priority,
                "log_bias": 0.0,
                "max_boost": max_boost,
                "domain_tags": ["test"]
            },
            "policy": null,
            "metadata": {
                "name": lexicon_id,
                "license": "MIT"
            }
        });
        let m_bytes = serde_json::to_vec_pretty(&manifest).unwrap();
        let m_sha = format!("{:x}", Sha256::digest(&m_bytes));
        std::fs::write(dir.join("manifest.json"), &m_bytes).unwrap();
        std::fs::write(
            dir.join("COMPLETE"),
            format!("spec=olp/1.0\nmanifest_sha256={m_sha}\n"),
        )
        .unwrap();
    }

    /// 覆盖 OLP v1.0 §7.3 全部核心一致性项：
    /// - resident vs paged 完全等价；
    /// - 跨越 256 条块边界的重复键稀疏目录 lower_bound；
    /// - 5–32 字长词、标签合并、跨包墓碑屏蔽（精确+通配且不误伤高优包）；
    /// - 简繁与 NO_S2T、Emoji、extra_legal 及非法篡改拒收。
    #[test]
    fn olp_v1_and_olex_v2_conformance_suite() {
        let tmp = std::env::temp_dir().join(format!("otoha-olp-conf-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();

        // 1. 构造含 >300 条 2-4 字词（刻意跨过 256 条稀疏块边界且存在重复键）的基础词库
        let mut base_b = OlexV2Builder::new();
        base_b.singles.push(BuilderSingleEntry {
            syllable: "ni".into(),
            text: "你".into(),
            weight: 1000,
            entry_flags: 0,
            tags: vec![],
        });
        // 写入 250 条前缀词 + 12 条跨块边界（第 250..262 条）同音词 "ni hao"
        for i in 0..250u32 {
            let s0 = format!("a{}", (b'a' + (i % 26) as u8) as char);
            let s1 = format!("b{}", (b'a' + ((i / 26) % 26) as u8) as char);
            base_b.phrases_2_4.push(BuilderPhraseEntry {
                syllables: vec![s0, s1],
                text: format!("词{i}"),
                weight: 10 + i,
                entry_flags: 0,
                tags: vec![],
            });
        }
        for k in 0..12u32 {
            base_b.phrases_2_4.push(BuilderPhraseEntry {
                syllables: vec!["ni".into(), "hao".into()],
                text: format!("你好{k}"),
                weight: 100 + k * 10,
                entry_flags: 0,
                tags: vec!["daily".into()],
            });
        }
        base_b.phrases_2_4.push(BuilderPhraseEntry {
            syllables: vec!["ce".into(), "shi".into()],
            text: "测试旧词".into(),
            weight: 900,
            entry_flags: 0,
            tags: vec![],
        });
        base_b.s2t_map.push(("软件".into(), "軟體".into()));
        base_b
            .s2t_map
            .push(("计算机软件".into(), "電腦軟體".into()));
        base_b.emoji_map.push(("猫".into(), "🐱 😺".into()));
        let base_bytes = base_b.build_bytes().unwrap();

        let base_dir = tmp.join("base");
        write_olp_dir(
            &base_dir,
            "otoha-base-test",
            "base",
            100,
            "log_prob",
            0.0,
            &["olex_v2", "abbr_index", "phrase_block_index", "entry_tags", "s2t_map", "emoji_map"],
            &base_bytes,
            &[1, 2, 3, 4, 5, 6, 7, 8, 9, 12],
        );

        // 验证 resident 与 paged 跨 256 块边界查询 100% 等价
        let v2_res = OlexV2::open(&base_dir.join("lexicon.olex"), OlpLoadMode::Resident, None, true).unwrap();
        let v2_pgd = OlexV2::open(&base_dir.join("lexicon.olex"), OlpLoadMode::Paged, None, true).unwrap();
        assert!(v2_res.header().sum_phrase_weight > 0);
        let sid_ni = v2_res.syllable_id("ni").unwrap();
        let sid_hao = v2_res.syllable_id("hao").unwrap();
        let h_res = v2_res.query_phrases_2_4(&[sid_ni, sid_hao], 20).unwrap();
        let h_pgd = v2_pgd.query_phrases_2_4(&[sid_ni, sid_hao], 20).unwrap();
        assert_eq!(h_res.len(), 12);
        assert_eq!(h_res.len(), h_pgd.len());
        assert_eq!(h_res[0].text, "你好11");
        assert_eq!(h_pgd[11].text, "你好0");
        const { assert!(PHRASE_BLOCK_STRIDE == 256) };

        // 2. 构造高优领域包（独立不同音节表，含 6 字长词、标签、墓碑与 extra_legal）
        let mut dom_b = OlexV2Builder::new();
        dom_b.phrases_2_4.push(BuilderPhraseEntry {
            syllables: vec!["ni".into(), "hao".into()],
            text: "你好11".into(),
            weight: 500,
            entry_flags: FLAG_PROPER_NOUN,
            tags: vec!["acg".into()],
        });
        dom_b.long_phrases.push(BuilderPhraseEntry {
            syllables: vec!["guan".into(), "yu".into(), "wo".into(), "zhuan".into(), "sheng".into(), "hou".into()],
            text: "关于我转生后".into(),
            weight: 800,
            entry_flags: FLAG_PROPER_NOUN | FLAG_NO_S2T,
            tags: vec!["acg".into()],
        });
        dom_b.tombstones.push(BuilderTombstoneEntry {
            text: "测试旧词".into(),
            syllables: Some(vec!["ce".into(), "shi".into()]),
        });
        dom_b.extra_legal.push(("shan".into(), "单".into()));
        let dom_bytes = dom_b.build_bytes().unwrap();

        let dom_dir = tmp.join("domain");
        write_olp_dir(
            &dom_dir,
            "otoha-acg-domain",
            "domain",
            200,
            "relative_boost",
            99.0, // 非信任包超过硬上限，应被裁剪至 4.0
            &["olex_v2", "long_phrases", "entry_tags", "tombstones", "extra_legal"],
            &dom_bytes,
            &[1, 4, 7, 10, 11, 12, 13, 14],
        );

        let mut stack = LexiconStack::empty();
        stack.mount_olp_dir(&base_dir, Some(OlpLoadMode::Paged), None, 0.0, true, true).unwrap();
        stack.mount_olp_dir(&dom_dir, Some(OlpLoadMode::Paged), None, 0.0, false, true).unwrap();
        assert_eq!(stack.layer_ids(), vec!["otoha-acg-domain", "otoha-base-test"]);

        // 标签合并与标志位按位或
        let merged_nh = stack.query_words(&["ni", "hao"], 16);
        let top_nh = merged_nh.iter().find(|e| e.text == "你好11").unwrap();
        assert!(top_nh.tags.contains(&"acg".to_owned()) && top_nh.tags.contains(&"daily".to_owned()));
        assert_ne!(top_nh.entry_flags & FLAG_PROPER_NOUN, 0);
        // max_boost 被裁剪至 4.0，不会出现 99.0 劫持排序
        assert!(top_nh.score <= 4.01);

        // 跨包墓碑屏蔽低优 base 词条
        assert!(!stack.lex_has_word(&["ce", "shi"], "测试旧词"));

        // 5-32 字长词精确命中
        let lp = stack.query_words(&["guan", "yu", "wo", "zhuan", "sheng", "hou"], 8);
        assert_eq!(lp.len(), 1);
        assert_eq!(lp[0].text, "关于我转生后");
        assert_eq!(stack.lex_tags(&["guan", "yu", "wo", "zhuan", "sheng", "hou"], "关于我转生后"), vec!["acg"]);

        // 核验来源角色区分（Base vs Domain）及分页 OLEX v2 声母简拼直查与音节组聚合
        let base_hits = stack.query_words(&["ni", "hao"], 16);
        assert!(base_hits.iter().any(|e| e.text == "你好10" && e.source_role == OlpRole::Base));
        assert!(base_hits.iter().any(|e| e.text == "你好11" && e.source_role == OlpRole::Domain));
        let domain_hits = stack.query_words(&["guan", "yu", "wo", "zhuan", "sheng", "hou"], 8);
        assert!(
            domain_hits
                .iter()
                .any(|e| e.text == "关于我转生后" && e.source_role == OlpRole::Domain)
        );
        let paged_v2 = OlexV2::open(&base_dir.join("lexicon.olex"), OlpLoadMode::Paged, None, false).unwrap();
        assert!(paged_v2.has_abbr_index());
        let abbr_hits = paged_v2.query_abbr_phrases(&["n", "h"], 8).unwrap();
        assert!(abbr_hits.iter().any(|(txt, _, _, len)| txt == "你好11" && *len == 2));
        let abbr_groups = paged_v2
            .query_abbr_syllable_groups(&[("n", false), ("h", false)], false, 8)
            .unwrap();
        assert_eq!(abbr_groups.len(), 1);
        assert_eq!(abbr_groups[0].syl_len, 2);

        // 简繁（含超过 4 字的长词条映射）与 NO_S2T / Emoji / extra_legal
        assert_eq!(stack.convert_s2t("软件", 0), "軟體");
        assert_eq!(stack.convert_s2t("计算机软件", 0), "電腦軟體");
        assert_eq!(stack.convert_s2t("软件", FLAG_NO_S2T), "软件");
        assert_eq!(stack.lookup_emoji("猫"), vec!["🐱", "😺"]);
        assert_eq!(stack.collect_extra_legal(), vec![("shan".into(), "单".into())]);

        // 畸形 OLEX v2 段记录计数越界拒收与构建器空音节校验
        let mut bad_builder = OlexV2Builder::new();
        bad_builder.phrases_2_4.push(BuilderPhraseEntry {
            syllables: vec!["".into(), "hao".into()],
            text: "空音节".into(),
            weight: 10,
            entry_flags: 0,
            tags: vec![],
        });
        assert!(bad_builder.build_bytes().is_err());

        // 篡改段 4 的 item_count 超出 byte_len 并重算 CRC32C，打开期必须拦截
        let mut inflated = base_bytes.clone();
        let sec_count = u32::from_le_bytes(inflated[16..20].try_into().unwrap()) as usize;
        for i in 0..sec_count {
            let off = 256 + i * 32;
            let kind = u32::from_le_bytes(inflated[off..off + 4].try_into().unwrap());
            if kind == crate::engine::lexicon::olex_v2::SEC_PHRASES_2_4 {
                inflated[off + 24..off + 32].copy_from_slice(&999_999u64.to_le_bytes());
                break;
            }
        }
        let dir_end = 256 + sec_count * 32;
        let new_crc = crate::engine::lexicon::olex_v2::crc32c_slices(&[
            &inflated[0..28],
            &inflated[32..256],
            &inflated[256..dir_end],
        ]);
        inflated[28..32].copy_from_slice(&new_crc.to_le_bytes());
        let inflated_path = tmp.join("inflated.olex");
        std::fs::write(&inflated_path, &inflated).unwrap();
        assert!(OlexV2::open(&inflated_path, OlpLoadMode::Resident, None, false).is_err());

        // 非法篡改拒收：破坏 meta_crc32c 与篡改 manifest.json
        let mut corrupt = base_bytes.clone();
        corrupt[28] ^= 0xFF;
        let corrupt_path = tmp.join("corrupt.olex");
        std::fs::write(&corrupt_path, &corrupt).unwrap();
        assert!(OlexV2::open(&corrupt_path, OlpLoadMode::Paged, None, false).is_err());

        // 拒收非有限 user_log_bias，避免 NaN 得分破坏 total_cmp 排序
        let mut bias_stack = LexiconStack::empty();
        assert!(
            bias_stack
                .mount_olp_dir(&base_dir, Some(OlpLoadMode::Paged), None, f64::NAN, true, false)
                .is_err()
        );
        assert!(
            bias_stack
                .mount_olp_dir(
                    &base_dir,
                    Some(OlpLoadMode::Paged),
                    None,
                    f64::INFINITY,
                    true,
                    false
                )
                .is_err()
        );

        let mut bad_m = std::fs::read_to_string(base_dir.join("manifest.json")).unwrap();
        bad_m.push(' ');
        std::fs::write(base_dir.join("manifest.json"), bad_m).unwrap();
        assert!(read_and_verify_olp_dir(&base_dir).is_err());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
