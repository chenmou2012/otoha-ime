//! 统一端到端组句、候选组装、会话缓存、未完音节续写与整句轮换引擎。
//!
//! 许可证：GPL-3.0-or-later
//! 将全部切分、排序、前缀词提取、差异摘要、简繁转换、短语与工具候选下沉到 Rust 后端，
//! 使跨平台前端（Rime / 未来原生 Fcitx5 / TSF / IMK）保持极薄。

use crate::{
    config::RuntimeConfig,
    inference::{MULTIPATH_PRIMARY_SCORE_THRESHOLD, Model, merge_multi_path_hypotheses},
    lexicon::Lexicon,
    pinyin::{ParsedSyllable, PinyinEngine, expand_fuzzy_syllables, find_single_split_index},
    protocol::{ComposeRequest, ComposedCandidate, Hypothesis},
    tools::evaluate_tools,
    user_dict::UserPhraseStore,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};
use zeroize::Zeroize;

/// 单次完整音节推理后的会话级缓存项（用于未完音节续写与超时退让）。
struct CompleteCacheEntry {
    seg_start: usize,
    seg_raw: String,
    scheme: String,
    paths: Vec<Vec<ParsedSyllable>>,
    hypotheses: Vec<Hypothesis>,
}

/// 每个输入上下文的轻量组句会话状态（仅存内存，隐私态或失焦时立刻清零擦除）。
#[derive(Default)]
pub struct SessionComposeState {
    complete_history: VecDeque<CompleteCacheEntry>,
    full_raw: String,
    full_scheme: String,
    full_hypotheses: Vec<Hypothesis>,
}

impl SessionComposeState {
    const CAP: usize = 16;

    pub fn clear_zeroize(&mut self) {
        self.full_raw.zeroize();
        self.full_raw.clear();
        self.full_scheme.clear();
        for h in &mut self.full_hypotheses {
            h.text.zeroize();
        }
        self.full_hypotheses.clear();
        while let Some(mut e) = self.complete_history.pop_back() {
            e.seg_raw.zeroize();
            for h in &mut e.hypotheses {
                h.text.zeroize();
            }
        }
    }

    fn record_complete(
        &mut self,
        seg_start: usize,
        seg_raw: &str,
        scheme: &str,
        paths: Vec<Vec<ParsedSyllable>>,
        hypotheses: Vec<Hypothesis>,
    ) {
        if let Some(pos) = self
            .complete_history
            .iter()
            .position(|e| e.seg_start == seg_start && e.seg_raw == seg_raw && e.scheme == scheme)
        {
            self.complete_history.remove(pos);
        }
        while self.complete_history.len() >= Self::CAP {
            if let Some(mut old) = self.complete_history.pop_back() {
                old.seg_raw.zeroize();
                for h in &mut old.hypotheses {
                    h.text.zeroize();
                }
            }
        }
        self.complete_history.push_front(CompleteCacheEntry {
            seg_start,
            seg_raw: seg_raw.to_owned(),
            scheme: scheme.to_owned(),
            paths,
            hypotheses,
        });
    }

    fn find_complete_exact(
        &self,
        seg_start: usize,
        seg_raw: &str,
        scheme: &str,
    ) -> Option<&CompleteCacheEntry> {
        self.complete_history
            .iter()
            .find(|e| e.seg_start == seg_start && e.seg_raw == seg_raw && e.scheme == scheme)
    }

    fn find_complete_longest_prefix(
        &self,
        seg_start: usize,
        seg_raw: &str,
        scheme: &str,
    ) -> Option<&CompleteCacheEntry> {
        let mut best: Option<&CompleteCacheEntry> = None;
        for e in &self.complete_history {
            if e.seg_start != seg_start || e.scheme != scheme || e.seg_raw.is_empty() {
                continue;
            }
            if e.seg_raw.len() < seg_raw.len()
                && seg_raw.starts_with(&e.seg_raw)
                && best.is_none_or(|b| e.seg_raw.len() > b.seg_raw.len())
            {
                best = Some(e);
            }
        }
        best
    }
}

/// 跨会话推理 LRU 缓存键（包含方案的模糊音指纹、音节序列与可选前缀）。
pub type PredictCacheKey = (u64, Vec<String>, Option<String>);

pub struct ComposeLruCache {
    cap: usize,
    entries: VecDeque<(PredictCacheKey, Vec<Hypothesis>)>,
}

impl ComposeLruCache {
    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            entries: VecDeque::with_capacity(cap),
        }
    }

    fn zeroize_entry(mut entry: (PredictCacheKey, Vec<Hypothesis>)) {
        for s in &mut entry.0.1 {
            s.zeroize();
        }
        if let Some(p) = &mut entry.0.2 {
            p.zeroize();
        }
        for h in &mut entry.1 {
            h.text.zeroize();
        }
    }

    pub fn get(
        &mut self,
        fuzzy_mask: u64,
        pinyin: &[String],
        prefix: Option<&str>,
    ) -> Option<Vec<Hypothesis>> {
        let pos = self
            .entries
            .iter()
            .position(|(k, _)| k.0 == fuzzy_mask && k.1.as_slice() == pinyin && k.2.as_deref() == prefix)?;
        let entry = self.entries.remove(pos)?;
        let value = entry.1.clone();
        self.entries.push_front(entry);
        Some(value)
    }

    pub fn insert(&mut self, key: PredictCacheKey, value: Vec<Hypothesis>) {
        if self.cap == 0 {
            return;
        }
        if let Some(pos) = self.entries.iter().position(|(k, _)| k == &key)
            && let Some(old) = self.entries.remove(pos)
        {
            Self::zeroize_entry(old);
        }
        while self.entries.len() >= self.cap {
            if let Some(old) = self.entries.pop_back() {
                Self::zeroize_entry(old);
            }
        }
        self.entries.push_front((key, value));
    }

    pub fn clear_zeroize(&mut self) {
        while let Some(old) = self.entries.pop_back() {
            Self::zeroize_entry(old);
        }
    }
}

/// 计算模糊音配置位掩码（作为缓存键区分不同模糊音状态）。
pub fn fuzzy_config_mask(cfg: &RuntimeConfig) -> u64 {
    let f = &cfg.fuzzy_pinyin;
    if !f.is_active() {
        return 0;
    }
    let mut m = 1u64;
    let flags = [
        f.z_zh, f.c_ch, f.s_sh, f.n_l, f.r_l, f.f_h, f.an_ang, f.en_eng, f.in_ing, f.ian_iang,
        f.uan_uang,
    ];
    for (i, &on) in flags.iter().enumerate() {
        if on {
            m |= 1u64 << (i + 1);
        }
    }
    m
}

