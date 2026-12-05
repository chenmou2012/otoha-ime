//! 上屏纠错差量学习管线：负反馈降权、OOV/冷门词提取与跨提交凑对造词。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    LearningIndex, LearningStore, RejectOutcome, SessionContext,
    db::PendingDelta,
    types::{
        MAX_LEARNED_WORD_CHARS, MAX_PICK_PAIR_CHARS, MIN_LEARNED_WORD_CHARS, OLEX_COMMON_TOP_RANK,
        OOV_REQUIRED_CONFIRMATIONS, PICK_PAIR_MAX_GAP_SECS, PICK_PAIR_THRESHOLD,
        RARE_LEX_REQUIRED_CONFIRMATIONS, has_stop_char_boundary, is_all_hanzi,
        is_non_learnable_source, join_pinyin_key, normalize_pinyin_syllables, unix_now_secs,
    },
};
use crate::{
    engine::{lexicon::Lexicon, pinyin::expand_fuzzy_syllables},
    storage::config::FuzzyPinyinConfig,
};
use otoha_protocol::messages::CommitLearnEvent;
use std::{
    collections::HashSet,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use zeroize::Zeroize;

struct CleanPiece {
    word: String,
    syls: Vec<String>,
    char_start: usize,
    char_end: usize,
    candidate_index: usize,
    source: String,
}

struct ExtractedCandidate {
    start: usize,
    end: usize,
    pinyin_key: String,
    word: String,
    required_count: u64,
    origin: &'static str,
}

impl LearningStore {
    /// 处理一次上屏提交学习事件：
    ///
    /// 1. 负反馈检测：若本次展示首选包含已生效词条（含模糊等价键）而被用户改选，自动降权或连续 2 次犯错自动遗忘；
    /// 2. 纠错驱动正反馈：仅当 `最终上屏 != 展示首选`（含同长与跨切分长度的 Tab 换句，或离线显式造词）时提取差异新词；
    /// 3. 严格准入：禁单字、禁词库前 10 名常见词、禁首尾虚词；纯 OOV 2 次毕业，词库第 11 位及以后冷门词 3 次毕业；
    /// 4. 跨提交凑对：10 秒内连续 3 次分两笔输入同一 2–4 字 OOV/冷门词自动毕业。
    pub fn record_commit(
        &self,
        event: &CommitLearnEvent,
        lex: Option<&Lexicon>,
        fuzzy: Option<&FuzzyPinyinConfig>,
    ) {
        if self.privacy_blocked.load(Ordering::Acquire) || event.pieces.is_empty() {
            return;
        }
        let now_ts = unix_now_secs();
        let now_inst = Instant::now();

        let mut cleaned: Vec<CleanPiece> = Vec::with_capacity(event.pieces.len());
        let mut saw_non_learnable = false;
        let mut cursor_char = 0usize;
        for piece in &event.pieces {
            if is_non_learnable_source(&piece.source) {
                saw_non_learnable = true;
                break;
            }
            let raw_text = piece
                .canonical_text
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&piece.text);
            let word = raw_text.trim();
            if !is_all_hanzi(word) {
                saw_non_learnable = true;
                break;
            }
            let Some(syls) = normalize_pinyin_syllables(&piece.preedit) else {
                saw_non_learnable = true;
                break;
            };
            let wlen = word.chars().count();
            if syls.len() != wlen {
                saw_non_learnable = true;
                break;
            }
            cleaned.push(CleanPiece {
                word: word.to_owned(),
                syls,
                char_start: cursor_char,
                char_end: cursor_char + wlen,
                candidate_index: piece.candidate_index,
                source: piece.source.clone(),
            });
            cursor_char += wlen;
        }

        if saw_non_learnable || cleaned.is_empty() {
            self.clear_session_context(event.session);
            return;
        }

        let mut full_syls: Vec<String> = Vec::with_capacity(cursor_char);
        let mut full_word = String::new();
        for cp in &cleaned {
            full_syls.extend(cp.syls.iter().cloned());
            full_word.push_str(&cp.word);
        }
        let full_chars: Vec<char> = full_word.chars().collect();
        let full_py_key = join_pinyin_key(&full_syls);

        let (shown_top1, prev_pair_ctx) = {
            let mut guard = self.sessions.lock().unwrap();
            if let Some(ctx) = guard.get_mut(&event.session) {
                let shown = if ctx
                    .shown_top1_at
                    .is_some_and(|t| t.elapsed() <= Duration::from_secs(120))
                    && !ctx.shown_top1_text.is_empty()
                    && syllable_streams_compatible(&ctx.shown_top1_syls, &full_syls, fuzzy, lex)
                {
                    Some((ctx.shown_top1_syls.clone(), ctx.shown_top1_text.clone()))
                } else {
                    None
                };
                ctx.clear_shown_top1_zeroize();

                let pair_ctx = if ctx.last_app == event.app
                    && ctx.last_eligible_for_pair
                    && ctx.updated_at.elapsed() <= Duration::from_secs(PICK_PAIR_MAX_GAP_SECS)
                    && !ctx.last_word.is_empty()
                {
                    Some((ctx.last_word.clone(), ctx.last_pinyin.clone()))
                } else {
                    None
                };
                (shown, pair_ctx)
            } else {
                (None, None)
            }
        };

        let mut deltas: Vec<PendingDelta> = Vec::new();
        let _maint = self.maintenance_lock.lock().unwrap();
        if self.privacy_blocked.load(Ordering::Acquire) {
            return;
        }

        let mut idx = self
            .index
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        for (epy, ew) in idx.prune_expired(now_ts) {
            deltas.push(PendingDelta::AutoForgetPhrase {
                pinyin_key: epy,
                word: ew,
            });
        }

        // 1. 负反馈检测与活跃刷新
        let mut penalized_ranges: Vec<(usize, usize)> = Vec::new();
        if let Some((ref shown_syls, ref shown_text)) = shown_top1 {
            let shown_chars: Vec<char> = shown_text.chars().collect();
            let active_in_shown =
                find_active_spans_in_text(&idx, shown_syls, &shown_chars, lex, fuzzy, now_ts);
            if shown_chars.len() == full_chars.len() {
                for (start, len, py_key, learned_word) in active_in_shown {
                    let committed_slice: String = full_chars[start..start + len].iter().collect();
                    if committed_slice == learned_word {
                        if let Some(touched) =
                            idx.touch_accepted_active(&py_key, &learned_word, now_ts)
                        {
                            deltas.push(PendingDelta::SyncPhrase(touched));
                        }
                    } else {
                        penalized_ranges.push((start, start + len));
                        match idx.penalize_rejected_active(&py_key, &learned_word, now_ts) {
                            RejectOutcome::Demoted(rec) => {
                                deltas.push(PendingDelta::SyncPhrase(rec));
                            }
                            RejectOutcome::AutoForgotten => {
                                deltas.push(PendingDelta::AutoForgetPhrase {
                                    pinyin_key: py_key,
                                    word: learned_word,
                                });
                            }
                            RejectOutcome::NotFound => {}
                        }
                    }
                }
            } else if !active_in_shown.is_empty() {
                let (pref, suf) = common_aligned_affixes(
                    shown_syls,
                    &shown_chars,
                    &full_syls,
                    &full_chars,
                    fuzzy,
                    lex,
                );
                let shown_mid_end = shown_chars.len().saturating_sub(suf);
                let full_mid_end = full_chars.len().saturating_sub(suf);
                for (start, len, py_key, learned_word) in active_in_shown {
                    let untouched = start + len <= pref || start >= shown_mid_end;
                    if untouched {
                        if let Some(touched) =
                            idx.touch_accepted_active(&py_key, &learned_word, now_ts)
                        {
                            deltas.push(PendingDelta::SyncPhrase(touched));
                        }
                    } else {
                        if full_mid_end > pref {
                            penalized_ranges.push((pref, full_mid_end));
                        }
                        match idx.penalize_rejected_active(&py_key, &learned_word, now_ts) {
                            RejectOutcome::Demoted(rec) => {
                                deltas.push(PendingDelta::SyncPhrase(rec));
                            }
                            RejectOutcome::AutoForgotten => {
                                deltas.push(PendingDelta::AutoForgetPhrase {
                                    pinyin_key: py_key,
                                    word: learned_word,
                                });
                            }
                            RejectOutcome::NotFound => {}
                        }
                    }
                }
            }
        }

        // 2. 纠错驱动正反馈
        let mut learned_this_commit = false;
        if let Some((ref shown_syls, ref shown_text)) = shown_top1 {
            if *shown_text != full_word {
                let shown_chars: Vec<char> = shown_text.chars().collect();
                let cands = extract_error_driven_candidates(
                    shown_syls,
                    &shown_chars,
                    &full_chars,
                    &full_syls,
                    &cleaned,
                    lex,
                    fuzzy,
                );
                for cand in cands {
                    let overlaps_penalized = penalized_ranges
                        .iter()
                        .any(|&(pl, pr)| cand.start < pr && cand.end > pl);
                    let cand_syls = &full_syls[cand.start..cand.end];
                    if overlaps_penalized
                        || idx.is_tombstoned_fuzzy(cand_syls, &cand.word, fuzzy, lex)
                    {
                        continue;
                    }
                    let target_py_key = idx
                        .resolve_existing_fuzzy_key(cand_syls, &cand.word, fuzzy, lex, now_ts)
                        .unwrap_or(cand.pinyin_key);
                    if let Some(rec) = idx.confirm_phrase(
                        &target_py_key,
                        &cand.word,
                        cand.required_count,
                        cand.origin,
                        now_ts,
                        false,
                    ) {
                        deltas.push(PendingDelta::SyncPhrase(rec));
                        learned_this_commit = true;
                    }
                }
            }
        } else {
            let has_explicit_correction = cleaned.len() >= 2
                || cleaned
                    .iter()
                    .any(|cp| cp.candidate_index > 0 || cp.source == "otoha_alt");
            if has_explicit_correction
                && (MIN_LEARNED_WORD_CHARS..=MAX_LEARNED_WORD_CHARS).contains(&full_chars.len())
                && let Some((req_cnt, kind)) =
                    classify_eligibility(&full_syls, &full_word, lex, fuzzy)
                && !idx.is_tombstoned_fuzzy(&full_syls, &full_word, fuzzy, lex)
            {
                let origin = if kind == "rare_lex" {
                    "rare_lex"
                } else if cleaned.len() >= 2 {
                    "oov_segment"
                } else {
                    "oov_correct"
                };
                let target_py_key = idx
                    .resolve_existing_fuzzy_key(&full_syls, &full_word, fuzzy, lex, now_ts)
                    .unwrap_or_else(|| full_py_key.clone());
                if let Some(rec) =
                    idx.confirm_phrase(&target_py_key, &full_word, req_cnt, origin, now_ts, false)
                {
                    deltas.push(PendingDelta::SyncPhrase(rec));
                    learned_this_commit = true;
                }
            }
        }

        // 3. 跨提交 3 次凑对造词
        let curr_pair_eligible = !learned_this_commit && full_chars.len() <= 2;
        if curr_pair_eligible && let Some((prev_word, prev_py)) = prev_pair_ctx {
            let prev_syls: Vec<String> = prev_py.split(' ').map(ToOwned::to_owned).collect();
            let merged_len = prev_syls.len() + full_syls.len();
            if (MIN_LEARNED_WORD_CHARS..=MAX_PICK_PAIR_CHARS).contains(&merged_len) {
                let mut merged_syls = prev_syls;
                merged_syls.extend(full_syls.iter().cloned());
                let merged_word = format!("{prev_word}{full_word}");
                let merged_py = join_pinyin_key(&merged_syls);
                if !idx.is_tombstoned_fuzzy(&merged_syls, &merged_word, fuzzy, lex)
                    && let Some((req_cnt, kind)) =
                        classify_eligibility(&merged_syls, &merged_word, lex, fuzzy)
                {
                    let pair_cnt =
                        idx.inc_pick_pair(&prev_py, &prev_word, &full_py_key, &full_word, now_ts);
                    if pair_cnt >= PICK_PAIR_THRESHOLD {
                        idx.remove_pick_pair(&prev_py, &prev_word, &full_py_key, &full_word);
                        let origin = if kind == "rare_lex" {
                            "rare_lex"
                        } else {
                            "oov_pair"
                        };
                        let target_merged_py = idx
                            .resolve_existing_fuzzy_key(
                                &merged_syls,
                                &merged_word,
                                fuzzy,
                                lex,
                                now_ts,
                            )
                            .unwrap_or(merged_py);
                        if let Some(rec) = idx.confirm_phrase(
                            &target_merged_py,
                            &merged_word,
                            req_cnt,
                            origin,
                            now_ts,
                            true,
                        ) {
                            deltas.push(PendingDelta::SyncPhrase(rec));
                        }
                        deltas.push(PendingDelta::DeletePickPair {
                            prev_pinyin: prev_py,
                            prev_word,
                            curr_pinyin: full_py_key.clone(),
                            curr_word: full_word.clone(),
                        });
                    } else {
                        deltas.push(PendingDelta::IncPickPair {
                            prev_pinyin: prev_py,
                            prev_word,
                            curr_pinyin: full_py_key.clone(),
                            curr_word: full_word.clone(),
                            now: now_ts,
                        });
                    }
                }
            }
        }

        drop(idx);

        {
            let mut guard = self.sessions.lock().unwrap();
            if curr_pair_eligible {
                if let Some(ctx) = guard.get_mut(&event.session) {
                    ctx.last_word = full_word;
                    ctx.last_pinyin = full_py_key;
                    ctx.last_app = event.app.clone();
                    ctx.last_eligible_for_pair = true;
                    ctx.updated_at = now_inst;
                } else {
                    guard.insert(
                        event.session,
                        SessionContext {
                            last_word: full_word,
                            last_pinyin: full_py_key,
                            last_app: event.app.clone(),
                            last_eligible_for_pair: true,
                            updated_at: now_inst,
                            shown_top1_syls: Vec::new(),
                            shown_top1_text: String::new(),
                            shown_top1_at: None,
                        },
                    );
                }
            } else if let Some(ctx) = guard.get_mut(&event.session) {
                ctx.last_word.zeroize();
                ctx.last_pinyin.zeroize();
                ctx.last_eligible_for_pair = false;
                ctx.updated_at = now_inst;
            }
        }

        if !deltas.is_empty() {
            self.enqueue_deltas(deltas);
        }
    }
}

