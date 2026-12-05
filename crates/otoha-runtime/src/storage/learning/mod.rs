//! 本地用户输入习惯学习引擎（纠错驱动 + OOV/冷门词两阶段毕业 + 犯错自动降权遗忘 + 严格无痕 ZDR）。
//!
//! 许可证：GPL-3.0-or-later

mod app_mode;
pub mod bias;
mod capture;
pub mod db;
pub mod index;
mod lifecycle;
pub mod types;

pub use bias::BeamBiasPlan;
pub use capture::classify_eligibility;
pub(crate) use capture::find_active_spans_in_text;
pub use db::default_learning_db_path;
pub use index::{AppModeRecord, LearnedPhraseRecord, LearningIndex, RejectOutcome};

use db::PendingDelta;
use lifecycle::spawn_flush_thread;
use rusqlite::Connection;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, RwLock, RwLockReadGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use types::is_all_hanzi;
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

/// 按应用手动切换中英文后的纯内存留存时长（10 分钟 = 600 秒，绝不落盘）。
const MANUAL_APP_MODE_RETENTION: Duration = Duration::from_secs(600);

/// 线程安全的用户习惯学习仓库（零网络依赖、延迟建库、后台批量落盘）。
pub struct LearningStore {
    db_path: PathBuf,
    index: Arc<RwLock<LearningIndex>>,
    sessions: Mutex<HashMap<u64, SessionContext>>,
    manual_app_modes: Mutex<HashMap<String, (bool, Instant)>>,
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
            manual_app_modes: Mutex::new(HashMap::new()),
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
            self.clear_manual_app_modes();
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
}

impl Drop for LearningStore {
    fn drop(&mut self) {
        self.shutdown_flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{config::RuntimeConfig, learning::types::unix_now_secs};
    use otoha_protocol::messages::{CommitLearnEvent, CommitLearnPiece};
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

    #[test]
    fn manual_app_mode_retention_priority_privacy_and_override_eviction_work() {
        let dir = std::env::temp_dir().join(format!(
            "otoha_manual_app_mode_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("user_learning.db");
        let store = LearningStore::open(db_path.clone(), false);
        let mut cfg = RuntimeConfig::default();
        cfg.app_mode_overrides
            .insert("alacritty".to_owned(), "en".to_owned());

        // 1. 仅存在固定覆写时返回 override
        assert_eq!(store.query_app_mode("alacritty", &cfg), ("en", "override"));

        // 2. 用户手动切回中文 -> 10 分钟纯内存留存优先级高于固定覆写，且绝不触盘建库
        store.record_manual_app_mode("alacritty", false, &cfg);
        assert_eq!(store.query_app_mode("alacritty", &cfg), ("zh", "manual"));
        assert!(!db_path.exists());

        // 3. 面板/CLI 修改固定覆写后精准驱逐匹配应用的临时留存
        store.evict_manual_app_modes_matching("Alacritty.exe");
        assert_eq!(store.query_app_mode("alacritty", &cfg), ("en", "override"));

        // 4. 开启隐私模式立即清空全部内存留存，且不接受新写入
        store.record_manual_app_mode("alacritty", false, &cfg);
        assert_eq!(store.query_app_mode("alacritty", &cfg), ("zh", "manual"));
        store.set_privacy_mode(true);
        cfg.privacy_mode = true;
        store.record_manual_app_mode("alacritty", false, &cfg);
        assert_eq!(store.query_app_mode("alacritty", &cfg), ("en", "override"));

        drop(store);
        let _ = fs::remove_dir_all(&dir);
    }
}
