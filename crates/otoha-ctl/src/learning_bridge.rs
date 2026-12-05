//! 用户习惯学习数据在线 IPC / 离线直读与物理清除桥接层。
//!
//! - 在线态：优先通过本地 IPC 委托 `otoha-runtime` 原子执行并同步刷新内存索引与缓存；
//! - 离线态：持有 `config.lock` 并复检运行态后，直接以安全方式只读查询、单条遗忘或物理删除
//!   `user_learning.db`（连同 `-wal`/`-shm`/`-journal` 旁路文件，拒绝符号链接）。
//!
//! 许可证：GPL-3.0-or-later

use crate::{config_bridge, error::CtlError, ipc, lock};
use anyhow::{Context, Result, bail};
use otoha_protocol::types::{AppModeEntry, LearnedEntry, LearningStatus};
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const DB_SIDECAR_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn sidecar_path(db_path: &Path, suffix: &str) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn reject_symlink_or_non_file(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            bail!("拒绝操作符号链接路径：{}", path.display());
        }
        Ok(meta) if !meta.file_type().is_file() => {
            bail!("目标路径不是普通文件：{}", path.display());
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("读取文件元信息失败：{}", path.display())),
    }
}

fn remove_sqlite_files_safely(db_path: &Path) -> Result<()> {
    reject_symlink_or_non_file(db_path)?;
    for suffix in DB_SIDECAR_SUFFIXES {
        reject_symlink_or_non_file(&sidecar_path(db_path, suffix))?;
    }
    for suffix in DB_SIDECAR_SUFFIXES {
        let sc = sidecar_path(db_path, suffix);
        match fs::remove_file(&sc) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("删除旁路文件失败：{}", sc.display())),
        }
    }
    match fs::remove_file(db_path) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e).with_context(|| format!("删除数据库文件失败：{}", db_path.display()));
        }
    }
    Ok(())
}

fn read_db_file_stats(db_path: &Path) -> (bool, u64) {
    let Ok(meta) = fs::symlink_metadata(db_path) else {
        return (false, 0);
    };
    if !meta.file_type().is_file() {
        return (false, 0);
    }
    let mut total = meta.len();
    for suffix in DB_SIDECAR_SUFFIXES {
        if let Ok(sm) = fs::symlink_metadata(sidecar_path(db_path, suffix))
            && sm.file_type().is_file()
        {
            total = total.saturating_add(sm.len());
        }
    }
    (true, total)
}

fn enforce_private_sqlite_permissions(db_path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::Permissions::from_mode(0o600);
        let _ = fs::set_permissions(db_path, mode.clone());
        for suffix in DB_SIDECAR_SUFFIXES {
            let sc = sidecar_path(db_path, suffix);
            if fs::symlink_metadata(&sc).is_ok_and(|m| m.file_type().is_file()) {
                let _ = fs::set_permissions(&sc, mode.clone());
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = db_path;
    }
}

fn resolve_safe_sqlite_path(path: &Path) -> Result<PathBuf> {
    #[cfg(unix)]
    {
        let Some(file_name) = path.file_name() else {
            bail!("数据库路径缺少文件名：{}", path.display());
        };
        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let canon_parent = fs::canonicalize(parent)
            .with_context(|| format!("解析数据库父目录真实路径失败：{}", parent.display()))?;
        Ok(canon_parent.join(file_name))
    }
    #[cfg(not(unix))]
    {
        Ok(path.to_path_buf())
    }
}

fn open_existing_ro(db_path: &Path) -> Result<Option<Connection>> {
    match fs::symlink_metadata(db_path) {
        Ok(meta) if meta.file_type().is_file() => {}
        Ok(_) => bail!("习惯学习库路径不是普通文件：{}", db_path.display()),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let safe_path = resolve_safe_sqlite_path(db_path)?;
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

fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        params![table],
        |r| r.get::<_, i64>(0),
    )
    .map(|v| v != 0)
    .unwrap_or(false)
}

fn count_table(conn: &Connection, table: &str) -> u64 {
    if !table_exists(conn, table) {
        return 0;
    }
    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| {
        r.get::<_, i64>(0)
    })
    .map(|n| n.max(0) as u64)
    .unwrap_or(0)
}