/// 判定候选词是否满足准入条件，并返回 `(毕业所需次数, 分类标签)`。
pub fn classify_eligibility(
    syls: &[String],
    word: &str,
    lex: Option<&Lexicon>,
    fuzzy: Option<&FuzzyPinyinConfig>,
) -> Option<(u64, &'static str)> {
    let len = word.chars().count();
    if !(MIN_LEARNED_WORD_CHARS..=MAX_LEARNED_WORD_CHARS).contains(&len)
        || syls.len() != len
        || !is_all_hanzi(word)
        || has_stop_char_boundary(word)
    {
        return None;
    }

    let Some(lex) = lex else {
        return Some((OOV_REQUIRED_CONFIRMATIONS, "oov"));
    };
    if len <= 4 {
        let mut found_rare = false;
        let check_ids = |ids: &[u16], rare_hit: &mut bool| -> bool {
            let top = lex.query_phrases(ids, 20);
            if let Some(rank_0) = top.iter().position(|e| e.text == word) {
                if rank_0 < OLEX_COMMON_TOP_RANK {
                    return true;
                }
                *rare_hit = true;
                return false;
            }
            if lex.has_phrase(ids, word) {
                *rare_hit = true;
            }
            false
        };

        let exact_ids: Option<Vec<u16>> = syls.iter().map(|s| lex.syllable_id(s)).collect();
        if let Some(ref ids) = exact_ids
            && check_ids(ids, &mut found_rare)
        {
            return None;
        }

        if let Some(f) = fuzzy.filter(|f| f.is_active()) {
            let groups: Vec<Vec<u16>> = syls
                .iter()
                .map(|s| {
                    let mut ids = Vec::new();
                    for cand in expand_fuzzy_syllables(s, f, lex).into_iter().take(4) {
                        if let Some(id) = lex.syllable_id(&cand)
                            && !ids.contains(&id)
                        {
                            ids.push(id);
                        }
                    }
                    ids
                })
                .collect();
            if groups.iter().all(|g| !g.is_empty()) && groups.iter().any(|g| g.len() > 1) {
                let mut combos: Vec<Vec<u16>> = vec![Vec::with_capacity(len)];
                for group in &groups {
                    let mut next = Vec::new();
                    for prefix in &combos {
                        for &id in group {
                            if next.len() >= 16 {
                                break;
                            }
                            let mut item = prefix.clone();
                            item.push(id);
                            next.push(item);
                        }
                        if next.len() >= 16 {
                            break;
                        }
                    }
                    combos = next;
                }
                for ids in combos {
                    if exact_ids.as_ref() == Some(&ids) {
                        continue;
                    }
                    if check_ids(&ids, &mut found_rare) {
                        return None;
                    }
                }
            }
        }

        if found_rare {
            return Some((RARE_LEX_REQUIRED_CONFIRMATIONS, "rare_lex"));
        }
    }
    Some((OOV_REQUIRED_CONFIRMATIONS, "oov"))
}