/// 组句执行输出及伴随的神经遥测信息。
pub struct ComposeOutcome {
    pub candidates: Vec<ComposedCandidate>,
    pub sentence_count: usize,
    pub hint_eligible: bool,
    pub hint_delay_ms: u32,
    pub is_partial: bool,
    pub top1_margin: Option<f32>,
    pub ran_neural: bool,
    pub all_cache_hit: bool,
    pub ran_multipath: bool,
    pub compute_ms: f64,
    pub beam_steps_total: u64,
    pub beam_steps_pruned: u64,
}

fn slice_suffix_hypotheses(
    full_hyps: &[Hypothesis],
    confirmed: &str,
    expected_rem_by_path: &[usize],
) -> Vec<Hypothesis> {
    if full_hyps.is_empty() || confirmed.is_empty() || expected_rem_by_path.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for h in full_hyps {
        let Some(tail) = h.text.strip_prefix(confirmed) else {
            continue;
        };
        if tail.is_empty() {
            continue;
        }
        let pi = h.path_index;
        let expected_rem = expected_rem_by_path
            .get(pi)
            .copied()
            .unwrap_or(expected_rem_by_path[0]);
        if expected_rem == 0 || tail.chars().count() != expected_rem || !seen.insert(tail.to_owned()) {
            continue;
        }
        out.push(Hypothesis {
            text: tail.to_owned(),
            score: h.score,
            path_index: pi,
        });
    }
    out
}

fn format_sentence_diff_summary(
    base_text: &str,
    alt_text: &str,
    base_path: Option<&[ParsedSyllable]>,
    alt_path: Option<&[ParsedSyllable]>,
    lex: &Lexicon,
) -> String {
    if base_text.is_empty() || alt_text.is_empty() || base_text == alt_text {
        return String::new();
    }
    let bc: Vec<char> = base_text.chars().collect();
    let ac: Vec<char> = alt_text.chars().collect();
    if bc.is_empty() || ac.is_empty() {
        return String::new();
    }

    let join_range = |v: &[char], l: usize, r: usize, max_chars: usize| -> String {
        let limit = r.min(l + max_chars);
        let mut s: String = v[l..limit].iter().collect();
        if r > limit {
            s.push('…');
        }
        s
    };

    if bc.len() == ac.len() {
        let n = bc.len();
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut i = 0;
        while i < n {
            if bc[i] == ac[i] {
                i += 1;
                continue;
            }
            let mut j = i + 1;
            while j < n && bc[j] != ac[j] {
                j += 1;
            }
            runs.push((i, j));
            i = j;
        }
        if runs.is_empty() {
            return String::new();
        }
        let is_dict_pair = |path: Option<&[ParsedSyllable]>, chars: &[char], pos: usize| -> bool {
            let Some(p) = path else {
                return false;
            };
            if p.len() != n || pos + 1 >= n {
                return false;
            }
            let mut word = String::with_capacity(8);
            word.push(chars[pos]);
            word.push(chars[pos + 1]);
            lex.has_phrase(&[p[pos].lex_id, p[pos + 1].lex_id], &word)
        };
        let mut expanded: Vec<(usize, usize)> = Vec::with_capacity(runs.len());
        for (ri, &(mut l, mut r)) in runs.iter().enumerate() {
            if r - l == 1 {
                let can_left = l > 0 && expanded.last().is_none_or(|b| l - 1 >= b.1);
                let can_right = r < n && runs.get(ri + 1).is_none_or(|nxt| r < nxt.0);
                if can_left && is_dict_pair(alt_path, &ac, l - 1) {
                    l -= 1;
                } else if can_right && is_dict_pair(alt_path, &ac, l) {
                    r += 1;
                } else if can_left && is_dict_pair(base_path, &bc, l - 1) {
                    l -= 1;
                } else if can_right && is_dict_pair(base_path, &bc, l) {
                    r += 1;
                }
            }
            if let Some(last) = expanded.last_mut()
                && l <= last.1
            {
                last.1 = last.1.max(r);
            } else {
                expanded.push((l, r));
            }
        }
        let shown = expanded.len().min(2);
        let mut summary = String::new();
        for (si, &(l, r)) in expanded.iter().take(shown).enumerate() {
            if si > 0 {
                summary.push_str(", ");
            }
            summary.push_str(&join_range(&bc, l, r, 5));
            summary.push('→');
            summary.push_str(&join_range(&ac, l, r, 5));
        }
        if expanded.len() > shown {
            summary.push_str(&format!(" 等{}处", expanded.len()));
        }
        return summary;
    }

    // 不同切分长度的备选（如「先」→「西安」）：裁去公共前后缀提取核心差异。
    let min_n = bc.len().min(ac.len());
    let mut pref = 0;
    while pref < min_n && bc[pref] == ac[pref] {
        pref += 1;
    }
    let mut suf = 0;
    while pref + suf < min_n && bc[bc.len() - 1 - suf] == ac[ac.len() - 1 - suf] {
        suf += 1;
    }
    let old_seg = join_range(&bc, pref, bc.len() - suf, 5);
    let new_seg = join_range(&ac, pref, ac.len() - suf, 5);
    if old_seg.is_empty() && new_seg.is_empty() {
        return String::new();
    }
    format!("{old_seg}→{new_seg}")
}

fn build_path_preedits(paths: &[Vec<ParsedSyllable>]) -> Vec<Vec<String>> {
    paths
        .iter()
        .map(|path| {
            let mut accum = String::new();
            let mut out = Vec::with_capacity(path.len());
            for p in path {
                if !accum.is_empty() {
                    accum.push(' ');
                }
                accum.push_str(&p.pinyin);
                out.push(accum.clone());
            }
            out
        })
        .collect()
}