fn normalize_pinyin_key(raw: &str) -> Result<String> {
    let mut parts = Vec::new();
    for part in raw
        .trim()
        .split(|c: char| c.is_ascii_whitespace() || c == '\'')
        .filter(|s| !s.is_empty())
    {
        let lower = part.to_ascii_lowercase();
        let norm = if lower == "u:" {
            "v".to_owned()
        } else if let Some(prefix) = lower.strip_suffix("u:") {
            format!("{prefix}v")
        } else {
            lower
        };
        if norm.is_empty() || norm.len() > 6 || !norm.bytes().all(|b| b.is_ascii_lowercase()) {
            return Err(anyhow::Error::new(CtlError::invalid_argument(format!(
                "拼音键格式非法：{raw}"
            ))));
        }
        parts.push(norm);
    }
    if parts.is_empty() {
        return Err(anyhow::Error::new(CtlError::invalid_argument(
            "拼音键不能为空",
        )));
    }
    Ok(parts.join(" "))
}

fn has_column(conn: &Connection, table: &str, column: &str) -> bool {
    let Ok(mut stmt) = conn.prepare(&format!("PRAGMA table_info({table})")) else {
        return false;
    };
    let Ok(mut rows) = stmt.query([]) else {
        return false;
    };
    while let Ok(Some(row)) = rows.next() {
        if row.get::<_, String>(1).ok().as_deref() == Some(column) {
            return true;
        }
    }
    false
}

/// 读取用户习惯学习与隐私模式摘要（在线经 IPC，离线只读磁盘）。
pub fn get_learning_status(endpoint: &str, config_path: &Path, db_path: &Path) -> LearningStatus {
    if let Ok(resp) = ipc::get_learning_status(endpoint)
        && resp["ok"].as_bool().unwrap_or(false)
        && let Ok(st) = serde_json::from_value::<LearningStatus>(resp["status"].clone())
    {
        return st;
    }

    let cfg = config_bridge::load_config_from_disk_readonly(config_path);
    let (db_exists, db_bytes) = read_db_file_stats(db_path);
    let (phrase_count, active_count, observing_count, tombstone_count) = if cfg.privacy_mode {
        // 严格无痕 ZDR：隐私模式下绝不打开学习数据库读取明细计数
        (0, 0, 0, 0)
    } else {
        match open_existing_ro(db_path) {
            Ok(Some(conn)) => {
                let total = count_table(&conn, "learned_phrases");
                let (act, obs) = if table_exists(&conn, "learned_phrases")
                    && has_column(&conn, "learned_phrases", "required_count")
                {
                    let a = conn
                        .query_row(
                            "SELECT count(*) FROM learned_phrases WHERE explicit_count >= required_count AND length(word) >= 2",
                            [],
                            |r| r.get::<_, i64>(0),
                        )
                        .map(|n| n.max(0) as u64)
                        .unwrap_or(0);
                    let o = conn
                        .query_row(
                            "SELECT count(*) FROM learned_phrases WHERE explicit_count > 0 AND explicit_count < required_count AND length(word) >= 2",
                            [],
                            |r| r.get::<_, i64>(0),
                        )
                        .map(|n| n.max(0) as u64)
                        .unwrap_or(0);
                    (a, o)
                } else {
                    (total, 0)
                };
                (total, act, obs, count_table(&conn, "forgotten_tombstones"))
            }
            _ => (0, 0, 0, 0),
        }
    };
    LearningStatus {
        learning_enabled: cfg.learning_enabled,
        privacy_mode: cfg.privacy_mode,
        db_exists,
        db_bytes,
        phrase_count,
        active_count,
        observing_count,
        bigram_count: 0,
        tombstone_count,
        db_path: db_path.to_string_lossy().into_owned(),
    }
}

