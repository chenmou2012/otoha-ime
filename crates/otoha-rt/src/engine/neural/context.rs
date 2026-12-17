//! Otoha v2 上下文消歧前文分词器、固定 0 号 `Null-KV` 槽与多会话增量 LCP KV 缓存。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    backend::{ContextEncoderBackend, SaePatchSet},
    scratch::LmHead,
};
use crate::package::manifest::ContextSpec;
use otoha_protocol::types::ContextEncoderTrace;
use std::sync::Arc;
use anyhow::{Result, ensure};
use pulp::Arch;
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
};
use zeroize::Zeroize;

/// 热 FP32 KV 槽位上限（2 槽共约 1.5 MiB；跨数百窗口的前文记忆由前端 256 槽轻文本池承接）。
const MAX_CACHED_SESSIONS: usize = 2;
/// 长文档 `[48, 64]` 迟滞分块滑窗的重置长度（超出 `max_ctx_len` 时回落至末尾 48 token，后续连续 4–5 句纯增量追加）。
const HYSTERESIS_REFILL_LEN: usize = 48;

/// 严格对齐上游 `otoha.v2.format.encode_context_text` 的纯 Rust 前文分词器（支持轻量单字繁转简归一）。
pub(super) struct ContextTokenizer {
    char_to_id: HashMap<char, i64>,
    t2s_map: HashMap<char, char>,
    punct_to_id: HashMap<char, i64>,
    base_vocab_size: i64,
    id_turn: i64,
    id_num: i64,
    id_en: i64,
    id_other: i64,
    max_ctx_len: usize,
}

impl ContextTokenizer {
    pub(super) fn from_manifest(
        tokens: &[String],
        spec: &ContextSpec,
        t2s_map: HashMap<char, char>,
    ) -> Result<Self> {
        ensure!(spec.max_ctx_len > 0, "context.max_ctx_len 必须为正整数");
        ensure!(
            spec.base_vocab_size == tokens.len(),
            "context.base_vocab_size 与词表长度不一致"
        );
        let mut char_to_id = HashMap::with_capacity(tokens.len());
        for (idx, tok) in tokens.iter().enumerate().skip(4) {
            let mut chars = tok.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                char_to_id.insert(ch, idx as i64);
            }
        }

