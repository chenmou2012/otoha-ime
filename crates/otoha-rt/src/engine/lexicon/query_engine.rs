//! 统一词库查询引擎门面（`LexiconQueryEngine`）：透明屏蔽单层 `OLEX v1` 与多层 `OLP v1.0` 词库栈差异。
//!
//! - 当未挂载任何外部 OLP 扩展包时，热路径全部走零堆分配的 `OLEX v1` 直通查询；
//! - 当挂载了 1 个或多个外部 OLP 包（`base` / `domain` / `patch` / `mapping`）时，自动经由
//!   `LexiconStack` 执行跨包音节 ID 桥接、权重归一化、量纲锚定与高优层墓碑屏蔽。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    AbbrSyllableGroup, Lexicon, StackedAbbrPhraseMatch, StackedLexiconEntry, TailCharMatch,
    olex_v2::FLAG_NO_S2T,
    stack::LexiconStack,
};
use crate::package::olp::OlpRole;

/// 只读、轻量可复制的统一词库查询引擎视图。
#[derive(Clone, Copy)]
pub struct LexiconQueryEngine<'a> {
    base: &'a Lexicon,
    stack: Option<&'a LexiconStack>,
}

impl<'a> LexiconQueryEngine<'a> {
    /// 仅基于单个 `OLEX v1` 词库构造查询引擎（用于无外部 OLP 或单元测试）。
    #[inline]
    pub fn from_lexicon(base: &'a Lexicon) -> Self {
        Self { base, stack: None }
    }

    /// 基于内嵌基础词库与可选多层 `LexiconStack` 构造统一查询引擎。
    #[inline]
    pub fn new(base: &'a Lexicon, stack: Option<&'a LexiconStack>) -> Self {
        Self { base, stack }
    }

