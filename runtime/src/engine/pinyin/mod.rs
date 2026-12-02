//! 全拼 + 7 套标准双拼 + 用户自定义双拼编解码、多路径切分与 11 组模糊音引擎。
//!
//! 许可证：GPL-3.0-or-later
//! 双拼方案在加载或热切换时编译为 27×27 查找表，同时为 Studio 键位速查图提供单一事实来源。

mod fuzzy;
mod lattice;
mod schemes;

pub use fuzzy::{canonicalize_fuzzy_path, expand_fuzzy_syllables};
pub use lattice::{find_single_split_index, path_signature};
pub use schemes::{
    DoublePinyinDef, KeyCapMeta, SchemeMeta, ZeroInitialMode, builtin_double_pinyin_defs,
    default_custom_keymap_path, load_custom_double_pinyin, save_custom_double_pinyin,
};

use crate::{engine::lexicon::Lexicon, storage::config::FuzzyPinyinConfig};
use lattice::EmptyHelper;
use schemes::key_to_slot;
use std::collections::{HashMap, HashSet};

/// 切分出的单个音节片段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSyllable {
    pub pinyin: String,
    pub lex_id: u16,
    pub start: usize,
    pub end: usize,
}

/// 切分结果（含完整多路径、未完音节尾段与全拼简码还音信息）。
#[derive(Debug, Clone, Default)]
pub struct ParseResult {
    pub paths: Vec<Vec<ParsedSyllable>>,
    pub partial: bool,
    /// 若 `partial == true`，表示完整音节前缀在原始输入中的结束字节位置。
    pub partial_end: usize,
    /// 是否通过全拼简码/混拼词图还音产出完整音节路径。
    pub restored: bool,
    /// 若 `restored == true`，保留主 Token 切分片段供短词直查与前缀展示。
    pub raw_tokens: Vec<String>,
    /// 若 `restored == true`，记录每条还音路径相对主路径（下标 0）的词图对数先验差（<= 0.0），
    /// 供神经多路径合并执行贝叶斯联合打分，避免低熵罕见音节路径仅凭条件概率反超常见词。
    pub path_prior_deltas: Vec<f32>,
}


/// 将标准拼音音节拆分为 (声母, 韵母)。
pub(super) fn split_initial_final(syl: &str) -> (&str, &str) {
    if syl.is_empty() {
        return ("", "");
    }
    if let Some(rest) = syl.strip_prefix("zh") {
        return ("zh", rest);
    }
    if let Some(rest) = syl.strip_prefix("ch") {
        return ("ch", rest);
    }
    if let Some(rest) = syl.strip_prefix("sh") {
        return ("sh", rest);
    }
    let first = syl.as_bytes()[0];
    if matches!(first, b'a' | b'e' | b'o') {
        ("", syl)
    } else if syl.is_char_boundary(1) {
        (&syl[0..1], &syl[1..])
    } else {
        ("", syl)
    }
}

/// 已编译的 27×27 双拼 O(1) 查找表。
struct CompiledDoublePinyin {
    uses_semicolon: bool,
    /// `pair_table[k0 * 27 + k1]` 存储映射到该双键的全部合法词库音节 ID（按单字权重降序）。
    pair_table: Vec<Vec<u16>>,
    /// `by_first_key[k0]` 存储所有以 `k0` 开头的候选音节 ID（用于未完音节续写）。
    by_first_key: [Vec<u16>; 27],
}