        let base = spec.base_vocab_size as i64;
        let mut punct_to_id = HashMap::with_capacity(48);
        for (idx, tok) in spec.extra_tokens.iter().take(28).enumerate() {
            let mut chars = tok.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                punct_to_id.insert(ch, base + idx as i64);
            }
        }
        // 与上游 Python 清洗器一致的全半角标点别名归一
        for (alias, target) in [
            ('(', '（'),
            (')', '）'),
            ('「', '“'),
            ('」', '”'),
            ('『', '‘'),
            ('』', '’'),
            ('–', '-'),
            ('－', '-'),
            ('．', '.'),
            ('｡', '。'),
            ('､', '、'),
            ('"', '“'),
            ('\'', '‘'),
        ] {
            if let Some(&tid) = punct_to_id.get(&target) {
                punct_to_id.entry(alias).or_insert(tid);
            }
        }

        let find_special = |tag: &str, fallback_off: usize| -> i64 {
            spec.extra_tokens
                .iter()
                .position(|t| t == tag)
                .map(|i| base + i as i64)
                .unwrap_or(base + fallback_off as i64)
        };

        Ok(Self {
            char_to_id,
            t2s_map,
            punct_to_id,
            base_vocab_size: base,
            id_turn: find_special("<TURN>", 27),
            id_num: find_special("<NUM>", 28),
            id_en: find_special("<EN>", 29),
            id_other: find_special("<OTHER>", 30),
            max_ctx_len: spec.max_ctx_len,
        })
    }

    /// 将已上屏前文完整编码为未截断的 `0..8035` 扩展上下文 ID 序列（遇 `<HARD_BREAK>` 清空前段，繁体字经 T2S 归一）。
    pub(super) fn encode_full(&self, text: &str, out: &mut Vec<i64>) {
        out.clear();
        if text.is_empty() {
            return;
        }
        let bytes = text.as_bytes();
        let n = bytes.len();
        let mut i = 0usize;

        while i < n {
            let rest = &text[i..];
            if rest.starts_with("<HARD_BREAK>") {
                out.clear();
                i += 12;
                continue;
            }
            if rest.starts_with("<TURN>") {
                out.push(self.id_turn);
                i += 6;
                continue;
            }
            if rest.starts_with("<NUM>") {
                if out.last().copied() != Some(self.id_num) {
                    out.push(self.id_num);
                }
                i += 5;
                continue;
            }
            if rest.starts_with("<EN>") {
                if out.last().copied() != Some(self.id_en) {
                    out.push(self.id_en);
                }
                i += 4;
                continue;
            }
            if rest.starts_with("<OTHER>") {
                if out.last().copied() != Some(self.id_other) {
                    out.push(self.id_other);
                }
                i += 7;
                continue;
            }

            let Some(ch) = rest.chars().next() else {
                break;
            };
            if let Some(&tid) = self.char_to_id.get(&ch) {
                out.push(tid);
                i += ch.len_utf8();
            } else if let Some(&simp) = self.t2s_map.get(&ch)
                && let Some(&tid) = self.char_to_id.get(&simp)
            {
                // 繁体前文单字经 OLEX T2S 归一至简体词表，避免退化为 <OTHER>
                out.push(tid);
                i += ch.len_utf8();
            } else if ch.is_whitespace() {
                if ch == '\n'
                    && let Some(&nid) = self.punct_to_id.get(&'\n')
                    && out.last().copied() != Some(nid)
                {
                    out.push(nid);
                }
                i += ch.len_utf8();
            } else if ch.is_ascii_digit() {
                i += 1;
                while i < n {
                    let b = bytes[i];
                    if b.is_ascii_digit() || matches!(b, b'.' | b'%' | b',' | b'-') {
                        i += 1;
                    } else {
                        break;
                    }
                }
                if out.last().copied() != Some(self.id_num) {
                    out.push(self.id_num);
                }
            } else if ch.is_ascii_alphabetic() {
                i += 1;
                while i < n {
                    let b = bytes[i];
                    if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'#') {
                        i += 1;
                    } else {
                        break;
                    }
                }
                if out.last().copied() != Some(self.id_en) {
                    out.push(self.id_en);
                }
            } else if let Some(&pid) = self.punct_to_id.get(&ch) {
                if out.last().copied() != Some(pid) {
                    out.push(pid);
                }
                i += ch.len_utf8();
            } else {
                if out.last().copied() != Some(self.id_other) {
                    out.push(self.id_other);
                }
                i += ch.len_utf8();
            }
        }
    }

    /// 将已上屏前文编码为长度不超过 `max_ctx_len` 的尾部 ID 序列（兼容短中篇与评测哈希口径）。
    pub(super) fn encode(&self, text: &str, out: &mut Vec<i64>) {
        self.encode_full(text, out);
        if out.len() > self.max_ctx_len {
            let drop_n = out.len() - self.max_ctx_len;
            out.drain(..drop_n);
        }
    }

    pub(super) fn base_vocab_size(&self) -> i64 {
        self.base_vocab_size
    }

    /// 将扩展上下文 ID 还原为可读字符或特殊标记文本（仅在加密诊断采集开启时使用）。
    pub(super) fn decode_id(&self, id: i64, base_tokens: &[String], extra_tokens: &[String]) -> String {
        if id >= 0 && id < self.base_vocab_size {
            if let Some(tok) = base_tokens.get(id as usize) {
                return tok.clone();
            }
        } else if id >= self.base_vocab_size {
            let off = (id - self.base_vocab_size) as usize;
            if let Some(tok) = extra_tokens.get(off) {
                return tok.clone();
            }
        }
        format!("<ID:{id}>")
    }
}

/// 计算非空前文 ID 序列的 64 位非零哈希（空序列固定返回 `0`）。
pub(super) fn hash_context_ids(ids: &[i64]) -> u64 {
    if ids.is_empty() {
        return 0;
    }
    let mut h = DefaultHasher::new();
    ids.hash(&mut h);
    h.finish() | 1
}

/// 对按 `[1, heads, old_len, hd]` 行优先排布的 KV 缓冲区执行原地尾部截断至 `new_len`，并立即擦除缩容尾部。
fn truncate_kv_heads(buf: &mut Vec<f32>, heads: usize, old_len: usize, new_len: usize, hd: usize) {
    debug_assert!(new_len <= old_len);
    if new_len == old_len {
        return;
    }
    if new_len == 0 {
        buf.zeroize();
        buf.clear();
        return;
    }
    let old_stride = old_len * hd;
    let new_stride = new_len * hd;
    for h in 1..heads {
        let src_start = h * old_stride;
        buf.copy_within(src_start..src_start + new_stride, h * new_stride);
    }
    let new_total = heads * new_stride;
    if new_total < buf.len() {
        buf[new_total..].zeroize();
    }
    buf.truncate(new_total);
}

/// 将 `[1, heads, delta_len, hd]` 增量 KV 按头拼接到 `[1, heads, old_len, hd]` 缓冲区末尾（预分配零重分配）。
fn append_kv_heads(
    dst: &mut Vec<f32>,
    old_len: usize,
    delta: &[f32],
    delta_len: usize,
    heads: usize,
    hd: usize,
    scratch: &mut Vec<f32>,
) {
    let new_len = old_len + delta_len;
    let old_stride = old_len * hd;
    let delta_stride = delta_len * hd;
    let needed = heads * new_len * hd;
    scratch.clear();
    if scratch.capacity() < needed {
        scratch.reserve(needed - scratch.capacity());
    }
    for h in 0..heads {
        if old_stride > 0 {
            let off = h * old_stride;
            scratch.extend_from_slice(&dst[off..off + old_stride]);
        }
        let doff = h * delta_stride;
        scratch.extend_from_slice(&delta[doff..doff + delta_stride]);
    }
    // 拷贝回定长预分配的 dst，避免 swap 交换容量，并物理擦除 scratch 临时内容
    dst.clear();
    dst.extend_from_slice(scratch);
    scratch.zeroize();
    scratch.clear();
}