/// 分页查询自动学习词条（在线经 IPC，离线只读 SQLite；隐私模式下返回空列表）。
pub fn list_learned_entries(
    endpoint: &str,
    config_path: &Path,
    db_path: &Path,
    query: Option<&str>,
    limit: usize,
    offset: usize,
) -> Result<Value> {
    let safe_limit = limit.clamp(1, 500);
    if let Ok(resp) = ipc::list_learned_entries(endpoint, query, Some(safe_limit), Some(offset))
        && resp["ok"].as_bool().unwrap_or(false)
    {
        return Ok(resp);
    }

    let cfg = config_bridge::load_config_from_disk_readonly(config_path);
    if cfg.privacy_mode {
        return Ok(json!({
            "type": "learned_entries",
            "ok": true,
            "runtime_online": false,
            "privacy_mode": true,
            "total": 0,
            "entries": [],
        }));
    }

    let Some(conn) = open_existing_ro(db_path)? else {
        return Ok(json!({
            "type": "learned_entries",
            "ok": true,
            "runtime_online": false,
            "privacy_mode": false,
            "total": 0,
            "entries": [],
        }));
    };
    if !table_exists(&conn, "learned_phrases") {
        return Ok(json!({
            "type": "learned_entries",
            "ok": true,
            "runtime_online": false,
            "privacy_mode": false,
            "total": 0,
            "entries": [],
        }));
    }

    let q = query
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let q_compact: String = q
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\'')
        .collect();

    let has_v2 = has_column(&conn, "learned_phrases", "required_count")
        && has_column(&conn, "learned_phrases", "reject_count")
        && has_column(&conn, "learned_phrases", "consecutive_rejects");
    let mut matched: Vec<LearnedEntry> = Vec::new();
    if has_v2 {
        let mut stmt = conn.prepare(
            "SELECT pinyin_key, word, abbr_key, explicit_count, default_count,
                    required_count, reject_count, consecutive_rejects,
                    origin, created_at, updated_at
             FROM learned_phrases",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let explicit_count = row.get::<_, i64>(3)?.max(0) as u64;
            let required_count = row.get::<_, i64>(5)?.max(2) as u64;
            let stage = if explicit_count >= required_count {
                "active".to_owned()
            } else {
                "observing".to_owned()
            };
            let entry = LearnedEntry {
                pinyin_key: row.get(0)?,
                word: row.get(1)?,
                abbr_key: row.get(2)?,
                explicit_count,
                default_count: row.get::<_, i64>(4)?.max(0) as u64,
                required_count,
                reject_count: row.get::<_, i64>(6)?.max(0) as u64,
                consecutive_rejects: row.get::<_, i64>(7)?.max(0) as u64,
                stage,
                origin: row.get(8)?,
                created_at: row.get(9)?,
                updated_at: row.get(10)?,
            };
            if !q.is_empty() {
                let py_compact: String = entry.pinyin_key.chars().filter(|c| *c != ' ').collect();
                let hit = entry.word.contains(&q)
                    || entry.pinyin_key.contains(&q)
                    || py_compact.contains(&q_compact)
                    || entry.abbr_key.contains(&q_compact);
                if !hit {
                    continue;
                }
            }
            matched.push(entry);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT pinyin_key, word, abbr_key, explicit_count, default_count, origin, created_at, updated_at
             FROM learned_phrases",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let explicit_count = row.get::<_, i64>(3)?.max(0) as u64;
            let stage = if explicit_count >= 2 {
                "active".to_owned()
            } else {
                "observing".to_owned()
            };
            let entry = LearnedEntry {
                pinyin_key: row.get(0)?,
                word: row.get(1)?,
                abbr_key: row.get(2)?,
                explicit_count,
                default_count: row.get::<_, i64>(4)?.max(0) as u64,
                required_count: 2,
                reject_count: 0,
                consecutive_rejects: 0,
                stage,
                origin: row.get(5)?,
                created_at: row.get(6)?,
                updated_at: row.get(7)?,
            };
            if !q.is_empty() {
                let py_compact: String = entry.pinyin_key.chars().filter(|c| *c != ' ').collect();
                let hit = entry.word.contains(&q)
                    || entry.pinyin_key.contains(&q)
                    || py_compact.contains(&q_compact)
                    || entry.abbr_key.contains(&q_compact);
                if !hit {
                    continue;
                }
            }
            matched.push(entry);
        }
    }

    matched.sort_by(|a, b| {
        (b.stage == "active")
            .cmp(&(a.stage == "active"))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| b.explicit_count.cmp(&a.explicit_count))
            .then_with(|| a.word.cmp(&b.word))
    });
    let total = matched.len();
    let page: Vec<LearnedEntry> = matched
        .into_iter()
        .skip(offset)
        .take(safe_limit)
        .collect();

    Ok(json!({
        "type": "learned_entries",
        "ok": true,
        "runtime_online": false,
        "privacy_mode": false,
        "total": total,
        "entries": page,
    }))
}

