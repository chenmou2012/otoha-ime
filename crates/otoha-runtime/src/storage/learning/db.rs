//! `user_learning.db` SQLite WAL 初始化、向后兼容迁移、批量事务、减半衰减、损坏隔离与安全删除。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    index::{AppModeRecord, LearnedPhraseRecord, LearningIndex},
    types::{
        MAX_APP_MODE_RECORDS, MAX_LEARNED_PHRASES, MAX_PICK_PAIRS, MAX_TOMBSTONES,
        MIN_LEARNED_WORD_CHARS, OBSERVATION_EXPIRY_SECS, STALE_ACTIVE_EXPIRY_SECS, unix_now_secs,
    },
};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior, params};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

/// 旁路文件后缀列表：清除与隔离时一并处理，避免残留 WAL 把已清空记录复活。
pub const DB_SIDECAR_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS learned_phrases (
    pinyin_key TEXT NOT NULL,
    word TEXT NOT NULL,
    abbr_key TEXT NOT NULL,
    explicit_count INTEGER NOT NULL DEFAULT 0,
    default_count INTEGER NOT NULL DEFAULT 0,
    required_count INTEGER NOT NULL DEFAULT 2,
    reject_count INTEGER NOT NULL DEFAULT 0,
    consecutive_rejects INTEGER NOT NULL DEFAULT 0,
    origin TEXT NOT NULL DEFAULT 'oov_correct',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (pinyin_key, word)
);
CREATE INDEX IF NOT EXISTS idx_learned_phrases_abbr ON learned_phrases(abbr_key);
CREATE INDEX IF NOT EXISTS idx_learned_phrases_updated ON learned_phrases(updated_at DESC);

CREATE TABLE IF NOT EXISTS personal_bigrams (
    prev_word TEXT NOT NULL,
    word TEXT NOT NULL,
    count INTEGER NOT NULL CHECK(count > 0),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (prev_word, word)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS pick_pairs (
    prev_pinyin TEXT NOT NULL,
    prev_word TEXT NOT NULL,
    curr_pinyin TEXT NOT NULL,
    curr_word TEXT NOT NULL,
    count INTEGER NOT NULL CHECK(count > 0),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (prev_pinyin, prev_word, curr_pinyin, curr_word)
);
CREATE INDEX IF NOT EXISTS idx_pick_pairs_updated ON pick_pairs(updated_at);

CREATE TABLE IF NOT EXISTS forgotten_tombstones (
    pinyin_key TEXT NOT NULL,
    word TEXT NOT NULL,
    forgotten_at INTEGER NOT NULL,
    PRIMARY KEY (pinyin_key, word)
);

CREATE TABLE IF NOT EXISTS app_mode_stats (
    app TEXT NOT NULL PRIMARY KEY,
    zh_score REAL NOT NULL DEFAULT 0.0,
    en_score REAL NOT NULL DEFAULT 0.0,
    learned_mode TEXT NOT NULL DEFAULT 'neutral',
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_app_mode_stats_updated ON app_mode_stats(updated_at DESC);
";

/// 返回默认 `user_learning.db` 路径（支持通过环境变量 `OTOHA_LEARNING_DB_PATH` 覆盖）。
pub fn default_learning_db_path() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_LEARNING_DB_PATH")
        && !p.trim().is_empty()
    {
        return PathBuf::from(p.trim());
    }
    crate::storage::default_data_dir().join("user_learning.db")
}

/// 生成附带旁路后缀的路径（如 `user_learning.db-wal`）。
pub fn sidecar_path(db_path: &Path, suffix: &str) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

/// 校验目标路径不是符号链接且若存在则为普通文件。
fn reject_symlink_or_non_file(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            bail!("拒绝访问符号链接数据库路径: {}", path.display());
        }
        Ok(meta) if !meta.file_type().is_file() => {
            bail!("数据库路径不是普通文件: {}", path.display());
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("读取数据库路径元信息失败: {}", path.display())),
    }
}