/// 计算统一 LCP + `[48, 64]` 迟滞分块滑窗的目标起点与可复用前缀长度 `(window_start, kept_lcp)`。
///
/// - `full_ids.len() <= max_len`：精确短中篇模式，起点固定为 `0`；
/// - `full_ids.len() > max_len`：在合法起点 `[full_ids.len() - max_len .. full_ids.len())` 内查找与
///   `cached_ids` 对齐且可保头复用的窗口起点；若超出 `max_len` 或未对齐，则一次性重置为末尾
///   `refill_len`（48）个 token 执行冷预填，使后续 4–5 句连续走纯增量追加。
fn select_hysteresis_window(
    full_ids: &[i64],
    cached_ids: &[i64],
    max_len: usize,
    refill_len: usize,
) -> (usize, usize) {
    let n = full_ids.len();
    if n <= max_len {
        let lcp = cached_ids
            .iter()
            .zip(full_ids.iter())
            .take_while(|(a, b)| a == b)
            .count();
        return (0, lcp);
    }

    let min_start = n - max_len;
    if !cached_ids.is_empty() {
        let first = cached_ids[0];
        let mut best: Option<(usize, usize)> = None;
        for start in min_start..n {
            if full_ids[start] != first {
                continue;
            }
            let slice = &full_ids[start..];
            let lcp = cached_ids
                .iter()
                .zip(slice.iter())
                .take_while(|(a, b)| a == b)
                .count();
            // 接受三种有效对齐：纯增量追加（lcp == cached_ids.len()）、纯退格截断（lcp == slice.len()）、
            // 或保留足够长稳定前缀的尾部微调（lcp >= 16）
            let valid = lcp == cached_ids.len() || lcp == slice.len() || lcp >= 16;
            if valid && best.is_none_or(|(_, bl)| lcp > bl) {
                best = Some((start, lcp));
            }
        }
        if let Some(found) = best {
            return found;
        }
    }

    let reset_len = refill_len.min(max_len).min(n);
    (n - reset_len, 0)
}

/// 单个输入会话的前文增量 KV 缓存（槽 0 固定存放 `Null-KV`，一次性定长预分配，隐私或失焦时立即清零擦除）。
struct ContextSessionSlot {
    session_id: u64,
    last_used: u64,
    cached_ids: Vec<i64>,
    self_kv: Vec<Vec<f32>>,
    enc_ctx_kv: Vec<Vec<f32>>,
    dec_ctx_kv: Vec<Vec<f32>>,
}

impl ContextSessionSlot {
    #[allow(clippy::too_many_arguments)]
    fn new_with_null_slots(
        session_id: u64,
        last_used: u64,
        ctx_layers: usize,
        max_ctx_len: usize,
        self_slot_floats: usize,
        base_slot_floats: usize,
        zero_enc_kv: &[Vec<f32>],
        zero_dec_kv: &[Vec<f32>],
    ) -> Self {
        let self_cap = max_ctx_len * self_slot_floats;
        let ctx_cap = (1 + max_ctx_len) * base_slot_floats;
        let self_kv = (0..2 * ctx_layers)
            .map(|_| Vec::with_capacity(self_cap))
            .collect();
        let enc_ctx_kv = zero_enc_kv
            .iter()
            .map(|z| {
                let mut v = Vec::with_capacity(ctx_cap);
                v.extend_from_slice(z);
                v
            })
            .collect();
        let dec_ctx_kv = zero_dec_kv
            .iter()
            .map(|z| {
                let mut v = Vec::with_capacity(ctx_cap);
                v.extend_from_slice(z);
                v
            })
            .collect();
        Self {
            session_id,
            last_used,
            cached_ids: Vec::with_capacity(max_ctx_len),
            self_kv,
            enc_ctx_kv,
            dec_ctx_kv,
        }
    }

    fn reset_to_null(&mut self, zero_enc_kv: &[Vec<f32>], zero_dec_kv: &[Vec<f32>]) {
        self.cached_ids.zeroize();
        self.cached_ids.clear();
        for buf in &mut self.self_kv {
            buf.zeroize();
            buf.clear();
        }
        for (dst, src) in self.enc_ctx_kv.iter_mut().zip(zero_enc_kv.iter()) {
            dst.zeroize();
            dst.clear();
            dst.extend_from_slice(src);
        }
        for (dst, src) in self.dec_ctx_kv.iter_mut().zip(zero_dec_kv.iter()) {
            dst.zeroize();
            dst.clear();
            dst.extend_from_slice(src);
        }
    }

