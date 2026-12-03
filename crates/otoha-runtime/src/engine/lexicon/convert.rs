//! 内嵌 OpenCC 简繁转换（`S2T_MAP`）与高频 Emoji 映射查询（`EMOJI_MAP`）。
//!
//! 许可证：GPL-3.0-or-later

use super::{KV_REC_SIZE, Lexicon, SectionSlice, read_u16, read_u32};

impl Lexicon {
    /// 在排序的 KV 段（`S2T_MAP` / `EMOJI_MAP`）上二分查找 UTF-8 键。
    fn kv_lookup(&self, sec: SectionSlice, key: &str) -> Option<&str> {
        if sec.item_count == 0 {
            return None;
        }
        let target = key.as_bytes();
        let bytes = &self.data[..];
        let mut lo = 0usize;
        let mut hi = sec.item_count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let rec = sec.offset + mid * KV_REC_SIZE;
            let ko = read_u32(bytes, rec) as usize;
            let kl = read_u16(bytes, rec + 8) as usize;
            let k_str = self.pool_str(ko, kl);
            match k_str.as_bytes().cmp(target) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => {
                    let vo = read_u32(bytes, rec + 4) as usize;
                    let vl = read_u16(bytes, rec + 10) as usize;
                    return Some(self.pool_str(vo, vl));
                }
            }
        }
        None
    }

    /// 使用内嵌 OpenCC `s2t` 映射表执行最长优先（最长 4 字）简体转繁体。
    pub fn convert_s2t(&self, input: &str) -> String {
        if self.sec_s2t.item_count == 0 || input.is_empty() {
            return input.to_owned();
        }
        let char_indices: Vec<usize> = input
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(input.len()))
            .collect();
        let n = char_indices.len() - 1;
        let mut out = String::with_capacity(input.len());
        let mut i = 0usize;
        while i < n {
            let max_len = (n - i).min(4);
            let mut matched = false;
            for len in (1..=max_len).rev() {
                let slice = &input[char_indices[i]..char_indices[i + len]];
                if let Some(trad) = self.kv_lookup(self.sec_s2t, slice) {
                    out.push_str(trad);
                    i += len;
                    matched = true;
                    break;
                }
            }
            if !matched {
                out.push_str(&input[char_indices[i]..char_indices[i + 1]]);
                i += 1;
            }
        }
        out
    }

    /// 查询中文触发词对应的 Emoji 列表（最多 3 个）。
    pub fn lookup_emoji(&self, word: &str) -> Vec<&str> {
        let Some(raw) = self.kv_lookup(self.sec_emoji, word) else {
            return Vec::new();
        };
        raw.split_whitespace().collect()
    }

}
