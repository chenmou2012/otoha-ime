//! OLEX 声母倒排索引（`PHRASE_ABBR_INDEX`）与简码/混拼模糊匹配查询。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    ABBR_BUCKET_SCAN_LIMIT, ABBR_REC_SIZE, AbbrPhraseMatch, AbbrSyllableGroup, Lexicon,
    pack_abbr_key, read_u32, unpack_phrase_syllables,
};
use crate::storage::config::FuzzyPinyinConfig;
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

    /// 枚举在当前模糊音配置下需要查询的全部声母倒排桶键（常规关闭模糊音时仅 1 个桶）。
    fn collect_abbr_bucket_keys(
        tokens: &[&str],
        fuzzy: Option<&FuzzyPinyinConfig>,
    ) -> Vec<u32> {
        let n = tokens.len();
        if !(2..=4).contains(&n) {
            return Vec::new();
        }
        let mut choices: [([u8; 3], usize); 4] = [([0u8; 3], 0); 4];
        for (i, tok) in tokens.iter().enumerate() {
            let Some(&b0) = tok.as_bytes().first() else {
                return Vec::new();
            };
            if !b0.is_ascii_lowercase() {
                return Vec::new();
            }
            let (arr, len) = fuzzy_first_letter_choices(b0, fuzzy);
            choices[i] = (arr, len);
        }

        let mut keys = Vec::with_capacity(4);
        let mut cur = [0u8; 4];
        fn dfs(
            pos: usize,
            n: usize,
            choices: &[([u8; 3], usize); 4],
            cur: &mut [u8; 4],
            out: &mut Vec<u32>,
        ) {
            if out.len() >= 16 {
                return;
            }
            if pos == n {
                if let Some(k) = pack_abbr_key(&cur[..n])
                    && !out.contains(&k)
                {
                    out.push(k);
                }
                return;
            }
            let (arr, len) = choices[pos];
            for &b in &arr[..len] {
                cur[pos] = b;
                dfs(pos + 1, n, choices, cur, out);
            }
        }
        dfs(0, n, &choices, &mut cur, &mut keys);
        keys
    }

    /// 简拼/混拼词条直查：返回按匹配精确度与词频排序的 2–4 字词候选（供直接展示与 Partial 补全）。
    pub fn query_abbr_phrases(
        &self,
        tokens: &[&str],
        fuzzy: Option<&FuzzyPinyinConfig>,
        limit: usize,
    ) -> Vec<AbbrPhraseMatch<'_>> {
        let n = tokens.len();
        if !(2..=4).contains(&n) || limit == 0 || self.abbr_index_len() == 0 {
            return Vec::new();
        }
        let mut full_flags = [false; 4];
        for (i, &tok) in tokens.iter().enumerate() {
            let norm = normalize_abbr_token(tok);
            full_flags[i] = norm.len() >= 2 && self.syllable_id(norm).is_some();
        }

        let bucket_keys = Self::collect_abbr_bucket_keys(tokens, fuzzy);
        let total_abbr = self.abbr_index_len();
        let mut hits: Vec<(usize, u32, AbbrPhraseMatch<'_>)> = Vec::with_capacity(limit.min(16));

        for akey in bucket_keys {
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
                        fuzzy,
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
                    // 单桶已按权重降序预排；若无模糊音跨桶且已收集足够无扩展命中可提前收敛
                    if fuzzy.is_none_or(|f| !f.is_active())
                        && hits.iter().filter(|h| h.0 == 0).count() >= limit * 2
                    {
                        break;
                    }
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
        fuzzy: Option<&FuzzyPinyinConfig>,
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
        let bucket_keys = Self::collect_abbr_bucket_keys(&raw_strs[..n], fuzzy);
        let total_abbr = self.abbr_index_len();
        let mut by_key: HashMap<u64, AbbrSyllableGroup> = HashMap::new();

        for akey in bucket_keys {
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
                        fuzzy,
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
fn normalize_abbr_token(tok: &str) -> &str {
    match tok {
        "nue" => "nve",
        "lue" => "lve",
        _ => tok,
    }
}

#[inline]
fn split_init_fin(syl: &str) -> (&str, &str) {
    if let Some(rest) = syl.strip_prefix("zh") {
        ("zh", rest)
    } else if let Some(rest) = syl.strip_prefix("ch") {
        ("ch", rest)
    } else if let Some(rest) = syl.strip_prefix("sh") {
        ("sh", rest)
    } else if let Some(first) = syl.as_bytes().first().copied() {
        if matches!(
            first,
            b'b' | b'p'
                | b'm'
                | b'f'
                | b'd'
                | b't'
                | b'n'
                | b'l'
                | b'g'
                | b'k'
                | b'h'
                | b'j'
                | b'q'
                | b'x'
                | b'r'
                | b'z'
                | b'c'
                | b's'
                | b'y'
                | b'w'
        ) {
            (&syl[..1], &syl[1..])
        } else {
            ("", syl)
        }
    } else {
        ("", "")
    }
}

#[inline]
fn fuzzy_first_letter_choices(b0: u8, fuzzy: Option<&FuzzyPinyinConfig>) -> ([u8; 3], usize) {
    let mut out = [b0, 0, 0];
    let mut len = 1usize;
    let Some(f) = fuzzy.filter(|f| f.is_active()) else {
        return (out, len);
    };
    let mut push = |b: u8| {
        if !out[..len].contains(&b) && len < 3 {
            out[len] = b;
            len += 1;
        }
    };
    if f.n_l {
        if b0 == b'n' {
            push(b'l');
        } else if b0 == b'l' {
            push(b'n');
        }
    }
    if f.r_l {
        if b0 == b'r' {
            push(b'l');
        } else if b0 == b'l' {
            push(b'r');
        }
    }
    if f.f_h {
        if b0 == b'f' {
            push(b'h');
        } else if b0 == b'h' {
            push(b'f');
        }
    }
    (out, len)
}

#[inline]
fn fuzzy_initial_equiv(a: &str, b: &str, f: &FuzzyPinyinConfig) -> bool {
    if a == b {
        return true;
    }
    (f.z_zh && ((a == "z" && b == "zh") || (a == "zh" && b == "z")))
        || (f.c_ch && ((a == "c" && b == "ch") || (a == "ch" && b == "c")))
        || (f.s_sh && ((a == "s" && b == "sh") || (a == "sh" && b == "s")))
        || (f.n_l && ((a == "n" && b == "l") || (a == "l" && b == "n")))
        || (f.r_l && ((a == "r" && b == "l") || (a == "l" && b == "r")))
        || (f.f_h && ((a == "f" && b == "h") || (a == "h" && b == "f")))
}

#[inline]
fn fuzzy_final_equiv(a: &str, b: &str, f: &FuzzyPinyinConfig) -> bool {
    if a == b {
        return true;
    }
    (f.an_ang && ((a == "an" && b == "ang") || (a == "ang" && b == "an")))
        || (f.en_eng && ((a == "en" && b == "eng") || (a == "eng" && b == "en")))
        || (f.in_ing && ((a == "in" && b == "ing") || (a == "ing" && b == "in")))
        || (f.ian_iang && ((a == "ian" && b == "iang") || (a == "iang" && b == "ian")))
        || (f.uan_uang && ((a == "uan" && b == "uang") || (a == "uang" && b == "uan")))
}

/// 判断单个简码/混拼 Token 是否匹配词库音节；命中时返回 `Some(是否对完整音节执行了前缀扩展)`。
fn token_matches_syllable(
    tok: &str,
    is_full: bool,
    is_last: bool,
    allow_last_full_expand: bool,
    syl: &str,
    fuzzy: Option<&FuzzyPinyinConfig>,
) -> Option<bool> {
    let norm = normalize_abbr_token(tok);
    if norm.is_empty() || syl.is_empty() {
        return None;
    }
    // 1. 精确音节匹配
    if syl == norm {
        return Some(false);
    }
    let active_fuzzy = fuzzy.filter(|f| f.is_active());
    // 2. 完整音节的模糊音等价精确匹配
    if is_full
        && let Some(f) = active_fuzzy
    {
        let (ia, fa) = split_init_fin(norm);
        let (ib, fb) = split_init_fin(syl);
        if fuzzy_initial_equiv(ia, ib, f) && fuzzy_final_equiv(fa, fb, f) {
            return Some(false);
        }
    }
    // 3. 前缀匹配：仅对声母/残缺前缀段、单字母 `a/e/o` 或允许扩展的末尾段放行；
    //    非末尾完整全拼段严禁前缀越界扩展（例如杜绝 `jin -> jing`、`qu -> quan`）。
    let allow_prefix = !is_full || norm.len() == 1 || (is_last && allow_last_full_expand);
    if !allow_prefix {
        return None;
    }
    let was_expanded = is_full && norm.len() >= 2;
    if syl.starts_with(norm) {
        return Some(was_expanded);
    }
    // 4. 开启模糊音时允许对应声母前缀互认（zh/z、ch/c、sh/s、n/l、r/l、f/h）
    if let Some(f) = active_fuzzy {
        if f.z_zh {
            if let Some(rest) = norm.strip_prefix("zh")
                && syl.starts_with('z')
                && !syl.starts_with("zh")
                && syl[1..].starts_with(rest)
            {
                return Some(was_expanded);
            }
            if norm.starts_with('z')
                && !norm.starts_with("zh")
                && let Some(srest) = syl.strip_prefix("zh")
                && srest.starts_with(&norm[1..])
            {
                return Some(was_expanded);
            }
        }
        if f.c_ch {
            if let Some(rest) = norm.strip_prefix("ch")
                && syl.starts_with('c')
                && !syl.starts_with("ch")
                && syl[1..].starts_with(rest)
            {
                return Some(was_expanded);
            }
            if norm.starts_with('c')
                && !norm.starts_with("ch")
                && let Some(srest) = syl.strip_prefix("ch")
                && srest.starts_with(&norm[1..])
            {
                return Some(was_expanded);
            }
        }
        if f.s_sh {
            if let Some(rest) = norm.strip_prefix("sh")
                && syl.starts_with('s')
                && !syl.starts_with("sh")
                && syl[1..].starts_with(rest)
            {
                return Some(was_expanded);
            }
            if norm.starts_with('s')
                && !norm.starts_with("sh")
                && let Some(srest) = syl.strip_prefix("sh")
                && srest.starts_with(&norm[1..])
            {
                return Some(was_expanded);
            }
        }
        let b0 = norm.as_bytes()[0];
        let sb0 = syl.as_bytes()[0];
        if b0 != sb0 {
            let (choices, len) = fuzzy_first_letter_choices(b0, Some(f));
            if choices[..len].contains(&sb0) && syl[1..].starts_with(&norm[1..]) {
                return Some(was_expanded);
            }
        }
    }
    None
}

