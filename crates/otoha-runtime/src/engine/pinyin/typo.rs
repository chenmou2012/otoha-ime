//! 全拼高频笔误 1-edit 容错回退（相邻字母换位与误连击重键去重）。
//!
//! 仅在标准全拼切分与单尾段未完切分均失败时触发，并强制要求修正跨度命中 OLEX 词库词组，
//! 保证零正常路径开销且绝不误抢全拼简码或双拼编码。
//!
//! 许可证：GPL-3.0-or-later

use super::{ParsedSyllable, PinyinEngine};
use crate::engine::lexicon::LexiconQueryEngine;

/// 触发 1-edit 笔误容错的最小与最大编码字节长度。
const MIN_TYPO_RAW_LEN: usize = 4;
const MAX_TYPO_RAW_LEN: usize = 48;
/// 容错路径允许的最大音节数（防止极长错误串产生大量试探）。
const MAX_TYPO_SYLLABLES: usize = 16;

impl PinyinEngine {
    /// 当标准全拼切分失败时，尝试单次相邻换位（如 `zhognwen -> zhongwen`、`shijain -> shijian`）
    /// 或单次误连击去重（如 `zhonngwen -> zhongwen`），返回词库得分最高的完整全拼路径。
    pub(super) fn try_typo_1edit_paths(
        &self,
        raw: &str,
        base: usize,
        max_paths: usize,
        query: LexiconQueryEngine<'_>,
    ) -> Option<Vec<Vec<ParsedSyllable>>> {
        let bytes = raw.as_bytes();
        let n = bytes.len();
        if !(MIN_TYPO_RAW_LEN..=MAX_TYPO_RAW_LEN).contains(&n)
            || !bytes.iter().all(|&b| b.is_ascii_lowercase())
        {
            return None;
        }

        let mut best: Option<(usize, f64, Vec<Vec<ParsedSyllable>>)> = None;
        let mut buf = bytes.to_vec();

        // 1. 相邻字母换位（保持字节长度不变，映射回原字节区间完全精确）
        for i in 0..n - 1 {
            if bytes[i] == bytes[i + 1] {
                continue;
            }
            buf.swap(i, i + 1);
            if let Ok(edited) = std::str::from_utf8(&buf) {
                let paths = self.parse_full_pinyin_paths(edited, base, max_paths, query);
                if let Some(score) = score_typo_candidate(&paths, base + i, base + i + 2, query) {
                    let syl_len = paths[0].len();
                    let better = match &best {
                        None => true,
                        Some((best_len, best_score, _)) => {
                            syl_len < *best_len || (syl_len == *best_len && score > *best_score)
                        }
                    };
                    if better {
                        best = Some((syl_len, score, paths));
                    }
                }
            }
            buf.swap(i, i + 1);
        }

        // 2. 误连击重复字母去重（如 `zhonngwen` -> `zhongwen`、`jintiann` -> `jintian`）
        let mut dedup_buf: Vec<u8> = Vec::with_capacity(n - 1);
        for i in 0..n - 1 {
            if bytes[i] != bytes[i + 1] {
                continue;
            }
            // 同组连续重复字母仅需尝试一次删除
            if i > 0 && bytes[i - 1] == bytes[i] {
                continue;
            }
            dedup_buf.clear();
            dedup_buf.extend_from_slice(&bytes[..i + 1]);
            dedup_buf.extend_from_slice(&bytes[i + 2..]);
            if let Ok(edited) = std::str::from_utf8(&dedup_buf) {
                let mut paths = self.parse_full_pinyin_paths(edited, 0, max_paths, query);
                if !paths.is_empty() {
                    // 将删去索引 `i + 1` 后的字节偏移精确还原到原始 `raw` 字节区间
                    let removed_idx = i + 1;
                    for path in &mut paths {
                        for syl in path.iter_mut() {
                            let orig_start = if syl.start >= removed_idx {
                                syl.start + 1
                            } else {
                                syl.start
                            };
                            let orig_end = if syl.end >= removed_idx {
                                syl.end + 1
                            } else {
                                syl.end
                            };
                            syl.start = base + orig_start;
                            syl.end = base + orig_end;
                        }
                    }
                    if let Some(score) =
                        score_typo_candidate(&paths, base + i, base + i + 2, query)
                    {
                        // 去重相比换位给予轻微先验折损，同音节数时优先相邻换位
                        let adjusted = score - 0.25;
                        let syl_len = paths[0].len();
                        let better = match &best {
                            None => true,
                            Some((best_len, best_score, _)) => {
                                syl_len < *best_len
                                    || (syl_len == *best_len && adjusted > *best_score)
                            }
                        };
                        if better {
                            best = Some((syl_len, adjusted, paths));
                        }
                    }
                }
            }
        }

        best.map(|(_, _, paths)| paths)
    }
}

/// 校验并打分 1-edit 容错候选：必须至少 2 音节、不超上限，且被编辑音节至少与相邻音节组成一条活跃词库词组。
fn score_typo_candidate(
    paths: &[Vec<ParsedSyllable>],
    edit_start: usize,
    edit_end: usize,
    query: LexiconQueryEngine<'_>,
) -> Option<f64> {
    let primary = paths.first()?;
    let n = primary.len();
    if !(2..=MAX_TYPO_SYLLABLES).contains(&n) {
        return None;
    }

    // 找到与编辑区间重叠的音节索引范围，要求其中至少一个音节与邻接音节命中活跃词库词组
    let mut touched_grounded = false;
    let mut score = 0.0f64;
    for (idx, syl) in primary.iter().enumerate() {
        let lp = query.top_single_log_prob(syl.lex_id).unwrap_or(-14.0);
        score += lp;
        let overlaps = syl.start < edit_end && syl.end > edit_start;
        if overlaps {
            if idx > 0 && query.has_any_phrase_2(primary[idx - 1].lex_id, syl.lex_id) {
                touched_grounded = true;
            }
            if idx + 1 < n && query.has_any_phrase_2(syl.lex_id, primary[idx + 1].lex_id) {
                touched_grounded = true;
            }
        }
    }
    if !touched_grounded {
        return None;
    }

    // 累加 2 音节词组对数频次，优先选择自然成词的纠错结果
    for pair in primary.windows(2) {
        if let Some(lp) = query.top_phrase_log_prob(&[pair[0].lex_id, pair[1].lex_id]) {
            score += (lp + 16.0).max(0.5) * 1.5;
        }
    }
    Some(score)
}
