//! 组句会话级缓存、推理 LRU 缓存与模糊音配置指纹掩码。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    engine::pinyin::ParsedSyllable,
    protocol::Hypothesis,
    storage::config::RuntimeConfig,
};
use std::{
    collections::{HashMap, VecDeque},
    hash::{Hash, Hasher},
};
use zeroize::Zeroize;

/// 单次完整音节推理后的会话级缓存项（用于未完音节续写、退格复用与超时退让）。
pub(super) struct CompleteCacheEntry {
    pub(super) seg_start: usize,
    pub(super) seg_raw: String,
    pub(super) scheme: String,
    pub(super) confirmed: String,
    pub(super) ctx_hash: u64,
    pub(super) paths: Vec<Vec<ParsedSyllable>>,
    pub(super) hypotheses: Vec<Hypothesis>,
}

/// 每个输入上下文的轻量组句会话状态（仅存内存，隐私态或失焦时立刻清零擦除）。
#[derive(Default)]
pub struct SessionComposeState {
    complete_history: VecDeque<CompleteCacheEntry>,
    pub(super) full_raw: String,
    pub(super) full_scheme: String,
    pub(super) full_ctx_hash: u64,
    pub(super) full_hypotheses: Vec<Hypothesis>,
}

impl CompleteCacheEntry {
    fn zeroize_sensitive(&mut self) {
        self.seg_raw.zeroize();
        self.scheme.zeroize();
        self.confirmed.zeroize();
        for path in &mut self.paths {
            for syl in path {
                syl.pinyin.zeroize();
            }
        }
        for h in &mut self.hypotheses {
            h.text.zeroize();
        }
    }
}

impl Drop for SessionComposeState {
    fn drop(&mut self) {
        self.clear_zeroize();
    }
}

impl SessionComposeState {
    const CAP: usize = 16;

