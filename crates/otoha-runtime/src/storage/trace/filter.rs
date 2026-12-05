//! 加密诊断语料结构定义与隐私敏感词 `contains` 拦截器。
//!
//! 许可证：GPL-3.0-or-later
//! 任意单条输入回合落盘前均扫描其全部人类可读文本字段：只要命中用户配置的任一敏感词
//! （ASCII 忽略大小写、中文精确子串匹配），即整条丢弃并物理清零，绝不加密落盘。

use otoha_protocol::messages::CommitLearnPiece;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

/// 因果上下文编码器单次前向的诊断摘要（仅在开启采集时构造，关闭态零开销）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ContextEncoderTrace {
    pub model_has_context_v2: bool,
    pub context_before_cursor: String,
    pub token_ids: Vec<i64>,
    pub tokens_readable: Vec<String>,
    pub lcp_reused_len: usize,
    pub delta_encoded_len: usize,
    pub total_ctx_slots: usize,
    pub hysteresis_reset: bool,
    pub context_hash: u64,
}

impl Drop for ContextEncoderTrace {
    fn drop(&mut self) {
        self.context_before_cursor.zeroize();
        self.token_ids.zeroize();
        for tok in &mut self.tokens_readable {
            tok.zeroize();
        }
        self.tokens_readable.clear();
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraceEnv {
    pub os: String,
    pub arch: String,
    pub runtime_version: String,
    pub model_id: String,
    pub model_version: String,
    pub vocabulary_version: String,
    pub inference_backend: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraceSurrounding {
    pub present: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraceRingText {
    pub history_before: String,
    pub draft_before: String,
    pub history_after: String,
    pub draft_after: String,
    pub draft_state_before: String,
    pub draft_state_after: String,
    pub arbitration_rule: String,
    pub host_ever_echoed: bool,
    pub bs_streak: u8,
    pub miss_streak: u8,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraceCandidateItem {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_text: Option<String>,
    pub preedit: String,
    pub source: String,
    pub underline_bytes: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraceHypothesisItem {
    pub text: String,
    pub score: f32,
    pub path_index: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraceTabCycleStep {
    pub cycle_index: usize,
    pub top1_text: String,
    pub top1_comment: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraceIntermediateStep {
    pub raw: String,
    pub seg_start: usize,
    pub confirmed: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_preedit: Option<String>,
    pub top_candidates: Vec<String>,
    pub compute_ms: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraceCompose {
    pub raw: String,
    pub full_raw: String,
    pub confirmed: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_preedit: Option<String>,
    pub beam_width: usize,
    pub compute_ms: f64,
    pub elapsed_ms: f64,
    pub ran_neural: bool,
    pub all_cache_hit: bool,
    pub ran_multipath: bool,
    pub beam_steps_total: u64,
    pub beam_steps_pruned: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top1_margin: Option<f32>,
    pub candidates: Vec<TraceCandidateItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub neural_hypotheses: Vec<TraceHypothesisItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tab_cycles_trace: Vec<TraceTabCycleStep>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intermediate_steps: Vec<TraceIntermediateStep>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraceCommit {
    pub kind: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_index: Option<usize>,
    pub was_top1: bool,
    pub keystrokes: u64,
    pub backspaces: u64,
    pub tab_cycles: u64,
    pub tab_rescued: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pieces: Vec<CommitLearnPiece>,
}

/// 单条完整输入回合的加密诊断记录（落盘前序列化为单行 JSON 并经 OpenPGP 公钥加密）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraceRecordV1 {
    pub schema_version: u32,
    pub timestamp_utc: String,
    pub timestamp_ms: i64,
    pub env: TraceEnv,
    pub session: u64,
    pub turn_seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    pub input_scheme: String,
    pub fuzzy_mask: u64,
    pub traditional_chinese: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surrounding_text: Option<TraceSurrounding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ring_text: Option<TraceRingText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub causal_context_encoder: Option<ContextEncoderTrace>,
    pub compose: TraceCompose,
    pub commit: TraceCommit,
}

impl TraceRecordV1 {
    /// 物理清零本条记录中的所有敏感明文字段。
    pub fn zeroize_sensitive(&mut self) {
        if let Some(a) = &mut self.app {
            a.zeroize();
        }
        if let Some(s) = &mut self.surrounding_text {
            if let Some(l) = &mut s.left {
                l.zeroize();
            }
            if let Some(r) = &mut s.right {
                r.zeroize();
            }
        }
        if let Some(r) = &mut self.ring_text {
            r.history_before.zeroize();
            r.draft_before.zeroize();
            r.history_after.zeroize();
            r.draft_after.zeroize();
        }
        self.causal_context_encoder = None;
        self.compose.raw.zeroize();
        self.compose.full_raw.zeroize();
        self.compose.confirmed.zeroize();
        if let Some(dp) = &mut self.compose.display_preedit {
            dp.zeroize();
        }
        for c in &mut self.compose.candidates {
            c.text.zeroize();
            if let Some(ct) = &mut c.canonical_text {
                ct.zeroize();
            }
            c.preedit.zeroize();
            c.comment.zeroize();
        }
        for h in &mut self.compose.neural_hypotheses {
            h.text.zeroize();
        }
        for t in &mut self.compose.tab_cycles_trace {
            t.top1_text.zeroize();
            t.top1_comment.zeroize();
        }
        for s in &mut self.compose.intermediate_steps {
            s.raw.zeroize();
            s.confirmed.zeroize();
            if let Some(dp) = &mut s.display_preedit {
                dp.zeroize();
            }
            for c in &mut s.top_candidates {
                c.zeroize();
            }
        }
        self.commit.text.zeroize();
        if let Some(ct) = &mut self.commit.canonical_text {
            ct.zeroize();
        }
        for p in &mut self.commit.pieces {
            p.text.zeroize();
            if let Some(ct) = &mut p.canonical_text {
                ct.zeroize();
            }
            p.preedit.zeroize();
        }
    }
}

impl Drop for TraceRecordV1 {
    fn drop(&mut self) {
        self.zeroize_sensitive();
    }
}

/// 将用户配置的敏感词列表预处理为小写 ASCII 折叠数组。
pub fn prepare_blocked_keywords(raw: &[String]) -> Vec<String> {
    raw.iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

/// 检查 `haystack` 是否包含任一已折叠小写敏感词（ASCII 字母忽略大小写，中文等非 ASCII 精确匹配）。
fn text_contains_any(haystack: &str, lowered_keywords: &[String]) -> bool {
    if haystack.is_empty() || lowered_keywords.is_empty() {
        return false;
    }
    if haystack.bytes().any(|b| b.is_ascii_uppercase()) {
        let mut folded = haystack.to_ascii_lowercase();
        let matched = lowered_keywords.iter().any(|kw| folded.contains(kw.as_str()));
        folded.zeroize();
        matched
    } else {
        lowered_keywords
            .iter()
            .any(|kw| haystack.contains(kw.as_str()))
    }
}

/// 检查整条输入回合的全部人类可读文本字段是否命中任一用户配置的隐私敏感词。
///
/// 只要任意字段命中 `contains`，调用方必须整条丢弃并物理清零，禁止进入密文落盘。
pub fn record_matches_blocked_keywords(rec: &TraceRecordV1, lowered_keywords: &[String]) -> bool {
    if lowered_keywords.is_empty() {
        return false;
    }
    if rec
        .app
        .as_deref()
        .is_some_and(|a| text_contains_any(a, lowered_keywords))
    {
        return true;
    }
    if let Some(s) = &rec.surrounding_text
        && (s.left
            .as_deref()
            .is_some_and(|t| text_contains_any(t, lowered_keywords))
            || s.right
                .as_deref()
                .is_some_and(|t| text_contains_any(t, lowered_keywords)))
    {
        return true;
    }
    if let Some(r) = &rec.ring_text
        && (text_contains_any(&r.history_before, lowered_keywords)
            || text_contains_any(&r.draft_before, lowered_keywords)
            || text_contains_any(&r.history_after, lowered_keywords)
            || text_contains_any(&r.draft_after, lowered_keywords))
    {
        return true;
    }
    if let Some(c) = &rec.causal_context_encoder {
        if text_contains_any(&c.context_before_cursor, lowered_keywords) {
            return true;
        }
        if !c.tokens_readable.is_empty() {
            let mut joined = String::new();
            for tok in &c.tokens_readable {
                joined.push_str(tok);
            }
            let hit = text_contains_any(&joined, lowered_keywords);
            joined.zeroize();
            if hit {
                return true;
            }
        }
    }
    if text_contains_any(&rec.compose.raw, lowered_keywords)
        || text_contains_any(&rec.compose.full_raw, lowered_keywords)
        || text_contains_any(&rec.compose.confirmed, lowered_keywords)
        || rec
            .compose
            .display_preedit
            .as_deref()
            .is_some_and(|t| text_contains_any(t, lowered_keywords))
    {
        return true;
    }
    for cand in &rec.compose.candidates {
        if text_contains_any(&cand.text, lowered_keywords)
            || cand
                .canonical_text
                .as_deref()
                .is_some_and(|t| text_contains_any(t, lowered_keywords))
            || text_contains_any(&cand.preedit, lowered_keywords)
            || text_contains_any(&cand.comment, lowered_keywords)
        {
            return true;
        }
    }
    for hyp in &rec.compose.neural_hypotheses {
        if text_contains_any(&hyp.text, lowered_keywords) {
            return true;
        }
    }
    for step in &rec.compose.tab_cycles_trace {
        if text_contains_any(&step.top1_text, lowered_keywords)
            || text_contains_any(&step.top1_comment, lowered_keywords)
        {
            return true;
        }
    }
    for step in &rec.compose.intermediate_steps {
        if text_contains_any(&step.raw, lowered_keywords)
            || text_contains_any(&step.confirmed, lowered_keywords)
            || step
                .display_preedit
                .as_deref()
                .is_some_and(|t| text_contains_any(t, lowered_keywords))
            || step
                .top_candidates
                .iter()
                .any(|c| text_contains_any(c, lowered_keywords))
        {
            return true;
        }
    }
    if text_contains_any(&rec.commit.text, lowered_keywords)
        || rec
            .commit
            .canonical_text
            .as_deref()
            .is_some_and(|t| text_contains_any(t, lowered_keywords))
    {
        return true;
    }
    for p in &rec.commit.pieces {
        if text_contains_any(&p.text, lowered_keywords)
            || p.canonical_text
                .as_deref()
                .is_some_and(|t| text_contains_any(t, lowered_keywords))
            || text_contains_any(&p.preedit, lowered_keywords)
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyword_filter_catches_all_human_readable_fields_case_insensitively() {
        let kws = prepare_blocked_keywords(&["SecretCode".into(), "身份证".into()]);

        let mut base = TraceRecordV1::default();
        base.commit.text = "明天开会".into();
        assert!(!record_matches_blocked_keywords(&base, &kws));

        // 1. 命中 surrounding_text.right（忽略 ASCII 大小写）
        let mut r1 = base.clone();
        r1.surrounding_text = Some(TraceSurrounding {
            present: true,
            left: None,
            right: Some("token=secretcode-123".into()),
        });
        assert!(record_matches_blocked_keywords(&r1, &kws));

        // 2. 命中 causal_context_encoder 拆成单字的 tokens_readable
        let mut r2 = base.clone();
        let mut ctx_tr = ContextEncoderTrace::default();
        ctx_tr.tokens_readable = vec!["我".into(), "的".into(), "身".into(), "份".into(), "证".into()];
        r2.causal_context_encoder = Some(ctx_tr);
        assert!(record_matches_blocked_keywords(&r2, &kws));

        // 3. 命中候选词或 RingText
        let mut r3 = base.clone();
        r3.ring_text = Some(TraceRingText {
            history_before: "内部代号 SECRETCODE".into(),
            ..Default::default()
        });
        assert!(record_matches_blocked_keywords(&r3, &kws));

        let mut r4 = base.clone();
        r4.compose.candidates.push(TraceCandidateItem {
            text: "身份证号".into(),
            ..Default::default()
        });
        assert!(record_matches_blocked_keywords(&r4, &kws));
    }

    #[test]
    fn keyword_filter_covers_every_single_human_readable_field_individually() {
        let kws = prepare_blocked_keywords(&["  SecretXYZ  ".into(), "".into()]);
        assert_eq!(kws, vec!["secretxyz"]);

        let hit = "prefix-SECRETXYZ-suffix".to_owned();
        type FieldMutator<'a> = (&'static str, Box<dyn Fn(&mut TraceRecordV1) + 'a>);
        let make_cases: Vec<FieldMutator<'_>> = vec![
            ("app", Box::new(|r| r.app = Some("my-secretxyz-app".into()))),
            ("surrounding.left", Box::new(|r| r.surrounding_text = Some(TraceSurrounding { present: true, left: Some(hit.clone()), right: None }))),
            ("surrounding.right", Box::new(|r| r.surrounding_text = Some(TraceSurrounding { present: true, left: None, right: Some(hit.clone()) }))),
            ("ring.history_before", Box::new(|r| r.ring_text = Some(TraceRingText { history_before: hit.clone(), ..Default::default() }))),
            ("ring.draft_before", Box::new(|r| r.ring_text = Some(TraceRingText { draft_before: hit.clone(), ..Default::default() }))),
            ("ring.history_after", Box::new(|r| r.ring_text = Some(TraceRingText { history_after: hit.clone(), ..Default::default() }))),
            ("ring.draft_after", Box::new(|r| r.ring_text = Some(TraceRingText { draft_after: hit.clone(), ..Default::default() }))),
            ("ctx.context_before_cursor", Box::new(|r| { let mut c = ContextEncoderTrace::default(); c.context_before_cursor = hit.clone(); r.causal_context_encoder = Some(c); })),
            ("ctx.tokens_readable", Box::new(|r| { let mut c = ContextEncoderTrace::default(); c.tokens_readable = vec!["sec".into(), "ret".into(), "XYZ".into()]; r.causal_context_encoder = Some(c); })),
            ("compose.raw", Box::new(|r| r.compose.raw = hit.clone())),
            ("compose.full_raw", Box::new(|r| r.compose.full_raw = hit.clone())),
            ("compose.confirmed", Box::new(|r| r.compose.confirmed = hit.clone())),
            ("compose.display_preedit", Box::new(|r| r.compose.display_preedit = Some(hit.clone()))),
            ("cand.text", Box::new(|r| r.compose.candidates.push(TraceCandidateItem { text: hit.clone(), ..Default::default() }))),
            ("cand.canonical_text", Box::new(|r| r.compose.candidates.push(TraceCandidateItem { canonical_text: Some(hit.clone()), ..Default::default() }))),
            ("cand.preedit", Box::new(|r| r.compose.candidates.push(TraceCandidateItem { preedit: hit.clone(), ..Default::default() }))),
            ("cand.comment", Box::new(|r| r.compose.candidates.push(TraceCandidateItem { comment: hit.clone(), ..Default::default() }))),
            ("hyp.text", Box::new(|r| r.compose.neural_hypotheses.push(TraceHypothesisItem { text: hit.clone(), ..Default::default() }))),
            ("tab.top1_text", Box::new(|r| r.compose.tab_cycles_trace.push(TraceTabCycleStep { top1_text: hit.clone(), ..Default::default() }))),
            ("tab.top1_comment", Box::new(|r| r.compose.tab_cycles_trace.push(TraceTabCycleStep { top1_comment: hit.clone(), ..Default::default() }))),
            ("inter.raw", Box::new(|r| r.compose.intermediate_steps.push(TraceIntermediateStep { raw: hit.clone(), ..Default::default() }))),
            ("inter.confirmed", Box::new(|r| r.compose.intermediate_steps.push(TraceIntermediateStep { confirmed: hit.clone(), ..Default::default() }))),
            ("inter.display_preedit", Box::new(|r| r.compose.intermediate_steps.push(TraceIntermediateStep { display_preedit: Some(hit.clone()), ..Default::default() }))),
            ("inter.top_candidates", Box::new(|r| r.compose.intermediate_steps.push(TraceIntermediateStep { top_candidates: vec![hit.clone()], ..Default::default() }))),
            ("commit.text", Box::new(|r| r.commit.text = hit.clone())),
            ("commit.canonical_text", Box::new(|r| r.commit.canonical_text = Some(hit.clone()))),
            ("commit.piece.text", Box::new(|r| r.commit.pieces.push(CommitLearnPiece { text: hit.clone(), canonical_text: None, preedit: String::new(), source: String::new(), candidate_index: 0 }))),
            ("commit.piece.canonical_text", Box::new(|r| r.commit.pieces.push(CommitLearnPiece { text: String::new(), canonical_text: Some(hit.clone()), preedit: String::new(), source: String::new(), candidate_index: 0 }))),
            ("commit.piece.preedit", Box::new(|r| r.commit.pieces.push(CommitLearnPiece { text: String::new(), canonical_text: None, preedit: hit.clone(), source: String::new(), candidate_index: 0 }))),
        ];

        for (name, mutate) in make_cases {
            let mut rec = TraceRecordV1::default();
            mutate(&mut rec);
            assert!(
                !record_matches_blocked_keywords(&rec, &[]),
                "空屏蔽词表不得误拦字段：{name}"
            );
            assert!(
                record_matches_blocked_keywords(&rec, &kws),
                "隐私敏感词拦截器漏检字段：{name}"
            );
            rec.zeroize_sensitive();
            assert!(
                !record_matches_blocked_keywords(&rec, &kws),
                "zeroize_sensitive 未彻底擦除字段：{name}"
            );
        }
    }
}