impl CompiledDoublePinyin {
    fn compile(def: &DoublePinyinDef, lex: &Lexicon) -> Self {
        let mut pair_table: Vec<Vec<u16>> = vec![Vec::new(); 27 * 27];
        let mut by_first: [Vec<u16>; 27] = std::array::from_fn(|_| Vec::new());

        let mut add_code = |c0: char, c1: char, sid: u16| {
            let Some(s0) = key_to_slot(c0 as u8) else {
                return;
            };
            let Some(s1) = key_to_slot(c1 as u8) else {
                return;
            };
            let cell = &mut pair_table[s0 * 27 + s1];
            if !cell.contains(&sid) {
                cell.push(sid);
            }
            if !by_first[s0].contains(&sid) {
                by_first[s0].push(sid);
            }
        };

        for (idx, syl) in lex.all_syllables().iter().enumerate() {
            let sid = (idx + 1) as u16;
            if syl.is_empty() {
                continue;
            }
            let (init, fin) = split_initial_final(syl);
            if init.is_empty() {
                // 零声母音节（a, o, e, ai, ei, ao, ou, an, en, er, ang, eng）
                let fin_keys = def.finals.get(fin).cloned().unwrap_or_default();
                let first_ch = syl.chars().next().unwrap();
                match def.zero_initial_mode {
                    ZeroInitialMode::FlypyZrm => {
                        if syl.len() == 1 {
                            add_code(first_ch, first_ch, sid);
                        } else if syl.len() == 2 {
                            let second_ch = syl.chars().nth(1).unwrap();
                            add_code(first_ch, second_ch, sid);
                            for fk in &fin_keys {
                                add_code(first_ch, *fk, sid);
                            }
                        } else {
                            for fk in &fin_keys {
                                add_code(first_ch, *fk, sid);
                            }
                        }
                    }
                    ZeroInitialMode::OOrSelfPrefix => {
                        for fk in &fin_keys {
                            add_code('o', *fk, sid);
                            if matches!(first_ch, 'a' | 'e') {
                                add_code(first_ch, *fk, sid);
                            }
                        }
                        if syl.len() == 2 && matches!(first_ch, 'a' | 'e') {
                            let second_ch = syl.chars().nth(1).unwrap();
                            // 兼容 er 等零声母音节直打原形
                            if syl == "er" {
                                add_code('e', second_ch, sid);
                            }
                        }
                    }
                    ZeroInitialMode::FixedO => {
                        for fk in &fin_keys {
                            add_code('o', *fk, sid);
                        }
                    }
                }
            } else {
                let init_key = match init {
                    "zh" => def.zh_key,
                    "ch" => def.ch_key,
                    "sh" => def.sh_key,
                    other => other.chars().next().unwrap(),
                };
                // j/q/x/y 后的 u 实际发 ü 音，兼容映射到 v 键位。
                let mut fin_keys = def.finals.get(fin).cloned().unwrap_or_default();
                if matches!(init, "j" | "q" | "x" | "y")
                    && fin == "u"
                    && let Some(vk) = def.finals.get("v")
                {
                    for &k in vk {
                        if !fin_keys.contains(&k) {
                            fin_keys.push(k);
                        }
                    }
                }
                for fk in fin_keys {
                    add_code(init_key, fk, sid);
                }
            }
        }

        // 重码槽按单字最高词频降序排列，保证默认首选符合现代常用度。
        for cell in &mut pair_table {
            cell.sort_by(|&a, &b| {
                lex.top_single_weight(b)
                    .cmp(&lex.top_single_weight(a))
                    .then_with(|| a.cmp(&b))
            });
        }
        for list in &mut by_first {
            list.sort_by_key(|&id| std::cmp::Reverse(lex.top_single_weight(id)));
        }

        Self {
            uses_semicolon: def.uses_semicolon(),
            pair_table,
            by_first_key: by_first,
        }
    }

    #[inline]
    fn lookup_pair(&self, b0: u8, b1: u8) -> &[u16] {
        let (Some(s0), Some(s1)) = (key_to_slot(b0), key_to_slot(b1)) else {
            return &[];
        };
        &self.pair_table[s0 * 27 + s1]
    }
}

/// 统一拼音/双拼切分器与模糊音扩展器。
pub struct PinyinEngine {
    /// 全拼精准音节映射与前缀补全表
    full_syl_to_id: HashMap<String, u16>,
    full_prefix_completions: HashMap<String, Vec<u16>>,
    /// 已编译的 7 套内置 + 1 套自定义双拼查找表
    double_tables: HashMap<String, CompiledDoublePinyin>,
    /// 所有方案元信息（供 Studio 展示）
    scheme_metas: Vec<SchemeMeta>,
    custom_def: DoublePinyinDef,
}

/// 构造全部 9 套输入方案元信息（不依赖词库，待机模式同样可用）。
pub fn list_builtin_scheme_metas(custom_def: &DoublePinyinDef) -> Vec<SchemeMeta> {
    let mut scheme_metas = Vec::with_capacity(9);
    scheme_metas.push(SchemeMeta {
        id: "full_pinyin".into(),
        name: "全拼".into(),
        kind: "full_pinyin".into(),
        description: "标准汉语全拼，支持智能多路径切分与 `'` 隔音符".into(),
        uses_semicolon: false,
        zero_initial_hint: "标准全拼，无需特殊零声母规则".into(),
        keymap: Vec::new(),
    });
    for def in builtin_double_pinyin_defs() {
        scheme_metas.push(def.to_scheme_meta());
    }
    scheme_metas.push(custom_def.to_scheme_meta());
    scheme_metas
}