    pub fn clear_zeroize(&mut self) {
        self.full_raw.zeroize();
        self.full_raw.clear();
        self.full_scheme.zeroize();
        self.full_scheme.clear();
        self.full_ctx_hash = 0;
        for h in &mut self.full_hypotheses {
            h.text.zeroize();
        }
        self.full_hypotheses.clear();
        while let Some(mut e) = self.complete_history.pop_back() {
            e.zeroize_sensitive();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_complete(
        &mut self,
        seg_start: usize,
        seg_raw: &str,
        scheme: &str,
        confirmed: &str,
        ctx_hash: u64,
        paths: Vec<Vec<ParsedSyllable>>,
        hypotheses: Vec<Hypothesis>,
    ) {
        if let Some(pos) = self.complete_history.iter().position(|e| {
            e.seg_start == seg_start
                && e.seg_raw == seg_raw
                && e.scheme == scheme
                && e.confirmed == confirmed
                && e.ctx_hash == ctx_hash
        }) && let Some(mut old) = self.complete_history.remove(pos)
        {
            old.zeroize_sensitive();
        }
        while self.complete_history.len() >= Self::CAP {
            if let Some(mut old) = self.complete_history.pop_back() {
                old.zeroize_sensitive();
            }
        }
        self.complete_history.push_front(CompleteCacheEntry {
            seg_start,
            seg_raw: seg_raw.to_owned(),
            scheme: scheme.to_owned(),
            confirmed: confirmed.to_owned(),
            ctx_hash,
            paths,
            hypotheses,
        });
    }

    pub(super) fn find_complete_exact(
        &self,
        seg_start: usize,
        seg_raw: &str,
        scheme: &str,
        confirmed: &str,
        ctx_hash: u64,
    ) -> Option<&CompleteCacheEntry> {
        self.complete_history.iter().find(|e| {
            e.seg_start == seg_start
                && e.seg_raw == seg_raw
                && e.scheme == scheme
                && e.confirmed == confirmed
                && e.ctx_hash == ctx_hash
        })
    }

    pub(super) fn find_complete_longest_prefix(
        &self,
        seg_start: usize,
        seg_raw: &str,
        scheme: &str,
        confirmed: &str,
        ctx_hash: u64,
    ) -> Option<&CompleteCacheEntry> {
        let mut best: Option<&CompleteCacheEntry> = None;
        for e in &self.complete_history {
            if e.seg_start != seg_start
                || e.scheme != scheme
                || e.confirmed != confirmed
                || e.ctx_hash != ctx_hash
                || e.seg_raw.is_empty()
            {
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

/// 跨会话推理 LRU 缓存键（包含模糊音指纹、习惯势能指纹、前文规范指纹、音节序列与可选前缀）。
pub type PredictCacheKey = (u64, u64, u64, Vec<String>, Option<String>);

struct LruSlot {
    key: PredictCacheKey,
    value: Vec<Hypothesis>,
    last_used: u64,
}

/// 计算缓存键 64 位摘要，支持查表阶段零堆分配直查。
fn hash_predict_key(
    fuzzy_mask: u64,
    bias_fingerprint: u64,
    ctx_hash: u64,
    pinyin: &[String],
    prefix: Option<&str>,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    fuzzy_mask.hash(&mut h);
    bias_fingerprint.hash(&mut h);
    ctx_hash.hash(&mut h);
    pinyin.len().hash(&mut h);
    for s in pinyin {
        s.hash(&mut h);
    }
    prefix.hash(&mut h);
    h.finish()
}

pub struct ComposeLruCache {
    cap: usize,
    tick: u64,
    entries: HashMap<u64, LruSlot>,
}

impl ComposeLruCache {
    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            tick: 0,
            entries: HashMap::with_capacity(cap),
        }
    }

    fn zeroize_slot(mut slot: LruSlot) {
        for s in &mut slot.key.3 {
            s.zeroize();
        }
        if let Some(p) = &mut slot.key.4 {
            p.zeroize();
        }
        for h in &mut slot.value {
            h.text.zeroize();
        }
    }

    pub fn get(
        &mut self,
        fuzzy_mask: u64,
        bias_fingerprint: u64,
        ctx_hash: u64,
        pinyin: &[String],
        prefix: Option<&str>,
    ) -> Option<Vec<Hypothesis>> {
        let key_hash = hash_predict_key(fuzzy_mask, bias_fingerprint, ctx_hash, pinyin, prefix);
        let slot = self.entries.get_mut(&key_hash)?;
        if slot.key.0 != fuzzy_mask
            || slot.key.1 != bias_fingerprint
            || slot.key.2 != ctx_hash
            || slot.key.3.as_slice() != pinyin
            || slot.key.4.as_deref() != prefix
        {
            return None;
        }
        self.tick = self.tick.wrapping_add(1);
        slot.last_used = self.tick;
        Some(slot.value.clone())
    }

    pub fn insert(&mut self, key: PredictCacheKey, value: Vec<Hypothesis>) {
        if self.cap == 0 {
            return;
        }
        let key_hash = hash_predict_key(key.0, key.1, key.2, &key.3, key.4.as_deref());
        if let Some(old) = self.entries.remove(&key_hash) {
            Self::zeroize_slot(old);
        }
        while self.entries.len() >= self.cap {
            if let Some((&evict_k, _)) = self.entries.iter().min_by_key(|(_, s)| s.last_used)
                && let Some(old) = self.entries.remove(&evict_k)
            {
                Self::zeroize_slot(old);
            } else {
                break;
            }
        }
        self.tick = self.tick.wrapping_add(1);
        self.entries.insert(
            key_hash,
            LruSlot {
                key,
                value,
                last_used: self.tick,
            },
        );
    }

    pub fn clear_zeroize(&mut self) {
        for (_, slot) in self.entries.drain() {
            Self::zeroize_slot(slot);
        }
    }
}

impl Drop for ComposeLruCache {
    fn drop(&mut self) {
        self.clear_zeroize();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_complete_longest_prefix_respects_confirmed_prefix() {
        let mut st = SessionComposeState::default();
        let hyp_a = vec![Hypothesis {
            text: "开发".into(),
            score: -1.0,
            path_index: 0,
        }];
        let hyp_b = vec![Hypothesis {
            text: "开放".into(),
            score: -1.0,
            path_index: 0,
        }];
        st.record_complete(4, "kaifa", "full_pinyin", "软件", 77, vec![], hyp_a);
        st.record_complete(4, "kai", "full_pinyin", "硬件", 77, vec![], hyp_b);

        // 更换已锁定前缀后，不能错命中旧前缀下更长的缓存项
        let hit_hw = st
            .find_complete_longest_prefix(4, "kaifang", "full_pinyin", "硬件", 77)
            .expect("同确认前缀应命中缓存");
        assert_eq!(hit_hw.confirmed, "硬件");
        assert_eq!(hit_hw.hypotheses[0].text, "开放");

        // 无匹配确认前缀时返回 None，避免跨前缀污染
        assert!(
            st.find_complete_longest_prefix(4, "kaifang", "full_pinyin", "固件", 77)
                .is_none()
        );
    }
}