/// 解析父目录真实路径并保留末级文件名原样，兼容 `$HOME` / `/tmp` 等合法祖先目录符号链接，
/// 同时让 `SQLITE_OPEN_NOFOLLOW` 严格拦截末级数据库文件本身为符号链接的情况。
fn resolve_safe_sqlite_path(path: &Path) -> Result<PathBuf> {
    #[cfg(unix)]
    {
        let Some(file_name) = path.file_name() else {
            bail!("数据库路径缺少文件名: {}", path.display());
        };
        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let canon_parent = fs::canonicalize(parent)
            .with_context(|| format!("解析数据库父目录真实路径失败: {}", parent.display()))?;
        Ok(canon_parent.join(file_name))
    }
    #[cfg(not(unix))]
    {
        Ok(path.to_path_buf())
    }
}

fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 将旧版 `user_learning.db` 平滑升级到新结构，并自动清理历史单字、纯默认记录与旧 Bigram。
fn migrate_schema_and_cleanup(conn: &Connection) -> Result<()> {
    let mut added_v2_cols = false;
    if !has_column(conn, "learned_phrases", "required_count")? {
        conn.execute(
            "ALTER TABLE learned_phrases ADD COLUMN required_count INTEGER NOT NULL DEFAULT 2",
            [],
        )?;
        added_v2_cols = true;
    }
    if !has_column(conn, "learned_phrases", "reject_count")? {
        conn.execute(
            "ALTER TABLE learned_phrases ADD COLUMN reject_count INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
        added_v2_cols = true;
    }
    if !has_column(conn, "learned_phrases", "consecutive_rejects")? {
        conn.execute(
            "ALTER TABLE learned_phrases ADD COLUMN consecutive_rejects INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
        added_v2_cols = true;
    }

    let now_ts = unix_now_secs();
    let obs_cutoff = now_ts.saturating_sub(OBSERVATION_EXPIRY_SECS);
    let stale_cutoff = now_ts.saturating_sub(STALE_ACTIVE_EXPIRY_SECS);
    // 清理不合规的单字/纯默认词条、过期观察态与超长期闲置项
    conn.execute(
        "DELETE FROM learned_phrases
         WHERE length(word) < ?1
            OR explicit_count <= 0
            OR (explicit_count < required_count AND updated_at > 0 AND updated_at < ?2)
            OR (updated_at > 0 AND updated_at < ?3)",
        params![MIN_LEARNED_WORD_CHARS as i64, obs_cutoff, stale_cutoff],
    )?;
    if added_v2_cols {
        // 从早期版本迁移时，移除旧版常见词自动入库与旧 Bigram，防止继续干扰神经语境
        let _ = conn.execute(
            "DELETE FROM learned_phrases WHERE origin = 'pick'",
            [],
        );
        let _ = conn.execute("DELETE FROM personal_bigrams", []);
    }
    Ok(())
}

/// 打开或创建私有 `user_learning.db` 连接，设置 `0600` 权限、WAL 模式与表结构。
pub fn open_rw_database(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let safe_path = resolve_safe_sqlite_path(path)?;
    reject_symlink_or_non_file(&safe_path)?;
    for suffix in DB_SIDECAR_SUFFIXES {
        reject_symlink_or_non_file(&sidecar_path(&safe_path, suffix))?;
    }
    let conn = Connection::open_with_flags(
        &safe_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .with_context(|| format!("无法打开习惯学习数据库 {}", safe_path.display()))?;
    let _ = crate::storage::set_private_file_permissions(&safe_path);
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA journal_size_limit = 4194304;
         PRAGMA busy_timeout = 1000;",
    )?;
    conn.execute_batch(SCHEMA_SQL)?;
    migrate_schema_and_cleanup(&conn)?;
    for suffix in DB_SIDECAR_SUFFIXES {
        let sc = sidecar_path(&safe_path, suffix);
        if sc.exists() {
            let _ = crate::storage::set_private_file_permissions(&sc);
        }
    }
    Ok(conn)
}

/// 以只读方式打开已存在的 `user_learning.db`（文件不存在时绝不创建）。
pub fn open_existing_ro(path: &Path) -> Result<Option<Connection>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => {}
        Ok(_) => bail!("习惯学习数据库路径非法: {}", path.display()),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let safe_path = resolve_safe_sqlite_path(path)?;
    reject_symlink_or_non_file(&safe_path)?;
    for suffix in DB_SIDECAR_SUFFIXES {
        reject_symlink_or_non_file(&sidecar_path(&safe_path, suffix))?;
    }
    let conn = Connection::open_with_flags(
        &safe_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    conn.execute_batch("PRAGMA busy_timeout = 1000;")?;
    Ok(Some(conn))
}

/// 检测已损坏的 `user_learning.db` 并连同旁路文件改名隔离，防止损坏文件阻断输入法启动。
pub fn quarantine_if_corrupt(path: &Path) -> Result<Option<PathBuf>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => {}
        _ => return Ok(None),
    }
    let safe_path = resolve_safe_sqlite_path(path)?;
    let probe = Connection::open_with_flags(
        &safe_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .and_then(|conn| {
        conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))
    });
    let is_corrupt = matches!(
        probe,
        Err(rusqlite::Error::SqliteFailure(ref err, _))
            if matches!(
                err.code,
                rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt
            )
    );
    if !is_corrupt {
        return Ok(None);
    }

    let stamp = unix_now_secs();
    let base_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("user_learning.db");
    let mut target = path.with_file_name(format!("{base_name}.corrupt-{stamp}"));
    let mut seq = 1u32;
    while fs::symlink_metadata(&target).is_ok() {
        target = path.with_file_name(format!("{base_name}.corrupt-{stamp}-{seq}"));
        seq += 1;
    }
    let target_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("user_learning.db.corrupt");
    for suffix in DB_SIDECAR_SUFFIXES {
        let sc = sidecar_path(path, suffix);
        if fs::symlink_metadata(&sc).is_ok() {
            let moved = path.with_file_name(format!("{target_name}{suffix}"));
            let _ = fs::rename(&sc, moved);
        }
    }
    fs::rename(path, &target)?;
    Ok(Some(target))
}

