//! 常驻词库单字、2–4 字短语与未完音节尾字续写查询。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    Lexicon, LexiconEntry, PHRASE_REC_SIZE, SINGLE_REC_SIZE, TailCharMatch, pack_phrase_key,
    read_u16, read_u32, read_u64,
};

impl Lexicon {
    /// `O(1)` 查询某音节下按权重降序排列的单字候选（最多返回 `limit` 条）。
    pub fn single_chars(&self, syl_id: u16, limit: usize) -> Vec<LexiconEntry<'_>> {
        let sid = syl_id as usize;
        if sid == 0 || sid > self.syllable_count || limit == 0 {
            return Vec::new();
        }
        let bytes = &self.data[..];
        let idx_off = self.sec_single_idx.offset + sid * 8;
        let start = read_u32(bytes, idx_off) as usize;
        let count = read_u32(bytes, idx_off + 4) as usize;
        let take = count.min(limit);
        let mut out = Vec::with_capacity(take);
        for i in 0..take {
            let rec = self.sec_single_chars.offset + (start + i) * SINGLE_REC_SIZE;
            let s_off = read_u32(bytes, rec) as usize;
            let s_len = read_u16(bytes, rec + 4) as usize;
            let weight = read_u32(bytes, rec + 8);
            let text = self.pool_str(s_off, s_len);
            if !text.is_empty() {
                out.push(LexiconEntry { text, weight });
            }
        }
        out
    }

    /// 查询某音节最高频单字权重（用于双拼重码消歧）。
    #[inline]
    pub fn top_single_weight(&self, syl_id: u16) -> u32 {
        let sid = syl_id as usize;
        if sid == 0 || sid > self.syllable_count {
            return 0;
        }
        let bytes = &self.data[..];
        let idx_off = self.sec_single_idx.offset + sid * 8;
        let start = read_u32(bytes, idx_off) as usize;
        let count = read_u32(bytes, idx_off + 4) as usize;
        if count == 0 {
            return 0;
        }
        read_u32(
            bytes,
            self.sec_single_chars.offset + start * SINGLE_REC_SIZE + 8,
        )
    }

    #[inline]
    fn phrase_key_at(&self, idx: usize) -> u64 {
        read_u64(
            &self.data[..],
            self.sec_phrases.offset + idx * PHRASE_REC_SIZE,
        )
    }

    #[inline]
    pub(super) fn phrase_entry_at(&self, idx: usize) -> (u64, LexiconEntry<'_>) {
        let bytes = &self.data[..];
        let rec = self.sec_phrases.offset + idx * PHRASE_REC_SIZE;
        let key = read_u64(bytes, rec);
        let s_off = read_u32(bytes, rec + 8) as usize;
        let s_len = read_u16(bytes, rec + 12) as usize;
        let weight = read_u32(bytes, rec + 16);
        (
            key,
            LexiconEntry {
                text: self.pool_str(s_off, s_len),
                weight,
            },
        )
    }

    /// 二分定位首个 `key >= target` 的词条下标。
    fn phrase_lower_bound(&self, target: u64) -> usize {
        let mut lo = 0usize;
        let mut hi = self.sec_phrases.item_count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.phrase_key_at(mid) < target {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// `O(log N)` 查询精确匹配 `syl_ids`（2–4 音节）的高频词条列表。
    pub fn query_phrases(&self, syl_ids: &[u16], limit: usize) -> Vec<LexiconEntry<'_>> {
        let Some(target) = pack_phrase_key(syl_ids) else {
            return Vec::new();
        };
        if limit == 0 {
            return Vec::new();
        }
        let mut idx = self.phrase_lower_bound(target);
        let mut out = Vec::with_capacity(limit.min(16));
        while idx < self.sec_phrases.item_count && out.len() < limit {
            let (k, entry) = self.phrase_entry_at(idx);
            if k != target {
                break;
            }
            if !entry.text.is_empty() {
                out.push(entry);
            }
            idx += 1;
        }
        out
    }

    /// 判断 `syl_ids` 对应的词库条目中是否存在完全等于 `text` 的合法词组。
    pub fn has_phrase(&self, syl_ids: &[u16], text: &str) -> bool {
        let Some(target) = pack_phrase_key(syl_ids) else {
            return false;
        };
        let mut idx = self.phrase_lower_bound(target);
        while idx < self.sec_phrases.item_count {
            let (k, entry) = self.phrase_entry_at(idx);
            if k != target {
                break;
            }
            if entry.text == text {
                return true;
            }
            idx += 1;
        }
        false
    }

    /// 判断两个音节是否构成任意合法二字词（用于多路径切分守卫）。
    #[inline]
    pub fn has_any_phrase_2(&self, s0: u16, s1: u16) -> bool {
        let Some(target) = pack_phrase_key(&[s0, s1]) else {
            return false;
        };
        let idx = self.phrase_lower_bound(target);
        idx < self.sec_phrases.item_count && self.phrase_key_at(idx) == target
    }

    /// 零分配二分查询 `2..=4` 音节精确匹配词条的最高权重（供加权词图切分热路径使用）。
    #[inline]
    pub fn top_phrase_weight(&self, syl_ids: &[u16]) -> Option<u32> {
        let target = pack_phrase_key(syl_ids)?;
        let mut idx = self.phrase_lower_bound(target);
        let mut best: Option<u32> = None;
        while idx < self.sec_phrases.item_count {
            let k = self.phrase_key_at(idx);
            if k != target {
                break;
            }
            let rec = self.sec_phrases.offset + idx * PHRASE_REC_SIZE;
            let w = read_u32(&self.data[..], rec + 16);
            best = Some(best.map_or(w, |cur| cur.max(w)));
            idx += 1;
        }
        best
    }

    /// 未完音节经典词库续写：查找与 `base_text` 尾部衔接的最高权重 4/3/2 字词。
    pub fn complete_tail_char(
        &self,
        prev_syl_ids: &[u16],
        base_text: &str,
        tail_syl_ids: &[u16],
    ) -> Option<TailCharMatch> {
        let n = prev_syl_ids.len();
        if n == 0 || tail_syl_ids.is_empty() {
            return None;
        }
        let chars: Vec<char> = base_text.chars().collect();
        if chars.len() != n {
            return None;
        }
        let mut best: Option<TailCharMatch> = None;

        // 4 字词前缀区间扫描：(p3, p2, p1, cand)
        if n >= 3
            && let (Some(lo_key), Some(hi_key)) = (
                pack_phrase_key(&[
                    prev_syl_ids[n - 3],
                    prev_syl_ids[n - 2],
                    prev_syl_ids[n - 1],
                    1,
                ]),
                pack_phrase_key(&[
                    prev_syl_ids[n - 3],
                    prev_syl_ids[n - 2],
                    prev_syl_ids[n - 1],
                    0x7FFF,
                ]),
            )
        {
            let req: String = chars[n - 3..n].iter().collect();
            let mut idx = self.phrase_lower_bound(lo_key);
            let mut scanned = 0usize;
            while idx < self.sec_phrases.item_count && scanned < 128 {
                let (k, entry) = self.phrase_entry_at(idx);
                if k > hi_key {
                    break;
                }
                let s3 = (k & 0x7FFF) as u16;
                if tail_syl_ids.contains(&s3)
                    && let Some(tail_ch) = entry.text.strip_prefix(&req)
                    && tail_ch.chars().count() == 1
                {
                    let sc = (entry.weight as f64).ln_1p() + 8.0;
                    if best.as_ref().is_none_or(|b| sc > b.score) {
                        best = Some(TailCharMatch {
                            ch: tail_ch.to_owned(),
                            syllable_id: s3,
                            syllable: self.syllable_str(s3).to_owned(),
                            score: sc,
                        });
                    }
                }
                idx += 1;
                scanned += 1;
            }
        }

        // 3 字词与 2 字词按候选中尾音节精确查表
        let req2: Option<String> = if n >= 2 {
            Some(chars[n - 2..n].iter().collect())
        } else {
            None
        };
        let req1: String = chars[n - 1..n].iter().collect();

        for &cid in tail_syl_ids {
            if let Some(ref r2) = req2
                && let Some(k3) = pack_phrase_key(&[prev_syl_ids[n - 2], prev_syl_ids[n - 1], cid])
            {
                let mut idx = self.phrase_lower_bound(k3);
                let mut scanned = 0usize;
                while idx < self.sec_phrases.item_count && scanned < 24 {
                    let (k, entry) = self.phrase_entry_at(idx);
                    if k != k3 {
                        break;
                    }
                    if let Some(tail_ch) = entry.text.strip_prefix(r2.as_str())
                        && tail_ch.chars().count() == 1
                    {
                        let sc = (entry.weight as f64).ln_1p() + 6.0;
                        if best.as_ref().is_none_or(|b| sc > b.score) {
                            best = Some(TailCharMatch {
                                ch: tail_ch.to_owned(),
                                syllable_id: cid,
                                syllable: self.syllable_str(cid).to_owned(),
                                score: sc,
                            });
                        }
                    }
                    idx += 1;
                    scanned += 1;
                }
            }
            if let Some(k2) = pack_phrase_key(&[prev_syl_ids[n - 1], cid]) {
                let mut idx = self.phrase_lower_bound(k2);
                let mut scanned = 0usize;
                while idx < self.sec_phrases.item_count && scanned < 24 {
                    let (k, entry) = self.phrase_entry_at(idx);
                    if k != k2 {
                        break;
                    }
                    if let Some(tail_ch) = entry.text.strip_prefix(req1.as_str())
                        && tail_ch.chars().count() == 1
                    {
                        let sc = (entry.weight as f64).ln_1p() + 4.0;
                        if best.as_ref().is_none_or(|b| sc > b.score) {
                            best = Some(TailCharMatch {
                                ch: tail_ch.to_owned(),
                                syllable_id: cid,
                                syllable: self.syllable_str(cid).to_owned(),
                                score: sc,
                            });
                        }
                    }
                    idx += 1;
                    scanned += 1;
                }
            }
        }
        best
    }

}