/// 在尚未加载词库的待机模式下，按方案定义判断指定方案是否占用分号 `;` 作为韵母键。
pub fn scheme_uses_semicolon_by_def(scheme_id: &str, custom_def: &DoublePinyinDef) -> bool {
    if scheme_id == "custom" {
        return custom_def.uses_semicolon();
    }
    builtin_double_pinyin_defs()
        .into_iter()
        .find(|d| d.id == scheme_id)
        .is_some_and(|d| d.uses_semicolon())
}

impl PinyinEngine {
    /// 基于已加载的 `Lexicon` 与自定义双拼定义构建切分引擎。
    pub fn build(lex: &Lexicon, custom_def: DoublePinyinDef) -> Self {
        let mut full_syl_to_id = HashMap::with_capacity(lex.all_syllables().len() + 8);
        let mut full_prefix: HashMap<String, Vec<u16>> = HashMap::new();
        for (idx, syl) in lex.all_syllables().iter().enumerate() {
            let sid = (idx + 1) as u16;
            // 全拼单字母完整音节仅保留真正的零声母单韵母 a/e/o，避免 m/n 截断声母前缀与误切
            if syl.len() == 1 && !matches!(syl.as_str(), "a" | "e" | "o") {
                continue;
            }
            full_syl_to_id.insert(syl.clone(), sid);
            // 兼容常见 ü 简写：nue -> nve, lue -> lve
            if syl == "nve" {
                full_syl_to_id.insert("nue".into(), sid);
            } else if syl == "lve" {
                full_syl_to_id.insert("lue".into(), sid);
            }
            for plen in 1..=syl.len() {
                let pref = &syl[..plen];
                full_prefix.entry(pref.to_owned()).or_default().push(sid);
            }
        }
        for list in full_prefix.values_mut() {
            list.sort_by_key(|&id| std::cmp::Reverse(lex.top_single_weight(id)));
            list.dedup();
        }

        let scheme_metas = list_builtin_scheme_metas(&custom_def);
        let mut double_tables = HashMap::new();
        for def in builtin_double_pinyin_defs() {
            double_tables.insert(def.id.clone(), CompiledDoublePinyin::compile(&def, lex));
        }
        double_tables.insert(
            "custom".into(),
            CompiledDoublePinyin::compile(&custom_def, lex),
        );

        Self {
            full_syl_to_id,
            full_prefix_completions: full_prefix,
            double_tables,
            scheme_metas,
            custom_def,
        }
    }

    /// 热更新用户自定义双拼表，无需重启进程。
    pub fn reload_custom(&mut self, lex: &Lexicon, custom_def: DoublePinyinDef) {
        self.double_tables.insert(
            "custom".into(),
            CompiledDoublePinyin::compile(&custom_def, lex),
        );
        let new_meta = custom_def.to_scheme_meta();
        if let Some(slot) = self.scheme_metas.iter_mut().find(|m| m.id == "custom") {
            *slot = new_meta;
        } else {
            self.scheme_metas.push(new_meta);
        }
        self.custom_def = custom_def;
    }

    pub fn custom_def(&self) -> &DoublePinyinDef {
        &self.custom_def
    }

    pub fn list_schemes(&self) -> &[SchemeMeta] {
        &self.scheme_metas
    }

    pub fn scheme_uses_semicolon(&self, scheme: &str) -> bool {
        self.double_tables
            .get(scheme)
            .map(|t| t.uses_semicolon)
            .unwrap_or(false)
    }

    pub fn is_double_pinyin(&self, scheme: &str) -> bool {
        scheme != "full_pinyin" && self.double_tables.contains_key(scheme)
    }

    /// 获取未完尾段（如全拼的 `t`/`zh` 或双拼单键 `t`）可能补全的全部合法音节 ID。
    pub fn collect_tail_syllable_ids(&self, scheme: &str, tail: &str) -> Vec<u16> {
        if tail.is_empty() || tail.len() > 6 {
            return Vec::new();
        }
        if let Some(dp) = self.double_tables.get(scheme) {
            if tail.len() == 1
                && let Some(slot) = key_to_slot(tail.as_bytes()[0])
            {
                return dp.by_first_key[slot].clone();
            }
            return Vec::new();
        }
        self.full_prefix_completions
            .get(tail)
            .cloned()
            .unwrap_or_default()
    }

    /// 对原始编码串执行完整多路径切分（支持全拼与全部 7+1 双拼方案）。
    pub fn parse_paths(
        &self,
        scheme: &str,
        raw: &str,
        base: usize,
        max_paths: usize,
        lex: &Lexicon,
    ) -> Vec<Vec<ParsedSyllable>> {
        let max_paths = max_paths.clamp(1, 4);
        if raw.is_empty() {
            return Vec::new();
        }
        if let Some(dp) = self.double_tables.get(scheme) {
            return self.parse_double_pinyin_paths(dp, raw, base, max_paths, lex);
        }
        self.parse_full_pinyin_paths(raw, base, max_paths, lex)
    }

