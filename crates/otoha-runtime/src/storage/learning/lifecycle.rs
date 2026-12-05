//! 学习仓库生命周期：单条遗忘、物理全清、状态查询与后台批量刷盘线程。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    FlushState, LearningIndex, LearningStore, db,
    db::PendingDelta,
    types::{
        FLUSH_BATCH_SIZE, FLUSH_DELAY_MS, join_pinyin_key, normalize_pinyin_syllables,
        unix_now_secs,
    },
    zeroize_and_clear_pending,
};
use anyhow::Result;
use otoha_protocol::types::{LearnedEntry, LearningStatus};
use rusqlite::Connection;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

impl LearningStore {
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
            let apply_res = if let Some(conn) = conn_guard.as_mut() {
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
                db::apply_deltas(
                    conn,
                    &[PendingDelta::ForgetPhrase {
                        pinyin_key: py_key,
                        word: word.to_owned(),
                        now: now_ts,
                    }],
                )
            } else {
                Ok(false)
            };
            if priv_blocked {
                *conn_guard = None;
            }
            let _ = apply_res?;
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
        self.clear_manual_app_modes();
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

    pub(super) fn enqueue_deltas(&self, mut deltas: Vec<PendingDelta>) {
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

pub(super) fn flush_batch_to_disk(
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

pub(super) fn spawn_flush_thread(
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
