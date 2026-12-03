//! 全拼简码/混拼 DAG 分段与 Viterbi 词图还音路径搜索。
//!
//! 许可证：GPL-3.0-or-later

use super::{ParsedSyllable, PinyinEngine};
use crate::{engine::lexicon::Lexicon, storage::config::FuzzyPinyinConfig};
use std::collections::HashSet;

#[derive(Debug, Clone)]
struct AbbrToken {
    text: String,
    start: usize,
    end: usize,
    is_full: bool,
}


type RestoredPaths = (Vec<Vec<ParsedSyllable>>, Vec<String>, Vec<f32>);

impl PinyinEngine {
    /// 将纯声母简拼串拆分为 2..=4 个有效拼音前缀段（优先匹配 `zh`/`ch`/`sh`）。
    pub fn split_initial_tokens(&self, raw: &str) -> Option<Vec<(usize, usize)>> {
        if !raw.is_ascii() {
            return None;
        }
        let bytes = raw.as_bytes();
        if bytes.len() < 2 || bytes.len() > 12 {
            return None;
        }
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos < bytes.len() {
            if bytes[pos] == b'\'' {
                pos += 1;
                continue;
            }
            if out.len() >= 4 {
                return None;
            }
            let two_ok = pos + 2 <= bytes.len()
                && matches!(&raw[pos..pos + 2], "zh" | "ch" | "sh")
                && self.full_prefix_completions.contains_key(&raw[pos..pos + 2]);
            if two_ok {
                out.push((pos, pos + 2));
                pos += 2;
                continue;
            }
            let one = &raw[pos..pos + 1];
            if self.full_prefix_completions.contains_key(one) {
                out.push((pos, pos + 1));
                pos += 1;
                continue;
            }
            return None;
        }
        if out.len() >= 2 { Some(out) } else { None }
    }

    /// 查找全拼输入串最长的有效单音节前缀字节长度（用于多声母兜底单字展示）。
    pub fn longest_full_prefix_len(&self, raw: &str) -> usize {
        let max_len = raw.len().min(5);
        for len in (1..=max_len).rev() {
            if raw.is_char_boundary(len) && self.full_prefix_completions.contains_key(&raw[..len]) {
                return len;
            }
        }
        0
    }