    /// 双拼切分：每两键严格对应一个音节（允许 `'` 显式分隔），重码音节自动展开为备选路径。
    fn parse_double_pinyin_paths(
        &self,
        dp: &CompiledDoublePinyin,
        raw: &str,
        base: usize,
        max_paths: usize,
        lex: &Lexicon,
    ) -> Vec<Vec<ParsedSyllable>> {
        let bytes = raw.as_bytes();
        let mut slots: Vec<(usize, usize, &[u16])> = Vec::new();
        let mut pos = 0usize;
        while pos < bytes.len() {
            if bytes[pos] == b'\'' {
                pos += 1;
                continue;
            }
            if pos + 1 >= bytes.len() {
                return Vec::new();
            }
            let cands = dp.lookup_pair(bytes[pos], bytes[pos + 1]);
            if cands.is_empty() {
                return Vec::new();
            }
            slots.push((pos, pos + 2, cands));
            pos += 2;
        }
        if slots.is_empty() || slots.len() > 64 {
            return Vec::new();
        }

        // 主路径：每个槽取词频最高的音节
        let primary: Vec<ParsedSyllable> = slots
            .iter()
            .map(|&(st, ed, cands)| ParsedSyllable {
                pinyin: lex.syllable_str(cands[0]).to_owned(),
                lex_id: cands[0],
                start: st + base,
                end: ed + base,
            })
            .collect();
        let mut out = vec![primary.clone()];

        // 若存在双拼重码槽（如小鹤 `lo` -> `luo` / `lo`），生成至多 max_paths-1 条单槽替换路径
        if max_paths > 1 {
            for (i, &(st, ed, cands)) in slots.iter().enumerate() {
                if cands.len() < 2 {
                    continue;
                }
                for &alt_id in &cands[1..] {
                    if out.len() >= max_paths {
                        break;
                    }
                    let mut alt = primary.clone();
                    alt[i] = ParsedSyllable {
                        pinyin: lex.syllable_str(alt_id).to_owned(),
                        lex_id: alt_id,
                        start: st + base,
                        end: ed + base,
                    };
                    out.push(alt);
                }
                if out.len() >= max_paths {
                    break;
                }
            }
        }
        out
    }

    /// 全拼逆向动态规划多路径切分（支持 `'` 隔音符与二字词防误拆守卫）。
    fn parse_full_pinyin_paths(
        &self,
        raw: &str,
        base: usize,
        max_paths: usize,
        lex: &Lexicon,
    ) -> Vec<Vec<ParsedSyllable>> {
        let bytes = raw.as_bytes();
        let n = bytes.len();
        if n == 0 || !bytes.iter().all(|&b| b.is_ascii_lowercase() || b == b'\'') {
            return Vec::new();
        }
        let mut dp: Vec<Vec<Vec<ParsedSyllable>>> = vec![Vec::new(); n + 1];
        dp[n] = vec![Vec::new()];

        let dp_cap = (max_paths * 3).max(6);
        for pos in (0..n).rev() {
            if bytes[pos] == b'\'' {
                dp[pos] = dp[pos + 1].clone();
                continue;
            }
            struct Cand {
                len: usize,
                edge_order: usize,
                suf_order: usize,
                path: Vec<ParsedSyllable>,
            }
            let mut cands: Vec<Cand> = Vec::new();
            let max_end = (pos + 6).min(n);
            let mut edge_order = 0usize;
            // 逆序优先匹配最长合法音节，减少短音节拆分歧义。
            for end in (pos + 1..=max_end).rev() {
                let seg = &raw[pos..end];
                if seg.contains('\'') {
                    continue;
                }
                let Some(&lex_id) = self.full_syl_to_id.get(seg) else {
                    continue;
                };
                if dp[end].is_empty() {
                    continue;
                }
                let head = ParsedSyllable {
                    pinyin: lex.syllable_str(lex_id).to_owned(),
                    lex_id,
                    start: pos + base,
                    end: end + base,
                };
                for (si, suf) in dp[end].iter().enumerate() {
                    if suf.len() + 1 > 64 {
                        continue;
                    }
                    let mut path = Vec::with_capacity(suf.len() + 1);
                    path.push(head.clone());
                    path.extend_from_slice(suf);
                    cands.push(Cand {
                        len: path.len(),
                        edge_order,
                        suf_order: si,
                        path,
                    });
                }
                edge_order += 1;
            }
            if cands.is_empty() {
                continue;
            }
            cands.sort_by(|a, b| {
                (a.len, a.edge_order, a.suf_order).cmp(&(b.len, b.edge_order, b.suf_order))
            });
            let min_len = cands[0].len;
            let mut kept = Vec::new();
            let mut seen: HashSet<String> = HashSet::new();
            for c in cands {
                if c.len > min_len + 1 {
                    break;
                }
                let sig = path_signature(&c.path);
                if seen.insert(sig) {
                    kept.push(c.path);
                    if kept.len() >= dp_cap {
                        break;
                    }
                }
            }
            dp[pos] = kept;
        }

        if dp[0].is_empty() {
            return Vec::new();
        }
        let raw_paths = &dp[0];
        let base_path = &raw_paths[0];
        let base_len = base_path.len();
        let mut result = vec![base_path.clone()];

        for cand in raw_paths.iter().skip(1) {
            if result.len() >= max_paths {
                break;
            }
            if cand.len() == base_len {
                result.push(cand.clone());
                continue;
            }
            if base_len > 14 || cand.len() != base_len + 1 {
                continue;
            }
            // 保护合法二字词（如 `jintian` -> 「今天」）不被误拆成 3 音节（`jin ti an`）
            if base_len == 2 && lex.has_any_phrase_2(base_path[0].lex_id, base_path[1].lex_id) {
                continue;
            }
            let Some(split_idx) = find_single_split_index(base_path, cand) else {
                continue;
            };
            let s2 = cand[split_idx + 1].pinyin.as_str();
            if s2 == "o" || s2 == "a" {
                continue;
            }
            if !lex.has_any_phrase_2(cand[split_idx].lex_id, cand[split_idx + 1].lex_id) {
                continue;
            }
            result.push(cand.clone());
        }
        result
    }


