//! SQLite WAL 初始化、模式迁移与批量异步刷盘落盘事务。
//!
//! 许可证：GPL-3.0-or-later

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, params};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::Instant,
};

pub(super) type PendingKey = (String, i64, String, String);

#[derive(Default)]
pub(super) struct PendingPredict {
    pub(super) predict_calls: i64,
    pub(super) cache_hits: i64,
    pub(super) multipath_calls: i64,
    pub(super) latency_sum_ms: f64,
    pub(super) hist: [i64; 12],
    pub(super) margin_sum: f64,
    pub(super) margin_samples: i64,
    pub(super) margin_hist: [i64; 8],
    pub(super) beam_steps_total: i64,
    pub(super) beam_steps_pruned: i64,
}

pub(super) struct State {
    pub(super) conn: Connection,
    pub(super) last_commit: Option<Instant>,
    /// 10 秒内存滑动窗口：(时刻, 字数, 击键数)，用于计算峰值爆发 CPM/KPM，永不落盘明细。
    pub(super) burst_window: VecDeque<(Instant, u64, u64)>,
    pub(super) wal_path: PathBuf,
    pub(super) flushes_since_ckpt: u32,
}


fn reject_symlink_or_non_file(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            bail!("拒绝访问符号链接统计库路径: {}", path.display());
        }
        Ok(meta) if !meta.file_type().is_file() => {
            bail!("统计库路径不是普通文件: {}", path.display());
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("读取统计库路径元信息失败: {}", path.display())),
    }
}

fn resolve_safe_sqlite_path(path: &Path) -> Result<PathBuf> {
    #[cfg(unix)]
    {
        let Some(file_name) = path.file_name() else {
            bail!("统计库路径缺少文件名: {}", path.display());
        };
        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let canon_parent = fs::canonicalize(parent)
            .with_context(|| format!("解析统计库父目录真实路径失败: {}", parent.display()))?;
        Ok(canon_parent.join(file_name))
    }
    #[cfg(not(unix))]
    {
        Ok(path.to_path_buf())
    }
}

pub(super) fn init_connection(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let safe_path = resolve_safe_sqlite_path(path)?;
    reject_symlink_or_non_file(&safe_path)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut os = safe_path.as_os_str().to_os_string();
        os.push(suffix);
        reject_symlink_or_non_file(Path::new(&os))?;
    }
    let conn = Connection::open_with_flags(
        &safe_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let _ = crate::storage::set_private_file_permissions(&safe_path);
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA busy_timeout = 1000;
         CREATE TABLE IF NOT EXISTS hourly_stats (
           day TEXT NOT NULL,
           hour INTEGER NOT NULL,
           model_id TEXT NOT NULL,
           scheme TEXT NOT NULL,
           commits_total INTEGER NOT NULL DEFAULT 0,
           chars_total INTEGER NOT NULL DEFAULT 0,
           syllables_total INTEGER NOT NULL DEFAULT 0,
           active_ms INTEGER NOT NULL DEFAULT 0,
           hits_otoha_top1 INTEGER NOT NULL DEFAULT 0,
           hits_otoha_alt INTEGER NOT NULL DEFAULT 0,
           hits_otoha_word INTEGER NOT NULL DEFAULT 0,
           hits_rime_fallback INTEGER NOT NULL DEFAULT 0,
           predict_calls INTEGER NOT NULL DEFAULT 0,
           cache_hits INTEGER NOT NULL DEFAULT 0,
           multipath_calls INTEGER NOT NULL DEFAULT 0,
           latency_sum_ms REAL NOT NULL DEFAULT 0.0,
           lat_b0 INTEGER NOT NULL DEFAULT 0,
           lat_b1 INTEGER NOT NULL DEFAULT 0,
           lat_b2 INTEGER NOT NULL DEFAULT 0,
           lat_b3 INTEGER NOT NULL DEFAULT 0,
           lat_b4 INTEGER NOT NULL DEFAULT 0,
           lat_b5 INTEGER NOT NULL DEFAULT 0,
           lat_b6 INTEGER NOT NULL DEFAULT 0,
           lat_b7 INTEGER NOT NULL DEFAULT 0,
           lat_b8 INTEGER NOT NULL DEFAULT 0,
           lat_b9 INTEGER NOT NULL DEFAULT 0,
           lat_b10 INTEGER NOT NULL DEFAULT 0,
           lat_b11 INTEGER NOT NULL DEFAULT 0,
           PRIMARY KEY (day, hour, model_id, scheme)
         );",
    )?;
    ensure_v2_columns(&conn)?;
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    Ok(conn)
}