    /// 全拼简码/混拼字符级带权 DAG 切分，返回代价最优的 Top-K Token 序列。
    ///
    /// 边权设计（越低越优先）：
    /// - 完整音节（长度 >= 2）：10；单字母零声母 `a/e/o`：15
    /// - 非完整合法前缀（长度 2..=5，如 `tia`/`zhon`）：16
    /// - 翘舌双字母声母 `zh/ch/sh`：18
    /// - 其余单字母声母：22
    fn tokenize_abbr_dag(
        &self,
        raw: &str,
        base: usize,
        k_best: usize,
    ) -> Vec<(i32, Vec<AbbrToken>)> {
        let bytes = raw.as_bytes();
        let n = bytes.len();
        if n == 0 || n > 128 || !bytes.iter().all(|&b| b.is_ascii_lowercase() || b == b'\'') {
            return Vec::new();
        }
        let mut dp: Vec<Vec<(i32, Vec<AbbrToken>)>> = vec![Vec::new(); n + 1];
        dp[n] = vec![(0, Vec::new())];
        let dp_cap = (k_best * 2).max(8);

        for pos in (0..n).rev() {
            if bytes[pos] == b'\'' {
                dp[pos] = dp[pos + 1].clone();
                continue;
            }
            let max_end = (pos + 6).min(n);
            let mut cands: Vec<(i32, Vec<AbbrToken>)> = Vec::new();

            for end in (pos + 1..=max_end).rev() {
                let seg = &raw[pos..end];
                if seg.contains('\'') || dp[end].is_empty() {
                    continue;
                }
                let seg_len = end - pos;
                let (cost, is_full) = if self.full_syl_to_id.contains_key(seg) {
                    (if seg_len >= 2 { 10 } else { 15 }, true)
                } else if matches!(seg, "zh" | "ch" | "sh")
                    && self.full_prefix_completions.contains_key(seg)
                {
                    (18, false)
                } else if (2..=5).contains(&seg_len)
                    && self.full_prefix_completions.contains_key(seg)
                {
                    (16, false)
                } else if seg_len == 1 && self.full_prefix_completions.contains_key(seg) {
                    (22, false)
                } else {
                    continue;
                };

                let tok = AbbrToken {
                    text: seg.to_owned(),
                    start: pos + base,
                    end: end + base,
                    is_full,
                };
                for (suf_cost, suf_toks) in &dp[end] {
                    if suf_toks.len() + 1 > 64 {
                        continue;
                    }
                    let mut seq = Vec::with_capacity(suf_toks.len() + 1);
                    seq.push(tok.clone());
                    seq.extend_from_slice(suf_toks);
                    cands.push((cost + *suf_cost, seq));
                }
            }

            if cands.is_empty() {
                continue;
            }
            cands.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.len().cmp(&b.1.len())));
            let min_cost = cands[0].0;
            let mut kept = Vec::with_capacity(dp_cap);
            let mut seen: HashSet<String> = HashSet::new();
            for (c, seq) in cands {
                if c > min_cost + 30 {
                    break;
                }
                let sig = abbr_tokens_signature(&seq);
                if seen.insert(sig) {
                    kept.push((c, seq));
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
        let min_cost = dp[0][0].0;
        dp[0]
            .iter()
            .filter(|(c, _)| *c <= min_cost + 30)
            .take(k_best)
            .cloned()
            .collect()
    }

    /// 基于 OLEX 声母倒排索引与归一化负对数概率 Viterbi 将简码/混拼还原为 Top-K 完整音节路径。
    pub(super) fn restore_full_pinyin_paths(
        &self,
        raw: &str,
        base: usize,
        max_paths: usize,
        fuzzy: Option<&FuzzyPinyinConfig>,
        lex: &Lexicon,
    ) -> Option<RestoredPaths> {
        let token_seqs = self.tokenize_abbr_dag(raw, base, 4);
        if token_seqs.is_empty() {
            return None;
        }

        const NODE_BEAM: usize = 8;
        let log_z_single = lex.log_z_single();
        let log_z_phrase = lex.log_z_phrase();

        struct RestoredCand {
            score: f64,
            path: Vec<ParsedSyllable>,
            raw_tokens: Vec<String>,
        }
        let mut all_cands: Vec<RestoredCand> = Vec::new();

        for (tok_cost, tokens) in token_seqs {
            let l = tokens.len();
            if !(2..=64).contains(&l) {
                continue;
            }
            // 每个状态记录 (累计负对数概率分, 是否至少命中 1 条词组或完整音节锚点, 已还原音节路径)
            let mut dp: Vec<Vec<(f64, bool, Vec<ParsedSyllable>)>> = vec![Vec::new(); l + 1];
            dp[0].push((0.0, false, Vec::new()));

            for i in 0..l {
                if dp[i].is_empty() {
                    continue;
                }
                prune_viterbi_states(&mut dp[i], NODE_BEAM);
                let states = dp[i].clone();

                // 1. 2–4 Token 词组还音边
                let max_span = 4.min(l - i);
                for span in 2..=max_span {
                    let mut sub: [(&str, bool); 4] = [("", false); 4];
                    for k in 0..span {
                        sub[k] = (tokens[i + k].text.as_str(), tokens[i + k].is_full);
                    }
                    let allow_last_expand = i + span == l;
                    let groups = lex.query_abbr_syllable_groups(
                        &sub[..span],
                        allow_last_expand,
                        fuzzy,
                        8,
                    );
                    for g in groups {
                        let edge_score = (g.max_weight.max(1) as f64).ln()
                            - log_z_phrase
                            - 2.5 * (g.full_expanded_count as f64);
                        let mut seg_syls = Vec::with_capacity(span);
                        for k in 0..span {
                            let lex_id = g.syl_ids[k];
                            seg_syls.push(ParsedSyllable {
                                pinyin: lex.syllable_str(lex_id).to_owned(),
                                lex_id,
                                start: tokens[i + k].start,
                                end: tokens[i + k].end,
                            });
                        }
                        for (st_score, _, st_path) in &states {
                            let mut next_path = Vec::with_capacity(st_path.len() + span);
                            next_path.extend_from_slice(st_path);
                            next_path.extend_from_slice(&seg_syls);
                            dp[i + span].push((st_score + edge_score, true, next_path));
                        }
                    }
                }

                // 2. 单 Token 完整音节锚点边（长度 >= 2）或单 Token 孤立声母/前缀兜底边
                let tok = &tokens[i];
                if tok.is_full && tok.text.len() >= 2 {
                    if let Some(&lex_id) = self.full_syl_to_id.get(&tok.text) {
                        let w = lex.top_single_weight(lex_id).max(1) as f64;
                        let edge_score = w.ln() - log_z_single - 2.0;
                        let syl = ParsedSyllable {
                            pinyin: lex.syllable_str(lex_id).to_owned(),
                            lex_id,
                            start: tok.start,
                            end: tok.end,
                        };
                        for (st_score, _, st_path) in &states {
                            let mut next_path = Vec::with_capacity(st_path.len() + 1);
                            next_path.extend_from_slice(st_path);
                            next_path.push(syl.clone());
                            dp[i + 1].push((st_score + edge_score, true, next_path));
                        }
                    }
                } else if let Some(cands) = self.full_prefix_completions.get(&tok.text) {
                    for &lex_id in cands.iter().take(3) {
                        let w = lex.top_single_weight(lex_id).max(1) as f64;
                        let edge_score = w.ln() - log_z_single - 5.5;
                        let syl = ParsedSyllable {
                            pinyin: lex.syllable_str(lex_id).to_owned(),
                            lex_id,
                            start: tok.start,
                            end: tok.end,
                        };
                        for (st_score, grounded, st_path) in &states {
                            let mut next_path = Vec::with_capacity(st_path.len() + 1);
                            next_path.extend_from_slice(st_path);
                            next_path.push(syl.clone());
                            dp[i + 1].push((st_score + edge_score, *grounded, next_path));
                        }
                    }
                }
            }

            if dp[l].is_empty() {
                continue;
            }
            prune_viterbi_states(&mut dp[l], NODE_BEAM);
            let raw_tok_strs: Vec<String> = tokens.into_iter().map(|t| t.text).collect();
            for (st_score, grounded, path) in dp[l].drain(..) {
                if !grounded || path.len() < 2 {
                    continue;
                }
                all_cands.push(RestoredCand {
                    score: st_score - 0.08 * (tok_cost as f64),
                    path,
                    raw_tokens: raw_tok_strs.clone(),
                });
            }
        }

        if all_cands.is_empty() {
            return None;
        }
        all_cands.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));

