//! 神经 Beam-5 势能浅融合（Potential-based Shallow Fusion）计划构建与零残留势能求值。
//!
//! 仅对已毕业（`active`）的词库外新词或词库极冷门词激活有界势能，单字与观察态词条绝不注入。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    index::{LearnedPhraseRecord, LearningIndex},
    types::{MAX_LEARNED_WORD_CHARS, MIN_LEARNED_WORD_CHARS, unix_now_secs},
};
use std::collections::HashMap;

/// 词库外（OOV）2 字已生效专名的势能上限（nats）。
const OOV_CAP_2: f32 = 6.8;
/// 词库外（OOV）3～6 字已生效专名的势能上限（nats）。
const OOV_CAP_3_PLUS: f32 = 9.0;
/// 词库冷门专名（rank >= 6）2 字势能上限（nats，更克制，避免压制语境）。
const RARE_LEX_CAP_2: f32 = 5.2;
/// 词库冷门专名（rank >= 6）3～4 字势能上限（nats）。
const RARE_LEX_CAP_3_PLUS: f32 = 7.0;
/// 证据强度平滑半饱和常数。
const PHRASE_STRENGTH_K: f32 = 1.4;
/// 已毕业 OOV 专名在零连续犯错时的基础意图加成（覆盖常见 DPO 锐化对数概率差）。
const ACTIVE_OOV_INTENT_BOOST: f32 = 1.5;
/// 部分前缀匹配阶段的前瞻势能系数（完成跨度时自动伸缩归并，中途分叉自动归零）。
const LOOKAHEAD_GAMMA: f32 = 0.75;
/// 单跨度模糊音组合展开上限，避免长串模糊音导致组合爆炸。
const MAX_FUZZY_SPAN_COMBOS: usize = 16;

/// 单个可匹配跨度偏置条目。
#[derive(Debug, Clone)]
pub struct BiasSpan {
    pub start: usize,
    pub len: usize,
    pub tokens: Vec<usize>,
    pub bonus: f32,
}

/// 绑定到单次神经解码音节序列的轻量化势能浅融合计划。
#[derive(Debug, Clone)]
pub struct BeamBiasPlan {
    pub spans: Vec<BiasSpan>,
    /// 供 `ComposeLruCache` 区分不同偏置态的稳定指纹（无偏置时为 0）。
    pub fingerprint: u64,
}