/// 物理删除 `user_learning.db` 及全部 SQLite 旁路文件（拒绝符号链接，防止 WAL 复活旧数据）。
pub fn remove_db_files_safely(path: &Path) -> Result<()> {
    reject_symlink_or_non_file(path)?;
    for suffix in DB_SIDECAR_SUFFIXES {
        let sc = sidecar_path(path, suffix);
        reject_symlink_or_non_file(&sc)?;
    }
    for suffix in DB_SIDECAR_SUFFIXES {
        let sc = sidecar_path(path, suffix);
        match fs::remove_file(&sc) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("删除旁路文件失败 {}", sc.display())),
        }
    }
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("删除学习库失败 {}", path.display())),
    }
    Ok(())
}

/// 读取学习库文件存在状态与磁盘总占用字节数（含 `-wal`）。
pub fn read_db_file_stats(path: &Path) -> (bool, u64) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return (false, 0);
    };
    if !meta.file_type().is_file() {
        return (false, 0);
    }
    let mut bytes = meta.len();
    for suffix in DB_SIDECAR_SUFFIXES {
        if let Ok(sm) = fs::symlink_metadata(sidecar_path(path, suffix))
            && sm.file_type().is_file()
        {
            bytes = bytes.saturating_add(sm.len());
        }
    }
    (true, bytes)
}

