//! 本地用户输入习惯学习引擎（纠错驱动 + OOV/冷门词两阶段毕业 + 犯错自动降权遗忘 + 严格无痕 ZDR）。
//!
//! 许可证：GPL-3.0-or-later

pub mod bias;
pub mod db;
pub mod index;
pub mod types;

pub use bias::BeamBiasPlan;
pub use db::default_learning_db_path;
pub use index::{AppModeRecord, LearnedPhraseRecord, LearningIndex, RejectOutcome};

use crate::{
    engine::{lexicon::Lexicon, pinyin::expand_fuzzy_syllables},
    storage::config::{FuzzyPinyinConfig, RuntimeConfig},
};
use anyhow::Result;
use db::PendingDelta;
use otoha_protocol::{
    messages::CommitLearnEvent,
    types::{AppModeEntry, LearnedEntry, LearningStatus},
};
use rusqlite::Connection;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, RwLock, RwLockReadGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use types::{
    FLUSH_BATCH_SIZE, FLUSH_DELAY_MS, MAX_LEARNED_WORD_CHARS, MAX_PICK_PAIR_CHARS,
    MIN_LEARNED_WORD_CHARS, OLEX_COMMON_TOP_RANK, OOV_REQUIRED_CONFIRMATIONS,
    PICK_PAIR_MAX_GAP_SECS, PICK_PAIR_THRESHOLD, RARE_LEX_REQUIRED_CONFIRMATIONS,
    has_stop_char_boundary, is_all_hanzi, is_non_learnable_source, join_pinyin_key,
    normalize_pinyin_syllables, unix_now_secs,
};
use zeroize::Zeroize;

/// 单次会话的组句首选快照与跨提交凑对暂存（仅存于内存，隐私模式或清空时立即 zeroize）。
struct SessionContext {
    last_word: String,
    last_pinyin: String,
    last_app: Option<String>,
    last_eligible_for_pair: bool,
    updated_at: Instant,
    shown_top1_syls: Vec<String>,
    shown_top1_text: String,
    shown_top1_at: Option<Instant>,
}

impl SessionContext {
    fn clear_shown_top1_zeroize(&mut self) {
        for s in &mut self.shown_top1_syls {
            s.zeroize();
        }
        self.shown_top1_syls.clear();
        self.shown_top1_text.zeroize();
        self.shown_top1_at = None;
    }

    fn clear_zeroize(&mut self) {
        self.last_word.zeroize();
        self.last_pinyin.zeroize();
        if let Some(app) = self.last_app.as_mut() {
            app.zeroize();
        }
        self.last_app = None;
        self.last_eligible_for_pair = false;
        self.clear_shown_top1_zeroize();
    }
}

#[derive(Default)]
struct FlushState {
    pending: Vec<PendingDelta>,
    first_queued_at: Option<Instant>,
    stopping: bool,
    flush_now: bool,
    generation: u64,
}

fn zeroize_and_clear_pending(pending: &mut Vec<PendingDelta>) {
    for d in pending.iter_mut() {
        d.zeroize_sensitive();
    }
    pending.clear();
}

/// 线程安全的用户习惯学习仓库（零网络依赖、延迟建库、后台批量落盘）。
pub struct LearningStore {
    db_path: PathBuf,
    index: Arc<RwLock<LearningIndex>>,
    sessions: Mutex<HashMap<u64, SessionContext>>,
    privacy_blocked: Arc<AtomicBool>,
    flush_generation: Arc<AtomicU64>,
    flush_signal: Arc<(Mutex<FlushState>, Condvar)>,
    maintenance_lock: Arc<Mutex<()>>,
    writer_conn: Arc<Mutex<Option<Connection>>>,
    flusher: Mutex<Option<JoinHandle<()>>>,
}

impl LearningStore {
    /// 打开或延迟初始化学习仓库。
    ///
    /// - 当 `initial_privacy_mode == true` 时绝不触碰磁盘文件，保持严格 ZDR；
    /// - 当数据库文件尚不存在时绝不提前建库，延迟到首次写入时再创建。
    pub fn open(db_path: PathBuf, initial_privacy_mode: bool) -> Self {
        let initial_index = if initial_privacy_mode {
            LearningIndex::default()
        } else {
            let _ = db::quarantine_if_corrupt(&db_path);
            match db::open_existing_ro(&db_path) {
                Ok(Some(conn)) => db::load_index_from_conn(&conn).unwrap_or_default(),
                _ => LearningIndex::default(),
            }
        };

        let index = Arc::new(RwLock::new(initial_index));
        let privacy_blocked = Arc::new(AtomicBool::new(initial_privacy_mode));
        let flush_generation = Arc::new(AtomicU64::new(0));
        let flush_signal = Arc::new((Mutex::new(FlushState::default()), Condvar::new()));
        let maintenance_lock = Arc::new(Mutex::new(()));
        let writer_conn = Arc::new(Mutex::new(None));

        let flusher = spawn_flush_thread(
            db_path.clone(),
            Arc::clone(&index),
            Arc::clone(&privacy_blocked),
            Arc::clone(&flush_generation),
            Arc::clone(&flush_signal),
            Arc::clone(&maintenance_lock),
            Arc::clone(&writer_conn),
        );

        Self {
            db_path,
            index,
            sessions: Mutex::new(HashMap::new()),
            privacy_blocked,
            flush_generation,
            flush_signal,
            maintenance_lock,
            writer_conn,
            flusher: Mutex::new(flusher),
        }
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn is_privacy_blocked(&self) -> bool {
        self.privacy_blocked.load(Ordering::Acquire)
    }

    /// 获取内存热索引只读借用（隐私模式下返回 `None`）。
    pub fn read_index(&self) -> Option<RwLockReadGuard<'_, LearningIndex>> {
        if self.privacy_blocked.load(Ordering::Acquire) {
            return None;
        }
        self.index.read().ok()
    }