/// 单条遗忘自动学习词条并写入防复活墓碑（在线经 IPC，离线持锁写 SQLite 事务）。
pub fn forget_learned_entry(
    endpoint: &str,
    config_path: &Path,
    db_path: &Path,
    pinyin_key: &str,
    word: &str,
) -> Result<Value> {
    let norm_py = normalize_pinyin_key(pinyin_key)?;
    let word = word.trim();
    if word.is_empty() {
        return Err(anyhow::Error::new(CtlError::invalid_argument(
            "词条文本不能为空",
        )));
    }

    if let Ok(resp) = ipc::forget_learned_entry(endpoint, &norm_py, word) {
        if !resp["ok"].as_bool().unwrap_or(false) {
            bail!(
                "{}",
                resp["error"].as_str().unwrap_or("单条遗忘学习词条失败")
            );
        }
        return Ok(resp);
    }

    let guard = lock::lock_config(config_path)?;
    if ipc::get_status(endpoint).is_ok() {
        drop(guard);
        let resp = ipc::forget_learned_entry(endpoint, &norm_py, word)?;
        if !resp["ok"].as_bool().unwrap_or(false) {
            bail!(
                "{}",
                resp["error"].as_str().unwrap_or("单条遗忘学习词条失败")
            );
        }
        return Ok(resp);
    }

    match fs::symlink_metadata(db_path) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Ok(json!({
                "type": "forget_learned_entry",
                "ok": true,
                "runtime_online": false,
                "removed": false,
            }));
        }
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    let safe_path = resolve_safe_sqlite_path(db_path)?;
    reject_symlink_or_non_file(&safe_path)?;
    for suffix in DB_SIDECAR_SUFFIXES {
        reject_symlink_or_non_file(&sidecar_path(&safe_path, suffix))?;
    }
    let mut conn = Connection::open_with_flags(
        &safe_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    conn.execute_batch("PRAGMA busy_timeout = 1000;")?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let deleted = if table_exists(&tx, "learned_phrases") {
        tx.execute(
            "DELETE FROM learned_phrases WHERE pinyin_key=?1 AND word=?2",
            params![norm_py, word],
        )?
    } else {
        0
    };
    if table_exists(&tx, "personal_bigrams") {
        tx.execute(
            "DELETE FROM personal_bigrams WHERE prev_word=?1 OR word=?1",
            params![word],
        )?;
    }
    if table_exists(&tx, "forgotten_tombstones") {
        tx.execute(
            "INSERT INTO forgotten_tombstones(pinyin_key, word, forgotten_at)
             VALUES(?1, ?2, ?3)
             ON CONFLICT(pinyin_key, word) DO UPDATE SET forgotten_at = excluded.forgotten_at",
            params![norm_py, word, unix_now_secs()],
        )?;
    }
    tx.commit()?;
    drop(conn);
    enforce_private_sqlite_permissions(db_path);
    drop(guard);

    Ok(json!({
        "type": "forget_learned_entry",
        "ok": true,
        "runtime_online": false,
        "removed": deleted > 0,
    }))
}

/// 物理清除全部自动学习记录，并按 `include_stats` 决定是否同步清空 `stats.sqlite3`。
pub fn clear_learning(
    endpoint: &str,
    config_path: &Path,
    db_path: &Path,
    stats_path: &Path,
    include_stats: bool,
) -> Result<Value> {
    if let Ok(resp) = ipc::clear_learning(endpoint, include_stats) {
        if !resp["ok"].as_bool().unwrap_or(false) {
            bail!("{}", resp["error"].as_str().unwrap_or("清除学习记录失败"));
        }
        return Ok(resp);
    }

    let guard = lock::lock_config(config_path)?;
    if ipc::get_status(endpoint).is_ok() {
        drop(guard);
        let resp = ipc::clear_learning(endpoint, include_stats)?;
        if !resp["ok"].as_bool().unwrap_or(false) {
            bail!("{}", resp["error"].as_str().unwrap_or("清除学习记录失败"));
        }
        return Ok(resp);
    }

    remove_sqlite_files_safely(db_path)?;
    if include_stats {
        remove_sqlite_files_safely(stats_path)?;
        // 同步清理早期遗留的 stats.db（若存在）
        if stats_path.file_name().and_then(|n| n.to_str()) == Some("stats.sqlite3") {
            let legacy_stats = stats_path.with_file_name("stats.db");
            if fs::symlink_metadata(&legacy_stats).is_ok() {
                let _ = remove_sqlite_files_safely(&legacy_stats);
            }
        }
    }
    drop(guard);

    Ok(json!({
        "type": "clear_learning",
        "ok": true,
        "runtime_online": false,
        "include_stats": include_stats,
    }))
}