/// 从磁盘完整加载内存热索引（兼容旧版列结构并自动跳过单字与过期词条）。
pub fn load_index_from_conn(conn: &Connection) -> Result<LearningIndex> {
    let mut index = LearningIndex::default();
    let now_ts = unix_now_secs();

    let table_exists = |name: &str| -> Result<bool> {
        let exists: i64 = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            params![name],
            |r| r.get(0),
        )?;
        Ok(exists != 0)
    };

    if table_exists("forgotten_tombstones")? {
        let mut stmt = conn.prepare("SELECT pinyin_key, word FROM forgotten_tombstones")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            index.tombstones.insert((row.get(0)?, row.get(1)?));
        }
    }

    if table_exists("learned_phrases")? {
        let has_v2 = has_column(conn, "learned_phrases", "required_count")?
            && has_column(conn, "learned_phrases", "reject_count")?
            && has_column(conn, "learned_phrases", "consecutive_rejects")?;
        if has_v2 {
            let mut stmt = conn.prepare(
                "SELECT pinyin_key, word, abbr_key, explicit_count, default_count,
                        required_count, reject_count, consecutive_rejects,
                        origin, created_at, updated_at
                 FROM learned_phrases",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let pinyin_key: String = row.get(0)?;
                let word: String = row.get(1)?;
                if index.tombstones.contains(&(pinyin_key.clone(), word.clone())) {
                    continue;
                }
                let rec = LearnedPhraseRecord {
                    pinyin_key,
                    word,
                    abbr_key: row.get(2)?,
                    explicit_count: row.get::<_, i64>(3)?.max(0) as u64,
                    default_count: row.get::<_, i64>(4)?.max(0) as u64,
                    required_count: row.get::<_, i64>(5)?.max(2) as u64,
                    reject_count: row.get::<_, i64>(6)?.max(0) as u64,
                    consecutive_rejects: row.get::<_, i64>(7)?.max(0) as u64,
                    origin: row.get(8)?,
                    created_at: row.get(9)?,
                    updated_at: row.get(10)?,
                };
                index.insert_record(rec, now_ts);
            }
        } else {
            // 只读加载尚未升级的旧库时，跳过旧版单字、纯默认记录与旧 pick 常见词
            let mut stmt = conn.prepare(
                "SELECT pinyin_key, word, abbr_key, explicit_count, default_count,
                        origin, created_at, updated_at
                 FROM learned_phrases
                 WHERE length(word) >= 2 AND explicit_count > 0 AND origin != 'pick'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let pinyin_key: String = row.get(0)?;
                let word: String = row.get(1)?;
                if index.tombstones.contains(&(pinyin_key.clone(), word.clone())) {
                    continue;
                }
                let rec = LearnedPhraseRecord {
                    pinyin_key,
                    word,
                    abbr_key: row.get(2)?,
                    explicit_count: row.get::<_, i64>(3)?.max(0) as u64,
                    default_count: row.get::<_, i64>(4)?.max(0) as u64,
                    required_count: 2,
                    reject_count: 0,
                    consecutive_rejects: 0,
                    origin: row.get(5)?,
                    created_at: row.get(6)?,
                    updated_at: row.get(7)?,
                };
                index.insert_record(rec, now_ts);
            }
        }
    }

    if table_exists("pick_pairs")? {
        let mut stmt = conn.prepare(
            "SELECT prev_pinyin, prev_word, curr_pinyin, curr_word, count, updated_at FROM pick_pairs",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let ppy: String = row.get(0)?;
            let pw: String = row.get(1)?;
            let cpy: String = row.get(2)?;
            let cw: String = row.get(3)?;
            let cnt: i64 = row.get(4)?;
            let ts: i64 = row.get(5)?;
            if cnt > 0 {
                index
                    .pick_pairs
                    .insert((ppy, pw, cpy, cw), (cnt as u64, ts));
            }
        }
    }

    if table_exists("app_mode_stats")? {
        let mut stmt = conn.prepare(
            "SELECT app, zh_score, en_score, learned_mode, updated_at FROM app_mode_stats",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let raw_zh = row.get::<_, f64>(1)?;
            let raw_en = row.get::<_, f64>(2)?;
            let zh_score = if raw_zh.is_finite() {
                raw_zh.clamp(0.0, 200.0)
            } else {
                0.0
            };
            let en_score = if raw_en.is_finite() {
                raw_en.clamp(0.0, 200.0)
            } else {
                0.0
            };
            let rec = AppModeRecord {
                app: row.get(0)?,
                zh_score,
                en_score,
                learned_mode: row.get(3)?,
                updated_at: row.get(4)?,
            };
            index.insert_app_mode(rec, now_ts);
        }
    }

    Ok(index)
}