    /// 四级优先级切分（含未完尾段检测、全拼简码/混拼词图还音与最长前缀恢复）：
    /// 1. 优先标准完整切分（纯全拼 / 双拼，零改动）；
    /// 2. 其次分离末尾单个合法未完声母/半音节（日常全拼输入中途走零推理快路径）；
    /// 3. 仅在全拼且启用 `abbr_enabled` 时尝试词图还音（整串及末尾误敲回退）；
    /// 4. 最后回退保留最长有效前缀，避免候选栏闪烁消失。
    #[allow(clippy::too_many_arguments)]
    pub fn parse_with_tail(
        &self,
        scheme: &str,
        raw: &str,
        base: usize,
        max_paths: usize,
        min_partial_syllables: usize,
        abbr_enabled: bool,
        fuzzy: Option<&FuzzyPinyinConfig>,
        lex: &Lexicon,
    ) -> ParseResult {
        // 优先级 1：标准完整切分
        let full = self.parse_paths(scheme, raw, base, max_paths, lex);
        if !full.empty_or_none() {
            return ParseResult {
                paths: full,
                partial: false,
                partial_end: base + raw.len(),
                restored: false,
                raw_tokens: Vec::new(),
                path_prior_deltas: Vec::new(),
            };
        }

        // 优先级 2：完整前缀 + 单个合法未完尾段
        let max_tail = if self.is_double_pinyin(scheme) {
            1
        } else {
            raw.len().min(5)
        };
        for tail_len in 1..=max_tail {
            let split = raw.len().saturating_sub(tail_len);
            if split == 0 {
                break;
            }
            if !raw.is_char_boundary(split) {
                continue;
            }
            let tail = &raw[split..];
            if self.collect_tail_syllable_ids(scheme, tail).is_empty() {
                continue;
            }
            let prefix_paths = self.parse_paths(scheme, &raw[..split], base, max_paths, lex);
            if let Some(first) = prefix_paths.first()
                && first.len() >= min_partial_syllables
            {
                return ParseResult {
                    paths: prefix_paths,
                    partial: true,
                    partial_end: base + split,
                    restored: false,
                    raw_tokens: Vec::new(),
                    path_prior_deltas: Vec::new(),
                };
            }
        }

        // 优先级 3：全拼简码与简全混拼两级词图还音（严格不影响双拼方案）
        if abbr_enabled && !self.is_double_pinyin(scheme) {
            if let Some((paths, raw_tokens, path_prior_deltas)) =
                self.restore_full_pinyin_paths(raw, base, max_paths, fuzzy, lex)
            {
                return ParseResult {
                    paths,
                    partial: false,
                    partial_end: base + raw.len(),
                    restored: true,
                    raw_tokens,
                    path_prior_deltas,
                };
            }
            // 末尾误敲非法字符（如 `nhaov`）时向前回退至多 4 字节尝试最长可还音前缀，避免候选栏闪烁
            let min_split = raw.len().saturating_sub(4).max(2);
            for split in (min_split..raw.len()).rev() {
                if !raw.is_char_boundary(split) {
                    continue;
                }
                if let Some((paths, raw_tokens, path_prior_deltas)) =
                    self.restore_full_pinyin_paths(&raw[..split], base, max_paths, fuzzy, lex)
                {
                    return ParseResult {
                        paths,
                        partial: true,
                        partial_end: base + split,
                        restored: true,
                        raw_tokens,
                        path_prior_deltas,
                    };
                }
            }
        }

        // 优先级 4：温和前缀恢复（末尾多声母续打或双拼误敲非法双键时保留最长有效前缀）
        for split in (1..raw.len()).rev() {
            if !raw.is_char_boundary(split) {
                continue;
            }
            if self.is_double_pinyin(scheme) && split % 2 != 0 && !raw[..split].contains('\'') {
                continue;
            }
            let prefix_paths = self.parse_paths(scheme, &raw[..split], base, max_paths, lex);
            if let Some(first) = prefix_paths.first()
                && first.len() >= min_partial_syllables
            {
                return ParseResult {
                    paths: prefix_paths,
                    partial: true,
                    partial_end: base + split,
                    restored: false,
                    raw_tokens: Vec::new(),
                    path_prior_deltas: Vec::new(),
                };
            }
        }
        ParseResult::default()
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn test_lexicon_path() -> PathBuf {
        if let Some(p) = std::env::var_os("OTOHA_TEST_LEXICON").filter(|v| !v.is_empty()) {
            return PathBuf::from(p);
        }
        crate::storage::config::default_data_dir().join("otoha-lexicon.bin")
    }

    #[test]
    fn all_8_schemes_and_fuzzy_work() {
        let path = test_lexicon_path();
        if !path.is_file() {
            return;
        }
        let lex = Lexicon::open(&path).unwrap();
        let custom = load_custom_double_pinyin(Path::new("/nonexistent-custom-keymap.json"));
        let engine = PinyinEngine::build(&lex, custom);

        // 全拼多路径：woquxianwan -> wo qu xian wan + wo qu xi an wan
        let fp = engine.parse_paths("full_pinyin", "woquxianwan", 0, 3, &lex);
        assert!(!fp.is_empty());
        assert_eq!(path_signature(&fp[0]), "wo'qu'xian'wan");
        assert!(fp.iter().any(|p| path_signature(p) == "wo'qu'xi'an'wan"));

        // 小鹤双拼：jbtm -> jin'tian；vsgorf -> zhong'guo'ren
        let fly = engine.parse_paths("flypy", "jbtm", 0, 3, &lex);
        assert_eq!(path_signature(&fly[0]), "jin'tian");
        let fly_zgr = engine.parse_paths("flypy", "vsgorf", 0, 3, &lex);
        assert_eq!(path_signature(&fly_zgr[0]), "zhong'guo'ren");

        // 微软双拼（含分号 `;` -> ing）：m;t -> ming't... -> `m;tm` = ming tian? 在微软双拼中 tian = tm, ming = m;
        assert!(engine.scheme_uses_semicolon("mspy"));
        assert!(engine.scheme_uses_semicolon("sogou"));
        assert!(engine.scheme_uses_semicolon("ziguang"));
        assert!(!engine.scheme_uses_semicolon("flypy"));
        let mspy = engine.parse_paths("mspy", "m;tm", 0, 3, &lex);
        assert_eq!(path_signature(&mspy[0]), "ming'tian");

        // 自然码：jntm -> jin'tian
        let zrm = engine.parse_paths("zrm", "jntm", 0, 3, &lex);
        assert_eq!(path_signature(&zrm[0]), "jin'tian");

        // 智能 ABC：vs -> sh..., zh=a, ong=s -> asgo = zhong'guo
        let abc = engine.parse_paths("abc", "asgo", 0, 3, &lex);
        assert_eq!(path_signature(&abc[0]), "zhong'guo");

        // 紫光：zh=u, ong=h -> uhgo = zhong'guo; ming = m;
        let zg = engine.parse_paths("ziguang", "uhgo", 0, 3, &lex);
        assert_eq!(path_signature(&zg[0]), "zhong'guo");

        // 拼音加加：zh=v, ong=y -> vygo = zhong'guo
        let jj = engine.parse_paths("jiajia", "vygo", 0, 3, &lex);
        assert_eq!(path_signature(&jj[0]), "zhong'guo");

        // 模糊音扩展：zong -> [zong, zhong]
        let fuzzy = FuzzyPinyinConfig {
            enabled: true,
            z_zh: true,
            an_ang: true,
            ..Default::default()
        };
        let exp = expand_fuzzy_syllables("zong", &fuzzy, &lex);
        assert!(exp.contains(&"zhong".to_owned()));
        let exp2 = expand_fuzzy_syllables("zan", &fuzzy, &lex);
        assert!(exp2.contains(&"zhan".to_owned()) && exp2.contains(&"zhang".to_owned()));

        // 模糊音 Viterbi 路径规范化：低频模糊拼写纠偏至高频词，同频真词保留原拼写
        let zongguo = engine.parse_paths("full_pinyin", "zongguo", 0, 3, &lex);
        let (canon_zg, gain_zg) = canonicalize_fuzzy_path(&zongguo[0], &fuzzy, &lex)
            .expect("zongguo 开启 z/zh 应规范化至 zhong'guo");
        assert_eq!(path_signature(&canon_zg), "zhong'guo");
        assert!(gain_zg > 0.0);

        let zongjie = engine.parse_paths("full_pinyin", "zongjie", 0, 3, &lex);
        assert!(
            canonicalize_fuzzy_path(&zongjie[0], &fuzzy, &lex).is_none(),
            "同频真词 zongjie（总结）应保留原拼写不被误改"
        );

        let fuzzy_sz = FuzzyPinyinConfig {
            enabled: true,
            z_zh: true,
            s_sh: true,
            ..Default::default()
        };
        let sjzg = engine.parse_paths("full_pinyin", "sijianzongguoren", 0, 3, &lex);
        let (canon_sjzg, _) = canonicalize_fuzzy_path(&sjzg[0], &fuzzy_sz, &lex)
            .expect("sijianzongguoren 开启 z/zh + s/sh 应规范化至 shi'jian'zhong'guo'ren");
        assert_eq!(path_signature(&canon_sjzg), "shi'jian'zhong'guo'ren");

        // 全拼单声母 `m`/`n` 不应被当作完整音节截断前缀；单音节 + 未完声母须正常产出 partial
        assert!(engine.parse_paths("full_pinyin", "n", 0, 3, &lex).is_empty());
        assert!(engine.parse_paths("full_pinyin", "m", 0, 3, &lex).is_empty());
        assert!(!engine.collect_tail_syllable_ids("full_pinyin", "n").is_empty());
        assert!(!engine.collect_tail_syllable_ids("full_pinyin", "m").is_empty());

        let nih = engine.parse_with_tail("full_pinyin", "nih", 0, 3, 1, true, None, &lex);
        assert!(
            nih.partial && !nih.restored && nih.paths.len() == 1 && path_signature(&nih.paths[0]) == "ni"
        );
        let wom = engine.parse_with_tail("full_pinyin", "wom", 0, 3, 1, true, None, &lex);
        assert!(wom.partial && !wom.restored && path_signature(&wom.paths[0]) == "wo");

        // 小鹤双拼第 3 键（1 完整音节 + 1 声母）及尾双键误敲恢复
        let jbt = engine.parse_with_tail("flypy", "jbt", 0, 3, 1, true, None, &lex);
        assert!(jbt.partial && !jbt.restored && path_signature(&jbt.paths[0]) == "jin");
        let typo = engine.parse_with_tail("flypy", "jbtmtmqivn", 0, 3, 1, true, None, &lex);
        assert!(typo.partial && !typo.restored && path_signature(&typo.paths[0]) == "jin'tian'tian'qi");

        // 全拼声母简拼拆分
        assert_eq!(engine.split_initial_tokens("nh"), Some(vec![(0, 1), (1, 2)]));
        assert_eq!(engine.split_initial_tokens("zhg"), Some(vec![(0, 2), (2, 3)]));
    }

    #[test]
    fn full_pinyin_abbr_and_mixed_restoration() {
        let path = test_lexicon_path();
        if !path.is_file() {
            return;
        }
        let lex = Lexicon::open(&path).unwrap();
        let custom = load_custom_double_pinyin(Path::new("/nonexistent-custom-keymap.json"));
        let engine = PinyinEngine::build(&lex, custom);

        // 1. 正常全拼零回退：全部走标准完整切分，不触发还音
        for normal in ["woquxianwan", "jintian", "fangan", "zhongguo"] {
            let r = engine.parse_with_tail("full_pinyin", normal, 0, 3, 1, true, None, &lex);
            assert!(!r.partial && !r.restored && !r.paths.is_empty(), "正常全拼 {normal} 不应触发还音");
        }

        // 2. 日常全拼打字中途单个未完尾段：走零推理 partial 路径，不误触发还音
        for mid in ["nih", "wom", "xianz", "jintiant", "zhongguor", "buhaoyis"] {
            let r = engine.parse_with_tail("full_pinyin", mid, 0, 3, 1, true, None, &lex);
            assert!(
                r.partial && !r.restored && !r.paths.is_empty(),
                "单未完尾段 {mid} 应保持 partial=true, restored=false，实际：{r:?}"
            );
        }

        // 3. 纯简拼、词内简全混拼与长句混拼词图还音校验（目标路径应落入 Top-3）
        let cases: &[(&str, &[&str])] = &[
            // `nh` 在 OLEX 词频桶中最高频前几项为 女孩(nv'hai)/你会(ni'hui)/男孩(nan'hai)/您好(nin'hao)/你好(ni'hao)
            ("nh", &["nv'hai", "ni'hui", "nan'hai", "nin'hao", "ni'hao"]),
            ("wm", &["wo'men"]),
            ("wsm", &["wei'shen'me"]),
            ("zhg", &["zhong'guo"]),
            ("zgr", &["zhong'guo'ren"]),
            ("zgrm", &["zhong'guo'ren'min"]),
            ("bhys", &["bu'hao'yi'si"]),
            ("nhao", &["ni'hao", "nin'hao"]),
            ("wshi", &["wo'shi"]),
            ("jtian", &["jin'tian"]),
            ("zhguo", &["zhong'guo"]),
            ("zguo", &["zhong'guo"]),
            ("wshizgr", &["wo'shi'zhong'guo'ren"]),
            ("woshizgr", &["wo'shi'zhong'guo'ren"]),
            ("jintianzhg", &["jin'tian'zhong'guo"]),
            ("xianzzenmban", &["xian'zai'zen'me'ban"]),
            ("wmjtianxiangquchfan", &["wo'men'jin'tian'xiang'qu'chi'fan"]),
            ("wjintianqu", &["wo'jin'tian'qu"]),
            ("jintianwsm", &["jin'tian'wei'shen'me"]),
        ];
        for &(raw, accepted) in cases {
            let r = engine.parse_with_tail("full_pinyin", raw, 0, 3, 1, true, None, &lex);
            let sigs: Vec<String> = r.paths.iter().map(|p| path_signature(p)).collect();
            assert!(
                r.restored && !r.partial,
                "用例 {raw} 应命中词图还音（restored=true, partial=false），实际：{sigs:?}"
            );
            assert!(
                sigs.iter().any(|s| accepted.contains(&s.as_str())),
                "用例 {raw} 期望命中 {accepted:?} 之一，实际还原路径：{sigs:?}"
            );
        }

        // 4. 字节偏移对齐校验：wshizgr 局部选词「我是」后的切分结束位置应精确为字节 4
        let ws = engine.parse_with_tail("full_pinyin", "wshizgr", 0, 3, 1, true, None, &lex);
        assert_eq!(ws.paths[0][0].start, 0);
        assert_eq!(ws.paths[0][0].end, 1);
        assert_eq!(ws.paths[0][1].start, 1);
        assert_eq!(ws.paths[0][1].end, 4);
        assert_eq!(ws.paths[0][2].start, 4);
        assert_eq!(ws.paths[0][4].end, 7);

        // 5. 末尾误敲非法字符回退防闪烁：nhaov -> partial=true, restored=true (prefix nhao)
        let typo = engine.parse_with_tail("full_pinyin", "nhaov", 0, 3, 1, true, None, &lex);
        assert!(typo.partial && typo.restored && typo.partial_end == 4);

        // 6. 关闭 abbr_pinyin_enabled 时彻底关闭还音
        let off = engine.parse_with_tail("full_pinyin", "wshizgr", 0, 3, 1, false, None, &lex);
        assert!(!off.restored);

        // 7. 非 ASCII 或空输入不得触发 UTF-8 字节边界切片 panic
        assert_eq!(split_initial_final(""), ("", ""));
        assert_eq!(split_initial_final("测试"), ("", "测试"));
        for bad in ["测试", "ni好", "好ni", "zh测", "中"] {
            let _ = engine.split_initial_tokens(bad);
            let _ = engine.longest_full_prefix_len(bad);
            let _ = engine.parse_with_tail("full_pinyin", bad, 0, 3, 1, true, None, &lex);
            let _ = engine.parse_with_tail("flypy", bad, 0, 3, 1, false, None, &lex);
        }
    }
}
