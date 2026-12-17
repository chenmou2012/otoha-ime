//! OLEX 声母倒排索引（`PHRASE_ABBR_INDEX`）与简码/混拼匹配查询。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    ABBR_BUCKET_SCAN_LIMIT, ABBR_REC_SIZE, AbbrPhraseMatch, AbbrSyllableGroup, Lexicon,
    pack_abbr_key, read_u32, unpack_phrase_syllables,
};
use std::collections::HashMap;

impl Lexicon {
    #[inline]
    pub fn has_abbr_index_section(&self) -> bool {
        self.sec_abbr_idx.item_count > 0
    }

    #[inline]
    fn abbr_index_len(&self) -> usize {
        if self.sec_abbr_idx.item_count > 0 {
            self.sec_abbr_idx.item_count
        } else {
            self.fallback_abbr_idx.len()
        }
    }

    #[inline]
    fn abbr_record_at(&self, idx: usize) -> (u32, u32) {
        if self.sec_abbr_idx.item_count > 0 {
            let bytes = &self.data[..];
            let rec = self.sec_abbr_idx.offset + idx * ABBR_REC_SIZE;
            (read_u32(bytes, rec), read_u32(bytes, rec + 4))
        } else {
            self.fallback_abbr_idx[idx]
        }
    }

    fn abbr_lower_bound(&self, target: u32) -> usize {
        let mut lo = 0usize;
        let mut hi = self.abbr_index_len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.abbr_record_at(mid).0 < target {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// 计算声母倒排桶键。
    pub(super) fn abbr_bucket_key(tokens: &[&str]) -> Option<u32> {
        let n = tokens.len();
        if !(2..=4).contains(&n) {
            return None;
        }
        let mut cur = [0u8; 4];
        for (i, tok) in tokens.iter().enumerate() {
            let b0 = *tok.as_bytes().first()?;
            if !b0.is_ascii_lowercase() {
                return None;
            }
            cur[i] = b0;
        }
        pack_abbr_key(&cur[..n])
    }

    /// 简拼/混拼词条直查：返回按匹配精确度与词频排序的 2–4 字词候选（供直接展示与 Partial 补全）。
    pub fn query_abbr_phrases(&self, tokens: &[&str], limit: usize) -> Vec<AbbrPhraseMatch<'_>> {
        let n = tokens.len();
        if !(2..=4).contains(&n) || limit == 0 || self.abbr_index_len() == 0 {
            return Vec::new();
        }
        let mut full_flags = [false; 4];
        for (i, &tok) in tokens.iter().enumerate() {
            let norm = normalize_abbr_token(tok);
            full_flags[i] = norm.len() >= 2 && self.syllable_id(norm).is_some();
        }

        let Some(akey) = Self::abbr_bucket_key(tokens) else {
            return Vec::new();
        };
        let total_abbr = self.abbr_index_len();
        let mut hits: Vec<(usize, u32, AbbrPhraseMatch<'_>)> = Vec::with_capacity(limit.min(16));

        let mut idx = self.abbr_lower_bound(akey);
        let mut scanned = 0usize;
        while idx < total_abbr && scanned < ABBR_BUCKET_SCAN_LIMIT {
            let (k, phrase_idx) = self.abbr_record_at(idx);
            if k != akey {
                break;
            }
            scanned += 1;
            idx += 1;

            let (pkey, entry) = self.phrase_entry_at(phrase_idx as usize);
            if entry.text.is_empty() {
                continue;
            }
            let (sids, slen) = unpack_phrase_syllables(pkey);
            if slen != n {
                continue;
            }
            let mut ok = true;
            let mut expanded_cnt = 0usize;
            for pos in 0..n {
                let syl = self.syllable_str(sids[pos]);
                match token_matches_syllable(
                    tokens[pos],
                    full_flags[pos],
                    pos + 1 == n,
                    true,
                    syl,
                ) {
                    Some(was_exp) => {
                        if was_exp {
                            expanded_cnt += 1;
                        }
                    }
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                hits.push((
                    expanded_cnt,
                    entry.weight,
                    AbbrPhraseMatch {
                        text: entry.text,
                        weight: entry.weight,
                        syl_ids: sids,
                        syl_len: slen,
                    },
                ));
                if hits.iter().filter(|h| h.0 == 0).count() >= limit * 2 {
                    break;
                }
            }
        }

        hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
        let mut out = Vec::with_capacity(limit.min(hits.len()));
        for (_, _, m) in hits {
            if !out.iter().any(|x: &AbbrPhraseMatch<'_>| x.text == m.text) {
                out.push(m);
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }

    /// 简拼/混拼音节组聚合查询：按完整音节序列去重并返回最高权重（用于词图还音边构造）。
    pub fn query_abbr_syllable_groups(
        &self,
        tokens: &[(&str, bool)],
        allow_last_full_expand: bool,
        limit: usize,
    ) -> Vec<AbbrSyllableGroup> {
        let n = tokens.len();
        if !(2..=4).contains(&n) || limit == 0 || self.abbr_index_len() == 0 {
            return Vec::new();
        }
        let mut raw_strs = [""; 4];
        for (i, &(tok, _)) in tokens.iter().enumerate() {
            raw_strs[i] = tok;
        }
        let Some(akey) = Self::abbr_bucket_key(&raw_strs[..n]) else {
            return Vec::new();
        };
        let total_abbr = self.abbr_index_len();
        let mut by_key: HashMap<u64, AbbrSyllableGroup> = HashMap::new();

        let mut idx = self.abbr_lower_bound(akey);
        let mut scanned = 0usize;
        while idx < total_abbr && scanned < ABBR_BUCKET_SCAN_LIMIT {
            let (k, phrase_idx) = self.abbr_record_at(idx);
            if k != akey {
                break;
            }
            scanned += 1;
            idx += 1;

            let (pkey, entry) = self.phrase_entry_at(phrase_idx as usize);
            let (sids, slen) = unpack_phrase_syllables(pkey);
            if slen != n {
                continue;
            }
            let mut ok = true;
            let mut expanded_cnt = 0usize;
            for pos in 0..n {
                let syl = self.syllable_str(sids[pos]);
                let (tok, is_full) = tokens[pos];
                match token_matches_syllable(
                    tok,
                    is_full,
                    pos + 1 == n,
                    allow_last_full_expand,
                    syl,
                ) {
                    Some(was_exp) => {
                        if was_exp {
                            expanded_cnt += 1;
                        }
                    }
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                continue;
            }
            by_key
                .entry(pkey)
                .and_modify(|g| {
                    if entry.weight > g.max_weight {
                        g.max_weight = entry.weight;
                    }
                    if expanded_cnt < g.full_expanded_count {
                        g.full_expanded_count = expanded_cnt;
                    }
                })
                .or_insert(AbbrSyllableGroup {
                    syl_ids: sids,
                    syl_len: slen,
                    max_weight: entry.weight,
                    full_expanded_count: expanded_cnt,
                });
        }

        let mut groups: Vec<AbbrSyllableGroup> = by_key.into_values().collect();
        groups.sort_unstable_by(|a, b| {
            a.full_expanded_count
                .cmp(&b.full_expanded_count)
                .then_with(|| b.max_weight.cmp(&a.max_weight))
        });
        groups.truncate(limit);
        groups
    }
}

#[inline]
pub(super) fn normalize_abbr_token(tok: &str) -> &str {
    match tok {
        "nue" => "nve",
        "lue" => "lve",
        _ => tok,
    }
}

/// 判断单个简码/混拼 Token 是否匹配词库音节；命中时返回 `Some(是否对完整音节执行了前缀扩展)`。
pub(super) fn token_matches_syllable(
    tok: &str,
    is_full: bool,
    is_last: bool,
    allow_last_full_expand: bool,
    syl: &str,
) -> Option<bool> {
    let norm = normalize_abbr_token(tok);
    if norm.is_empty() || syl.is_empty() {
        return None;
    }
    if syl == norm {
        return Some(false);
    }
    // 前缀匹配：仅对声母/残缺前缀段、单字母 `a/e/o` 或允许扩展的末尾段放行；
    // 非末尾完整全拼段严禁前缀越界扩展（例如杜绝 `jin -> jing`、`qu -> quan`）。
    let allow_prefix = !is_full || norm.len() == 1 || (is_last && allow_last_full_expand);
    if !allow_prefix {
        return None;
    }
    let was_expanded = is_full && norm.len() >= 2;
    if syl.starts_with(norm) {
        return Some(was_expanded);
    }
    None
}