/// 待异步落盘的单条增量变更。
#[derive(Debug, Clone)]
pub enum PendingDelta {
    /// 幂等同步整条词条记录的最新状态（含确认数、门槛、犯错计数与更新时间）。
    SyncPhrase(LearnedPhraseRecord),
    /// 自动遗忘或过期清理：仅删词条，不写永久墓碑。
    AutoForgetPhrase { pinyin_key: String, word: String },
    /// 用户手动遗忘：删词条并写入永久防复活墓碑。
    ForgetPhrase {
        pinyin_key: String,
        word: String,
        now: i64,
    },
    IncPickPair {
        prev_pinyin: String,
        prev_word: String,
        curr_pinyin: String,
        curr_word: String,
        now: i64,
    },
    DeletePickPair {
        prev_pinyin: String,
        prev_word: String,
        curr_pinyin: String,
        curr_word: String,
    },
    /// 幂等同步单条按应用初始中英文模式学习统计（零明文纯数值）。
    SyncAppMode(AppModeRecord),
    /// 删除单个应用的自动中英文模式学习统计。
    DeleteAppMode { app: String },
    /// 清空全部应用的自动中英文模式学习统计。
    ClearAllAppModes,
}

impl PendingDelta {
    /// 擦除增量项中的敏感明文字段（隐私模式切换或丢弃过期批次时调用）。
    pub fn zeroize_sensitive(&mut self) {
        use zeroize::Zeroize;
        match self {
            Self::SyncPhrase(rec) => {
                rec.pinyin_key.zeroize();
                rec.word.zeroize();
                rec.abbr_key.zeroize();
                rec.origin.zeroize();
            }
            Self::AutoForgetPhrase { pinyin_key, word }
            | Self::ForgetPhrase {
                pinyin_key, word, ..
            } => {
                pinyin_key.zeroize();
                word.zeroize();
            }
            Self::IncPickPair {
                prev_pinyin,
                prev_word,
                curr_pinyin,
                curr_word,
                ..
            }
            | Self::DeletePickPair {
                prev_pinyin,
                prev_word,
                curr_pinyin,
                curr_word,
            } => {
                prev_pinyin.zeroize();
                prev_word.zeroize();
                curr_pinyin.zeroize();
                curr_word.zeroize();
            }
            Self::SyncAppMode(rec) => {
                rec.app.zeroize();
                rec.learned_mode.zeroize();
            }
            Self::DeleteAppMode { app } => {
                app.zeroize();
            }
            Self::ClearAllAppModes => {}
        }
    }
}