/// 将神经候选排序并提取词库验证前缀词、整句轮换视图与低分差 `⇥` 提示状态。
#[allow(clippy::too_many_arguments)]
fn rank_neural_candidates(
    raw_hyps: &[Hypothesis],
    paths: &[Vec<ParsedSyllable>],
    lex: &Lexicon,
    seg_start: usize,
    target_end: usize,
    is_partial: bool,
    cfg: &RuntimeConfig,
    active_sentence_idx: usize,
    allow_hint_display: bool,
) -> (Vec<ComposedCandidate>, usize, bool, Option<f32>) {
    let split_indices: Vec<Option<usize>> = (0..paths.len())
        .map(|pi| {
            if pi == 0 {
                None
            } else {
                find_single_split_index(&paths[0], &paths[pi])
            }
        })
        .collect();

    let mut hyps: Vec<Hypothesis> = Vec::with_capacity(raw_hyps.len());
    for h in raw_hyps {
        if h.text.is_empty() || h.text.len() > 256 {
            continue;
        }
        let pi = if h.path_index < paths.len() {
            h.path_index
        } else {
            0
        };
        if pi > 0
            && let Some(k) = split_indices[pi]
        {
            let word: String = h.text.chars().skip(k).take(2).collect();
            if word.chars().count() < 2
                || !lex.has_phrase(&[paths[pi][k].lex_id, paths[pi][k + 1].lex_id], &word)
            {
                continue;
            }
        }
        hyps.push(Hypothesis {
            text: h.text.clone(),
            score: h.score,
            path_index: pi,
        });
    }
    if hyps.is_empty() {
        return (Vec::new(), 0, false, None);
    }

    let path_preedits = build_path_preedits(paths);
    let full_preedit_for = |pi: usize| -> String {
        path_preedits
            .get(pi)
            .and_then(|v| v.last())
            .cloned()
            .unwrap_or_default()
    };

    struct SentCand {
        text: String,
        score: f32,
        path_index: usize,
        preedit: String,
    }
    let mut sentences: Vec<SentCand> = Vec::new();
    let mut seen_sent: HashSet<String> = HashSet::new();
    let p0 = hyps[0].path_index;
    let top_score = hyps[0].score;
    let p0_len = paths[p0].len();
    for (hi, h) in hyps.iter().enumerate() {
        let pi = h.path_index;
        if hi > 0 && paths[pi].len() > p0_len && top_score >= -0.15 {
            continue;
        }
        let pre = full_preedit_for(pi);
        if pre.is_empty() || !seen_sent.insert(h.text.clone()) {
            continue;
        }
        sentences.push(SentCand {
            text: h.text.clone(),
            score: h.score,
            path_index: pi,
            preedit: pre,
        });
    }
    if sentences.is_empty() {
        return (Vec::new(), 0, false, None);
    }

    let sentence_count = sentences.len();
    let top1_margin = if sentence_count >= 2 {
        Some((sentences[0].score - sentences[1].score).max(0.0))
    } else {
        None
    };

    let active_idx = if active_sentence_idx < sentence_count {
        active_sentence_idx
    } else {
        0
    };
    let primary = &sentences[active_idx];

    let mut items: Vec<ComposedCandidate> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut primary_comment = String::new();
    if active_idx > 0 {
        let mut counter = format!("{}/{}", active_idx + 1, sentence_count);
        if cfg.sentence_cycle_diff_badge {
            let base_p = paths.get(sentences[0].path_index).map(Vec::as_slice);
            let alt_p = paths.get(primary.path_index).map(Vec::as_slice);
            let diff = format_sentence_diff_summary(&sentences[0].text, &primary.text, base_p, alt_p, lex);
            if !diff.is_empty() {
                counter.push_str(" · ");
                counter.push_str(&diff);
            }
        }
        primary_comment = counter;
    }

    let primary_source = if active_idx > 0 {
        "otoha_alt"
    } else if is_partial {
        "otoha_partial"
    } else {
        "otoha"
    };

    items.push(ComposedCandidate {
        text: primary.text.clone(),
        comment: primary_comment,
        preedit: primary.preedit.clone(),
        start: seg_start,
        end: target_end,
        source: primary_source.into(),
        underline_bytes: primary.text.len(),
    });
    seen.insert(primary.text.clone());

    // 仅对 <= 3 音节短语在未轮换时直接展示第 2 条同分近邻整句
    if active_idx == 0
        && !is_partial
        && p0_len <= 3
        && cfg.second_sentence_margin > 0.0
        && sentences.len() >= 2
    {
        for s in sentences.iter().skip(1) {
            if s.score < top_score - cfg.second_sentence_margin {
                break;
            }
            if !seen.insert(s.text.clone()) {
                continue;
            }
            items.push(ComposedCandidate {
                text: s.text.clone(),
                comment: String::new(),
                preedit: s.preedit.clone(),
                start: seg_start,
                end: target_end,
                source: "otoha_alt".into(),
                underline_bytes: s.text.len(),
            });
            if items.len() >= 2 {
                break;
            }
        }
    }
    let sentence_items = items.len();

    // 极窄单字符低分差轻提示（`⇥` 或 `` ` ``），仅停手防抖放行后才点亮
    let hint_eligible = active_idx == 0
        && !is_partial
        && sentence_items == 1
        && sentence_count >= 2
        && cfg.sentence_cycle_key != "off"
        && cfg.sentence_cycle_hint_margin > 0.0
        && top1_margin.is_some_and(|m| m <= cfg.sentence_cycle_hint_margin);
    if hint_eligible && allow_hint_display {
        let glyph = if cfg.sentence_cycle_key == "grave" {
            "`"
        } else {
            "⇥"
        };
        if !items[0].comment.is_empty() {
            items[0].comment.push(' ');
        }
        items[0].comment.push_str(glyph);
    }

    // 从 Beam 候选中提取词库验证的前缀短词（#2..#K）
    let max_words = cfg.max_word_candidates.clamp(0, 8);
    if max_words > 0 {
        let score_margin = 3.0f32;
        let global_max_len = paths
            .iter()
            .filter(|p| p.len() >= 2)
            .map(|p| (p.len() - 1).min(4))
            .max()
            .unwrap_or(0);
        let mut top1_had_multi_word = false;
        for len in (2..=global_max_len).rev() {
            if items.len() - sentence_items >= max_words {
                break;
            }
            for (hi, h) in hyps.iter().enumerate() {
                if items.len() - sentence_items >= max_words {
                    break;
                }
                if hi > 0 && h.score < top_score - score_margin {
                    continue;
                }
                let pi = h.path_index;
                if paths[pi].len() <= len || h.text.chars().count() < len {
                    continue;
                }
                let pref: String = h.text.chars().take(len).collect();
                if pref.is_empty() || seen.contains(&pref) {
                    continue;
                }
                let sub_ids: Vec<u16> = paths[pi][..len].iter().map(|s| s.lex_id).collect();
                if lex.has_phrase(&sub_ids, &pref) {
                    let end_byte = paths[pi][len - 1].end;
                    let pref_bytes = pref.len();
                    seen.insert(pref.clone());
                    items.push(ComposedCandidate {
                        text: pref,
                        comment: String::new(),
                        preedit: path_preedits[pi][len - 1].clone(),
                        start: seg_start,
                        end: end_byte,
                        source: "otoha_word".into(),
                        underline_bytes: pref_bytes,
                    });
                    if hi == 0 {
                        top1_had_multi_word = true;
                    }
                }
            }
        }
        if !top1_had_multi_word
            && paths[p0].len() >= 2
            && (items.len() - sentence_items) < max_words
            && let Some(ch1) = hyps[0].text.chars().next()
        {
            let s1 = ch1.to_string();
            if seen.insert(s1.clone()) {
                let bytes = s1.len();
                items.push(ComposedCandidate {
                    text: s1,
                    comment: String::new(),
                    preedit: path_preedits[p0][0].clone(),
                    start: seg_start,
                    end: paths[p0][0].end,
                    source: "otoha_word".into(),
                    underline_bytes: bytes,
                });
            }
        }
    }

    (items, sentence_count, hint_eligible, top1_margin)
}