fn syllables_equiv(
    a: &str,
    b: &str,
    fuzzy: Option<&FuzzyPinyinConfig>,
    lex: Option<&Lexicon>,
) -> bool {
    if a == b {
        return true;
    }
    let (Some(f), Some(lex)) = (fuzzy.filter(|f| f.is_active()), lex) else {
        return false;
    };
    expand_fuzzy_syllables(b, f, lex)
        .iter()
        .any(|cand| cand == a)
}

fn syllable_streams_compatible(
    shown: &[String],
    committed: &[String],
    fuzzy: Option<&FuzzyPinyinConfig>,
    lex: Option<&Lexicon>,
) -> bool {
    if shown.is_empty() || committed.is_empty() {
        return false;
    }
    if shown == committed {
        return true;
    }
    if shown.len() == committed.len()
        && shown
            .iter()
            .zip(committed.iter())
            .all(|(a, b)| syllables_equiv(a, b, fuzzy, lex))
    {
        return true;
    }
    if shown
        .iter()
        .flat_map(|s| s.bytes())
        .eq(committed.iter().flat_map(|s| s.bytes()))
    {
        return true;
    }
    if fuzzy.is_some_and(FuzzyPinyinConfig::is_active) {
        let min_len = shown.len().min(committed.len());
        let mut pref = 0usize;
        while pref < min_len && syllables_equiv(&shown[pref], &committed[pref], fuzzy, lex) {
            pref += 1;
        }
        let mut suf = 0usize;
        while pref + suf < min_len
            && syllables_equiv(
                &shown[shown.len() - 1 - suf],
                &committed[committed.len() - 1 - suf],
                fuzzy,
                lex,
            )
        {
            suf += 1;
        }
        let s_mid = &shown[pref..shown.len() - suf];
        let c_mid = &committed[pref..committed.len() - suf];
        if !s_mid.is_empty()
            && !c_mid.is_empty()
            && s_mid
                .iter()
                .flat_map(|s| s.bytes())
                .eq(c_mid.iter().flat_map(|s| s.bytes()))
        {
            return true;
        }
    }
    false
}

