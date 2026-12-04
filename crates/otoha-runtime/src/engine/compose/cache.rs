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
    pub(super) paths: Vec<Vec<ParsedSyllable>>,
    pub(super) hypotheses: Vec<Hypothesis>,
}

/// 每个输入上下文的轻量组句会话状态（仅存内存，隐私态或失焦时立刻清零擦除）。
#[derive(Default)]
pub struct SessionComposeState {
    complete_history: VecDeque<CompleteCacheEntry>,
    pub(super) full_raw: String,
    pub(super) full_scheme: String,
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
        for h in &mut self.full_hypotheses {
            h.text.zeroize();
        }
        self.full_hypotheses.clear();
        while let Some(mut e) = self.complete_history.pop_back() {
            e.zeroize_sensitive();
        }
    }

    pub(super) fn record_complete(
        &mut self,
        seg_start: usize,
        seg_raw: &str,
        scheme: &str,
        confirmed: &str,
        paths: Vec<Vec<ParsedSyllable>>,
        hypotheses: Vec<Hypothesis>,
    ) {
        if let Some(pos) = self.complete_history.iter().position(|e| {
            e.seg_start == seg_start
                && e.seg_raw == seg_raw
                && e.scheme == scheme
                && e.confirmed == confirmed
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
    ) -> Option<&CompleteCacheEntry> {
        self.complete_history.iter().find(|e| {
            e.seg_start == seg_start
                && e.seg_raw == seg_raw
                && e.scheme == scheme
                && e.confirmed == confirmed
        })
    }

    pub(super) fn find_complete_longest_prefix(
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

/// 跨会话推理 LRU 缓存键（包含模糊音指纹、习惯势能指纹、音节序列与可选前缀）。
pub type PredictCacheKey = (u64, u64, Vec<String>, Option<String>);

struct LruSlot {
    key: PredictCacheKey,
    value: Vec<Hypothesis>,
    last_used: u64,
}

/// 计算缓存键 64 位摘要，支持查表阶段零堆分配直查。
fn hash_predict_key(
    fuzzy_mask: u64,
    bias_fingerprint: u64,
    pinyin: &[String],
    prefix: Option<&str>,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    fuzzy_mask.hash(&mut h);
    bias_fingerprint.hash(&mut h);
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
        for s in &mut slot.key.2 {
            s.zeroize();
        }
        if let Some(p) = &mut slot.key.3 {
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
        pinyin: &[String],
        prefix: Option<&str>,
    ) -> Option<Vec<Hypothesis>> {
        let key_hash = hash_predict_key(fuzzy_mask, bias_fingerprint, pinyin, prefix);
        let slot = self.entries.get_mut(&key_hash)?;
        if slot.key.0 != fuzzy_mask
            || slot.key.1 != bias_fingerprint
            || slot.key.2.as_slice() != pinyin
            || slot.key.3.as_deref() != prefix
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
        let key_hash = hash_predict_key(key.0, key.1, &key.2, key.3.as_deref());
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