/// 追加经典词库候选（多字词 + 首音节单字），保证翻页始终能选到任意汉字或短词。
fn append_classic_candidates(
    out: &mut Vec<ComposedCandidate>,
    seen: &mut HashSet<String>,
    path: &[ParsedSyllable],
    seg_start: usize,
    cfg: &RuntimeConfig,
    lex: &Lexicon,
) {
    if path.is_empty() {
        return;
    }
    let preedits = build_path_preedits(&[path.to_vec()]);
    let pre = &preedits[0];

    // 1. 若总长 2..=4 音节，先补充词库精确匹配词条
    if (2..=4).contains(&path.len()) {
        let ids: Vec<u16> = path.iter().map(|s| s.lex_id).collect();
        for e in lex.query_phrases(&ids, 20) {
            if seen.insert(e.text.to_owned()) {
                out.push(ComposedCandidate {
                    text: e.text.to_owned(),
                    comment: String::new(),
                    preedit: pre.last().cloned().unwrap_or_default(),
                    start: seg_start,
                    end: path.last().unwrap().end,
                    source: "otoha_lex".into(),
                    underline_bytes: 0,
                });
            }
        }
    }

    // 2. 前缀 2..=3 音节词补充
    for len in (2..=path.len().min(3)).rev() {
        if len == path.len() {
            continue;
        }
        let ids: Vec<u16> = path[..len].iter().map(|s| s.lex_id).collect();
        for e in lex.query_phrases(&ids, 8) {
            if seen.insert(e.text.to_owned()) {
                out.push(ComposedCandidate {
                    text: e.text.to_owned(),
                    comment: String::new(),
                    preedit: pre[len - 1].clone(),
                    start: seg_start,
                    end: path[len - 1].end,
                    source: "otoha_lex".into(),
                    underline_bytes: 0,
                });
            }
        }
    }

    // 3. 首音节全量单字表（支持模糊音等价音节合并与翻页选生僻字）
    let first_syl = &path[0];
    let mut syl_ids = vec![first_syl.lex_id];
    if cfg.fuzzy_pinyin.is_active() {
        for alt in expand_fuzzy_syllables(&first_syl.pinyin, &cfg.fuzzy_pinyin, lex) {
            if let Some(aid) = lex.syllable_id(&alt)
                && !syl_ids.contains(&aid)
            {
                syl_ids.push(aid);
            }
        }
    }
    let cap = if path.len() == 1 { 80 } else { 40 };
    for &sid in &syl_ids {
        for e in lex.single_chars(sid, cap) {
            if seen.insert(e.text.to_owned()) {
                out.push(ComposedCandidate {
                    text: e.text.to_owned(),
                    comment: String::new(),
                    preedit: pre[0].clone(),
                    start: seg_start,
                    end: first_syl.end,
                    source: "otoha_lex".into(),
                    underline_bytes: 0,
                });
            }
        }
    }
}

/// 当开启繁体中文输出时，将候选文本与下划线字节数按字符长度安全映射为繁体。
fn apply_s2t_if_enabled(
    candidates: &mut [ComposedCandidate],
    cfg: &RuntimeConfig,
    lex: &Lexicon,
) {
    if !cfg.traditional_chinese {
        return;
    }
    for c in candidates.iter_mut() {
        if c.source == "otoha_tool" || c.source == "otoha_emoji" {
            continue;
        }
        let ul_chars = if c.underline_bytes == 0 {
            0
        } else if c.underline_bytes >= c.text.len() {
            usize::MAX
        } else {
            c.text[..c.underline_bytes].chars().count()
        };
        let trad = lex.convert_s2t(&c.text);
        c.underline_bytes = if ul_chars == 0 {
            0
        } else if ul_chars == usize::MAX {
            trad.len()
        } else {
            trad.char_indices()
                .nth(ul_chars)
                .map(|(i, _)| i)
                .unwrap_or(trad.len())
        };
        c.text = trad;
        if !c.comment.is_empty() && c.comment.contains('→') {
            c.comment = lex.convert_s2t(&c.comment);
        }
    }
}