pub(super) fn wal_path_for(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push("-wal");
    PathBuf::from(os)
}

fn ensure_v2_columns(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(hourly_stats)")?;
    let existing: HashSet<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(|r| r.ok())
        .collect();
    let additions = [
        ("keystrokes_total", "INTEGER NOT NULL DEFAULT 0"),
        ("backspaces_total", "INTEGER NOT NULL DEFAULT 0"),
        ("aborts_total", "INTEGER NOT NULL DEFAULT 0"),
        ("punct_commits_total", "INTEGER NOT NULL DEFAULT 0"),
        ("peak_cpm_x10", "INTEGER NOT NULL DEFAULT 0"),
        ("peak_kpm_x10", "INTEGER NOT NULL DEFAULT 0"),
        ("hits_user_phrase", "INTEGER NOT NULL DEFAULT 0"),
        ("hits_utility", "INTEGER NOT NULL DEFAULT 0"),
        ("margin_sum", "REAL NOT NULL DEFAULT 0.0"),
        ("margin_samples", "INTEGER NOT NULL DEFAULT 0"),
        ("margin_b0", "INTEGER NOT NULL DEFAULT 0"),
        ("margin_b1", "INTEGER NOT NULL DEFAULT 0"),
        ("margin_b2", "INTEGER NOT NULL DEFAULT 0"),
        ("margin_b3", "INTEGER NOT NULL DEFAULT 0"),
        ("margin_b4", "INTEGER NOT NULL DEFAULT 0"),
        ("margin_b5", "INTEGER NOT NULL DEFAULT 0"),
        ("margin_b6", "INTEGER NOT NULL DEFAULT 0"),
        ("margin_b7", "INTEGER NOT NULL DEFAULT 0"),
        ("hint_shown_total", "INTEGER NOT NULL DEFAULT 0"),
        ("tab_cycles_total", "INTEGER NOT NULL DEFAULT 0"),
        ("tab_rescues_total", "INTEGER NOT NULL DEFAULT 0"),
        ("len_b0", "INTEGER NOT NULL DEFAULT 0"),
        ("len_b1", "INTEGER NOT NULL DEFAULT 0"),
        ("len_b2", "INTEGER NOT NULL DEFAULT 0"),
        ("len_b3", "INTEGER NOT NULL DEFAULT 0"),
        ("len_b4", "INTEGER NOT NULL DEFAULT 0"),
        ("len_b5", "INTEGER NOT NULL DEFAULT 0"),
        ("beam_steps_total", "INTEGER NOT NULL DEFAULT 0"),
        ("beam_steps_pruned", "INTEGER NOT NULL DEFAULT 0"),
    ];
    for (col, spec) in additions {
        if !existing.contains(col) {
            conn.execute(&format!("ALTER TABLE hourly_stats ADD COLUMN {col} {spec}"), [])?;
        }
    }
    Ok(())
}