    /// 返回底层基础词库引用（供音节表字符串与静态元信息读取）。
    #[inline]
    pub fn base(&self) -> &'a Lexicon {
        self.base
    }

    /// 当且仅当存在除内嵌回退层外的外部 OLP 层时返回活跃词库栈。
    #[inline]
    fn active_stack(&self) -> Option<&'a LexiconStack> {
        self.stack.filter(|s| s.has_external_layers())
    }

    /// 返回是否启用了外部 OLP 词库层。
    #[inline]
    pub fn has_external_olp(&self) -> bool {
        self.active_stack().is_some()
    }

    /// 按 1-based 全局音节 ID 返回标准音节文本。
    #[inline]
    pub fn syllable_str(&self, id: u16) -> &'a str {
        self.base.syllable_str(id)
    }

    /// 返回活跃词库支持的最大词组音节长度（无外部长词 OLP 时为 4，上限 8）。
    #[inline]
    pub fn max_phrase_len(&self) -> usize {
        self.active_stack()
            .map(|s| s.max_phrase_len().clamp(4, 8))
            .unwrap_or(4)
    }

    /// 词图切分热路径：查询单音节的最高有效归一化对数概率。
    #[inline]
    pub fn top_single_log_prob(&self, lex_id: u16) -> Option<f64> {
        if let Some(stack) = self.active_stack() {
            return stack.top_span_log_prob_by_ids(self.base, &[lex_id]);
        }
        let w = self.base.top_single_weight(lex_id);
        if w == 0 {
            None
        } else {
            Some((f64::from(w) + 1.0).ln() - self.base.log_z_single())
        }
    }

    /// 词图切分热路径：查询 `2..=8` 音节词组的最高有效归一化对数概率。
    #[inline]
    pub fn top_phrase_log_prob(&self, lex_ids: &[u16]) -> Option<f64> {
        let len = lex_ids.len();
        if !(2..=8).contains(&len) {
            return None;
        }
        if let Some(stack) = self.active_stack() {
            return stack.top_span_log_prob_by_ids(self.base, lex_ids);
        }
        if len > 4 {
            return None;
        }
        self.base
            .top_phrase_weight(lex_ids)
            .map(|w| (f64::from(w) + 1.0).ln() - self.base.log_z_phrase())
    }

    /// 判断两个音节是否构成任意未被高优层墓碑屏蔽的二字词。
    #[inline]
    pub fn has_any_phrase_2(&self, s0: u16, s1: u16) -> bool {
        if let Some(stack) = self.active_stack() {
            return stack
                .top_span_log_prob_by_ids(self.base, &[s0, s1])
                .is_some();
        }
        self.base.has_any_phrase_2(s0, s1)
    }

    /// 统一查询单音节融合单字列表（含多 OLP 权重合并、置顶提示与墓碑屏蔽）。
    pub fn query_single_chars(&self, lex_id: u16, limit: usize) -> Vec<StackedLexiconEntry> {
        if limit == 0 {
            return Vec::new();
        }
        if let Some(stack) = self.active_stack() {
            let syl = self.base.syllable_str(lex_id);
            if syl.is_empty() {
                return Vec::new();
            }
            return stack.query_words(&[syl], limit);
        }
        let log_z = self.base.log_z_single();
        self.base
            .single_chars(lex_id, limit)
            .into_iter()
            .map(|e| StackedLexiconEntry {
                text: e.text.to_owned(),
                score: (f64::from(e.weight) + 1.0).ln() - log_z,
                entry_flags: 0,
                tags: Vec::new(),
                pin_top_hint: false,
                source_pack_id: "_embedded_base".to_owned(),
                source_role: OlpRole::Base,
            })
            .collect()
    }

    /// 统一查询 `1..=32` 音节融合词条（支持 OLEX v1 1–4 字与 OLEX v2 1–32 字、置顶提示与墓碑屏蔽）。
    pub fn query_words_by_ids(&self, lex_ids: &[u16], limit: usize) -> Vec<StackedLexiconEntry> {
        if lex_ids.is_empty() || limit == 0 {
            return Vec::new();
        }
        if let Some(stack) = self.active_stack() {
            let mut syls: Vec<&str> = Vec::with_capacity(lex_ids.len());
            for &id in lex_ids {
                let s = self.base.syllable_str(id);
                if s.is_empty() {
                    return Vec::new();
                }
                syls.push(s);
            }
            return stack.query_words(&syls, limit);
        }
        match lex_ids.len() {
            1 => self.query_single_chars(lex_ids[0], limit),
            2..=4 => {
                let log_z = self.base.log_z_phrase();
                self.base
                    .query_phrases(lex_ids, limit)
                    .into_iter()
                    .map(|e| StackedLexiconEntry {
                        text: e.text.to_owned(),
                        score: (f64::from(e.weight) + 1.0).ln() - log_z,
                        entry_flags: 0,
                        tags: Vec::new(),
                        pin_top_hint: false,
                        source_pack_id: "_embedded_base".to_owned(),
                        source_role: OlpRole::Base,
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// 按原始近似频次权重返回 `2..=4`（及外部 OLP 长词）融合词条，供习惯重排器与既有评分口径衔接。
    pub fn query_phrases_with_weight(
        &self,
        lex_ids: &[u16],
        limit: usize,
    ) -> Vec<(StackedLexiconEntry, u32)> {
        if lex_ids.len() < 2 || limit == 0 {
            return Vec::new();
        }
        if let Some(stack) = self.active_stack() {
            let entries = self.query_words_by_ids(lex_ids, limit);
            let log_z = self.base.log_z_phrase();
            return entries
                .into_iter()
                .map(|e| {
                    // 将对数先验映射回与 OLEX v1 权重同量纲的正整数，供 `merge_and_rerank_homophones` 使用
                    let approx_w = (e.score + log_z).clamp(0.0, 22.0).exp().round() as u32;
                    let w = approx_w.max(if e.source_role != OlpRole::Base {
                        // 外部领域词即使来自 RelativeBoost 也保留合理最小排序权
                        let _ = stack;
                        50
                    } else {
                        1
                    });
                    (e, w)
                })
                .collect();
        }
        if lex_ids.len() > 4 {
            return Vec::new();
        }
        let log_z = self.base.log_z_phrase();
        self.base
            .query_phrases(lex_ids, limit)
            .into_iter()
            .map(|e| {
                let entry = StackedLexiconEntry {
                    text: e.text.to_owned(),
                    score: (f64::from(e.weight) + 1.0).ln() - log_z,
                    entry_flags: 0,
                    tags: Vec::new(),
                    pin_top_hint: false,
                    source_pack_id: "_embedded_base".to_owned(),
                    source_role: OlpRole::Base,
                };
                (entry, e.weight)
            })
            .collect()
    }

    /// 判断 `lex_ids` 对应的活跃词库栈中是否存在精确匹配 `text` 且未被墓碑屏蔽的词条。
    pub fn has_phrase(&self, lex_ids: &[u16], text: &str) -> bool {
        if lex_ids.len() < 2 || text.is_empty() {
            return false;
        }
        if let Some(stack) = self.active_stack() {
            let mut syls: Vec<&str> = Vec::with_capacity(lex_ids.len());
            for &id in lex_ids {
                let s = self.base.syllable_str(id);
                if s.is_empty() {
                    return false;
                }
                syls.push(s);
            }
            return stack.lex_has_word(&syls, text);
        }
        self.base.has_phrase(lex_ids, text)
    }

    /// 跨层未完音节尾字经典词库续写。
    pub fn complete_tail_char(
        &self,
        prev_ids: &[u16],
        base_text: &str,
        tail_ids: &[u16],
    ) -> Option<TailCharMatch> {
        if let Some(stack) = self.active_stack() {
            return stack.complete_tail_char_by_ids(self.base, prev_ids, base_text, tail_ids);
        }
        self.base.complete_tail_char(prev_ids, base_text, tail_ids)
    }

    /// 声母简拼直查候选词（优先外部 `OLEX v2 base` 包的倒排索引，自动过滤高优 OLP 层墓碑屏蔽词条）。
    pub fn query_abbr_phrases(&self, tokens: &[&str], limit: usize) -> Vec<StackedAbbrPhraseMatch> {
        if let Some(stack) = self.active_stack()
            && let Some(ext) = stack.query_external_base_abbr_phrases(self.base, tokens, limit)
        {
            return ext;
        }
        let raw = self.base.query_abbr_phrases(tokens, limit.saturating_mul(2).max(16));
        let tomb_stack = self.active_stack().filter(|s| s.has_any_tombstone_layer());
        let mut out = Vec::with_capacity(limit.min(raw.len()));
        for m in raw {
            if let Some(stack) = tomb_stack {
                let syls: Vec<&str> = m.syl_ids[..m.syl_len]
                    .iter()
                    .map(|&id| self.base.syllable_str(id))
                    .collect();
                if stack.is_base_entry_tombstoned(m.text, &syls) {
                    continue;
                }
            }
            out.push(StackedAbbrPhraseMatch {
                text: m.text.to_owned(),
                weight: m.weight,
                syl_ids: m.syl_ids,
                syl_len: m.syl_len,
            });
            if out.len() >= limit {
                break;
            }
        }
        out
    }

    /// 声母/混拼词图还音音节分组查询（优先外部 `OLEX v2 base` 包，叠加墓碑层过滤）。
    pub fn query_abbr_syllable_groups(
        &self,
        tokens: &[(&str, bool)],
        allow_last_expand: bool,
        limit: usize,
    ) -> Vec<AbbrSyllableGroup> {
        if let Some(stack) = self.active_stack()
            && let Some(ext) = stack.query_external_base_abbr_syllable_groups(
                self.base,
                tokens,
                allow_last_expand,
                limit,
            )
        {
            return ext;
        }
        let groups = self
            .base
            .query_abbr_syllable_groups(tokens, allow_last_expand, limit);
        let Some(stack) = self.active_stack().filter(|s| s.has_any_tombstone_layer()) else {
            return groups;
        };
        groups
            .into_iter()
            .filter(|g| {
                stack
                    .top_span_log_prob_by_ids(self.base, &g.syl_ids[..g.syl_len])
                    .is_some()
            })
            .collect()
    }

    /// 统一简体转繁体（优先活跃 OLP 栈，自动尊重 `FLAG_NO_S2T` 标志位）。
    pub fn convert_s2t(&self, text: &str, entry_flags: u16) -> String {
        if (entry_flags & FLAG_NO_S2T) != 0 || text.is_empty() {
            return text.to_owned();
        }
        if let Some(stack) = self.active_stack() {
            return stack.convert_s2t(text, entry_flags);
        }
        self.base.convert_s2t(text)
    }

    /// 繁体归简（用于续写已锁定前文归一化）。
    #[inline]
    pub fn convert_t2s_chars(&self, text: &str) -> String {
        self.base.convert_t2s_chars(text)
    }

    /// 统一查询中文词条对应 Emoji 列表（优先活跃 OLP 栈）。
    pub fn lookup_emoji(&self, word: &str) -> Vec<String> {
        if let Some(stack) = self.active_stack() {
            return stack.lookup_emoji(word);
        }
        self.base
            .lookup_emoji(word)
            .into_iter()
            .take(8)
            .map(ToOwned::to_owned)
            .collect()
    }

    /// 返回基础词库单字权重表总和自然对数（供简拼还音归一化）。
    #[inline]
    pub fn log_z_single(&self) -> f64 {
        self.base.log_z_single()
    }

    /// 返回基础词库词组权重表总和自然对数（供简拼还音归一化）。
    #[inline]
    pub fn log_z_phrase(&self) -> f64 {
        self.base.log_z_phrase()
    }
}