const APP_MODE_HALF_LIFE_SECS: f64 = 21.0 * 86_400.0;
const APP_MODE_EXPIRE_SECS: i64 = 180 * 86_400;
const APP_MODE_MIN_TOTAL_WEIGHT: f64 = 6.0;

/// 列出已学习及手动固定初始中英文模式的应用（在线经 IPC，离线直读配置与数据库）。
pub fn list_app_modes(endpoint: &str, config_path: &Path, db_path: &Path) -> Result<Value> {
    if let Ok(resp) = ipc::list_app_modes(endpoint)
        && resp["ok"].as_bool().unwrap_or(false)
    {
        return Ok(resp);
    }

    let cfg = config_bridge::load_config_from_disk_readonly(config_path);
    let now = unix_now_secs();
    let mut map: BTreeMap<String, AppModeEntry> = BTreeMap::new();

    if !cfg.privacy_mode
        && let Some(conn) = open_existing_ro(db_path)?
        && table_exists(&conn, "app_mode_stats")
    {
        let mut stmt = conn.prepare(
            "SELECT app, zh_score, en_score, learned_mode, updated_at FROM app_mode_stats",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let app: String = row.get(0)?;
            let raw_zh_in: f64 = row.get(1)?;
            let raw_en_in: f64 = row.get(2)?;
            let raw_zh = if raw_zh_in.is_finite() {
                raw_zh_in.clamp(0.0, 200.0)
            } else {
                0.0
            };
            let raw_en = if raw_en_in.is_finite() {
                raw_en_in.clamp(0.0, 200.0)
            } else {
                0.0
            };
            let saved_mode: String = row.get(3)?;
            let updated_at: i64 = row.get(4)?;
            if updated_at <= 0 || now.saturating_sub(updated_at) > APP_MODE_EXPIRE_SECS {
                continue;
            }
            let dt = (now - updated_at).max(0) as f64;
            let decay = 0.5_f64.powf(dt / APP_MODE_HALF_LIFE_SECS);
            let zh = raw_zh * decay;
            let en = raw_en * decay;
            let total = zh + en;
            let en_ratio = if total > 1e-6 { en / total } else { 0.0 };
            // 与运行时保持完全一致的迟滞阈值判定（>=0.80 切英，<=0.50 切中，中间态保持上次判定）
            let learned_mode = if total < APP_MODE_MIN_TOTAL_WEIGHT {
                "neutral".to_owned()
            } else if en_ratio >= 0.80 {
                "en".to_owned()
            } else if en_ratio <= 0.50 {
                "zh".to_owned()
            } else if saved_mode == "en" {
                "en".to_owned()
            } else {
                "zh".to_owned()
            };
            let override_mode = cfg.app_mode_override(&app).map(str::to_owned);
            let effective_mode = override_mode
                .clone()
                .unwrap_or_else(|| {
                    if cfg.auto_app_mode_enabled && learned_mode == "en" {
                        "en".to_owned()
                    } else {
                        "zh".to_owned()
                    }
                });
            map.insert(
                app.clone(),
                AppModeEntry {
                    app,
                    zh_score: (zh * 100.0).round() / 100.0,
                    en_score: (en * 100.0).round() / 100.0,
                    en_ratio: (en_ratio * 1000.0).round() / 1000.0,
                    learned_mode,
                    override_mode,
                    effective_mode,
                    updated_at,
                },
            );
        }
    }

    for (app, mode) in &cfg.app_mode_overrides {
        map.entry(app.clone()).or_insert_with(|| AppModeEntry {
            app: app.clone(),
            zh_score: 0.0,
            en_score: 0.0,
            en_ratio: 0.0,
            learned_mode: "neutral".to_owned(),
            override_mode: Some(mode.clone()),
            effective_mode: mode.clone(),
            updated_at: 0,
        });
    }

    let mut entries: Vec<AppModeEntry> = map.into_values().collect();
    entries.sort_by(|a, b| {
        b.override_mode
            .is_some()
            .cmp(&a.override_mode.is_some())
            .then_with(|| (b.zh_score + b.en_score).total_cmp(&(a.zh_score + a.en_score)))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.app.cmp(&b.app))
    });

    Ok(json!({
        "type": "app_modes",
        "ok": true,
        "runtime_online": false,
        "privacy_mode": cfg.privacy_mode,
        "auto_app_mode_enabled": cfg.auto_app_mode_enabled,
        "entries": entries,
    }))
}