fn common_aligned_affixes(
    shown_syls: &[String],
    shown_chars: &[char],
    full_syls: &[String],
    full_chars: &[char],
    fuzzy: Option<&FuzzyPinyinConfig>,
    lex: Option<&Lexicon>,
) -> (usize, usize) {
    let m = shown_chars.len();
    let n = full_chars.len();
    let min_len = m.min(n).min(shown_syls.len()).min(full_syls.len());
    let mut pref = 0usize;
    while pref < min_len
        && shown_chars[pref] == full_chars[pref]
        && syllables_equiv(&shown_syls[pref], &full_syls[pref], fuzzy, lex)
    {
        pref += 1;
    }
    let mut suf = 0usize;
    while pref + suf < min_len
        && shown_chars[m - 1 - suf] == full_chars[n - 1 - suf]
        && syllables_equiv(
            &shown_syls[shown_syls.len() - 1 - suf],
            &full_syls[full_syls.len() - 1 - suf],
            fuzzy,
            lex,
        )
    {
        suf += 1;
    }
    (pref, suf)
}

/// 扫描 `text_chars` 中所有与当前已生效学习词匹配的跨度 `(start, len, stored_pinyin_key, word)`。
pub(crate) fn find_active_spans_in_text(
    idx: &LearningIndex,
    syls: &[String],
    text_chars: &[char],
    lex: Option<&Lexicon>,
    fuzzy: Option<&FuzzyPinyinConfig>,
    now_ts: i64,
) -> Vec<(usize, usize, String, String)> {
    let n = text_chars.len();
    if n < MIN_LEARNED_WORD_CHARS || syls.len() != n || idx.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let max_span = n.min(MAX_LEARNED_WORD_CHARS);
    let mut word_buf = String::with_capacity(24);
    for start in 0..n {
        let limit = (n - start).min(max_span);
        for len in MIN_LEARNED_WORD_CHARS..=limit {
            let active =
                idx.lookup_exact_active_fuzzy(&syls[start..start + len], fuzzy, lex, now_ts);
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

#[allow(clippy::too_many_arguments)]
fn extract_error_driven_candidates(
    shown_syls: &[String],
    shown_chars: &[char],
    full_chars: &[char],
    full_syls: &[String],
    cleaned: &[CleanPiece],
    lex: Option<&Lexicon>,
    fuzzy: Option<&FuzzyPinyinConfig>,
) -> Vec<ExtractedCandidate> {
    let n = full_chars.len();
    if full_syls.len() != n || n < MIN_LEARNED_WORD_CHARS || shown_chars.is_empty() {
        return Vec::new();
    }

    let is_dict_pair = |syl_src: &[String], char_src: &[char], pos: usize| -> bool {
        let Some(lex) = lex else {
            return false;
        };
        if pos + 1 >= char_src.len() || pos + 1 >= syl_src.len() {
            return false;
        }
        let (Some(a), Some(b)) = (
            lex.syllable_id(&syl_src[pos]),
            lex.syllable_id(&syl_src[pos + 1]),
        ) else {
            return false;
        };
        let mut w = String::with_capacity(8);
        w.push(char_src[pos]);
        w.push(char_src[pos + 1]);
        lex.has_phrase(&[a, b], &w)
    };

    let mut out: Vec<ExtractedCandidate> = Vec::new();
    let mut dedup: HashSet<(String, String)> = HashSet::new();

    let mut try_push = |l: usize, r: usize, origin_override: Option<&'static str>| -> bool {
        if r <= l || r > n {
            return false;
        }
        let span_len = r - l;
        if !(MIN_LEARNED_WORD_CHARS..=MAX_LEARNED_WORD_CHARS).contains(&span_len) {
            return false;
        }
        let w: String = full_chars[l..r].iter().collect();
        let syl_slice = &full_syls[l..r];
        let Some((req_cnt, kind)) = classify_eligibility(syl_slice, &w, lex, fuzzy) else {
            return false;
        };
        let py_key = join_pinyin_key(syl_slice);
        if !dedup.insert((py_key.clone(), w.clone())) {
            return true;
        }
        let origin = if kind == "rare_lex" {
            "rare_lex"
        } else if let Some(ov) = origin_override {
            ov
        } else if cleaned.len() >= 2 {
            "oov_segment"
        } else {
            "oov_correct"
        };
        out.push(ExtractedCandidate {
            start: l,
            end: r,
            pinyin_key: py_key,
            word: w,
            required_count: req_cnt,
            origin,
        });
        true
    };

    let mut runs: Vec<(usize, usize)> = Vec::new();
    let same_len = shown_chars.len() == n;
    if same_len {
        let mut i = 0usize;
        while i < n {
            if shown_chars[i] == full_chars[i] {
                i += 1;
                continue;
            }
            let mut j = i + 1;
            while j < n && shown_chars[j] != full_chars[j] {
                j += 1;
            }
            runs.push((i, j));
            i = j;
        }
    } else {
        let (pref, suf) =
            common_aligned_affixes(shown_syls, shown_chars, full_syls, full_chars, fuzzy, lex);
        let mid_l = pref;
        let mid_r = n.saturating_sub(suf);
        if mid_r > mid_l {
            runs.push((mid_l, mid_r));
        }
    }
    if runs.is_empty() {
        return Vec::new();
    }

    for (l, r) in runs {
        let mut matched_run = false;

        if cleaned.len() >= 2 {
            let mut p_start = cleaned
                .iter()
                .position(|cp| cp.char_end > l)
                .unwrap_or(0);
            let mut p_end = cleaned
                .iter()
                .rposition(|cp| cp.char_start < r)
                .unwrap_or(cleaned.len() - 1);

            while cleaned[p_start].char_end - cleaned[p_start].char_start == 1
                && p_start > 0
                && cleaned[p_start - 1].char_end - cleaned[p_start - 1].char_start == 1
                && cleaned[p_end].char_end - cleaned[p_start - 1].char_start
                    <= MAX_LEARNED_WORD_CHARS
            {
                p_start -= 1;
            }
            while cleaned[p_end].char_end - cleaned[p_end].char_start == 1
                && p_end + 1 < cleaned.len()
                && cleaned[p_end + 1].char_end - cleaned[p_end + 1].char_start == 1
                && cleaned[p_end + 1].char_end - cleaned[p_start].char_start
                    <= MAX_LEARNED_WORD_CHARS
            {
                p_end += 1;
            }
            let sl = cleaned[p_start].char_start;
            let sr = cleaned[p_end].char_end;
            matched_run = try_push(sl, sr, Some("oov_segment"));
        }

        if !matched_run && r - l >= MIN_LEARNED_WORD_CHARS {
            matched_run = try_push(l, r, None);
        }

        if !matched_run && same_len && r - l == 1 {
            let k = l;
            if k > 0 && is_dict_pair(shown_syls, shown_chars, k - 1) {
                matched_run = try_push(k - 1, k + 1, None);
            }
            if !matched_run && k + 1 < n && is_dict_pair(shown_syls, shown_chars, k) {
                matched_run = try_push(k, k + 2, None);
            }
            if !matched_run && k > 0 {
                matched_run = try_push(k - 1, k + 1, None);
            }
            if !matched_run && k + 1 < n {
                matched_run = try_push(k, k + 2, None);
            }
        }

        if !matched_run && (MIN_LEARNED_WORD_CHARS..=MAX_LEARNED_WORD_CHARS).contains(&n) {
            let _ = try_push(0, n, None);
        }
    }

    out
}
