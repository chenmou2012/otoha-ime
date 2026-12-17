//! 内嵌 OpenCC 简繁转换（`S2T_MAP`）与高频 Emoji 映射查询（`EMOJI_MAP`）。
//!
//! 许可证：GPL-3.0-or-later

use super::{KV_REC_SIZE, Lexicon, SectionSlice, read_u16, read_u32};
use std::collections::HashMap;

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

    /// 在内嵌 `S2T_MAP` 中执行精确键查询（供多层词库栈按最长匹配逐层仲裁，避免低优层局部命中越权截断）。
    pub(crate) fn lookup_s2t_exact(&self, key: &str) -> Option<&str> {
        self.kv_lookup(self.sec_s2t, key)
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

    /// 从内嵌 `S2T_MAP` 反向构建轻量单字繁转简表（优先单字项，缺失字再从等长多字项补齐）。
    pub fn build_single_char_t2s_map(&self) -> HashMap<char, char> {
        let sec = self.sec_s2t;
        if sec.item_count == 0 {
            return HashMap::new();
        }
        let bytes = &self.data[..];
        let mut map = HashMap::with_capacity(sec.item_count / 2);
        let mut multi_fallback: Vec<(char, char)> = Vec::new();
        for idx in 0..sec.item_count {
            let rec = sec.offset + idx * KV_REC_SIZE;
            let ko = read_u32(bytes, rec) as usize;
            let kl = read_u16(bytes, rec + 8) as usize;
            let vo = read_u32(bytes, rec + 4) as usize;
            let vl = read_u16(bytes, rec + 10) as usize;
            let simp = self.pool_str(ko, kl);
            let trad = self.pool_str(vo, vl);
            let mut sc = simp.chars();
            let mut tc = trad.chars();
            match (sc.next(), sc.next(), tc.next(), tc.next()) {
                (Some(s_ch), None, Some(t_ch), None) => {
                    if s_ch != t_ch {
                        map.entry(t_ch).or_insert(s_ch);
                    }
                }
                _ if simp.chars().count() == trad.chars().count() => {
                    for (s_ch, t_ch) in simp.chars().zip(trad.chars()) {
                        if s_ch != t_ch {
                            multi_fallback.push((t_ch, s_ch));
                        }
                    }
                }
                _ => {}
            }
        }
        for (t_ch, s_ch) in multi_fallback {
            map.entry(t_ch).or_insert(s_ch);
        }
        map
    }

    /// 按内嵌 `S2T_MAP` 反向单字表将繁体前缀安全归一为简体（懒加载缓存，简体文本无开销）。
    pub fn convert_t2s_chars(&self, input: &str) -> String {
        if self.sec_s2t.item_count == 0 || input.is_empty() {
            return input.to_owned();
        }
        let map = self
            .t2s_cache
            .get_or_init(|| self.build_single_char_t2s_map());
        input
            .chars()
            .map(|ch| map.get(&ch).copied().unwrap_or(ch))
            .collect()
    }
}