    fn zeroize_all(&mut self) {
        self.cached_ids.zeroize();
        self.cached_ids.clear();
        for buf in &mut self.self_kv {
            buf.zeroize();
            buf.clear();
        }
        for buf in &mut self.enc_ctx_kv {
            buf.zeroize();
            buf.clear();
        }
        for buf in &mut self.dec_ctx_kv {
            buf.zeroize();
            buf.clear();
        }
    }
}

impl Drop for ContextSessionSlot {
    fn drop(&mut self) {
        self.zeroize_all();
    }
}

/// 当次推理准备就绪的只读前文 KV 切片视图（无拷贝直接传给编码器与多束解码器）。
pub(super) struct PreparedContext<'a> {
    pub(super) ctx_slots: usize,
    pub(super) enc_kvs: &'a [Vec<f32>],
    pub(super) dec_kvs: &'a [Vec<f32>],
}

/// 最近一次前文分词结果缓存（仅保存 SHA-256 摘要与 Token ID，不保留明文），
/// 消除单次击键中 `context_hash` 与 `prepare_session_context` 的重复分词与临时堆分配。
struct TokenizeCache {
    digest: Option<[u8; 32]>,
    full_ids: Vec<i64>,
    tail_hash: u64,
}

impl TokenizeCache {
    fn new() -> Self {
        Self {
            digest: None,
            full_ids: Vec::with_capacity(256),
            tail_hash: 0,
        }
    }

    fn clear_zeroize(&mut self) {
        self.digest = None;
        self.full_ids.zeroize();
        self.full_ids.clear();
        self.tail_hash = 0;
    }
}

/// Otoha v2 上下文编码器会话、固定 0 号 `Null-KV` 槽与多会话增量 LCP 缓存管理器。
pub(super) struct ContextRuntime {
    backend: Box<dyn ContextEncoderBackend>,
    arch: Arch,
    spec: ContextSpec,
    tokenizer: ContextTokenizer,
    base_hidden: usize,
    base_heads: usize,
    base_hd: usize,
    ctx_hd: usize,
    zero_enc_kv: Vec<Vec<f32>>,
    zero_dec_kv: Vec<Vec<f32>>,
    new_enc_kvs: Vec<Vec<f32>>,
    new_dec_kvs: Vec<Vec<f32>>,
    slots: Vec<ContextSessionSlot>,
    tick: u64,
    tok_cache: RefCell<TokenizeCache>,
    full_ids_buf: Vec<i64>,
    target_ids_buf: Vec<i64>,
    emb_buf: Vec<f32>,
    kv_scratch: Vec<f32>,
    last_lcp_reused: usize,
    last_delta_encoded: usize,
    last_hysteresis_reset: bool,
    last_ctx_slots: usize,
}