impl BeamBiasPlan {
    /// 构建针对本次解码的势能浅融合计划；若无任何已生效词条命中则返回 `None`。
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        index: &LearningIndex,
        py: &[String],
        fuzzy_alts: Option<&[Vec<String>]>,
        token_ids: &HashMap<String, usize>,
        syllables: &HashMap<String, i64>,
        legal_by_id: &[Vec<usize>],
    ) -> Option<Self> {
        let seq_len = py.len();
        if seq_len < MIN_LEARNED_WORD_CHARS || index.is_empty() {
            return None;
        }
        let now_ts = unix_now_secs();

        // 用 `(start, tokens)` 去重合并相同跨度的词级奖励
        let mut merged: HashMap<(usize, Vec<usize>), f32> = HashMap::new();

        let max_span = seq_len.min(MAX_LEARNED_WORD_CHARS);
        let mut key_buf = String::with_capacity(48);
        for start in 0..seq_len {
            let limit = (seq_len - start).min(max_span);
            for len in MIN_LEARNED_WORD_CHARS..=limit {
                let mut candidates_records: Vec<&LearnedPhraseRecord> = Vec::new();
                key_buf.clear();
                for (off, s) in py[start..start + len].iter().enumerate() {
                    if off > 0 {
                        key_buf.push(' ');
                    }
                    key_buf.push_str(s);
                }
                for rec in index.lookup_exact_active(&key_buf, now_ts) {
                    candidates_records.push(rec);
                }

                // 模糊音启用时，按小预算补充等价音节组合的已生效词条
                if let Some(alts) = fuzzy_alts {
                    let slice = &alts[start..start + len];
                    if slice.iter().any(|g| g.len() > 1) {
                        let mut combos: Vec<Vec<&str>> = vec![Vec::with_capacity(len)];
                        for group in slice {
                            let mut next = Vec::new();
                            for prefix in &combos {
                                for s in group {
                                    if next.len() >= MAX_FUZZY_SPAN_COMBOS {
                                        break;
                                    }
                                    let mut item = prefix.clone();
                                    item.push(s.as_str());
                                    next.push(item);
                                }
                                if next.len() >= MAX_FUZZY_SPAN_COMBOS {
                                    break;
                                }
                            }
                            combos = next;
                        }
                        for combo in combos {
                            let fk = combo.join(" ");
                            if fk == key_buf {
                                continue;
                            }
                            for rec in index.lookup_exact_active(&fk, now_ts) {
                                if !candidates_records.iter().any(|r| r.word == rec.word) {
                                    candidates_records.push(rec);
                                }
                            }
                        }
                    }
                }

                for rec in candidates_records {
                    let Some(toks) = word_to_legal_tokens(
                        &rec.word,
                        &py[start..start + len],
                        fuzzy_alts.map(|a| &a[start..start + len]),
                        token_ids,
                        syllables,
                        legal_by_id,
                    ) else {
                        continue;
                    };
                    let bonus = phrase_beam_bonus(rec, len, now_ts);
                    if bonus > 0.0 {
                        let entry = merged.entry((start, toks)).or_insert(0.0);
                        *entry = entry.max(bonus);
                    }
                }
            }
        }

        if merged.is_empty() {
            return None;
        }

        let mut spans: Vec<BiasSpan> = merged
            .into_iter()
            .map(|((start, tokens), bonus)| BiasSpan {
                start,
                len: tokens.len(),
                tokens,
                bonus,
            })
            .collect();
        spans.sort_by(|a, b| {
            a.start
                .cmp(&b.start)
                .then_with(|| a.len.cmp(&b.len))
                .then_with(|| a.tokens.cmp(&b.tokens))
        });

        let fingerprint = compute_plan_fingerprint(&spans);
        Some(Self { spans, fingerprint })
    }

    /// 计算前缀历史 `hist` 对应的势能 `Phi(hist)`（基于不重叠最优跨度动态规划 + 活跃前缀前瞻）。
    pub fn potential(&self, hist: &[usize]) -> f32 {
        self.potential_impl(hist, None)
    }

    /// 计算在前缀 `hist` 后追加候选 `next_token` 后的势能 `Phi(hist + [next_token])`。
    pub fn potential_with_next(&self, hist: &[usize], next_token: usize) -> f32 {
        self.potential_impl(hist, Some(next_token))
    }

    fn potential_impl(&self, hist: &[usize], next_token: Option<usize>) -> f32 {
        let base_len = hist.len();
        let pos = base_len + usize::from(next_token.is_some());
        if pos == 0 || self.spans.is_empty() {
            return 0.0;
        }
        let token_at = |i: usize| -> usize {
            if i < base_len {
                hist[i]
            } else {
                next_token.unwrap_or(0)
            }
        };

        // 栈上 DP：对齐模型最大长度上限（256 音节），避免超过 64 字长句截断势能计算。
        let mut dp = [0.0f32; 257];
        let max_p = pos.min(256);
        for p in 1..=max_p {
            let mut best = dp[p - 1];
            for span in &self.spans {
                if span.start + span.len == p {
                    let mut eq = true;
                    for off in 0..span.len {
                        if token_at(span.start + off) != span.tokens[off] {
                            eq = false;
                            break;
                        }
                    }
                    if eq {
                        let cand = dp[span.start] + span.bonus;
                        if cand > best {
                            best = cand;
                        }
                    }
                }
            }
            dp[p] = best;
        }

        // 叠加处于活跃前缀匹配中的临时前瞻势能；若下一步分叉则自动扣回，零残留
        let mut best_total = dp[max_p];
        for span in &self.spans {
            if span.start < max_p && span.start + span.len > max_p {
                let matched = max_p - span.start;
                let mut eq = true;
                for off in 0..matched {
                    if token_at(span.start + off) != span.tokens[off] {
                        eq = false;
                        break;
                    }
                }
                if eq {
                    let lookahead =
                        LOOKAHEAD_GAMMA * (matched as f32 / span.len as f32) * span.bonus;
                    let cand = dp[span.start] + lookahead;
                    if cand > best_total {
                        best_total = cand;
                    }
                }
            }
        }
        best_total
    }
}