/// 设定或取消指定应用的初始中英文手动固定偏好（`auto` | `zh` | `en`）。
pub fn set_app_mode_override(
    endpoint: &str,
    config_path: &Path,
    app: &str,
    mode: &str,
) -> Result<Value> {
    let clean_app = app.trim();
    if clean_app.is_empty() || clean_app.len() > 128 || clean_app.chars().any(char::is_control) {
        return Err(anyhow::Error::new(CtlError::invalid_argument(
            "应用标识必须为 1–128 字节且不含控制字符",
        )));
    }
    let clean_mode = mode.trim().to_ascii_lowercase();
    if clean_mode != "auto" && clean_mode != "zh" && clean_mode != "en" {
        return Err(anyhow::Error::new(CtlError::invalid_argument(format!(
            "目标模式仅支持 auto、zh 或 en：{mode}"
        ))));
    }

    let apply_online = |mut overrides: BTreeMap<String, String>| -> Result<Value> {
        if clean_mode == "auto" {
            if overrides.remove(clean_app).is_none() {
                overrides.retain(|k, _| !otoha_protocol::types::app_id_matches(k, clean_app));
            }
        } else {
            overrides.insert(clean_app.to_owned(), clean_mode.clone());
        }
        let resp = ipc::update_config(endpoint, json!({ "app_mode_overrides": overrides }))?;
        if !resp["ok"].as_bool().unwrap_or(false) {
            bail!(
                "{}",
                resp["error"]
                    .as_str()
                    .unwrap_or("运行时拒绝更新应用初始中英文偏好")
            );
        }
        Ok(json!({
            "type": "set_app_mode_override",
            "ok": true,
            "runtime_online": true,
            "app": clean_app,
            "mode": clean_mode,
            "config": resp.get("config").cloned().unwrap_or(Value::Null),
        }))
    };

    if let Ok(resp) = ipc::get_config(endpoint)
        && let Some(cfg_val) = resp.get("config")
        && let Ok(cfg) = serde_json::from_value::<otoha_protocol::RuntimeConfig>(cfg_val.clone())
    {
        return apply_online(cfg.app_mode_overrides);
    }

    // 离线态持有 config.lock 串行完成读-改-写，防止并发 CLI/Studio 丢失更新
    let guard = lock::lock_config(config_path)?;
    if let Ok(resp) = ipc::get_config(endpoint)
        && let Some(cfg_val) = resp.get("config")
        && let Ok(cfg) = serde_json::from_value::<otoha_protocol::RuntimeConfig>(cfg_val.clone())
    {
        drop(guard);
        return apply_online(cfg.app_mode_overrides);
    }

    let mut cfg = config_bridge::load_config_from_disk_strict(config_path)?;
    if clean_mode == "auto" {
        if cfg.app_mode_overrides.remove(clean_app).is_none() {
            cfg.app_mode_overrides
                .retain(|k, _| !otoha_protocol::types::app_id_matches(k, clean_app));
        }
    } else {
        cfg.app_mode_overrides
            .insert(clean_app.to_owned(), clean_mode.clone());
    }
    cfg.sanitize();
    config_bridge::write_atomic_json_private(config_path, &cfg)?;
    drop(guard);

    Ok(json!({
        "type": "set_app_mode_override",
        "ok": true,
        "runtime_online": false,
        "app": clean_app,
        "mode": clean_mode,
        "config": serde_json::to_value(&cfg).unwrap_or(Value::Null),
    }))
}