impl ContextRuntime {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        backend: Box<dyn ContextEncoderBackend>,
        arch: Arch,
        spec: ContextSpec,
        tokens: &[String],
        t2s_map: HashMap<char, char>,
        base_hidden: usize,
        base_heads: usize,
        null_k_floats: &[f32],
    ) -> Result<Self> {
        ensure!(
            spec.ctx_layers > 0
                && spec.ctx_layers <= 32
                && spec.ctx_heads > 0
                && spec.ctx_hidden > 0
                && spec.ctx_hidden.is_multiple_of(spec.ctx_heads)
                && spec.cross_attn_null_kv,
            "context_v2 架构参数不合法"
        );
        let base_hd = base_hidden / base_heads;
        let ctx_hd = spec.ctx_hidden / spec.ctx_heads;
        ensure!(
            (2..=128).contains(&ctx_hd) && ctx_hd.is_multiple_of(2),
            "context_v2 注意力头维度必须在 2..=128 且为偶数（实际 {ctx_hd}）"
        );
        let n_enc = spec.enc_ctx_layers.len();
        let n_dec = spec.dec_ctx_layers.len();
        let slot_floats = base_heads * base_hd;
        ensure!(
            null_k_floats.len() == (n_enc + n_dec) * slot_floats,
            "context_null_k.bin 浮点数量与注入层配置不匹配"
        );

        let tokenizer = ContextTokenizer::from_manifest(tokens, &spec, t2s_map)?;

        let mut zero_enc_kv = Vec::with_capacity(2 * n_enc);
        for i in 0..n_enc {
            let off = i * slot_floats;
            zero_enc_kv.push(null_k_floats[off..off + slot_floats].to_vec());
            zero_enc_kv.push(vec![0.0f32; slot_floats]);
        }
        let mut zero_dec_kv = Vec::with_capacity(2 * n_dec);
        for i in 0..n_dec {
            let off = (n_enc + i) * slot_floats;
            zero_dec_kv.push(null_k_floats[off..off + slot_floats].to_vec());
            zero_dec_kv.push(vec![0.0f32; slot_floats]);
        }

        let max_ctx_len = spec.max_ctx_len;
        let new_kv_cap = max_ctx_len * base_hidden;
        let new_enc_kvs = (0..2 * n_enc)
            .map(|_| Vec::with_capacity(new_kv_cap))
            .collect();
        let new_dec_kvs = (0..2 * n_dec)
            .map(|_| Vec::with_capacity(new_kv_cap))
            .collect();

        Ok(Self {
            backend,
            arch,
            spec,
            tokenizer,
            base_hidden,
            base_heads,
            base_hd,
            ctx_hd,
            zero_enc_kv,
            zero_dec_kv,
            new_enc_kvs,
            new_dec_kvs,
            slots: Vec::with_capacity(MAX_CACHED_SESSIONS),
            tick: 0,
            tok_cache: RefCell::new(TokenizeCache::new()),
            full_ids_buf: Vec::with_capacity(256),
            target_ids_buf: Vec::with_capacity(max_ctx_len),
            emb_buf: Vec::with_capacity(max_ctx_len * base_hidden),
            kv_scratch: Vec::with_capacity((1 + max_ctx_len) * base_hidden),
            last_lcp_reused: 0,
            last_delta_encoded: 0,
            last_hysteresis_reset: false,
            last_ctx_slots: 1,
        })
    }

    /// 供缓存键调用：计算前文文本对应的 64 位规范指纹（空串或无有效 token 返回 `0`）。
    ///
    /// 同步将完整分词结果写入复用的 `tok_cache`，供紧随其后的 `prepare_session_context` 直接复用。
    pub(super) fn context_hash(&self, ctx_text: Option<&str>) -> u64 {
        let Some(text) = ctx_text.filter(|s| !s.is_empty()) else {
            return 0;
        };
        let digest: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        let mut cache = self.tok_cache.borrow_mut();
        if cache.digest == Some(digest) {
            return cache.tail_hash;
        }
        self.tokenizer.encode_full(text, &mut cache.full_ids);
        let max_len = self.spec.max_ctx_len;
        let tail = if cache.full_ids.len() > max_len {
            &cache.full_ids[cache.full_ids.len() - max_len..]
        } else {
            &cache.full_ids[..]
        };
        let h = hash_context_ids(tail);
        cache.digest = Some(digest);
        cache.tail_hash = h;
        h
    }

    /// 仅用于微基准测试或冷启动：清除指定会话的前文 KV 缓存并清零敏感内存。
    pub(super) fn clear_session(&mut self, session_id: u64) {
        if let Some(pos) = self.slots.iter().position(|s| s.session_id == session_id) {
            let mut slot = self.slots.swap_remove(pos);
            slot.zeroize_all();
        }
    }

    /// 供加密诊断语料采集调用：导出当前会话送入因果上下文编码器的精确 Token ID 与可读文本。
    pub(super) fn snapshot_trace(
        &self,
        session_id: u64,
        ctx_text: Option<&str>,
        base_tokens: &[String],
    ) -> ContextEncoderTrace {
        let raw_text = ctx_text.unwrap_or("");
        let (ids, ctx_slots) = if raw_text.is_empty() {
            // 空前文走 0 号 Null-KV 槽，绝不复用同会话上一句残留的 cached_ids
            (Vec::new(), 1)
        } else {
            let mut probe = Vec::with_capacity(self.spec.max_ctx_len);
            self.tokenizer.encode(raw_text, &mut probe);
            if probe.is_empty() {
                (Vec::new(), 1)
            } else if let Some(slot) = self.slots.iter().find(|s| s.session_id == session_id)
                && !slot.cached_ids.is_empty()
                && probe.ends_with(&slot.cached_ids)
            {
                (slot.cached_ids.clone(), 1 + slot.cached_ids.len())
            } else {
                let slots = 1 + probe.len();
                (probe, slots)
            }
        };
        let hash = hash_context_ids(&ids);
        let tokens_readable = ids
            .iter()
            .map(|&id| self.tokenizer.decode_id(id, base_tokens, &self.spec.extra_tokens))
            .collect();
        ContextEncoderTrace {
            model_has_context_v2: true,
            context_before_cursor: raw_text.to_owned(),
            token_ids: ids,
            tokens_readable,
            lcp_reused_len: self.last_lcp_reused,
            delta_encoded_len: self.last_delta_encoded,
            total_ctx_slots: ctx_slots,
            hysteresis_reset: self.last_hysteresis_reset,
            context_hash: hash,
        }
    }

    /// 热挂载或清空稀疏 JumpReLU SAE 特征补丁，并清零所有前文 KV 缓存。
    pub(super) fn set_sae_patch(&mut self, patch: Option<Arc<SaePatchSet>>) {
        self.backend.set_sae_patch(patch);
        self.clear_all_zeroize();
    }

    /// 隐私模式激活、总开关关闭或模型热切换时，立即擦除全部会话前文缓存与临时缓冲区。
    pub(super) fn clear_all_zeroize(&mut self) {
        for slot in &mut self.slots {
            slot.zeroize_all();
        }
        self.slots.clear();
        self.tok_cache.get_mut().clear_zeroize();
        self.full_ids_buf.zeroize();
        self.full_ids_buf.clear();
        self.target_ids_buf.zeroize();
        self.target_ids_buf.clear();
        self.emb_buf.zeroize();
        self.emb_buf.clear();
        self.kv_scratch.zeroize();
        self.kv_scratch.clear();
        self.backend.clear_scratch_zeroize();
        for buf in &mut self.new_enc_kvs {
            buf.zeroize();
            buf.clear();
        }
        for buf in &mut self.new_dec_kvs {
            buf.zeroize();
            buf.clear();
        }
    }

    /// 焦点切入时的异步预热入口：提前将前文编入热 KV 槽，不返回视图。
    pub(super) fn warmup_session_context(
        &mut self,
        session_id: u64,
        ctx_text: &str,
        lm_head: &LmHead,
    ) -> Result<()> {
        let _ = self.prepare_session_context(session_id, Some(ctx_text), lm_head)?;
        Ok(())
    }

    /// 按统一 LCP + `[48, 64]` 迟滞滑窗状态机更新会话上下文 KV 缓存并返回只读切片视图。
    ///
    /// - 空前文：直接返回固定 0 号 `Null-KV` 槽（长度 1），0 次 ONNX 调用；
    /// - 短中篇（`<= 64`）：严格精确 LCP；
    /// - 长文档（`> 64`）：`[48, 64]` 迟滞分块滑窗，超 64 时一次性重置至末尾 48 token，后续连续 4–5 句纯增量追加。
    pub(super) fn prepare_session_context(
        &mut self,
        session_id: u64,
        ctx_text: Option<&str>,
        lm_head: &LmHead,
    ) -> Result<PreparedContext<'_>> {
        let Some(text) = ctx_text.filter(|s| !s.is_empty()) else {
            self.last_lcp_reused = 0;
            self.last_delta_encoded = 0;
            self.last_hysteresis_reset = false;
            self.last_ctx_slots = 1;
            return Ok(PreparedContext {
                ctx_slots: 1,
                enc_kvs: &self.zero_enc_kv,
                dec_kvs: &self.zero_dec_kv,
            });
        };

        let digest: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        let cache = self.tok_cache.get_mut();
        if cache.digest == Some(digest) {
            self.full_ids_buf.clear();
            self.full_ids_buf.extend_from_slice(&cache.full_ids);
        } else {
            self.tokenizer.encode_full(text, &mut self.full_ids_buf);
            cache.full_ids.clear();
            cache.full_ids.extend_from_slice(&self.full_ids_buf);
            let max_len = self.spec.max_ctx_len;
            let tail = if cache.full_ids.len() > max_len {
                &cache.full_ids[cache.full_ids.len() - max_len..]
            } else {
                &cache.full_ids[..]
            };
            cache.digest = Some(digest);
            cache.tail_hash = hash_context_ids(tail);
        }
        if self.full_ids_buf.is_empty() {
            self.last_lcp_reused = 0;
            self.last_delta_encoded = 0;
            self.last_hysteresis_reset = false;
            self.last_ctx_slots = 1;
            return Ok(PreparedContext {
                ctx_slots: 1,
                enc_kvs: &self.zero_enc_kv,
                dec_kvs: &self.zero_dec_kv,
            });
        }

        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        let slot_idx = if let Some(pos) = self.slots.iter().position(|s| s.session_id == session_id) {
            self.slots[pos].last_used = tick;
            pos
        } else if self.slots.len() < MAX_CACHED_SESSIONS {
            self.slots.push(ContextSessionSlot::new_with_null_slots(
                session_id,
                tick,
                self.spec.ctx_layers,
                self.spec.max_ctx_len,
                self.spec.ctx_heads * self.ctx_hd,
                self.base_heads * self.base_hd,
                &self.zero_enc_kv,
                &self.zero_dec_kv,
            ));
            self.slots.len() - 1
        } else {
            let evict_idx = self
                .slots
                .iter()
                .enumerate()
                .min_by_key(|(_, s)| s.last_used)
                .map(|(i, _)| i)
                .unwrap_or(0);
            self.slots[evict_idx].reset_to_null(&self.zero_enc_kv, &self.zero_dec_kv);
            self.slots[evict_idx].session_id = session_id;
            self.slots[evict_idx].last_used = tick;
            evict_idx
        };

        let (win_start, lcp) = select_hysteresis_window(
            &self.full_ids_buf,
            &self.slots[slot_idx].cached_ids,
            self.spec.max_ctx_len,
            HYSTERESIS_REFILL_LEN,
        );
        self.target_ids_buf.clear();
        self.target_ids_buf
            .extend_from_slice(&self.full_ids_buf[win_start..]);
        self.full_ids_buf.zeroize();
        self.full_ids_buf.clear();

        let target_len = self.target_ids_buf.len();
        let old_len = self.slots[slot_idx].cached_ids.len();
        self.last_lcp_reused = lcp;
        self.last_delta_encoded = target_len.saturating_sub(lcp);
        self.last_hysteresis_reset = win_start > 0 && lcp == 0;
        self.last_ctx_slots = 1 + target_len;

        // 1. 若存在尾部回退、截断或滑窗重置，先截断并擦尾或重置到 lcp
        if lcp < old_len {
            if lcp == 0 {
                self.slots[slot_idx].reset_to_null(&self.zero_enc_kv, &self.zero_dec_kv);
            } else {
                let slot = &mut self.slots[slot_idx];
                slot.cached_ids[lcp..].zeroize();
                slot.cached_ids.truncate(lcp);
                for buf in &mut slot.self_kv {
                    truncate_kv_heads(buf, self.spec.ctx_heads, old_len, lcp, self.ctx_hd);
                }
                for buf in &mut slot.enc_ctx_kv {
                    truncate_kv_heads(buf, self.base_heads, 1 + old_len, 1 + lcp, self.base_hd);
                }
                for buf in &mut slot.dec_ctx_kv {
                    truncate_kv_heads(buf, self.base_heads, 1 + old_len, 1 + lcp, self.base_hd);
                }
            }
        }

        // 2. 若仍有未编码的增量片段，调用一次融合 context_encoder.onnx 追加 KV
        if lcp < target_len {
            let delta_ids = &self.target_ids_buf[lcp..];
            let delta_len = delta_ids.len();
            let base_vocab = self.tokenizer.base_vocab_size();
            self.emb_buf.clear();
            self.emb_buf.resize(delta_len * self.base_hidden, 0.0);
            for (pos, &tid) in delta_ids.iter().enumerate() {
                if tid >= 0 && tid < base_vocab {
                    let row = (tid as usize) * self.base_hidden;
                    let dst = pos * self.base_hidden;
                    self.emb_buf[dst..dst + self.base_hidden]
                        .copy_from_slice(&lm_head.weights[row..row + self.base_hidden]);
                }
            }

            let slot = &mut self.slots[slot_idx];
            self.backend.run_incremental(
                self.arch,
                &self.emb_buf[..],
                delta_ids,
                lcp,
                &mut slot.self_kv,
                &mut self.kv_scratch,
                &mut self.new_enc_kvs,
                &mut self.new_dec_kvs,
            )?;
            for (i, new_kv) in self.new_enc_kvs.iter_mut().enumerate() {
                append_kv_heads(
                    &mut slot.enc_ctx_kv[i],
                    1 + lcp,
                    new_kv,
                    delta_len,
                    self.base_heads,
                    self.base_hd,
                    &mut self.kv_scratch,
                );
                new_kv.zeroize();
            }
            for (i, new_kv) in self.new_dec_kvs.iter_mut().enumerate() {
                append_kv_heads(
                    &mut slot.dec_ctx_kv[i],
                    1 + lcp,
                    new_kv,
                    delta_len,
                    self.base_heads,
                    self.base_hd,
                    &mut self.kv_scratch,
                );
                new_kv.zeroize();
            }
            slot.cached_ids.extend_from_slice(delta_ids);
        }

        let slot = &self.slots[slot_idx];
        Ok(PreparedContext {
            ctx_slots: 1 + slot.cached_ids.len(),
            enc_kvs: &slot.enc_ctx_kv,
            dec_kvs: &slot.dec_ctx_kv,
        })
    }
}