/// 根据已生效词条的来源类型、有效强度（含时间半衰期与犯错退让）计算有界总偏置。
fn phrase_beam_bonus(rec: &LearnedPhraseRecord, len: usize, now_ts: i64) -> f32 {
    let mut eff = rec.effective_strength(now_ts) as f32;
    if eff <= 0.0 {
        return 0.0;
    }
    let is_rare_lex = rec.origin == "rare_lex";
    if !is_rare_lex && rec.consecutive_rejects == 0 {
        eff += ACTIVE_OOV_INTENT_BOOST;
    }
    let cap = if is_rare_lex {
        if len <= 2 {
            RARE_LEX_CAP_2
        } else {
            RARE_LEX_CAP_3_PLUS
        }
    } else if len <= 2 {
        OOV_CAP_2
    } else {
        OOV_CAP_3_PLUS
    };
    cap * (eff / (eff + PHRASE_STRENGTH_K))
}

/// 将目标词映射为模型词表 ID，并校验每个字均位于对应位置的音节合法汉字集合内。
fn word_to_legal_tokens(
    word: &str,
    py_slice: &[String],
    fuzzy_slice: Option<&[Vec<String>]>,
    token_ids: &HashMap<String, usize>,
    syllables: &HashMap<String, i64>,
    legal_by_id: &[Vec<usize>],
) -> Option<Vec<usize>> {
    let chars: Vec<char> = word.chars().collect();
    if chars.len() != py_slice.len() {
        return None;
    }
    let mut out = Vec::with_capacity(chars.len());
    let mut buf = [0u8; 4];
    for (step, &ch) in chars.iter().enumerate() {
        let s = ch.encode_utf8(&mut buf);
        let tid = *token_ids.get(s)?;
        let mut legal = false;
        if let Some(fslice) = fuzzy_slice
            && let Some(group) = fslice.get(step)
            && group.len() > 1
        {
            for alt_syl in group {
                if let Some(&sid) = syllables.get(alt_syl)
                    && let Some(legals) = legal_by_id.get(sid as usize)
                    && legals.contains(&tid)
                {
                    legal = true;
                    break;
                }
            }
        } else if let Some(&sid) = syllables.get(&py_slice[step])
            && let Some(legals) = legal_by_id.get(sid as usize)
            && legals.contains(&tid)
        {
            legal = true;
        }
        if !legal {
            return None;
        }
        out.push(tid);
    }
    Some(out)
}

/// 计算非零 FNV-1a 偏置指纹（用于精确隔离不同学习状态下的推理缓存）。
fn compute_plan_fingerprint(spans: &[BiasSpan]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |acc: &mut u64, v: u64| {
        *acc ^= v;
        *acc = acc.wrapping_mul(0x0000_0100_0000_01B3);
    };
    for sp in spans {
        mix(&mut h, sp.start as u64);
        mix(&mut h, sp.len as u64);
        for &t in &sp.tokens {
            mix(&mut h, t as u64);
        }
        let q = (sp.bonus * 100.0).round().max(0.0) as u64;
        mix(&mut h, q);
    }
    if h == 0 { 1 } else { h }
}

#[cfg(test)]
mod tests {
    use super::*;

    type MockVocab = (HashMap<String, usize>, HashMap<String, i64>, Vec<Vec<usize>>);

    fn mock_vocab() -> MockVocab {
        let mut token_ids = HashMap::new();
        for (i, ch) in ["音", "羽", "乐", "输", "入", "书", "屋", "中", "国", "人", "画"]
            .iter()
            .enumerate()
        {
            token_ids.insert((*ch).to_owned(), i + 4);
        }
        let mut syllables = HashMap::new();
        let syl_list = ["yin", "yu", "le", "shu", "ru", "wu", "zhong", "guo", "ren", "hua"];
        for (i, s) in syl_list.iter().enumerate() {
            syllables.insert((*s).to_owned(), i as i64);
        }
        let legal_by_id = vec![
            vec![token_ids["音"]],
            vec![token_ids["羽"], token_ids["乐"]],
            vec![token_ids["乐"]],
            vec![token_ids["输"], token_ids["书"]],
            vec![token_ids["入"]],
            vec![token_ids["屋"]],
            vec![token_ids["中"]],
            vec![token_ids["国"]],
            vec![token_ids["人"]],
            vec![token_ids["画"]],
        ];
        (token_ids, syllables, legal_by_id)
    }