    /// 切换全局隐私模式（严格无痕 ZDR）。
    ///
    /// - 进入隐私模式：先刷盘进入前的既有增量，再清零内存热索引与会话上下文，释放 SQLite 写连接；
    /// - 退出隐私模式：重新从已有 `user_learning.db` 只读加载热索引，恢复既有学习记录。
    pub fn set_privacy_mode(&self, enabled: bool) {
        let prev = self.privacy_blocked.load(Ordering::Acquire);
        if prev == enabled {
            return;
        }
        if enabled {
            self.flush_blocking();
            let _maint = self.maintenance_lock.lock().unwrap();
            self.privacy_blocked.store(true, Ordering::Release);
            let next_gen = self.flush_generation.fetch_add(1, Ordering::AcqRel) + 1;
            {
                let mut st = self.flush_signal.0.lock().unwrap();
                st.generation = next_gen;
                zeroize_and_clear_pending(&mut st.pending);
                st.first_queued_at = None;
                st.flush_now = false;
            }
            self.clear_all_session_contexts();
            if let Ok(mut idx) = self.index.write() {
                idx.clear_zeroize();
            }
            if let Ok(mut conn_guard) = self.writer_conn.lock() {
                *conn_guard = None;
            }
        } else {
            let _maint = self.maintenance_lock.lock().unwrap();
            let _ = db::quarantine_if_corrupt(&self.db_path);
            let loaded = match db::open_existing_ro(&self.db_path) {
                Ok(Some(conn)) => db::load_index_from_conn(&conn).unwrap_or_default(),
                _ => LearningIndex::default(),
            };
            if let Ok(mut idx) = self.index.write() {
                *idx = loaded;
            }
            self.privacy_blocked.store(false, Ordering::Release);
        }
    }

    /// 记录指定会话在 `seg_start == 0` 且 `cycle_index == 0` 时展示给用户的第 1 候选，
    /// 供提交时做纠错对比与已生效词条犯错检测。
    pub fn record_shown_top1(&self, session: u64, syls: Vec<String>, top1_text: String) {
        if self.privacy_blocked.load(Ordering::Acquire)
            || syls.is_empty()
            || top1_text.is_empty()
            || !is_all_hanzi(&top1_text)
            || syls.len() != top1_text.chars().count()
        {
            return;
        }
        let Ok(mut guard) = self.sessions.lock() else {
            return;
        };
        if self.privacy_blocked.load(Ordering::Acquire) {
            return;
        }
        let now = Instant::now();
        if let Some(ctx) = guard.get_mut(&session) {
            ctx.clear_shown_top1_zeroize();
            ctx.shown_top1_syls = syls;
            ctx.shown_top1_text = top1_text;
            ctx.shown_top1_at = Some(now);
        } else {
            if guard.len() >= 128
                && let Some(oldest_sid) = guard
                    .iter()
                    .min_by_key(|(_, c)| c.updated_at)
                    .map(|(k, _)| *k)
                && let Some(mut old) = guard.remove(&oldest_sid)
            {
                old.clear_zeroize();
            }
            guard.insert(
                session,
                SessionContext {
                    last_word: String::new(),
                    last_pinyin: String::new(),
                    last_app: None,
                    last_eligible_for_pair: false,
                    updated_at: now,
                    shown_top1_syls: syls,
                    shown_top1_text: top1_text,
                    shown_top1_at: Some(now),
                },
            );
        }
    }

    /// 清除并 zeroize 单个会话的上下文与展示基线。
    pub fn clear_session_context(&self, session: u64) {
        if let Ok(mut guard) = self.sessions.lock()
            && let Some(mut ctx) = guard.remove(&session)
        {
            ctx.clear_zeroize();
        }
    }

    /// 清除并 zeroize 全部会话的上下文与展示基线。
    pub fn clear_all_session_contexts(&self) {
        if let Ok(mut guard) = self.sessions.lock() {
            for (_, mut ctx) in guard.drain() {
                ctx.clear_zeroize();
            }
        }
    }

    /// 查询指定应用的初始中英文模式建议（按手动钉选 > 自动学习 > 默认中文决策，纯内存零磁盘 I/O）。
    pub fn query_app_mode(&self, app: &str, cfg: &RuntimeConfig) -> (&'static str, &'static str) {
        let app_trimmed = app.trim();
        if app_trimmed.is_empty() || cfg.is_excluded(app_trimmed) {
            return ("zh", "default");
        }
        if let Some(ov) = cfg.app_mode_override(app_trimmed) {
            return (if ov == "en" { "en" } else { "zh" }, "override");
        }
        if !cfg.auto_app_mode_active() || self.privacy_blocked.load(Ordering::Acquire) {
            return ("zh", "default");
        }
        let now_ts = unix_now_secs();
        if let Ok(idx) = self.index.read()
            && let Some(learned) = idx.query_learned_app_mode(app_trimmed, now_ts)
        {
            return (learned, "learned");
        }
        ("zh", "default")
    }

    /// 记录一次按应用的中英文回合或刚切入应用时的强纠偏信号（零明文、后台批量落盘）。
    pub fn record_app_mode_event(&self, app: &str, is_en: bool, strong: bool) {
        if self.privacy_blocked.load(Ordering::Acquire) {
            return;
        }
        let app_trimmed = app.trim();
        if app_trimmed.is_empty() || app_trimmed.len() > 128 {
            return;
        }
        let now_ts = unix_now_secs();
        let _maint = self.maintenance_lock.lock().unwrap();
        if self.privacy_blocked.load(Ordering::Acquire) {
            return;
        }
        let snap = {
            let mut idx = self
                .index
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            idx.record_app_mode_signal(app_trimmed, is_en, strong, now_ts)
        };
        if let Some(rec) = snap {
            self.enqueue_deltas(vec![PendingDelta::SyncAppMode(rec)]);
        }
    }

    /// 列出全部已观测或已手动钉选的应用初始中英文模式摘要（隐私模式下不读取自动统计，仅返回手动钉选）。
    pub fn list_app_modes(&self, cfg: &RuntimeConfig) -> Vec<AppModeEntry> {
        let now_ts = unix_now_secs();
        if cfg.privacy_mode || self.privacy_blocked.load(Ordering::Acquire) {
            return cfg
                .app_mode_overrides
                .iter()
                .map(|(app, ov)| AppModeEntry {
                    app: app.clone(),
                    zh_score: 0.0,
                    en_score: 0.0,
                    en_ratio: 0.0,
                    learned_mode: "neutral".to_owned(),
                    override_mode: Some(ov.clone()),
                    effective_mode: ov.clone(),
                    updated_at: 0,
                })
                .collect();
        }
        if let Ok(idx) = self.index.read() {
            idx.list_app_modes(&cfg.app_mode_overrides, cfg.auto_app_mode_enabled, now_ts)
        } else {
            Vec::new()
        }
    }