/// 执行完整端到端组句（由推理工作线程独占调用）。
#[allow(clippy::too_many_arguments)]
pub fn run_compose(
    req: &ComposeRequest,
    cfg: &RuntimeConfig,
    private: bool,
    model: &mut Model,
    lex: &Lexicon,
    pinyin: &PinyinEngine,
    user_phrases: &UserPhraseStore,
    lru: &mut ComposeLruCache,
    sessions: &mut HashMap<u64, SessionComposeState>,
    received_at: Instant,
    is_cancelled: &impl Fn() -> bool,
) -> ComposeOutcome {
    let start = Instant::now();
    let active_scheme = req
        .scheme
        .as_deref()
        .filter(|s| !s.is_empty() && *s != "otoha")
        .unwrap_or(&cfg.input_scheme);
    let active_scheme = crate::config::normalize_input_scheme(active_scheme);

    let mut out = ComposeOutcome {
        candidates: Vec::new(),
        sentence_count: 0,
        hint_eligible: false,
        hint_delay_ms: cfg.sentence_cycle_hint_delay_ms,
        is_partial: false,
        top1_margin: None,
        ran_neural: false,
        all_cache_hit: true,
        ran_multipath: false,
        compute_ms: 0.0,
        beam_steps_total: 0,
        beam_steps_pruned: 0,
    };

    if req.raw.is_empty() || req.raw.len() > 512 {
        return out;
    }

    // 1. 优先检查非拼音前缀工具（`=` 计算器 / `u+` Unicode）
    let mut tool_cands = if req.seg_start == 0 {
        evaluate_tools(&req.raw, &cfg.tools_enabled)
    } else {
        Vec::new()
    };
    if req.seg_start == 0
        && (req.raw.starts_with('=') || req.raw.starts_with("u+") || req.raw.starts_with("U+"))
    {
        for tc in tool_cands {
            out.candidates.push(ComposedCandidate {
                text: tc.text,
                comment: tc.comment,
                preedit: tc.preedit,
                start: 0,
                end: req.raw.len(),
                source: "otoha_tool".into(),
                underline_bytes: 0,
            });
        }
        out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
        return out;
    }

    // 2. 用户自定义短语精确匹配（从头组句时生效）
    let mut user_head: Vec<ComposedCandidate> = Vec::new();
    if req.seg_start == 0 {
        for up in user_phrases.lookup(&req.raw, &active_scheme) {
            user_head.push(ComposedCandidate {
                text: up.text,
                comment: String::new(),
                preedit: req.raw.clone(),
                start: 0,
                end: req.raw.len(),
                source: "otoha_user".into(),
                underline_bytes: 0,
            });
        }
    }

    // 3. 拼音/双拼切分（含未完尾段识别、全拼简码/混拼词图还音与最长前缀恢复）
    let fuzzy_opt = cfg.fuzzy_pinyin.is_active().then_some(&cfg.fuzzy_pinyin);
    let parsed = pinyin.parse_with_tail(
        &active_scheme,
        &req.raw,
        req.seg_start,
        cfg.max_segmentation_paths,
        1,
        cfg.abbr_pinyin_enabled,
        fuzzy_opt,
        lex,
    );

    // 若连 1 个完整音节都尚未构成且未命中还音（如刚敲单声母 `n`/`zh`/双拼首键、关闭简码后的连续声母或误敲首双键），
    // 提供前缀单字、工具/短语及兜底原串候选，确保候选栏始终稳定呈现
    if parsed.paths.is_empty() {
        let mut seen = HashSet::new();
        for c in user_head {
            if seen.insert(c.text.clone()) {
                out.candidates.push(c);
            }
        }
        for tc in tool_cands.drain(..) {
            if seen.insert(tc.text.clone()) {
                out.candidates.push(ComposedCandidate {
                    text: tc.text,
                    comment: tc.comment,
                    preedit: tc.preedit,
                    start: 0,
                    end: req.raw.len(),
                    source: "otoha_tool".into(),
                    underline_bytes: 0,
                });
            }
        }
        let tail_ids = pinyin.collect_tail_syllable_ids(&active_scheme, &req.raw);
        if !tail_ids.is_empty() {
            for sid in tail_ids.into_iter().take(12) {
                for e in lex.single_chars(sid, 4) {
                    if seen.insert(e.text.to_owned()) {
                        out.candidates.push(ComposedCandidate {
                            text: e.text.to_owned(),
                            comment: String::new(),
                            preedit: req.raw.clone(),
                            start: req.seg_start,
                            end: req.seg_start + req.raw.len(),
                            source: "otoha_lex".into(),
                            underline_bytes: 0,
                        });
                    }
                    if out.candidates.len() >= 30 {
                        break;
                    }
                }
                if out.candidates.len() >= 30 {
                    break;
                }
            }
        } else if !pinyin.is_double_pinyin(&active_scheme) {
            // 补充最长有效首声母/前缀单字候选（覆盖单键残缺、关闭简码或无词匹配时的防空窗兜底）
            let pref_len = pinyin.longest_full_prefix_len(&req.raw);
            if pref_len > 0 {
                let pref_str = &req.raw[..pref_len];
                let pref_ids = pinyin.collect_tail_syllable_ids(&active_scheme, pref_str);
                for sid in pref_ids.into_iter().take(10) {
                    for e in lex.single_chars(sid, 4) {
                        if seen.insert(e.text.to_owned()) {
                            out.candidates.push(ComposedCandidate {
                                text: e.text.to_owned(),
                                comment: String::new(),
                                preedit: pref_str.to_owned(),
                                start: req.seg_start,
                                end: req.seg_start + pref_len,
                                source: "otoha_lex".into(),
                                underline_bytes: 0,
                            });
                        }
                        if out.candidates.len() >= 30 {
                            break;
                        }
                    }
                    if out.candidates.len() >= 30 {
                        break;
                    }
                }
            }
        } else if req.raw.len() >= 2 {
            // 双拼首个双键误敲非法组合时，保留首键声母单字候选避免弹窗消失
            let first_key = &req.raw[..1];
            let first_ids = pinyin.collect_tail_syllable_ids(&active_scheme, first_key);
            for sid in first_ids.into_iter().take(10) {
                for e in lex.single_chars(sid, 4) {
                    if seen.insert(e.text.to_owned()) {
                        out.candidates.push(ComposedCandidate {
                            text: e.text.to_owned(),
                            comment: String::new(),
                            preedit: first_key.to_owned(),
                            start: req.seg_start,
                            end: req.seg_start + 1,
                            source: "otoha_lex".into(),
                            underline_bytes: 0,
                        });
                    }
                    if out.candidates.len() >= 24 {
                        break;
                    }
                }
                if out.candidates.len() >= 24 {
                    break;
                }
            }
        }
        // 终极防空窗兜底（如全拼单键 `i`/`u`/`v` 或紫光单键 `e`/`v`），保证候选栏始终稳定呈现
        if out.candidates.is_empty() {
            out.candidates.push(ComposedCandidate {
                text: req.raw.clone(),
                comment: String::new(),
                preedit: req.raw.clone(),
                start: req.seg_start,
                end: req.seg_start + req.raw.len(),
                source: "otoha_lex".into(),
                underline_bytes: 0,
            });
        }
        apply_s2t_if_enabled(&mut out.candidates, cfg, lex);
        out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
        return out;
    }

    let session = sessions.entry(req.session).or_default();
    let target_end = req.seg_start + req.raw.len();

    // 4. 单音节完整输入：直接走常驻词库单字表 + 短语/工具/Emoji，不触发神经解码
    if !parsed.partial && parsed.paths[0].len() < 2 {
        let mut seen = HashSet::new();
        for c in user_head {
            if seen.insert(c.text.clone()) {
                out.candidates.push(c);
            }
        }
        append_classic_candidates(&mut out.candidates, &mut seen, &parsed.paths[0], req.seg_start, cfg, lex);
        for tc in tool_cands.drain(..) {
            if seen.insert(tc.text.clone()) {
                out.candidates.push(ComposedCandidate {
                    text: tc.text,
                    comment: tc.comment,
                    preedit: tc.preedit,
                    start: 0,
                    end: req.raw.len(),
                    source: "otoha_tool".into(),
                    underline_bytes: 0,
                });
            }
        }
        if out.candidates.is_empty() {
            out.candidates.push(ComposedCandidate {
                text: req.raw.clone(),
                comment: String::new(),
                preedit: req.raw.clone(),
                start: req.seg_start,
                end: target_end,
                source: "otoha_lex".into(),
                underline_bytes: 0,
            });
        }
        apply_s2t_if_enabled(&mut out.candidates, cfg, lex);
        out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
        return out;
    }

    // 5. 未完音节尾段路径：
    //    - 前缀满 2 音节时优先复用会话/LRU 已缓存神经整句前缀 + 经典词库尾字续写；
    //    - 前缀为 1 音节时（如双拼第 3 键 `jbt` 或全拼 `nih`/`wom`）直接匹配高频二字词 + 首音节单字；
    //    全程不触发 ONNX 推理，彻底避免少字声母敲击时候选栏闪烁消失。
    if parsed.partial {
        out.is_partial = true;
        let prefix_len = parsed.partial_end.saturating_sub(req.seg_start);
        let seg_prefix_raw = &req.raw[..prefix_len.min(req.raw.len())];
        let tail_raw = &req.raw[prefix_len.min(req.raw.len())..];

        let mut seen = HashSet::new();
        for c in user_head {
            if seen.insert(c.text.clone()) {
                out.candidates.push(c);
            }
        }

        let fuzzy_mask = fuzzy_config_mask(cfg);
        let tail_ids = if cfg.partial_completion_enabled && !tail_raw.is_empty() {
            pinyin.collect_tail_syllable_ids(&active_scheme, tail_raw)
        } else {
            Vec::new()
        };

        if parsed.paths[0].len() == 1 {
            // 单音节 + 未完声母：全拼走 OLEX 倒排索引补全（支持模糊音），双拼走按尾音节高频二字词补全
            if !tail_ids.is_empty() {
                let syl0 = &parsed.paths[0][0];
                let pair_preedit = format!("{} {}", syl0.pinyin, tail_raw);
                if !pinyin.is_double_pinyin(&active_scheme) {
                    let toks = [syl0.pinyin.as_str(), tail_raw];
                    for m in lex.query_abbr_phrases(&toks, fuzzy_opt, 8) {
                        if seen.insert(m.text.to_owned()) {
                            out.candidates.push(ComposedCandidate {
                                text: m.text.to_owned(),
                                comment: String::new(),
                                preedit: pair_preedit.clone(),
                                start: req.seg_start,
                                end: target_end,
                                source: "otoha_lex".into(),
                                underline_bytes: 0,
                            });
                        }
                    }
                } else {
                    let mut pair_hits: Vec<(u32, String)> = Vec::new();
                    for &tid in tail_ids.iter().take(24) {
                        for pe in lex.query_phrases(&[syl0.lex_id, tid], 6) {
                            pair_hits.push((pe.weight, pe.text.to_owned()));
                        }
                    }
                    pair_hits.sort_by(|a, b| b.0.cmp(&a.0));
                    let mut added = 0usize;
                    for (_, text) in pair_hits {
                        if seen.insert(text.clone()) {
                            out.candidates.push(ComposedCandidate {
                                text,
                                comment: String::new(),
                                preedit: pair_preedit.clone(),
                                start: req.seg_start,
                                end: target_end,
                                source: "otoha_lex".into(),
                                underline_bytes: 0,
                            });
                            added += 1;
                            if added >= 6 {
                                break;
                            }
                        }
                    }
                }
            }
        } else {
            // 多音节 + 未完尾段：依次查找会话精确缓存 -> LRU 缓存 -> 会话最长前缀缓存
            let neural_cached: Option<(Vec<Hypothesis>, Vec<Vec<ParsedSyllable>>, usize, bool)> =
                if let Some(cached) = session.find_complete_exact(req.seg_start, seg_prefix_raw, &active_scheme) {
                    Some((cached.hypotheses.clone(), cached.paths.clone(), parsed.partial_end, true))
                } else if !private && cfg.enabled {
                    let py_vec: Vec<String> = parsed.paths[0].iter().map(|s| s.pinyin.clone()).collect();
                    if let Some(hit) = lru.get(fuzzy_mask, &py_vec, None) {
                        Some((hit, parsed.paths.clone(), parsed.partial_end, true))
                    } else if let Some(fb) =
                        session.find_complete_longest_prefix(req.seg_start, seg_prefix_raw, &active_scheme)
                    {
                        let fb_end = req.seg_start + fb.seg_raw.len();
                        Some((fb.hypotheses.clone(), fb.paths.clone(), fb_end, false))
                    } else {
                        None
                    }
                } else {
                    None
                };

            let mut cached_items: Vec<ComposedCandidate> = Vec::new();
            if let Some((hyps, paths, end_pos, exact_prefix)) = neural_cached {
                let (mut items, _, _, _) = rank_neural_candidates(
                    &hyps,
                    &paths,
                    lex,
                    req.seg_start,
                    end_pos,
                    true,
                    cfg,
                    0,
                    false,
                );
                if exact_prefix && !items.is_empty() && !tail_ids.is_empty() {
                    let prev_ids: Vec<u16> = paths[0].iter().map(|s| s.lex_id).collect();
                    if let Some(m) = lex.complete_tail_char(&prev_ids, &items[0].text, &tail_ids) {
                        let neural_bytes = items[0].text.len();
                        items[0].text.push_str(&m.ch);
                        items[0].end = target_end;
                        items[0].underline_bytes = neural_bytes;
                        if !items[0].preedit.is_empty() {
                            items[0].preedit.push(' ');
                        }
                        items[0].preedit.push_str(tail_raw);
                    }
                }
                cached_items = items;
            }

            // 全拼 2–3 音节 + 1 未完尾段（如 `buhaoyis`、`zhongguor`）：直接通过 OLEX 声母倒排表补全 3–4 字词，
            // 既覆盖无缓存冷启动，也在已命中神经续写时补充同前缀词条
            let mut partial_abbr_cands: Vec<ComposedCandidate> = Vec::new();
            if !pinyin.is_double_pinyin(&active_scheme)
                && !parsed.restored
                && parsed.paths[0].len() <= 3
                && !tail_raw.is_empty()
                && cfg.partial_completion_enabled
            {
                let mut toks: Vec<&str> = parsed.paths[0].iter().map(|s| s.pinyin.as_str()).collect();
                toks.push(tail_raw);
                let mut base_pre = toks.join(" ");
                if base_pre.is_empty() {
                    base_pre = req.raw.clone();
                }
                for m in lex.query_abbr_phrases(&toks, fuzzy_opt, 8) {
                    partial_abbr_cands.push(ComposedCandidate {
                        text: m.text.to_owned(),
                        comment: String::new(),
                        preedit: base_pre.clone(),
                        start: req.seg_start,
                        end: target_end,
                        source: "otoha_lex".into(),
                        underline_bytes: 0,
                    });
                }
            }

            for item in cached_items {
                if seen.insert(item.text.clone()) {
                    out.candidates.push(item);
                }
            }
            for item in partial_abbr_cands {
                if seen.insert(item.text.clone()) {
                    out.candidates.push(item);
                }
            }
        }

        append_classic_candidates(&mut out.candidates, &mut seen, &parsed.paths[0], req.seg_start, cfg, lex);
        for tc in tool_cands.drain(..) {
            if seen.insert(tc.text.clone()) {
                out.candidates.push(ComposedCandidate {
                    text: tc.text,
                    comment: tc.comment,
                    preedit: tc.preedit,
                    start: 0,
                    end: req.raw.len(),
                    source: "otoha_tool".into(),
                    underline_bytes: 0,
                });
            }
        }
        if out.candidates.is_empty() {
            out.candidates.push(ComposedCandidate {
                text: req.raw.clone(),
                comment: String::new(),
                preedit: req.raw.clone(),
                start: req.seg_start,
                end: target_end,
                source: "otoha_lex".into(),
                underline_bytes: 0,
            });
        }
        apply_s2t_if_enabled(&mut out.candidates, cfg, lex);
        out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
        return out;
    }

    // 6. 完整多音节神经推理路径（含 Tab 轮换零推理快路径、前缀续写切片、多路径合并与模糊音掩码）
    let parsed_restored = parsed.restored;
    let parsed_raw_tokens = parsed.raw_tokens;
    let parsed_prior_deltas = parsed.path_prior_deltas;
    let active_paths = parsed.paths;
    let fuzzy_mask = fuzzy_config_mask(cfg);

    // 若为纯 Tab 轮换或停手亮 `⇥` 提示刷新，直接命中会话内完整缓存而不触碰 ONNX
    let cached_exact_hyps: Option<Vec<Hypothesis>> = if req.cycle_index > 0 || req.allow_hint {
        session
            .find_complete_exact(req.seg_start, &req.raw, &active_scheme)
            .map(|e| e.hypotheses.clone())
    } else {
        None
    };

    let mut predict_path = |syls: &[ParsedSyllable],
                            prefix: Option<&str>,
                            budget: Duration,
                            ran_neural: &mut bool,
                            all_hit: &mut bool,
                            steps_total: &mut u64,
                            steps_pruned: &mut u64|
     -> anyhow::Result<Vec<Hypothesis>> {
        let py_vec: Vec<String> = syls.iter().map(|s| s.pinyin.clone()).collect();
        *ran_neural = true;
        if !private
            && let Some(hit) = lru.get(fuzzy_mask, &py_vec, prefix)
        {
            return Ok(hit);
        }
        *all_hit = false;
        let fuzzy_alts: Option<Vec<Vec<String>>> = if cfg.fuzzy_pinyin.is_active() {
            Some(
                py_vec
                    .iter()
                    .map(|s| expand_fuzzy_syllables(s, &cfg.fuzzy_pinyin, lex))
                    .collect(),
            )
        } else {
            None
        };
        let res = model.predict_with_options(
            &py_vec,
            fuzzy_alts.as_deref(),
            prefix,
            || is_cancelled() || received_at.elapsed() > budget,
        )?;
        *steps_total += res.beam_steps_total;
        *steps_pruned += res.beam_steps_pruned;
        if !private && !is_cancelled() {
            lru.insert((fuzzy_mask, py_vec, prefix.map(ToOwned::to_owned)), res.hypotheses.clone());
        }
        Ok(res.hypotheses)
    };

    let mut apply_hyps: Vec<Hypothesis> = Vec::new();
    let continuing = req.seg_start > 0
        && !req.confirmed.is_empty()
        && !session.full_raw.is_empty()
        && req.full_raw == session.full_raw
        && session.full_scheme == active_scheme;

    if let Some(hit) = cached_exact_hyps {
        apply_hyps = hit;
    } else if !cfg.enabled || private {
        // 神经暂停或隐私态：跳过神经推理，仅保留词库候选
    } else if continuing {
        let rem_lens: Vec<usize> = active_paths.iter().map(Vec::len).collect();
        let mut rem = slice_suffix_hypotheses(&session.full_hypotheses, &req.confirmed, &rem_lens);
        if rem.len() < 2 {
            let all_parsed = pinyin.parse_with_tail(
                &active_scheme,
                &req.full_raw,
                0,
                cfg.max_segmentation_paths,
                1,
                cfg.abbr_pinyin_enabled,
                fuzzy_opt,
                lex,
            );
            let all_paths = if !all_parsed.partial {
                all_parsed.paths
            } else {
                Vec::new()
            };
            let conf_chars = req.confirmed.chars().count();
            if let Some(ap0) = all_paths.first()
                && conf_chars + active_paths[0].len() == ap0.len()
            {
                let valid_all: Vec<&Vec<ParsedSyllable>> = all_paths
                    .iter()
                    .filter(|ap| ap.len() > conf_chars && ap.len() <= 64)
                    .collect();
                if let Some(first_all) = valid_all.first()
                    && let Ok(full_h) = predict_path(
                        first_all,
                        Some(&req.confirmed),
                        Duration::from_millis(120),
                        &mut out.ran_neural,
                        &mut out.all_cache_hit,
                        &mut out.beam_steps_total,
                        &mut out.beam_steps_pruned,
                    )
                {
                    let expected_rem: Vec<usize> =
                        valid_all.iter().map(|ap| ap.len() - conf_chars).collect();
                    let sliced = slice_suffix_hypotheses(&full_h, &req.confirmed, &expected_rem);
                    if !sliced.is_empty() {
                        session.full_hypotheses = full_h;
                        rem = sliced;
                    }
                }
            }
            if rem.is_empty()
                && let Ok(fresh) = predict_path(
                    &active_paths[0],
                    None,
                    Duration::from_millis(120),
                    &mut out.ran_neural,
                    &mut out.all_cache_hit,
                    &mut out.beam_steps_total,
                    &mut out.beam_steps_pruned,
                )
            {
                rem = fresh;
            }
        }
        apply_hyps = rem;
    } else {
        // 标准整句多路径推理
        let p0_t0 = Instant::now();
        if let Ok(primary) = predict_path(
            &active_paths[0],
            None,
            Duration::from_millis(120),
            &mut out.ran_neural,
            &mut out.all_cache_hit,
            &mut out.beam_steps_total,
            &mut out.beam_steps_pruned,
        ) {
            let primary_ms = p0_t0.elapsed();
            let max_extra = cfg.max_segmentation_paths.saturating_sub(1);
            if active_paths.len() > 1 && max_extra > 0 {
                let primary_len = active_paths[0].len();
                let primary_score = primary.first().map(|h| h.score).unwrap_or(-100.0);
                let mut merged_paths = vec![(0usize, primary_len, primary)];
                let alt_budget = Duration::from_millis(35);
                for (idx, alt) in active_paths.iter().skip(1).take(max_extra).enumerate() {
                    if alt.len() > primary_len && primary_score >= MULTIPATH_PRIMARY_SCORE_THRESHOLD {
                        continue;
                    }
                    let elapsed = received_at.elapsed();
                    if is_cancelled()
                        || elapsed >= alt_budget
                        || elapsed.saturating_add(primary_ms) > alt_budget
                    {
                        break;
                    }
                    out.ran_multipath = true;
                    if let Ok(mut ah) = predict_path(
                        alt,
                        None,
                        alt_budget,
                        &mut out.ran_neural,
                        &mut out.all_cache_hit,
                        &mut out.beam_steps_total,
                        &mut out.beam_steps_pruned,
                    ) {
                        // 简码/混拼多路径合并时引入阶段一词图对数先验差（贝叶斯联合打分）：
                        // - 2–3 字短词缺少句内语境，较高先验权重防止低熵罕见音节凭条件概率反超高频词（如 我们/文明）；
                        // - 4 字及以上长句保留更温和的先验权重，让神经整句语义优先纠正局部词图误切（如 我今天去 vs 为今天去）
                        if parsed_restored {
                            let (prior_w, alt_margin) = if primary_len <= 3 {
                                (0.7f32, 0.5f32)
                            } else {
                                (0.45f32, 0.15f32)
                            };
                            let delta = parsed_prior_deltas.get(idx + 1).copied().unwrap_or(0.0).min(0.0);
                            let prior_adj = prior_w * delta - alt_margin;
                            for h in &mut ah {
                                h.score += prior_adj;
                            }
                        }
                        merged_paths.push((idx + 1, alt.len(), ah));
                    }
                }
                if merged_paths.len() == 1 {
                    apply_hyps = merged_paths.pop().unwrap().2;
                } else {
                    let keep = model.beam_width() + active_paths.len() - 1;
                    apply_hyps = merge_multi_path_hypotheses(merged_paths, keep);
                }
            } else {
                apply_hyps = primary;
            }
        }
    }

    // 若偶发超时无结果，温和回退到本句最长已缓存前缀，避免候选栏下划线突然闪烁消失
    let mut final_paths = active_paths.clone();
    let mut final_end = target_end;
    let mut fallback_partial = false;
    if apply_hyps.is_empty() && cfg.enabled && !private && !continuing {
        if let Some(fb) = session.find_complete_longest_prefix(req.seg_start, &req.raw, &active_scheme) {
            apply_hyps = fb.hypotheses.clone();
            final_paths = fb.paths.clone();
            final_end = req.seg_start + fb.seg_raw.len();
            fallback_partial = true;
        }
    } else if !apply_hyps.is_empty() && !private {
        session.record_complete(
            req.seg_start,
            &req.raw,
            &active_scheme,
            active_paths.clone(),
            apply_hyps.clone(),
        );
        if req.seg_start == 0 {
            session.full_raw = req.raw.clone();
            session.full_scheme = active_scheme.clone();
            session.full_hypotheses = apply_hyps.clone();
        }
    }

    let mut seen = HashSet::new();
    for c in user_head {
        if seen.insert(c.text.clone()) {
            out.candidates.push(c);
        }
    }

    if !apply_hyps.is_empty() {
        let (neural_items, scount, hint_ok, margin) = rank_neural_candidates(
            &apply_hyps,
            &final_paths,
            lex,
            req.seg_start,
            final_end,
            fallback_partial,
            cfg,
            req.cycle_index,
            req.allow_hint,
        );
        out.sentence_count = scount;
        out.hint_eligible = hint_ok;
        out.top1_margin = margin;
        out.is_partial = fallback_partial;

        // 对常规完整输入的短词（<= 4 字）若开启 Emoji 且命中映射，紧随首选整句附带轻量 Emoji 候选；
        // 简码/混拼多义还音短词优先把首屏位置留给高频词条，避免 Emoji 挤占候选槽
        let mut emoji_cands = Vec::new();
        if cfg.tools_enabled.emoji
            && !fallback_partial
            && !parsed_restored
            && req.cycle_index == 0
            && let Some(first) = neural_items.first()
            && first.text.chars().count() <= 4
        {
            for em in lex.lookup_emoji(&first.text).into_iter().take(2) {
                emoji_cands.push(ComposedCandidate {
                    text: em.to_owned(),
                    comment: first.text.clone(),
                    preedit: first.preedit.clone(),
                    start: first.start,
                    end: first.end,
                    source: "otoha_emoji".into(),
                    underline_bytes: 0,
                });
            }
        }

        // 若为 2–4 段简码/混拼还音短词，先输出神经整句候选，紧随融合 OLEX 倒排直查高频词，
        // 再输出其余前缀词/单字，确保如 `shj`/`nh` 的高频词组集中在首屏
        let inject_abbr_phrases =
            parsed_restored && (2..=4).contains(&parsed_raw_tokens.len()) && !fallback_partial;
        let mut deferred_words: Vec<ComposedCandidate> = Vec::new();

        for (idx, item) in neural_items.into_iter().enumerate() {
            if inject_abbr_phrases && item.source == "otoha_word" {
                deferred_words.push(item);
                continue;
            }
            if seen.insert(item.text.clone()) {
                out.candidates.push(item);
            }
            if idx == 0 {
                for ec in emoji_cands.drain(..) {
                    if seen.insert(ec.text.clone()) {
                        out.candidates.push(ec);
                    }
                }
            }
        }

        if inject_abbr_phrases {
            let tok_refs: Vec<&str> = parsed_raw_tokens.iter().map(String::as_str).collect();
            for m in lex.query_abbr_phrases(&tok_refs, fuzzy_opt, 10) {
                if seen.insert(m.text.to_owned()) {
                    let mut pre = String::new();
                    for (i, &sid) in m.syl_ids[..m.syl_len].iter().enumerate() {
                        if i > 0 {
                            pre.push(' ');
                        }
                        pre.push_str(lex.syllable_str(sid));
                    }
                    out.candidates.push(ComposedCandidate {
                        text: m.text.to_owned(),
                        comment: String::new(),
                        preedit: pre,
                        start: req.seg_start,
                        end: target_end,
                        source: "otoha_lex".into(),
                        underline_bytes: 0,
                    });
                }
            }
            for item in deferred_words {
                if seen.insert(item.text.clone()) {
                    out.candidates.push(item);
                }
            }
        }
    } else if parsed_restored && (2..=4).contains(&parsed_raw_tokens.len()) && !fallback_partial {
        // 神经暂停或隐私态下，2–4 段简拼仍可通过 OLEX 倒排表直接产出高频短词
        let tok_refs: Vec<&str> = parsed_raw_tokens.iter().map(String::as_str).collect();
        for m in lex.query_abbr_phrases(&tok_refs, fuzzy_opt, 10) {
            if seen.insert(m.text.to_owned()) {
                let mut pre = String::new();
                for (i, &sid) in m.syl_ids[..m.syl_len].iter().enumerate() {
                    if i > 0 {
                        pre.push(' ');
                    }
                    pre.push_str(lex.syllable_str(sid));
                }
                out.candidates.push(ComposedCandidate {
                    text: m.text.to_owned(),
                    comment: String::new(),
                    preedit: pre,
                    start: req.seg_start,
                    end: target_end,
                    source: "otoha_lex".into(),
                    underline_bytes: 0,
                });
            }
        }
    }

    // 补充工具触发候选（如 date/time/rq/sj/uuid）
    for tc in tool_cands.drain(..) {
        if seen.insert(tc.text.clone()) {
            out.candidates.push(ComposedCandidate {
                text: tc.text,
                comment: tc.comment,
                preedit: tc.preedit,
                start: 0,
                end: req.raw.len(),
                source: "otoha_tool".into(),
                underline_bytes: 0,
            });
        }
    }

    // 追加经典词库词条与单字（供翻页与局部选字）
    append_classic_candidates(&mut out.candidates, &mut seen, &final_paths[0], req.seg_start, cfg, lex);
    if out.candidates.is_empty() {
        out.candidates.push(ComposedCandidate {
            text: req.raw.clone(),
            comment: String::new(),
            preedit: req.raw.clone(),
            start: req.seg_start,
            end: target_end,
            source: "otoha_lex".into(),
            underline_bytes: 0,
        });
    }
    apply_s2t_if_enabled(&mut out.candidates, cfg, lex);
    out.compute_ms = start.elapsed().as_secs_f64() * 1000.0;
    out
}