    #[test]
    fn observing_phrase_does_not_activate_beam_bias_until_graduated() {
        let (tok, syl, legal) = mock_vocab();
        let mut idx = LearningIndex::default();
        let now = unix_now_secs();
        // 仅确认 1 次（观察态）：绝不注入 Beam-5
        idx.confirm_phrase("yin yu", "音羽", 2, "oov_segment", now, false);
        let py: Vec<String> = ["yin", "yu"].iter().map(|s| (*s).into()).collect();
        assert!(BeamBiasPlan::build(&idx, &py, None, &tok, &syl, &legal).is_none());

        // 第 2 次确认毕业为正式态：立即激活 Beam-5
        idx.confirm_phrase("yin yu", "音羽", 2, "oov_segment", now, false);
        assert!(BeamBiasPlan::build(&idx, &py, None, &tok, &syl, &legal).is_some());
    }

    #[test]
    fn telescoping_potential_cancels_on_divergence_and_hits_exact_bonus_on_match() {
        let (tok, syl, legal) = mock_vocab();
        let mut idx = LearningIndex::default();
        let now = unix_now_secs();
        idx.confirm_phrase("yin yu", "音羽", 2, "oov_segment", now, true);
        let py: Vec<String> = ["yin", "yu", "shu", "ru"]
            .iter()
            .map(|s| (*s).into())
            .collect();
        let plan = BeamBiasPlan::build(&idx, &py, None, &tok, &syl, &legal).unwrap();
        let target_bonus = plan.spans[0].bonus;
        assert!(target_bonus > 4.0 && target_bonus <= OOV_CAP_2);

        // 匹配路径：音 -> 羽 -> 输 -> 入，逐步势能差分之和精确等于 target_bonus
        let match_seq = [tok["音"], tok["羽"], tok["输"], tok["入"]];
        let mut hist = Vec::new();
        let mut total_delta = 0.0f32;
        for &t in &match_seq {
            total_delta += plan.potential_with_next(&hist, t) - plan.potential(&hist);
            hist.push(t);
        }
        assert!((total_delta - target_bonus).abs() < 1e-4);

        // 分叉路径：音 -> 乐 -> 输 -> 入，中途分叉自动扣回，总偏置精确为 0.0
        let div_seq = [tok["音"], tok["乐"], tok["输"], tok["入"]];
        hist.clear();
        let mut div_delta = 0.0f32;
        for &t in &div_seq {
            div_delta += plan.potential_with_next(&hist, t) - plan.potential(&hist);
            hist.push(t);
        }
        assert!(div_delta.abs() < 1e-4);
    }

    #[test]
    fn overlapping_spans_never_double_count_and_reject_attenuates_bonus() {
        let (tok, syl, legal) = mock_vocab();
        let mut idx = LearningIndex::default();
        let now = unix_now_secs();
        idx.confirm_phrase("zhong guo", "中国", 2, "oov_segment", now, true);
        idx.confirm_phrase("guo ren", "国人", 2, "oov_segment", now, true);
        let py: Vec<String> = ["zhong", "guo", "ren"].iter().map(|s| (*s).into()).collect();
        let plan = BeamBiasPlan::build(&idx, &py, None, &tok, &syl, &legal).unwrap();
        let max_single = plan.spans.iter().map(|s| s.bonus).fold(0.0f32, f32::max);
        let seq = [tok["中"], tok["国"], tok["人"]];
        assert!((plan.potential(&seq) - max_single).abs() < 1e-4);

        // 模拟首选犯错 1 次：偏置立即大幅退让
        let before = max_single;
        let _ = idx.penalize_rejected_active("zhong guo", "中国", now);
        let plan2 = BeamBiasPlan::build(&idx, &py, None, &tok, &syl, &legal).unwrap();
        let zhongguo_after = plan2
            .spans
            .iter()
            .find(|s| s.start == 0)
            .map(|s| s.bonus)
            .unwrap();
        assert!(zhongguo_after < before * 0.5, "单次犯错后偏置应显著回落");
    }
}