    /// 重置单个或全部应用的自动中英文模式学习统计（同步刷盘，保留 `config.json` 中的手动钉选）。
    pub fn reset_app_mode(&self, app: Option<&str>) -> Result<bool> {
        let _maint = self.maintenance_lock.lock().unwrap();
        let target_app = app.map(str::trim).filter(|s| !s.is_empty());
        // 先剔除异步待刷盘队列中的同类记录，防止后台线程在 2 秒内把已重置的应用统计写回磁盘
        {
            let mut st = self.flush_signal.0.lock().unwrap();
            let mut i = 0;
            while i < st.pending.len() {
                let drop_item = match (&st.pending[i], target_app) {
                    (PendingDelta::SyncAppMode(rec), Some(a)) => rec.app == a,
                    (PendingDelta::DeleteAppMode { app: pa }, Some(a)) => pa == a,
                    (
                        PendingDelta::SyncAppMode(_)
                        | PendingDelta::DeleteAppMode { .. }
                        | PendingDelta::ClearAllAppModes,
                        None,
                    ) => true,
                    _ => false,
                };
                if drop_item {
                    let mut removed = st.pending.remove(i);
                    removed.zeroize_sensitive();
                } else {
                    i += 1;
                }
            }
        }
        let removed_mem = if !self.privacy_blocked.load(Ordering::Acquire) {
            let mut idx = self
                .index
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match target_app {
                Some(a) => idx.remove_app_mode(a),
                None => idx.clear_app_modes(),
            }
        } else {
            false
        };
        let mut removed_disk = false;
        if std::fs::symlink_metadata(&self.db_path).is_ok() {
            let mut conn_guard = self.writer_conn.lock().unwrap();
            if conn_guard.is_none() {
                *conn_guard = Some(db::open_rw_database(&self.db_path)?);
            }
            if let Some(conn) = conn_guard.as_mut() {
                let delta = match target_app {
                    Some(a) => {
                        let existed: i64 = conn
                            .query_row(
                                "SELECT EXISTS(SELECT 1 FROM app_mode_stats WHERE app=?1)",
                                rusqlite::params![a],
                                |r| r.get(0),
                            )
                            .unwrap_or(0);
                        removed_disk = existed != 0;
                        PendingDelta::DeleteAppMode { app: a.to_owned() }
                    }
                    None => {
                        let count: i64 = conn
                            .query_row("SELECT count(*) FROM app_mode_stats", [], |r| r.get(0))
                            .unwrap_or(0);
                        removed_disk = count > 0;
                        PendingDelta::ClearAllAppModes
                    }
                };
                let _ = db::apply_deltas(conn, &[delta])?;
            }
            if self.privacy_blocked.load(Ordering::Acquire) {
                *conn_guard = None;
            }
        }
        Ok(removed_mem || removed_disk)
    }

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

        // 取出并清零本次会话的展示首选基线与上一次提交信息（支持精确、模糊等价与跨切分长度 Tab 对齐）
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

        // 顺手清理已过期观察态与超长期闲置项
        for (epy, ew) in idx.prune_expired(now_ts) {
            deltas.push(PendingDelta::AutoForgetPhrase {
                pinyin_key: epy,
                word: ew,
            });
        }

        // 1. 负反馈检测与活跃刷新：检查展示首选里是否包含当前已生效的自学习词条（含模糊等价键与跨切分场景）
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
                        // 已生效学习词在首选位置犯错并被用户主动改选：自动降权或自动遗忘，
                        // 并屏蔽该跨度的正向入库（此次偏差源自自学习偏置而非基线神经错漏）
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

        // 2. 纠错驱动正反馈：仅当最终上屏与展示首选不同（含跨切分长度 Tab 换句或离线显式造词）才提取候选新词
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
                    // 跨模糊音再次确认同一词条时复用原有存储键，避免拆成两条观察态无法毕业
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
            // 无展示基线（例如独立 IPC 注入或旧前端未先触发 compose）：仅接受显式多段拼词或非首位点选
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

        // 3. 跨提交 3 次凑对造词（<= 10 秒，合并 2..=4 字，仅限 OOV 或词库冷门词且无首尾虚词）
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

        // 更新跨提交凑对暂存上下文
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