impl Drop for ContextRuntime {
    fn drop(&mut self) {
        self.clear_all_zeroize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tokenizer() -> ContextTokenizer {
        let mut tokens = vec![
            "<pad>".to_owned(),
            "<bos>".to_owned(),
            "<eos>".to_owned(),
            "<unk>".to_owned(),
        ];
        for ch in ["今", "天", "会", "议", "测", "试"] {
            tokens.push(ch.to_owned());
        }
        let extra_tokens: Vec<String> = [
            "，", "。", "？", "！", "、", "；", "：", "（", "）", "“", "”", "‘", "’", "《", "》",
            "—", "…", "·", ",", ".", "?", "!", ";", ":", "-", "/", "\n", "<TURN>", "<NUM>",
            "<EN>", "<OTHER>", "<HARD_BREAK>",
        ]
        .into_iter()
        .map(ToOwned::to_owned)
        .collect();
        let spec = ContextSpec {
            ctx_layers: 3,
            ctx_hidden: 256,
            ctx_heads: 4,
            max_ctx_len: 8,
            enc_ctx_layers: vec![6],
            dec_ctx_layers: vec![1, 3],
            cross_attn_null_kv: true,
            base_vocab_size: tokens.len(),
            extra_tokens,
        };
        ContextTokenizer::from_manifest(
            &tokens,
            &spec,
            HashMap::from([('會', '会'), ('議', '议'), ('測', '测'), ('試', '试')]),
        )
        .unwrap()
    }

    #[test]
    fn tokenizer_handles_aliases_folding_t2s_and_hard_break() {
        let tok = sample_tokenizer();
        let mut out = Vec::new();
        // base_vocab_size = 10 -> 10='，', 17='（', 18='）', 36='\n', 37=<TURN>, 38=<NUM>, 39=<EN>, 40=<OTHER>
        tok.encode("今天(2026.12)GPT-5<TURN>會議測試", &mut out);
        // 繁体「會議測試」经轻量 T2S 归一至简体「会议测试」(6, 7, 8, 9)，无 <OTHER> 退化
        assert_eq!(out, vec![39, 34, 38, 37, 6, 7, 8, 9]);

        tok.encode("今天会议<HARD_BREAK>測試123.4%abc_1", &mut out);
        assert_eq!(out, vec![8, 9, 38, 39]);

        // 连续空白忽略，连续换行折叠为 1 个 '\n'
        tok.encode("今   \n\n天", &mut out);
        assert_eq!(out, vec![4, 36, 5]);

        // 显式控制标记 <NUM>/<EN>/<OTHER> 折叠、未知符号归并以及 decode_id 边界校验
        tok.encode("<NUM><NUM><EN><EN><OTHER><OTHER>😀😁", &mut out);
        assert_eq!(out, vec![38, 39, 40]);

        let base_tokens: Vec<String> = ["<pad>", "<bos>", "<eos>", "<unk>", "今", "天", "会", "议", "测", "试"]
            .into_iter()
            .map(ToOwned::to_owned)
            .collect();
        let extra_tokens: Vec<String> = [
            "，", "。", "？", "！", "、", "；", "：", "（", "）", "“", "”", "‘", "’", "《", "》",
            "—", "…", "·", ",", ".", "?", "!", ";", ":", "-", "/", "\n", "<TURN>", "<NUM>",
            "<EN>", "<OTHER>", "<HARD_BREAK>",
        ]
        .into_iter()
        .map(ToOwned::to_owned)
        .collect();
        // id == base_vocab_size(10) 必须落入 extra_tokens[0]（"，"），而非越界或回退 <ID:10>
        assert_eq!(tok.decode_id(4, &base_tokens, &extra_tokens), "今");
        assert_eq!(tok.decode_id(10, &base_tokens, &extra_tokens), "，");
        assert_eq!(tok.decode_id(37, &base_tokens, &extra_tokens), "<TURN>");
        assert_eq!(tok.decode_id(-1, &base_tokens, &extra_tokens), "<ID:-1>");
        assert_eq!(tok.decode_id(999, &base_tokens, &extra_tokens), "<ID:999>");
    }

    #[test]
    fn hysteresis_48_64_window_cuts_long_doc_cold_prefills_over_4x() {
        // 模拟长文档从 48 token 每次追加 4 token 连续增长至 128 token（共 21 轮）
        let doc: Vec<i64> = (100..228).collect();
        let mut cached: Vec<i64> = Vec::new();
        let mut cold_refills = 0usize;
        let mut inc_steps = 0usize;
        let mut zero_steps = 0usize;

        for cur_len in (48..=128).step_by(4) {
            let (start, lcp) = select_hysteresis_window(&doc[..cur_len], &cached, 64, 48);
            let target = &doc[start..cur_len];
            assert!(target.len() <= 64);
            if lcp == 0 {
                cold_refills += 1;
            } else if lcp < target.len() {
                inc_steps += 1;
            } else {
                zero_steps += 1;
            }
            cached = target.to_vec();
        }
        // 逐句滑窗在 68..=128 共 16 次都会冷重填；[48, 64] 迟滞滑窗仅触发 4 次（每涨 16+4=20 才重填 1 次，压缩 4x）
        assert!(cold_refills <= 5, "冷预填次数过多：{cold_refills}");
        assert!(inc_steps >= 15, "纯增量步数不足：{inc_steps}");
        assert_eq!(zero_steps, 0);

        // 重复命中（句内击键）零重算
        let (s_hit, lcp_hit) = select_hysteresis_window(&doc[..128], &cached, 64, 48);
        assert_eq!(lcp_hit, doc[s_hit..128].len());

        // 退格缩短 2 token：纯 O(1) 截断，无冷重填
        let (s_bs, lcp_bs) = select_hysteresis_window(&doc[..126], &cached, 64, 48);
        assert_eq!(lcp_bs, doc[s_bs..126].len());
    }

    #[test]
    fn kv_head_append_and_truncate_preserve_layout() {
        let heads = 2;
        let hd = 3;
        // 初始 1 槽（模拟 0 号 Null-KV）：head0=[1,2,3], head1=[10,11,12]
        let mut buf = vec![1.0, 2.0, 3.0, 10.0, 11.0, 12.0];
        // 追加 2 槽：head0=[4,5,6, 7,8,9], head1=[13,14,15, 16,17,18]
        let delta = vec![4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18.0];
        let mut scratch = Vec::new();
        append_kv_heads(&mut buf, 1, &delta, 2, heads, hd, &mut scratch);
        assert_eq!(
            buf,
            vec![
                1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0,
                10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18.0
            ]
        );
        // 截断回 2 槽（保留 0 号 Null-KV + 第 1 槽）
        truncate_kv_heads(&mut buf, heads, 3, 2, hd);
        assert_eq!(
            buf,
            vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0]
        );
    }
}
