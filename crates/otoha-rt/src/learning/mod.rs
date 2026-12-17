//! 纯内存用户习惯热索引与神经 Beam 势能偏置结构（零 SQLite 依赖）。
//!
//! 许可证：GPL-3.0-or-later

pub mod bias;
pub mod index;
pub mod types;

pub use bias::BeamBiasPlan;
pub use index::{AppModeRecord, LearnedPhraseRecord, LearningIndex, RejectOutcome};

/// 扫描 `text_chars` 中所有与当前已生效学习词匹配的跨度 `(start, len, stored_pinyin_key, word)`。
pub fn find_active_spans_in_text(
    idx: &LearningIndex,
    syls: &[String],
    text_chars: &[char],
    now_ts: i64,
) -> Vec<(usize, usize, String, String)> {
    let n = text_chars.len();
    if n < types::MIN_LEARNED_WORD_CHARS || syls.len() != n || idx.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let max_span = n.min(types::MAX_LEARNED_WORD_CHARS);
    let mut word_buf = String::with_capacity(24);
    for start in 0..n {
        let limit = (n - start).min(max_span);
        for len in types::MIN_LEARNED_WORD_CHARS..=limit {
            let py_key = types::join_pinyin_key(&syls[start..start + len]);
            let active = idx.lookup_exact_active(&py_key, now_ts);
            if active.is_empty() {
                continue;
            }
            word_buf.clear();
            for &ch in &text_chars[start..start + len] {
                word_buf.push(ch);
            }
            if let Some(rec) = active.iter().find(|r| r.word == word_buf) {
                out.push((start, len, rec.pinyin_key.clone(), rec.word.clone()));
            }
        }
    }
    out
}