    /// 单条遗忘（同步删除内存记录与写入永久墓碑，并立刻刷盘）。
    pub fn forget_entry(&self, raw_pinyin_key: &str, raw_word: &str) -> Result<bool> {
        let Some(syls) = normalize_pinyin_syllables(raw_pinyin_key) else {
            anyhow::bail!("拼音键格式非法");
        };
        let word = raw_word.trim();
        anyhow::ensure!(!word.is_empty(), "词条文本不能为空");
        let py_key = join_pinyin_key(&syls);
        let now_ts = unix_now_secs();

        let _maint = self.maintenance_lock.lock().unwrap();
        // 先清理待异步刷盘队列中针对该词条的挂起写入，防止后台刷盘在 2 秒内复活已遗忘词条
        {
            let mut st = self.flush_signal.0.lock().unwrap();
            let mut i = 0;
            while i < st.pending.len() {
                let drop_item = match &st.pending[i] {
                    PendingDelta::SyncPhrase(rec) => rec.pinyin_key == py_key && rec.word == word,
                    PendingDelta::AutoForgetPhrase {
                        pinyin_key: pk,
                        word: w,
                    }
                    | PendingDelta::ForgetPhrase {
                        pinyin_key: pk,
                        word: w,
                        ..
                    } => pk == &py_key && w == word,
                    _ => false,
                };
                if drop_item {
                    let mut removed = st.pending.remove(i);
                    removed.zeroize_sensitive();
                } else {
                    i += 1;
                }
            }
        }
        let removed_mem = if !self.privacy_blocked.load(Ordering::Acquire) {
            let mut idx = self
                .index
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            idx.forget_phrase(&py_key, word)
        } else {
            false
        };

        let mut removed_disk = false;
        let db_present = std::fs::symlink_metadata(&self.db_path).is_ok();
        let priv_blocked = self.privacy_blocked.load(Ordering::Acquire);
        if db_present || !priv_blocked {
            let mut conn_guard = self.writer_conn.lock().unwrap();
            if conn_guard.is_none() {
                *conn_guard = Some(db::open_rw_database(&self.db_path)?);
            }
            if let Some(conn) = conn_guard.as_mut() {
                if db_present {
                    let existed: i64 = conn
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM learned_phrases WHERE pinyin_key=?1 AND word=?2)",
                            rusqlite::params![py_key, word],
                            |r| r.get(0),
                        )
                        .unwrap_or(0);
                    removed_disk = existed != 0;
                }
                let _ = db::apply_deltas(
                    conn,
                    &[PendingDelta::ForgetPhrase {
                        pinyin_key: py_key,
                        word: word.to_owned(),
                        now: now_ts,
                    }],
                )?;
            }
            if priv_blocked {
                *conn_guard = None;
            }
        }

        Ok(removed_mem || removed_disk)
    }

    /// 一键物理清除全部自动学习记录：清零内存与暂存队列、释放写连接并安全删除主库与全部旁路文件。
    pub fn clear_all(&self) -> Result<()> {
        let _maint = self.maintenance_lock.lock().unwrap();
        let next_gen = self.flush_generation.fetch_add(1, Ordering::AcqRel) + 1;
        {
            let mut st = self.flush_signal.0.lock().unwrap();
            st.generation = next_gen;
            zeroize_and_clear_pending(&mut st.pending);
            st.first_queued_at = None;
            st.flush_now = false;
        }
        self.clear_all_session_contexts();
        if let Ok(mut idx) = self.index.write() {
            idx.clear_zeroize();
        }
        if let Ok(mut conn_guard) = self.writer_conn.lock() {
            *conn_guard = None;
        }
        db::remove_db_files_safely(&self.db_path)?;
        Ok(())
    }

    /// 返回当前用户习惯学习与隐私模式摘要（隐私模式下不读取数据库明细）。
    pub fn status(&self, learning_enabled: bool, privacy_mode: bool) -> LearningStatus {
        let (db_exists, db_bytes) = db::read_db_file_stats(&self.db_path);
        let (phrase_count, active_count, observing_count, tombstone_count) =
            if privacy_mode || self.privacy_blocked.load(Ordering::Acquire) {
                (0, 0, 0, 0)
            } else if let Ok(idx) = self.index.read() {
                idx.counts()
            } else {
                (0, 0, 0, 0)
            };
        LearningStatus {
            learning_enabled,
            privacy_mode,
            db_exists,
            db_bytes,
            phrase_count,
            active_count,
            observing_count,
            bigram_count: 0,
            tombstone_count,
            db_path: self.db_path.to_string_lossy().into_owned(),
        }
    }

    /// 分页查询自动学习词条（隐私模式下返回空列表且不读盘）。
    pub fn list_entries(
        &self,
        query: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> (bool, usize, Vec<LearnedEntry>) {
        if self.privacy_blocked.load(Ordering::Acquire) {
            return (true, 0, Vec::new());
        }
        let safe_limit = limit.clamp(1, 500);
        let Ok(idx) = self.index.read() else {
            return (false, 0, Vec::new());
        };
        let (total, entries) = idx.list_entries(query, safe_limit, offset);
        (false, total, entries)
    }

    /// 立即同步刷盘当前队列中的全部增量（阻塞直至本批落盘完成）。
    pub fn flush_blocking(&self) {
        let (lock, cvar) = &*self.flush_signal;
        let (batch_gen, mut drained) = {
            let mut st = lock.lock().unwrap();
            st.first_queued_at = None;
            st.flush_now = false;
            (st.generation, std::mem::take(&mut st.pending))
        };
        cvar.notify_one();
        if drained.is_empty() {
            return;
        }
        if self.privacy_blocked.load(Ordering::Acquire) {
            zeroize_and_clear_pending(&mut drained);
            return;
        }
        let _maint = self.maintenance_lock.lock().unwrap();
        if self.privacy_blocked.load(Ordering::Acquire)
            || self.flush_generation.load(Ordering::Acquire) != batch_gen
        {
            zeroize_and_clear_pending(&mut drained);
            return;
        }
        flush_batch_to_disk(&self.db_path, &self.index, &self.writer_conn, &drained);
        zeroize_and_clear_pending(&mut drained);
    }

    /// 进程退出前优雅刷盘并回收后台落盘线程。
    pub fn shutdown_flush(&self) {
        self.flush_blocking();
        {
            let (lock, cvar) = &*self.flush_signal;
            let mut st = lock.lock().unwrap();
            st.stopping = true;
            cvar.notify_all();
        }
        if let Ok(mut guard) = self.flusher.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }
        if let Ok(mut conn_guard) = self.writer_conn.lock() {
            *conn_guard = None;
        }
    }

    fn enqueue_deltas(&self, mut deltas: Vec<PendingDelta>) {
        let (lock, cvar) = &*self.flush_signal;
        let mut st = lock.lock().unwrap();
        if st.pending.is_empty() {
            st.first_queued_at = Some(Instant::now());
        }
        st.pending.append(&mut deltas);
        if st.pending.len() >= FLUSH_BATCH_SIZE {
            st.flush_now = true;
        }
        cvar.notify_one();
    }
}

impl Drop for LearningStore {
    fn drop(&mut self) {
        self.shutdown_flush();
    }
}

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

/// 判定候选词是否满足准入条件，并返回 `(毕业所需次数, 分类标签)`：
/// - 单字、超长、非全汉字或首尾粘连虚词 → `None`；
/// - OLEX 前 10 名常见词（含模糊音等价拼音键）→ `None`；
/// - OLEX 第 11 位及以后的冷门词（含模糊音等价拼音键）→ `Some((3, "rare_lex"))`；
/// - 词库外纯新词（OOV）→ `Some((2, "oov"))`。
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

/// 判断两个单音节在当前模糊音配置下是否等价。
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

/// 判断展示首选的音节序列与最终上屏的音节序列是否源自同一组拼音输入：
/// 支持完全相等、模糊等价、跨切分同字母流（如 `xian` ↔ `xi an`），以及模糊规范化与跨切分叠加场景。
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

/// 计算跨切分长度对比时的最长公共前缀与最长公共后缀长度（要求字符与音节同时对齐）。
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

/// 扫描 `text_chars` 中所有与当前已生效学习词匹配的跨度 `(start, len, stored_pinyin_key, word)`，
/// 支持模糊音展开并返回原存储规范拼音键（供犯错检测与候选栏原地遗忘复用）。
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
            let active = idx.lookup_exact_active_fuzzy(&syls[start..start + len], fuzzy, lex, now_ts);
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

/// 对比模型原始展示首选 `shown_chars` 与用户最终提交 `full_chars`，精准抽取符合 OOV/冷门准入的纠错词。
/// 同时支持等长纠错与超长句内跨切分长度的 Tab 纠错（如局部 `xian` ↔ `xi an`）。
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

    // 构造差异区间列表：等长时逐字扫描全部连续差异段；跨切分长度时剥离公共前后缀后提取中间变更段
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
            // 分段选词场景：定位覆盖该差异区间的最小连续 piece 范围，并吸收紧邻单字拼装段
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

        // 等长单字差异（如「我喜欢音域输入法」→「我喜欢音羽输入法」）：
        // 优先沿展示基线的词库双字边界扩出 2 字新词；跨切分长度收缩至 1 字时不做盲目邻字拼接，避免造脏词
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

        // 兜底：若整串本身就是 2..=6 字整体 OOV 复合专名（如「明日方舟」「水杉输入法」），保留整词
        if !matched_run && (MIN_LEARNED_WORD_CHARS..=MAX_LEARNED_WORD_CHARS).contains(&n) {
            let _ = try_push(0, n, None);
        }
    }

    out
}