/// 将一批增量变更写入单个 `IMMEDIATE` 事务，并在超限时触发活动量减半衰减。
///
/// 返回 `Ok(true)` 表示本次触发了减半衰减，调用方应从磁盘重建内存索引保持一致。
pub fn apply_deltas_with_limits(
    conn: &mut Connection,
    deltas: &[PendingDelta],
    max_phrases: usize,
) -> Result<bool> {
    if deltas.is_empty() {
        return Ok(false);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut touched_phrases = false;
    let mut touched_pick_pairs = false;
    let mut touched_tombstones = false;
    let mut touched_app_modes = false;

    {
        let mut st_sync = tx.prepare_cached(
            "INSERT INTO learned_phrases(
                pinyin_key, word, abbr_key, explicit_count, default_count,
                required_count, reject_count, consecutive_rejects,
                origin, created_at, updated_at
             ) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(pinyin_key, word) DO UPDATE SET
                abbr_key = excluded.abbr_key,
                explicit_count = excluded.explicit_count,
                default_count = excluded.default_count,
                required_count = excluded.required_count,
                reject_count = excluded.reject_count,
                consecutive_rejects = excluded.consecutive_rejects,
                origin = excluded.origin,
                updated_at = max(updated_at, excluded.updated_at)",
        )?;
        let mut st_del_phrase = tx.prepare_cached(
            "DELETE FROM learned_phrases WHERE pinyin_key=?1 AND word=?2",
        )?;
        let mut st_tombstone = tx.prepare_cached(
            "INSERT INTO forgotten_tombstones(pinyin_key, word, forgotten_at)
             VALUES(?1, ?2, ?3)
             ON CONFLICT(pinyin_key, word) DO UPDATE SET forgotten_at = excluded.forgotten_at",
        )?;
        let mut st_pair_inc = tx.prepare_cached(
            "INSERT INTO pick_pairs(prev_pinyin, prev_word, curr_pinyin, curr_word, count, updated_at)
             VALUES(?1, ?2, ?3, ?4, 1, ?5)
             ON CONFLICT(prev_pinyin, prev_word, curr_pinyin, curr_word) DO UPDATE SET
                count = count + 1,
                updated_at = max(updated_at, excluded.updated_at)",
        )?;
        let mut st_pair_del = tx.prepare_cached(
            "DELETE FROM pick_pairs WHERE prev_pinyin=?1 AND prev_word=?2 AND curr_pinyin=?3 AND curr_word=?4",
        )?;
        let mut st_app_sync = tx.prepare_cached(
            "INSERT INTO app_mode_stats(app, zh_score, en_score, learned_mode, updated_at)
             VALUES(?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(app) DO UPDATE SET
                zh_score = excluded.zh_score,
                en_score = excluded.en_score,
                learned_mode = excluded.learned_mode,
                updated_at = max(updated_at, excluded.updated_at)",
        )?;
        let mut st_app_del = tx.prepare_cached("DELETE FROM app_mode_stats WHERE app=?1")?;
        let mut st_app_clear = tx.prepare_cached("DELETE FROM app_mode_stats")?;

        for delta in deltas {
            match delta {
                PendingDelta::SyncPhrase(rec) => {
                    st_sync.execute(params![
                        rec.pinyin_key,
                        rec.word,
                        rec.abbr_key,
                        rec.explicit_count as i64,
                        rec.default_count as i64,
                        rec.required_count as i64,
                        rec.reject_count as i64,
                        rec.consecutive_rejects as i64,
                        rec.origin,
                        rec.created_at,
                        rec.updated_at,
                    ])?;
                    touched_phrases = true;
                }
                PendingDelta::AutoForgetPhrase { pinyin_key, word } => {
                    st_del_phrase.execute(params![pinyin_key, word])?;
                }
                PendingDelta::ForgetPhrase {
                    pinyin_key,
                    word,
                    now,
                } => {
                    st_del_phrase.execute(params![pinyin_key, word])?;
                    st_tombstone.execute(params![pinyin_key, word, now])?;
                    touched_tombstones = true;
                }
                PendingDelta::IncPickPair {
                    prev_pinyin,
                    prev_word,
                    curr_pinyin,
                    curr_word,
                    now,
                } => {
                    st_pair_inc.execute(params![
                        prev_pinyin,
                        prev_word,
                        curr_pinyin,
                        curr_word,
                        now
                    ])?;
                    touched_pick_pairs = true;
                }
                PendingDelta::DeletePickPair {
                    prev_pinyin,
                    prev_word,
                    curr_pinyin,
                    curr_word,
                } => {
                    st_pair_del.execute(params![prev_pinyin, prev_word, curr_pinyin, curr_word])?;
                }
                PendingDelta::SyncAppMode(rec) => {
                    st_app_sync.execute(params![
                        rec.app,
                        rec.zh_score,
                        rec.en_score,
                        rec.learned_mode,
                        rec.updated_at,
                    ])?;
                    touched_app_modes = true;
                }
                PendingDelta::DeleteAppMode { app } => {
                    st_app_del.execute(params![app])?;
                }
                PendingDelta::ClearAllAppModes => {
                    st_app_clear.execute([])?;
                }
            }
        }
    }

    let mut decayed = false;
    if touched_phrases && halve_phrases_if_over_limit(&tx, max_phrases)? {
        decayed = true;
    }
    if touched_pick_pairs {
        trim_pick_pairs(&tx, MAX_PICK_PAIRS)?;
    }
    if touched_tombstones {
        trim_tombstones(&tx, MAX_TOMBSTONES)?;
    }
    if touched_app_modes {
        trim_app_modes(&tx, MAX_APP_MODE_RECORDS)?;
    }
    tx.commit()?;
    Ok(decayed)
}

pub fn apply_deltas(conn: &mut Connection, deltas: &[PendingDelta]) -> Result<bool> {
    apply_deltas_with_limits(conn, deltas, MAX_LEARNED_PHRASES)
}

fn table_row_count(tx: &Transaction<'_>, table: &str) -> Result<usize> {
    let n: i64 = tx.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
    Ok(n.max(0) as usize)
}

fn halve_phrases_if_over_limit(tx: &Transaction<'_>, limit: usize) -> Result<bool> {
    if limit == 0 || table_row_count(tx, "learned_phrases")? <= limit {
        return Ok(false);
    }
    let low_water = limit - limit / 4;
    // 先清理未毕业的观察态，再对已毕业词条折半但保底不低于各自毕业门槛，避免触发 14 天批量误过期
    tx.execute_batch(
        "DELETE FROM learned_phrases WHERE explicit_count < required_count;
         UPDATE learned_phrases
         SET explicit_count = max(required_count, explicit_count / 2)
         WHERE explicit_count >= required_count;",
    )?;
    let now = table_row_count(tx, "learned_phrases")?;
    if now > low_water {
        let overflow = now.saturating_sub(low_water);
        tx.execute(
            "DELETE FROM learned_phrases WHERE rowid IN (
                SELECT rowid FROM learned_phrases
                ORDER BY explicit_count ASC, updated_at ASC, rowid ASC
                LIMIT ?1
             )",
            params![overflow as i64],
        )?;
    }
    Ok(true)
}