pub(super) fn apply_pending_batch(conn: &Connection, batch: &HashMap<PendingKey, PendingPredict>) {
    if batch.is_empty() {
        return;
    }
    if let Ok(mut stmt) = conn.prepare_cached(
        "INSERT INTO hourly_stats (
           day, hour, model_id, scheme,
           predict_calls, cache_hits, multipath_calls, latency_sum_ms,
           lat_b0, lat_b1, lat_b2, lat_b3, lat_b4, lat_b5,
           lat_b6, lat_b7, lat_b8, lat_b9, lat_b10, lat_b11,
           margin_sum, margin_samples,
           margin_b0, margin_b1, margin_b2, margin_b3,
           margin_b4, margin_b5, margin_b6, margin_b7,
           beam_steps_total, beam_steps_pruned
         ) VALUES (
           ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
           ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20,
           ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32
         )
         ON CONFLICT(day, hour, model_id, scheme) DO UPDATE SET
           predict_calls = predict_calls + excluded.predict_calls,
           cache_hits = cache_hits + excluded.cache_hits,
           multipath_calls = multipath_calls + excluded.multipath_calls,
           latency_sum_ms = latency_sum_ms + excluded.latency_sum_ms,
           lat_b0 = lat_b0 + excluded.lat_b0,
           lat_b1 = lat_b1 + excluded.lat_b1,
           lat_b2 = lat_b2 + excluded.lat_b2,
           lat_b3 = lat_b3 + excluded.lat_b3,
           lat_b4 = lat_b4 + excluded.lat_b4,
           lat_b5 = lat_b5 + excluded.lat_b5,
           lat_b6 = lat_b6 + excluded.lat_b6,
           lat_b7 = lat_b7 + excluded.lat_b7,
           lat_b8 = lat_b8 + excluded.lat_b8,
           lat_b9 = lat_b9 + excluded.lat_b9,
           lat_b10 = lat_b10 + excluded.lat_b10,
           lat_b11 = lat_b11 + excluded.lat_b11,
           margin_sum = margin_sum + excluded.margin_sum,
           margin_samples = margin_samples + excluded.margin_samples,
           margin_b0 = margin_b0 + excluded.margin_b0,
           margin_b1 = margin_b1 + excluded.margin_b1,
           margin_b2 = margin_b2 + excluded.margin_b2,
           margin_b3 = margin_b3 + excluded.margin_b3,
           margin_b4 = margin_b4 + excluded.margin_b4,
           margin_b5 = margin_b5 + excluded.margin_b5,
           margin_b6 = margin_b6 + excluded.margin_b6,
           margin_b7 = margin_b7 + excluded.margin_b7,
           beam_steps_total = beam_steps_total + excluded.beam_steps_total,
           beam_steps_pruned = beam_steps_pruned + excluded.beam_steps_pruned",
    ) {
        for ((day, hour, model, sch), d) in batch {
            let _ = stmt.execute(params![
                day,
                hour,
                model,
                sch,
                d.predict_calls,
                d.cache_hits,
                d.multipath_calls,
                d.latency_sum_ms,
                d.hist[0],
                d.hist[1],
                d.hist[2],
                d.hist[3],
                d.hist[4],
                d.hist[5],
                d.hist[6],
                d.hist[7],
                d.hist[8],
                d.hist[9],
                d.hist[10],
                d.hist[11],
                d.margin_sum,
                d.margin_samples,
                d.margin_hist[0],
                d.margin_hist[1],
                d.margin_hist[2],
                d.margin_hist[3],
                d.margin_hist[4],
                d.margin_hist[5],
                d.margin_hist[6],
                d.margin_hist[7],
                d.beam_steps_total,
                d.beam_steps_pruned,
            ]);
        }
    }
}

pub(super) fn maybe_checkpoint_wal(state: &mut State) {
    state.flushes_since_ckpt = state.flushes_since_ckpt.saturating_add(1);
    let wal_large = fs::metadata(&state.wal_path)
        .map(|m| m.len() >= 512 * 1024)
        .unwrap_or(false);
    if wal_large || state.flushes_since_ckpt >= 32 {
        let _ = state.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        state.flushes_since_ckpt = 0;
    }
}