fn flush_batch_to_disk(
    db_path: &Path,
    index: &Arc<RwLock<LearningIndex>>,
    writer_conn: &Arc<Mutex<Option<Connection>>>,
    batch: &[PendingDelta],
) {
    if batch.is_empty() {
        return;
    }
    let Ok(mut conn_guard) = writer_conn.lock() else {
        return;
    };
    if conn_guard.is_none() {
        let _ = db::quarantine_if_corrupt(db_path);
        match db::open_rw_database(db_path) {
            Ok(c) => *conn_guard = Some(c),
            Err(_) => return,
        }
    }
    let Some(conn) = conn_guard.as_mut() else {
        return;
    };
    match db::apply_deltas(conn, batch) {
        Ok(true) => {
            if let Ok(reloaded) = db::load_index_from_conn(conn)
                && let Ok(mut idx) = index.write()
            {
                *idx = reloaded;
            }
        }
        Ok(false) => {}
        Err(_) => {
            *conn_guard = None;
        }
    }
}

fn spawn_flush_thread(
    db_path: PathBuf,
    index: Arc<RwLock<LearningIndex>>,
    privacy_blocked: Arc<AtomicBool>,
    flush_generation: Arc<AtomicU64>,
    flush_signal: Arc<(Mutex<FlushState>, Condvar)>,
    maintenance_lock: Arc<Mutex<()>>,
    writer_conn: Arc<Mutex<Option<Connection>>>,
) -> Option<JoinHandle<()>> {
    thread::Builder::new()
        .name("otoha-learning-flush".into())
        .spawn(move || {
            let (lock, cvar) = &*flush_signal;
            loop {
                let (batch_gen, mut batch) = {
                    let mut st = lock.lock().unwrap();
                    loop {
                        if st.stopping && st.pending.is_empty() {
                            return;
                        }
                        if !st.pending.is_empty() {
                            let due = st.stopping
                                || st.flush_now
                                || st.pending.len() >= FLUSH_BATCH_SIZE
                                || st.first_queued_at.is_some_and(|t| {
                                    t.elapsed() >= Duration::from_millis(FLUSH_DELAY_MS)
                                });
                            if due {
                                st.first_queued_at = None;
                                st.flush_now = false;
                                break (st.generation, std::mem::take(&mut st.pending));
                            }
                            let wait = st
                                .first_queued_at
                                .map(|t| {
                                    Duration::from_millis(FLUSH_DELAY_MS)
                                        .saturating_sub(t.elapsed())
                                })
                                .unwrap_or_else(|| Duration::from_millis(FLUSH_DELAY_MS));
                            let (guard, _) = cvar.wait_timeout(st, wait).unwrap();
                            st = guard;
                        } else {
                            st = cvar.wait(st).unwrap();
                        }
                    }
                };

                if batch.is_empty() {
                    continue;
                }
                if privacy_blocked.load(Ordering::Acquire) {
                    zeroize_and_clear_pending(&mut batch);
                    continue;
                }
                let _maint = maintenance_lock.lock().unwrap();
                if privacy_blocked.load(Ordering::Acquire)
                    || flush_generation.load(Ordering::Acquire) != batch_gen
                {
                    zeroize_and_clear_pending(&mut batch);
                    continue;
                }
                flush_batch_to_disk(&db_path, &index, &writer_conn, &batch);
                zeroize_and_clear_pending(&mut batch);
            }
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use otoha_protocol::messages::CommitLearnPiece;
    use std::fs;

    fn temp_db(tag: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "otoha-learning-v2-{tag}-{}-{}",
            std::process::id(),
            unix_now_secs()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("user_learning.db");
        (dir, db)
    }

    #[test]
    fn error_driven_two_stage_graduation_auto_forget_and_privacy_work() {
        let (dir, db_path) = temp_db("e2e");
        let store = LearningStore::open(db_path.clone(), false);
        assert!(!db_path.exists(), "未发生学习前不应提前建库");

        // 1. 单字与默认无错上屏绝不入库
        store.record_shown_top1(1, vec!["wo".into()], "我".into());
        store.record_commit(
            &CommitLearnEvent {
                session: 1,
                pieces: vec![CommitLearnPiece {
                    text: "我".into(),
                    canonical_text: None,
                    preedit: "wo".into(),
                    source: "otoha".into(),
                    candidate_index: 0,
                }],
                input_scheme: "full_pinyin".into(),
                app: None,
            },
            None,
            None,
        );
        // 哪怕单字改选（做 -> 作）也绝对禁止入库
        store.record_shown_top1(1, vec!["zuo".into()], "做".into());
        store.record_commit(
            &CommitLearnEvent {
                session: 1,
                pieces: vec![CommitLearnPiece {
                    text: "作".into(),
                    canonical_text: None,
                    preedit: "zuo".into(),
                    source: "otoha_lex".into(),
                    candidate_index: 2,
                }],
                input_scheme: "full_pinyin".into(),
                app: None,
            },
            None,
            None,
        );
        // 常见词无错上屏（我的+电脑 == 我的电脑）也不入库
        store.record_shown_top1(
            1,
            vec!["wo".into(), "de".into(), "dian".into(), "nao".into()],
            "我的电脑".into(),
        );
        store.record_commit(
            &CommitLearnEvent {
                session: 1,
                pieces: vec![
                    CommitLearnPiece {
                        text: "我的".into(),
                        canonical_text: None,
                        preedit: "wo de".into(),
                        source: "otoha_word".into(),
                        candidate_index: 1,
                    },
                    CommitLearnPiece {
                        text: "电脑".into(),
                        canonical_text: None,
                        preedit: "dian nao".into(),
                        source: "otoha".into(),
                        candidate_index: 0,
                    },
                ],
                input_scheme: "full_pinyin".into(),
                app: None,
            },
            None,
            None,
        );
        assert_eq!(store.list_entries(None, 50, 0).1, 0, "单字与无错常见词绝不应入库");

        // 2. 第 1 次纠错造出 OOV 新词「音羽」→ 进入观察态 (1/2)
        store.record_shown_top1(2, vec!["yin".into(), "yu".into()], "银鱼".into());
        store.record_commit(
            &CommitLearnEvent {
                session: 2,
                pieces: vec![
                    CommitLearnPiece {
                        text: "音".into(),
                        canonical_text: None,
                        preedit: "yin".into(),
                        source: "otoha_lex".into(),
                        candidate_index: 2,
                    },
                    CommitLearnPiece {
                        text: "羽".into(),
                        canonical_text: None,
                        preedit: "yu".into(),
                        source: "otoha_lex".into(),
                        candidate_index: 4,
                    },
                ],
                input_scheme: "full_pinyin".into(),
                app: None,
            },
            None,
            None,
        );
        let (_, total, entries) = store.list_entries(Some("音羽"), 10, 0);
        assert_eq!(total, 1);
        assert_eq!(entries[0].stage, "observing");
        assert_eq!(entries[0].explicit_count, 1);
        assert_eq!(entries[0].required_count, 2);

        // 3. 第 2 次主动选「音羽」→ 毕业为正式态 (2/2)
        store.record_shown_top1(2, vec!["yin".into(), "yu".into()], "银鱼".into());
        store.record_commit(
            &CommitLearnEvent {
                session: 2,
                pieces: vec![CommitLearnPiece {
                    text: "音羽".into(),
                    canonical_text: None,
                    preedit: "yin yu".into(),
                    source: "otoha_lex".into(),
                    candidate_index: 1,
                }],
                input_scheme: "full_pinyin".into(),
                app: None,
            },
            None,
            None,
        );
        let (_, _, entries2) = store.list_entries(Some("音羽"), 10, 0);
        assert_eq!(entries2[0].stage, "active");
        assert_eq!(entries2[0].explicit_count, 2);

        // 4. 自学习词条在首选犯错测试：
        // 第 1 次犯错（首选显示「音羽」但用户改选「银鱼」）：降权但保留
        store.record_shown_top1(3, vec!["yin".into(), "yu".into()], "音羽".into());
        store.record_commit(
            &CommitLearnEvent {
                session: 3,
                pieces: vec![CommitLearnPiece {
                    text: "银鱼".into(),
                    canonical_text: None,
                    preedit: "yin yu".into(),
                    source: "otoha_alt".into(),
                    candidate_index: 1,
                }],
                input_scheme: "full_pinyin".into(),
                app: None,
            },
            None,
            None,
        );
        let (_, _, after_r1) = store.list_entries(Some("音羽"), 10, 0);
        assert_eq!(after_r1.len(), 1);
        assert_eq!(after_r1[0].reject_count, 1);
        assert_eq!(after_r1[0].consecutive_rejects, 1);

        // 连续第 2 次犯错：自动遗忘（不写永久墓碑，从词库移除）
        store.record_shown_top1(3, vec!["yin".into(), "yu".into()], "音羽".into());
        store.record_commit(
            &CommitLearnEvent {
                session: 3,
                pieces: vec![CommitLearnPiece {
                    text: "银鱼".into(),
                    canonical_text: None,
                    preedit: "yin yu".into(),
                    source: "otoha_alt".into(),
                    candidate_index: 1,
                }],
                input_scheme: "full_pinyin".into(),
                app: None,
            },
            None,
            None,
        );
        assert_eq!(
            store.list_entries(Some("音羽"), 10, 0).1,
            0,
            "连续 2 次首选犯错后应自动遗忘"
        );

        // 5. 跨提交 3 次凑对造词（非虚词 2–4 字 OOV 直接毕业）
        for _ in 0..3 {
            store.record_commit(
                &CommitLearnEvent {
                    session: 4,
                    pieces: vec![CommitLearnPiece {
                        text: "星".into(),
                        canonical_text: None,
                        preedit: "xing".into(),
                        source: "otoha_lex".into(),
                        candidate_index: 2,
                    }],
                    input_scheme: "full_pinyin".into(),
                    app: Some("editor".into()),
                },
                None,
                None,
            );
            store.record_commit(
                &CommitLearnEvent {
                    session: 4,
                    pieces: vec![CommitLearnPiece {
                        text: "岚".into(),
                        canonical_text: None,
                        preedit: "lan".into(),
                        source: "otoha_lex".into(),
                        candidate_index: 3,
                    }],
                    input_scheme: "full_pinyin".into(),
                    app: Some("editor".into()),
                },
                None,
                None,
            );
        }
        let (_, _, pair_entries) = store.list_entries(Some("星岚"), 10, 0);
        assert_eq!(pair_entries.len(), 1);
        assert_eq!(pair_entries[0].stage, "active");
        assert_eq!(pair_entries[0].origin, "oov_pair");

        // 6. 隐私模式零读写 + 退出恢复 + 手动遗忘墓碑 + 物理清除
        store.flush_blocking();
        store.set_privacy_mode(true);
        assert!(store.list_entries(None, 50, 0).0);
        let before_meta = fs::metadata(&db_path).unwrap().modified().unwrap();
        store.record_shown_top1(5, vec!["mi".into(), "ma".into()], "米马".into());
        store.record_commit(
            &CommitLearnEvent {
                session: 5,
                pieces: vec![
                    CommitLearnPiece {
                        text: "秘".into(),
                        canonical_text: None,
                        preedit: "mi".into(),
                        source: "otoha_lex".into(),
                        candidate_index: 1,
                    },
                    CommitLearnPiece {
                        text: "码".into(),
                        canonical_text: None,
                        preedit: "ma".into(),
                        source: "otoha_lex".into(),
                        candidate_index: 1,
                    },
                ],
                input_scheme: "full_pinyin".into(),
                app: None,
            },
            None,
            None,
        );
        store.flush_blocking();
        assert_eq!(
            fs::metadata(&db_path).unwrap().modified().unwrap(),
            before_meta
        );

        store.set_privacy_mode(false);
        assert_eq!(store.list_entries(Some("星岚"), 10, 0).1, 1);
        assert_eq!(store.list_entries(Some("密码"), 10, 0).1, 0);

        assert!(store.forget_entry("xing lan", "星岚").unwrap());
        store.record_shown_top1(6, vec!["xing".into(), "lan".into()], "星兰".into());
        store.record_commit(
            &CommitLearnEvent {
                session: 6,
                pieces: vec![
                    CommitLearnPiece {
                        text: "星".into(),
                        canonical_text: None,
                        preedit: "xing".into(),
                        source: "otoha_lex".into(),
                        candidate_index: 1,
                    },
                    CommitLearnPiece {
                        text: "岚".into(),
                        canonical_text: None,
                        preedit: "lan".into(),
                        source: "otoha_lex".into(),
                        candidate_index: 1,
                    },
                ],
                input_scheme: "full_pinyin".into(),
                app: None,
            },
            None,
            None,
        );
        assert_eq!(store.list_entries(Some("星岚"), 10, 0).1, 0, "手动遗忘墓碑应防复活");

        store.clear_all().unwrap();
        assert!(!db_path.exists());
        drop(store);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn canonical_text_normalizes_traditional_commits_to_simplified() {
        let (dir, db_path) = temp_db("s2t");
        let store = LearningStore::open(db_path.clone(), false);
        store.record_shown_top1(
            1,
            vec!["yin".into(), "yu".into(), "fa".into()],
            "音域法".into(),
        );
        store.record_commit(
            &CommitLearnEvent {
                session: 1,
                pieces: vec![
                    CommitLearnPiece {
                        text: "音羽".into(),
                        canonical_text: Some("音羽".into()),
                        preedit: "yin yu".into(),
                        source: "otoha_lex".into(),
                        candidate_index: 1,
                    },
                    CommitLearnPiece {
                        text: "語".into(),
                        canonical_text: Some("语".into()),
                        preedit: "fa".into(),
                        source: "otoha_lex".into(),
                        candidate_index: 1,
                    },
                ],
                input_scheme: "full_pinyin".into(),
                app: None,
            },
            None,
            None,
        );
        let (_, _, entries) = store.list_entries(Some("音羽语"), 10, 0);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].word, "音羽语");
        drop(store);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_db_migration_drops_single_chars_and_old_pick_entries() {
        let (dir, db_path) = temp_db("migrate");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE learned_phrases (
                    pinyin_key TEXT NOT NULL,
                    word TEXT NOT NULL,
                    abbr_key TEXT NOT NULL,
                    explicit_count INTEGER NOT NULL DEFAULT 0,
                    default_count INTEGER NOT NULL DEFAULT 0,
                    origin TEXT NOT NULL DEFAULT 'pick',
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    PRIMARY KEY (pinyin_key, word)
                );
                CREATE TABLE personal_bigrams (
                    prev_word TEXT NOT NULL,
                    word TEXT NOT NULL,
                    count INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    PRIMARY KEY (prev_word, word)
                ) WITHOUT ROWID;
                INSERT INTO learned_phrases VALUES ('wo', '我', 'w', 0, 5, 'pick', 100, 9999999999);
                INSERT INTO learned_phrases VALUES ('jin tian', '今天', 'jt', 2, 3, 'pick', 100, 9999999999);
                INSERT INTO learned_phrases VALUES ('yin yu', '音羽', 'yy', 2, 0, 'segment', 100, 9999999999);
                INSERT INTO personal_bigrams VALUES ('我', '今天', 3, 9999999999);",
            )
            .unwrap();
        }
        let conn = db::open_rw_database(&db_path).unwrap();
        let idx = db::load_index_from_conn(&conn).unwrap();
        assert!(idx.lookup_exact("wo").is_empty(), "单字应被迁移清理");
        assert!(idx.lookup_exact("jin tian").is_empty(), "旧版常见 pick 词应被迁移清理");
        assert_eq!(idx.lookup_exact("yin yu").len(), 1, "旧版分段造词「音羽」应平滑保留");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn halving_decay_and_corrupt_quarantine_work() {
        let (dir, db_path) = temp_db("decay");
        let mut conn = db::open_rw_database(&db_path).unwrap();
        let now = unix_now_secs();
        let mut deltas = Vec::new();
        for i in 0..8 {
            let rec = LearnedPhraseRecord {
                pinyin_key: format!("ci {}", (b'a' + i) as char),
                word: format!("词{}", char::from_u32('甲' as u32 + i as u32).unwrap()),
                abbr_key: format!("c{}", (b'a' + i) as char),
                explicit_count: if i < 4 { 1 } else { 4 },
                default_count: 0,
                required_count: 2,
                reject_count: 0,
                consecutive_rejects: 0,
                origin: "oov_segment".into(),
                created_at: now,
                updated_at: now + i as i64,
            };
            deltas.push(PendingDelta::SyncPhrase(rec));
        }
        let decayed = db::apply_deltas_with_limits(&mut conn, &deltas, 4).unwrap();
        assert!(decayed);
        let idx = db::load_index_from_conn(&conn).unwrap();
        assert!(idx.counts().0 <= 4);
        drop(conn);

        fs::write(&db_path, b"not a valid sqlite database payload!").unwrap();
        let moved = db::quarantine_if_corrupt(&db_path).unwrap();
        assert!(moved.is_some());
        assert!(!db_path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cross_segmentation_tab_diff_extracts_middle_phrase_and_rejects_active() {
        let (dir, db_path) = temp_db("cross-tab");
        let store = LearningStore::open(db_path.clone(), false);

        // 1. 8 字句 -> 9 字句跨切分 Tab 换句：剥离公共前后缀「我喜欢」与「那输入法」，精准抽出 2 字 OOV「启奥」
        store.record_shown_top1(
            1,
            vec![
                "wo".into(),
                "xi".into(),
                "huan".into(),
                "qiao".into(),
                "na".into(),
                "shu".into(),
                "ru".into(),
                "fa".into(),
            ],
            "我喜欢桥那输入法".into(),
        );
        store.record_commit(
            &CommitLearnEvent {
                session: 1,
                pieces: vec![CommitLearnPiece {
                    text: "我喜欢启奥那输入法".into(),
                    canonical_text: None,
                    preedit: "wo xi huan qi ao na shu ru fa".into(),
                    source: "otoha_alt".into(),
                    candidate_index: 0,
                }],
                input_scheme: "full_pinyin".into(),
                app: None,
            },
            None,
            None,
        );
        let (_, total, entries) = store.list_entries(None, 20, 0);
        assert_eq!(total, 1, "跨切分超长句 Tab 纠错应仅抽出中间 2 字新词而非整句");
        assert_eq!(entries[0].word, "启奥");
        assert_eq!(entries[0].pinyin_key, "qi ao");
        assert_eq!(entries[0].stage, "observing");

        // 2. 第 2 次跨切分 Tab 确认「启奥」→ 毕业为正式态
        store.record_shown_top1(
            2,
            vec![
                "wo".into(),
                "xi".into(),
                "huan".into(),
                "qiao".into(),
                "na".into(),
                "shu".into(),
                "ru".into(),
                "fa".into(),
            ],
            "我喜欢桥那输入法".into(),
        );
        store.record_commit(
            &CommitLearnEvent {
                session: 2,
                pieces: vec![CommitLearnPiece {
                    text: "我喜欢启奥那输入法".into(),
                    canonical_text: None,
                    preedit: "wo xi huan qi ao na shu ru fa".into(),
                    source: "otoha_alt".into(),
                    candidate_index: 0,
                }],
                input_scheme: "full_pinyin".into(),
                app: None,
            },
            None,
            None,
        );
        let (_, _, entries2) = store.list_entries(Some("启奥"), 10, 0);
        assert_eq!(entries2[0].stage, "active");

        // 3. 反向跨切分 Tab 犯错：首选包含已生效「启奥」(9 字)，用户按 Tab 切回 8 字「桥那」→ 应触发降权犯错
        store.record_shown_top1(
            3,
            vec![
                "wo".into(),
                "xi".into(),
                "huan".into(),
                "qi".into(),
                "ao".into(),
                "na".into(),
                "shu".into(),
                "ru".into(),
                "fa".into(),
            ],
            "我喜欢启奥那输入法".into(),
        );
        store.record_commit(
            &CommitLearnEvent {
                session: 3,
                pieces: vec![CommitLearnPiece {
                    text: "我喜欢桥那输入法".into(),
                    canonical_text: None,
                    preedit: "wo xi huan qiao na shu ru fa".into(),
                    source: "otoha_alt".into(),
                    candidate_index: 0,
                }],
                input_scheme: "full_pinyin".into(),
                app: None,
            },
            None,
            None,
        );
        let (_, _, after_reject) = store.list_entries(Some("启奥"), 10, 0);
        assert_eq!(after_reject.len(), 1);
        assert_eq!(after_reject[0].reject_count, 1);
        assert_eq!(after_reject[0].consecutive_rejects, 1);

        drop(store);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn app_mode_learning_hysteresis_override_and_privacy_work() {
        let (dir, db_path) = temp_db("app-mode");
        let store = LearningStore::open(db_path.clone(), false);
        let mut cfg = RuntimeConfig::default();

        // 1. 冷启动期（总权重 < 6.0）保持保守默认中文
        assert_eq!(store.query_app_mode("konsole", &cfg), ("zh", "default"));
        store.record_app_mode_event("konsole", true, true); // 3.0
        assert_eq!(store.query_app_mode("konsole", &cfg), ("zh", "default"));

        // 2. 第 2 次强纠偏切英文（累计 6.0，p_en = 1.0 >= 0.80）→ 自动判为默认英文
        store.record_app_mode_event("konsole", true, true); // 6.0
        assert_eq!(store.query_app_mode("konsole", &cfg), ("en", "learned"));

        // 3. 迟滞防抖：在 konsole 里偶尔打几次中文（en=6, zh=3 → p_en=0.67 > 0.50）仍保持默认英文不抖动
        for _ in 0..3 {
            store.record_app_mode_event("konsole", false, false);
        }
        assert_eq!(store.query_app_mode("konsole", &cfg), ("en", "learned"));

        // 4. 持续高频打中文拉低至 p_en <= 0.50（en=6, zh=6 → 0.50）→ 平滑切回默认中文
        for _ in 0..3 {
            store.record_app_mode_event("konsole", false, false);
        }
        assert_eq!(store.query_app_mode("konsole", &cfg), ("zh", "learned"));

        // 5. 手动钉选覆盖优先级高于自动学习，且隐私模式下手动钉选仍生效、自动学习暂停
        cfg.app_mode_overrides
            .insert("konsole".into(), "en".into());
        assert_eq!(store.query_app_mode("konsole", &cfg), ("en", "override"));

        store.flush_blocking();
        store.set_privacy_mode(true);
        cfg.privacy_mode = true;
        assert_eq!(store.query_app_mode("konsole", &cfg), ("en", "override"));
        store.record_app_mode_event("kitty", true, true);
        store.record_app_mode_event("kitty", true, true);
        assert_eq!(store.query_app_mode("kitty", &cfg), ("zh", "default"));

        store.set_privacy_mode(false);
        cfg.privacy_mode = false;
        assert_eq!(store.query_app_mode("kitty", &cfg), ("zh", "default"));
        assert!(store.reset_app_mode(Some("konsole")).unwrap());
        let listed = store.list_app_modes(&cfg);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].app, "konsole");
        assert_eq!(listed[0].override_mode.as_deref(), Some("en"));
        assert_eq!(listed[0].zh_score, 0.0);

        drop(store);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn forget_reset_and_clear_drop_pending_async_deltas_without_resurrection() {
        let (dir, db_path) = temp_db("async-race");
        let store = LearningStore::open(db_path.clone(), false);

        // 连续两次学习使「音羽」入队待刷盘（不先 flush_blocking）
        for _ in 0..2 {
            store.record_shown_top1(1, vec!["yin".into(), "yu".into()], "银鱼".into());
            store.record_commit(
                &CommitLearnEvent {
                    session: 1,
                    pieces: vec![
                        CommitLearnPiece {
                            text: "音".into(),
                            canonical_text: None,
                            preedit: "yin".into(),
                            source: "otoha_lex".into(),
                            candidate_index: 2,
                        },
                        CommitLearnPiece {
                            text: "羽".into(),
                            canonical_text: None,
                            preedit: "yu".into(),
                            source: "otoha_lex".into(),
                            candidate_index: 3,
                        },
                    ],
                    input_scheme: "full_pinyin".into(),
                    app: None,
                },
                None,
                None,
            );
        }
        // 立刻遗忘「音羽」，并记录应用模式后立刻重置，随后强制 flush 模拟后台刷盘到达
        assert!(store.forget_entry("yin yu", "音羽").unwrap());
        store.record_app_mode_event("kitty", true, true);
        assert!(store.reset_app_mode(Some("kitty")).unwrap());
        store.flush_blocking();

        // 重开数据库验证「音羽」与 kitty 均未复活
        drop(store);
        let reopened = LearningStore::open(db_path.clone(), false);
        assert_eq!(reopened.list_entries(Some("音羽"), 10, 0).1, 0);
        let cfg = RuntimeConfig::default();
        assert!(reopened.list_app_modes(&cfg).is_empty());

        // 入队新词条后立刻 clear_all，再 flush_blocking 绝不重建已删除数据库
        reopened.record_app_mode_event("alacritty", true, true);
        reopened.clear_all().unwrap();
        reopened.flush_blocking();
        assert!(!db_path.exists());

        drop(reopened);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_parent_dir_succeeds_but_leaf_symlink_fails() {
        use std::os::unix::fs::symlink;
        use std::time::{SystemTime, UNIX_EPOCH};

        let base = std::env::temp_dir().join(format!(
            "otoha_learning_symlink_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let real_dir = base.join("real_home").join("otoha");
        let link_home = base.join("link_home");
        fs::create_dir_all(&real_dir).unwrap();
        symlink(base.join("real_home"), &link_home).unwrap();

        let via_link_db = link_home.join("otoha").join("user_learning.db");
        let conn = db::open_rw_database(&via_link_db).expect("祖先目录为符号链接时应允许读写打开习惯学习库");
        drop(conn);
        assert!(
            db::open_existing_ro(&via_link_db)
                .expect("祖先目录为符号链接时应允许只读打开习惯学习库")
                .is_some()
        );
        assert!(
            db::quarantine_if_corrupt(&via_link_db)
                .expect("健康数据库探针不应报错")
                .is_none()
        );

        let leaf_link = link_home.join("otoha").join("evil_learning.db");
        symlink(real_dir.join("user_learning.db"), &leaf_link).unwrap();
        assert!(
            db::open_rw_database(&leaf_link).is_err(),
            "末级符号链接习惯学习库文件必须被拒绝读写打开"
        );
        assert!(
            db::open_existing_ro(&leaf_link).is_err(),
            "末级符号链接习惯学习库文件必须被拒绝只读打开"
        );

        let _ = fs::remove_dir_all(&base);
    }
}