        let mut paths = Vec::with_capacity(max_paths);
        let mut prior_deltas = Vec::with_capacity(max_paths);
        let mut seen: HashSet<String> = HashSet::new();
        let mut primary_tokens: Vec<String> = Vec::new();
        let mut top_prior = 0.0f64;
        for c in all_cands {
            let sig = path_signature(&c.path);
            if seen.insert(sig) {
                if paths.is_empty() {
                    primary_tokens = c.raw_tokens;
                    top_prior = c.score;
                    prior_deltas.push(0.0);
                } else {
                    prior_deltas.push((c.score - top_prior).min(0.0) as f32);
                }
                paths.push(c.path);
                if paths.len() >= max_paths {
                    break;
                }
            }
        }
        if paths.is_empty() {
            None
        } else {
            Some((paths, primary_tokens, prior_deltas))
        }
    }

}

fn abbr_tokens_signature(seq: &[AbbrToken]) -> String {
    let mut sig = String::new();
    for (i, t) in seq.iter().enumerate() {
        if i > 0 {
            sig.push('|');
        }
        sig.push_str(&t.text);
    }
    sig
}

fn prune_viterbi_states(states: &mut Vec<(f64, bool, Vec<ParsedSyllable>)>, cap: usize) {
    states.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    let mut seen: HashSet<String> = HashSet::new();
    let mut kept = Vec::with_capacity(cap.min(states.len()));
    for st in states.drain(..) {
        let sig = path_signature(&st.2);
        if seen.insert(sig) {
            kept.push(st);
            if kept.len() >= cap {
                break;
            }
        }
    }
    *states = kept;
}

pub(super) trait EmptyHelper {
    fn empty_or_none(&self) -> bool;
}
impl EmptyHelper for Vec<Vec<ParsedSyllable>> {
    fn empty_or_none(&self) -> bool {
        self.is_empty() || self[0].is_empty()
    }
}

/// 计算路径的唯一拼音签名。
pub fn path_signature(path: &[ParsedSyllable]) -> String {
    let mut sig = String::new();
    for (i, p) in path.iter().enumerate() {
        if i > 0 {
            sig.push('\'');
        }
        sig.push_str(&p.pinyin);
    }
    sig
}

/// 若 `alt` 恰好是将 `base` 第 `k` 个音节拆分成两个音节所得，返回 `Some(k)`。
pub fn find_single_split_index(
    base: &[ParsedSyllable],
    alt: &[ParsedSyllable],
) -> Option<usize> {
    if alt.len() != base.len() + 1 {
        return None;
    }
    let mut k = 0usize;
    while k < base.len() && base[k].start == alt[k].start && base[k].end == alt[k].end {
        k += 1;
    }
    if k >= base.len() {
        return None;
    }
    if alt[k].start != base[k].start || alt[k + 1].end != base[k].end {
        return None;
    }
    for j in (k + 1)..base.len() {
        if base[j].start != alt[j + 1].start || base[j].end != alt[j + 1].end {
            return None;
        }
    }
    Some(k)
}