/// 清除单个或全部应用的自动学习中英文统计（保留 `config.json` 中的手动固定偏好）。
pub fn reset_app_mode(
    endpoint: &str,
    config_path: &Path,
    db_path: &Path,
    app: Option<&str>,
) -> Result<Value> {
    let clean_app = app.map(str::trim).filter(|s| !s.is_empty());
    if let Ok(resp) = ipc::reset_app_mode(endpoint, clean_app) {
        if !resp["ok"].as_bool().unwrap_or(false) {
            bail!(
                "{}",
                resp["error"].as_str().unwrap_or("重置应用模式统计失败")
            );
        }
        return Ok(resp);
    }

    let guard = lock::lock_config(config_path)?;
    if ipc::get_status(endpoint).is_ok() {
        drop(guard);
        let resp = ipc::reset_app_mode(endpoint, clean_app)?;
        if !resp["ok"].as_bool().unwrap_or(false) {
            bail!(
                "{}",
                resp["error"].as_str().unwrap_or("重置应用模式统计失败")
            );
        }
        return Ok(resp);
    }

    match fs::symlink_metadata(db_path) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            drop(guard);
            return Ok(json!({
                "type": "reset_app_mode",
                "ok": true,
                "runtime_online": false,
                "removed": false,
            }));
        }
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    let safe_path = resolve_safe_sqlite_path(db_path)?;
    reject_symlink_or_non_file(&safe_path)?;
    for suffix in DB_SIDECAR_SUFFIXES {
        reject_symlink_or_non_file(&sidecar_path(&safe_path, suffix))?;
    }
    let mut conn = Connection::open_with_flags(
        &safe_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    conn.execute_batch("PRAGMA busy_timeout = 1000;")?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let deleted = if table_exists(&tx, "app_mode_stats") {
        if let Some(target) = clean_app {
            tx.execute("DELETE FROM app_mode_stats WHERE app=?1", params![target])?
        } else {
            tx.execute("DELETE FROM app_mode_stats", [])?
        }
    } else {
        0
    };
    tx.commit()?;
    drop(conn);
    enforce_private_sqlite_permissions(db_path);
    drop(guard);

    Ok(json!({
        "type": "reset_app_mode",
        "ok": true,
        "runtime_online": false,
        "removed": deleted > 0,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed_db(path: &Path) {
        let conn = Connection::open(path).unwrap();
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
            );
            CREATE TABLE forgotten_tombstones (
                pinyin_key TEXT NOT NULL,
                word TEXT NOT NULL,
                forgotten_at INTEGER NOT NULL,
                PRIMARY KEY (pinyin_key, word)
            );
            INSERT INTO learned_phrases VALUES('yin yu','音羽','yy',4,1,'segment',100,200);
            INSERT INTO learned_phrases VALUES('shui shan','水杉','ss',2,0,'pair',100,150);
            INSERT INTO personal_bigrams VALUES('我','音羽',2,200);",
        )
        .unwrap();
    }

    #[test]
    fn offline_learning_status_list_forget_and_clear_work() {
        let root = std::env::temp_dir().join(format!(
            "otohactl-learn-test-{}-{}",
            std::process::id(),
            unix_now_secs()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let ep = root.join("missing.sock").to_string_lossy().into_owned();
        let cfg = root.join("config.json");
        let db = root.join("user_learning.db");
        let stats = root.join("stats.db");
        seed_db(&db);
        fs::write(&stats, b"dummy-stats").unwrap();
        fs::write(sidecar_path(&db, "-wal"), b"dummy-wal").unwrap();

        let st = get_learning_status(&ep, &cfg, &db);
        assert!(st.db_exists);
        assert_eq!(st.phrase_count, 2);
        assert_eq!(st.active_count, 2);
        assert_eq!(st.observing_count, 0);

        let listed = list_learned_entries(&ep, &cfg, &db, Some("yy"), 20, 0).unwrap();
        assert_eq!(listed["total"], 1);
        assert_eq!(listed["entries"][0]["word"], "音羽");
        assert_eq!(listed["entries"][0]["stage"], "active");

        // 隐私模式下离线 status 与 list 均不读取学习库明细
        fs::write(&cfg, r#"{"privacy_mode":true}"#).unwrap();
        let priv_st = get_learning_status(&ep, &cfg, &db);
        assert!(priv_st.privacy_mode);
        assert_eq!(priv_st.phrase_count, 0);
        assert_eq!(priv_st.active_count, 0);
        assert_eq!(priv_st.tombstone_count, 0);
        let priv_listed = list_learned_entries(&ep, &cfg, &db, None, 20, 0).unwrap();
        assert_eq!(priv_listed["privacy_mode"], true);
        assert_eq!(priv_listed["total"], 0);
        fs::write(&cfg, r#"{"privacy_mode":false}"#).unwrap();

        // 单条遗忘删词条并写墓碑
        let fg = forget_learned_entry(&ep, &cfg, &db, "yin'yu", "音羽").unwrap();
        assert_eq!(fg["removed"], true);
        let st2 = get_learning_status(&ep, &cfg, &db);
        assert_eq!(st2.phrase_count, 1);
        assert_eq!(st2.tombstone_count, 1);

        // 清除学习记录默认保留 stats.db
        clear_learning(&ep, &cfg, &db, &stats, false).unwrap();
        assert!(!db.exists());
        assert!(!sidecar_path(&db, "-wal").exists());
        assert!(stats.exists());

        // 带 include_stats 连 stats.db 一并清除
        seed_db(&db);
        clear_learning(&ep, &cfg, &db, &stats, true).unwrap();
        assert!(!db.exists());
        assert!(!stats.exists());

        // 离线按应用初始中英文列表、手动固定与重置
        {
            let conn = Connection::open(&db).unwrap();
            let now = unix_now_secs();
            conn.execute_batch(
                "CREATE TABLE app_mode_stats (
                    app TEXT PRIMARY KEY,
                    zh_score REAL NOT NULL,
                    en_score REAL NOT NULL,
                    learned_mode TEXT NOT NULL,
                    updated_at INTEGER NOT NULL
                );",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO app_mode_stats VALUES('alacritty', 0.5, 9.5, 'en', ?1)",
                params![now],
            )
            .unwrap();
        }
        set_app_mode_override(&ep, &cfg, "qq", "zh").unwrap();
        let modes = list_app_modes(&ep, &cfg, &db).unwrap();
        let arr = modes["entries"].as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["app"], "qq");
        assert_eq!(arr[0]["override_mode"], "zh");
        assert_eq!(arr[1]["app"], "alacritty");
        assert_eq!(arr[1]["effective_mode"], "en");

        // 隐私模式下仅展示手动固定项，不读自动统计
        fs::write(&cfg, r#"{"privacy_mode":true,"app_mode_overrides":{"qq":"zh"}}"#).unwrap();
        let priv_modes = list_app_modes(&ep, &cfg, &db).unwrap();
        let priv_arr = priv_modes["entries"].as_array().unwrap();
        assert_eq!(priv_arr.len(), 1);
        assert_eq!(priv_arr[0]["app"], "qq");
        fs::write(&cfg, r#"{"privacy_mode":false,"app_mode_overrides":{"qq":"zh"}}"#).unwrap();

        // 重置 alacritty 自动统计后保留 qq 手动固定
        let rst = reset_app_mode(&ep, &cfg, &db, Some("alacritty")).unwrap();
        assert_eq!(rst["removed"], true);
        let after_rst = list_app_modes(&ep, &cfg, &db).unwrap();
        assert_eq!(after_rst["entries"].as_array().unwrap().len(), 1);

        // 通过跨平台规则匹配的别名（Code.exe -> code）切回 auto 时必须清除原固定项
        set_app_mode_override(&ep, &cfg, "Code.exe", "en").unwrap();
        set_app_mode_override(&ep, &cfg, "code", "auto").unwrap();
        let after_auto = list_app_modes(&ep, &cfg, &db).unwrap();
        assert!(
            !after_auto["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["app"] == "Code.exe" || e["app"] == "code"),
            "切回 auto 后不应残留 Code.exe 手动固定规则"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn offline_learning_ops_work_under_symlinked_parent_and_reject_leaf_symlink() {
        use std::os::unix::fs::symlink;

        let base = std::env::temp_dir().join(format!(
            "otoha_ctl_learning_symlink_{}_{}",
            std::process::id(),
            unix_now_secs()
        ));
        let real_home = base.join("real_home");
        let link_home = base.join("link_home");
        fs::create_dir_all(&real_home).unwrap();
        symlink(&real_home, &link_home).unwrap();

        let ep = link_home.join("offline.sock").display().to_string();
        let cfg = link_home.join("config.json");
        let db = link_home.join("user_learning.db");
        fs::write(&cfg, r#"{"privacy_mode":false}"#).unwrap();
        seed_db(&real_home.join("user_learning.db"));

        // 通过符号链接父目录路径离线读取与单条遗忘均应成功
        let listed = list_learned_entries(&ep, &cfg, &db, None, 20, 0).unwrap();
        assert_eq!(listed["total"], 2);
        let fg = forget_learned_entry(&ep, &cfg, &db, "yin'yu", "音羽").unwrap();
        assert_eq!(fg["removed"], true);

        // 末级数据库文件本身为符号链接时必须被拒绝
        let leaf_link = link_home.join("evil.db");
        symlink(real_home.join("user_learning.db"), &leaf_link).unwrap();
        assert!(list_learned_entries(&ep, &cfg, &leaf_link, None, 20, 0).is_err());
        assert!(forget_learned_entry(&ep, &cfg, &leaf_link, "qi ta", "其他").is_err());

        let _ = fs::remove_dir_all(&base);
    }
}