fn trim_pick_pairs(tx: &Transaction<'_>, limit: usize) -> Result<()> {
    tx.execute(
        "DELETE FROM pick_pairs WHERE rowid IN (
            SELECT rowid FROM pick_pairs ORDER BY updated_at ASC, rowid ASC
            LIMIT max(0, (SELECT count(*) FROM pick_pairs) - ?1)
        )",
        params![limit as i64],
    )?;
    Ok(())
}

fn trim_tombstones(tx: &Transaction<'_>, limit: usize) -> Result<()> {
    tx.execute(
        "DELETE FROM forgotten_tombstones WHERE rowid IN (
            SELECT rowid FROM forgotten_tombstones ORDER BY forgotten_at ASC, rowid ASC
            LIMIT max(0, (SELECT count(*) FROM forgotten_tombstones) - ?1)
        )",
        params![limit as i64],
    )?;
    Ok(())
}

fn trim_app_modes(tx: &Transaction<'_>, limit: usize) -> Result<()> {
    tx.execute(
        "DELETE FROM app_mode_stats WHERE rowid IN (
            SELECT rowid FROM app_mode_stats ORDER BY updated_at ASC, rowid ASC
            LIMIT max(0, (SELECT count(*) FROM app_mode_stats) - ?1)
        )",
        params![limit as i64],
    )?;
    Ok(())
}
