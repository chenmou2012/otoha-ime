//! 基于 SQLite WAL 的零明文隐私安全本地统计引擎（v2）。
//!
//! 许可证：GPL-3.0-or-later
//! 隐私红线：绝不落盘任何汉字、拼音、原始按键字符或应用正文；仅按
//! `(day, hour, model_id, scheme)` 聚合纯数值计数、分位桶与统计摘要。

use crate::protocol::CommitStatsEvent;
use anyhow::Result;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
#[cfg(not(windows))]
use std::time::{SystemTime, UNIX_EPOCH};

const LAT_EDGES_MS: [f64; 12] = [
    2.0, 4.0, 6.0, 8.0, 10.0, 14.0, 20.0, 30.0, 50.0, 100.0, 200.0, 300.0,
];

const MARGIN_EDGES: [f64; 7] = [0.2, 0.5, 1.0, 1.5, 2.5, 4.0, 6.0];

fn latency_bucket(ms: f64) -> usize {
    for (i, &edge) in LAT_EDGES_MS.iter().take(11).enumerate() {
        if ms < edge {
            return i;
        }
    }
    11
}

fn margin_bucket(margin: f64) -> usize {
    for (i, &edge) in MARGIN_EDGES.iter().enumerate() {
        if margin < edge {
            return i;
        }
    }
    7
}

fn length_bucket(chars: u64) -> usize {
    match chars {
        0..=1 => 0,
        2 => 1,
        3 => 2,
        4..=6 => 3,
        7..=12 => 4,
        _ => 5,
    }
}

fn percentile_from_hist(hist: &[u64; 12], q: f64) -> f64 {
    let total: u64 = hist.iter().sum();
    if total == 0 {
        return 0.0;
    }
    let target = ((total as f64) * q).ceil().max(1.0) as u64;
    let mut cum = 0u64;
    for (i, &cnt) in hist.iter().enumerate() {
        cum += cnt;
        if cum >= target {
            let lo = if i == 0 { 0.0 } else { LAT_EDGES_MS[i - 1] };
            let hi = LAT_EDGES_MS[i];
            let prev = cum - cnt;
            let frac = if cnt > 0 {
                (target - prev) as f64 / cnt as f64
            } else {
                0.5
            };
            return ((lo + (hi - lo) * frac) * 100.0).round() / 100.0;
        }
    }
    LAT_EDGES_MS[11]
}

fn local_day_hour_offset(days_ago: i64) -> (String, i64) {
    #[cfg(unix)]
    {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64
            - days_ago * 86_400;
        let t = secs as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        unsafe {
            libc::localtime_r(&t, &mut tm);
        }
        let day = format!(
            "{:04}-{:02}-{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday
        );
        (day, tm.tm_hour as i64)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe {
            GetLocalTime(&mut st);
        }
        let y0 = st.wYear as i64 - if st.wMonth <= 2 { 1 } else { 0 };
        let era0 = if y0 >= 0 { y0 } else { y0 - 399 } / 400;
        let yoe0 = (y0 - era0 * 400) as u64;
        let m0 = st.wMonth as u64;
        let d0 = st.wDay as u64;
        let doy0 = (153 * (if m0 > 2 { m0 - 3 } else { m0 + 9 }) + 2) / 5 + d0 - 1;
        let doe0 = yoe0 * 365 + yoe0 / 4 - yoe0 / 100 + doy0;
        let z = era0 * 146_097 + doe0 as i64 - days_ago;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let y = (yoe as i64) + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = y + if m <= 2 { 1 } else { 0 };
        (format!("{year:04}-{m:02}-{d:02}"), st.wHour as i64)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64
            - days_ago * 86_400;
        let z = secs.div_euclid(86_400) + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let y = (yoe as i64) + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = y + if m <= 2 { 1 } else { 0 };
        let hour = (secs.rem_euclid(86_400)) / 3600;
        (format!("{year:04}-{m:02}-{d:02}"), hour)
    }
}

/// 统计总览指标（供 Studio 仪表板所有核心 KPI 与分位组件共享）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatsOverview {
    pub commits_total: u64,
    pub chars_total: u64,
    pub syllables_total: u64,
    pub keystrokes_total: u64,
    pub backspaces_total: u64,
    pub aborts_total: u64,
    pub punct_commits_total: u64,
    pub active_seconds: f64,
    pub cpm: f64,
    pub kpm: f64,
    pub peak_cpm: f64,
    pub peak_kpm: f64,
    pub avg_code_length: f64,
    pub backspace_rate_pct: f64,
    pub abort_rate_pct: f64,
    pub punct_commit_rate_pct: f64,
    pub top1_hit_rate_pct: f64,
    pub neural_assist_rate_pct: f64,
    pub avg_margin: f64,
    pub hint_shown_total: u64,
    pub tab_cycles_total: u64,
    pub tab_rescues_total: u64,
    pub tab_rescue_rate_pct: f64,
    pub predict_calls: u64,
    pub cache_hits: u64,
    pub cache_hit_rate_pct: f64,
    pub multipath_calls: u64,
    pub multipath_rate_pct: f64,
    pub avg_latency_ms: f64,
    pub p50_latency_ms: f64,
    pub p90_latency_ms: f64,
    pub p95_latency_ms: f64,
    pub p99_latency_ms: f64,
    pub beam_steps_total: u64,
    pub beam_steps_pruned: u64,
    pub beam_pruned_pct: f64,
    pub active_days: u64,
    pub streak_days: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceBreakdown {
    pub otoha_top1: u64,
    pub otoha_alt: u64,
    pub otoha_word: u64,
    pub user_phrase: u64,
    pub utility: u64,
    pub rime_fallback: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyPoint {
    pub day: String,
    pub chars: u64,
    pub commits: u64,
    pub cpm: f64,
    pub top1_hit_rate_pct: f64,
    pub avg_latency_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HourlyPoint {
    pub hour: u32,
    pub chars: u64,
    pub commits: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelStatsRow {
    pub model_id: String,
    pub commits: u64,
    pub chars: u64,
    pub top1_hit_rate_pct: f64,
    pub neural_assist_rate_pct: f64,
    pub avg_margin: f64,
    pub p50_latency_ms: f64,
    pub p95_latency_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchemeStatsRow {
    pub scheme: String,
    pub commits: u64,
    pub chars: u64,
    pub cpm: f64,
    pub kpm: f64,
    pub avg_code_length: f64,
    pub top1_hit_rate_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatsReport {
    pub range: String,
    pub overview: StatsOverview,
    pub sources: SourceBreakdown,
    pub latency_histogram: [u64; 12],
    pub margin_histogram: [u64; 8],
    pub length_histogram: [u64; 6],
    pub daily: Vec<DailyPoint>,
    pub hourly: Vec<HourlyPoint>,
    pub models: Vec<ModelStatsRow>,
    pub schemes: Vec<SchemeStatsRow>,
}

type PendingKey = (String, i64, String, String);

#[derive(Default)]
struct PendingPredict {
    predict_calls: i64,
    cache_hits: i64,
    multipath_calls: i64,
    latency_sum_ms: f64,
    hist: [i64; 12],
    margin_sum: f64,
    margin_samples: i64,
    margin_hist: [i64; 8],
    beam_steps_total: i64,
    beam_steps_pruned: i64,
}

struct State {
    conn: Connection,
    last_commit: Option<Instant>,
    /// 10 秒内存滑动窗口：(时刻, 字数, 击键数)，用于计算峰值爆发 CPM/KPM，永不落盘明细。
    burst_window: VecDeque<(Instant, u64, u64)>,
    wal_path: PathBuf,
    flushes_since_ckpt: u32,
}

pub struct StatsStore {
    pending: Mutex<HashMap<PendingKey, PendingPredict>>,
    state: Mutex<State>,
}

impl Drop for StatsStore {
    fn drop(&mut self) {
        self.flush_pending();
    }
}

pub fn default_stats_path() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_STATS_PATH")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    crate::config::default_data_dir().join("stats.sqlite3")
}

fn wal_path_for(db_path: &Path) -> PathBuf {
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

fn apply_pending_batch(conn: &Connection, batch: &HashMap<PendingKey, PendingPredict>) {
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

fn maybe_checkpoint_wal(state: &mut State) {
    state.flushes_since_ckpt = state.flushes_since_ckpt.saturating_add(1);
    let wal_large = fs::metadata(&state.wal_path)
        .map(|m| m.len() >= 512 * 1024)
        .unwrap_or(false);
    if wal_large || state.flushes_since_ckpt >= 32 {
        let _ = state.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        state.flushes_since_ckpt = 0;
    }
}

impl StatsStore {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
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
        Ok(Self {
            pending: Mutex::new(HashMap::new()),
            state: Mutex::new(State {
                conn,
                last_commit: None,
                burst_window: VecDeque::with_capacity(64),
                wal_path: wal_path_for(path),
                flushes_since_ckpt: 0,
            }),
        })
    }

    /// 启动后台定时刷盘线程，避免单次推理热路径直接触盘。
    pub fn spawn_periodic_flusher(store: Arc<Self>, interval: Duration) {
        let _ = thread::Builder::new()
            .name("otoha-stats-flush".into())
            .spawn(move || {
                loop {
                    thread::sleep(interval);
                    store.flush_pending();
                }
            });
    }

    /// 纯内存记录一次神经推理遥测（含延迟、置信分差与自适应剪枝步数）。
    #[allow(clippy::too_many_arguments)]
    pub fn record_predict_ext(
        &self,
        model_id: &str,
        scheme: &str,
        elapsed_ms: f64,
        cache_hit: bool,
        multipath: bool,
        top1_margin: Option<f32>,
        beam_steps_total: u64,
        beam_steps_pruned: u64,
    ) {
        let (day, hour) = local_day_hour_offset(0);
        let model = if model_id.is_empty() {
            "unknown"
        } else {
            model_id
        };
        let sch = if scheme.is_empty() {
            "full_pinyin"
        } else {
            scheme
        };
        let key = (day, hour, model.to_owned(), sch.to_owned());
        let mut pending = self.pending.lock().unwrap();
        let entry = pending.entry(key).or_default();
        entry.predict_calls += 1;
        if cache_hit {
            entry.cache_hits += 1;
        } else {
            entry.hist[latency_bucket(elapsed_ms)] += 1;
            entry.latency_sum_ms += elapsed_ms.max(0.0);
        }
        if multipath {
            entry.multipath_calls += 1;
        }
        if let Some(m) = top1_margin
            && m.is_finite()
            && m >= 0.0
        {
            let mf = m as f64;
            entry.margin_sum += mf;
            entry.margin_samples += 1;
            entry.margin_hist[margin_bucket(mf)] += 1;
        }
        entry.beam_steps_total += beam_steps_total as i64;
        entry.beam_steps_pruned += beam_steps_pruned as i64;
    }

    /// 兼容旧调用签名。
    pub fn record_predict(
        &self,
        model_id: &str,
        scheme: &str,
        elapsed_ms: f64,
        cache_hit: bool,
        multipath: bool,
    ) {
        self.record_predict_ext(model_id, scheme, elapsed_ms, cache_hit, multipath, None, 0, 0);
    }

    /// 将内存中聚合的推理增量批量刷入 SQLite。
    pub fn flush_pending(&self) {
        let batch = {
            let mut pending = self.pending.lock().unwrap();
            if pending.is_empty() {
                return;
            }
            std::mem::take(&mut *pending)
        };
        let mut g = self.state.lock().unwrap();
        let _ = g.conn.execute_batch("BEGIN IMMEDIATE;");
        apply_pending_batch(&g.conn, &batch);
        let _ = g.conn.execute_batch("COMMIT;");
        maybe_checkpoint_wal(&mut g);
    }

    /// 进程优雅退出前强制刷盘并执行一次完整的 WAL 截断检查点。
    pub fn shutdown_flush(&self) {
        self.flush_pending();
        let mut g = self.state.lock().unwrap();
        let _ = g.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        g.flushes_since_ckpt = 0;
    }

    /// 记录一次未上屏的按键中止事件（如 Esc 清空编码）。
    pub fn record_abort(&self, model_id: &str, scheme: &str, keystrokes: u64, backspaces: u64, aborts: u64) {
        if keystrokes == 0 && backspaces == 0 && aborts == 0 {
            return;
        }
        let (day, hour) = local_day_hour_offset(0);
        let model = if model_id.is_empty() {
            "unknown"
        } else {
            model_id
        };
        let sch = if scheme.is_empty() {
            "full_pinyin"
        } else {
            scheme
        };
        let mut g = self.state.lock().unwrap();
        let _ = g.conn.execute(
            "INSERT INTO hourly_stats (
               day, hour, model_id, scheme,
               keystrokes_total, backspaces_total, aborts_total
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(day, hour, model_id, scheme) DO UPDATE SET
               keystrokes_total = keystrokes_total + excluded.keystrokes_total,
               backspaces_total = backspaces_total + excluded.backspaces_total,
               aborts_total = aborts_total + excluded.aborts_total",
            params![
                day,
                hour,
                model,
                sch,
                keystrokes as i64,
                backspaces as i64,
                aborts as i64
            ],
        );
        maybe_checkpoint_wal(&mut g);
    }

    /// 记录一次完整上屏遥测事件（支持扩展击键、码长、退格与轮换漏斗统计）。
    pub fn record_commit_event(&self, model_id: &str, ev: &CommitStatsEvent) {
        if ev.chars == 0 {
            return;
        }
        let (day, hour) = local_day_hour_offset(0);
        let model = if model_id.is_empty() {
            "unknown"
        } else {
            model_id
        };
        let sch = if ev.input_scheme.is_empty() {
            "full_pinyin"
        } else {
            ev.input_scheme.as_str()
        };
        let (h_top1, h_alt, h_word, h_user, h_util, h_fall) = match ev.source.as_str() {
            "otoha" | "otoha_partial" => (1i64, 0, 0, 0, 0, 0),
            "otoha_alt" => (0, 1, 0, 0, 0, 0),
            "otoha_word" => (0, 0, 1, 0, 0, 0),
            "otoha_user" => (0, 0, 0, 1, 0, 0),
            "otoha_tool" | "otoha_emoji" => (0, 0, 0, 0, 1, 0),
            _ => (0, 0, 0, 0, 0, 1),
        };
        // 若前端未上报击键数，按音节数保底估算，确保老客户端仍可展示合理码长。
        let keystrokes = if ev.keystrokes > 0 {
            ev.keystrokes
        } else {
            ev.syllables.saturating_mul(2).max(ev.chars)
        };
        let mut len_buckets = [0i64; 6];
        len_buckets[length_bucket(ev.chars)] = 1;

        let batch = {
            let mut pending = self.pending.lock().unwrap();
            std::mem::take(&mut *pending)
        };
        let mut g = self.state.lock().unwrap();
        let now = Instant::now();
        let active_ms = match g.last_commit {
            Some(prev) if now.duration_since(prev).as_millis() <= 5_000 => {
                (now.duration_since(prev).as_millis() as i64).clamp(120, 5_000)
            }
            _ => ((ev.chars as i64) * 260).clamp(250, 3_000),
        };
        g.last_commit = Some(now);

        // 更新内存 10 秒滑窗以计算短时峰值爆发速度（CPM / KPM）。
        while let Some(&(ts, _, _)) = g.burst_window.front() {
            if now.duration_since(ts) > Duration::from_secs(10) {
                g.burst_window.pop_front();
            } else {
                break;
            }
        }
        g.burst_window.push_back((now, ev.chars, keystrokes));
        let (peak_cpm_x10, peak_kpm_x10) = if g.burst_window.len() >= 2 {
            let span_s = now
                .duration_since(g.burst_window.front().unwrap().0)
                .as_secs_f64()
                .max(3.0);
            let sum_c: u64 = g.burst_window.iter().map(|x| x.1).sum();
            let sum_k: u64 = g.burst_window.iter().map(|x| x.2).sum();
            (
                ((sum_c as f64 / span_s) * 600.0).round().clamp(0.0, 6000.0) as i64,
                ((sum_k as f64 / span_s) * 600.0).round().clamp(0.0, 20000.0) as i64,
            )
        } else {
            let span_s = (active_ms as f64 / 1000.0).max(1.0);
            (
                ((ev.chars as f64 / span_s) * 600.0).round().clamp(0.0, 6000.0) as i64,
                ((keystrokes as f64 / span_s) * 600.0)
                    .round()
                    .clamp(0.0, 20000.0) as i64,
            )
        };

        let _ = g.conn.execute_batch("BEGIN IMMEDIATE;");
        apply_pending_batch(&g.conn, &batch);
        let _ = g.conn.execute(
            "INSERT INTO hourly_stats (
               day, hour, model_id, scheme,
               commits_total, chars_total, syllables_total, active_ms,
               hits_otoha_top1, hits_otoha_alt, hits_otoha_word, hits_rime_fallback,
               hits_user_phrase, hits_utility,
               keystrokes_total, backspaces_total, aborts_total, punct_commits_total,
               peak_cpm_x10, peak_kpm_x10,
               hint_shown_total, tab_cycles_total, tab_rescues_total,
               len_b0, len_b1, len_b2, len_b3, len_b4, len_b5
             ) VALUES (
               ?1, ?2, ?3, ?4, 1, ?5, ?6, ?7,
               ?8, ?9, ?10, ?11, ?12, ?13,
               ?14, ?15, ?16, ?17, ?18, ?19,
               ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28
             )
             ON CONFLICT(day, hour, model_id, scheme) DO UPDATE SET
               commits_total = commits_total + 1,
               chars_total = chars_total + excluded.chars_total,
               syllables_total = syllables_total + excluded.syllables_total,
               active_ms = active_ms + excluded.active_ms,
               hits_otoha_top1 = hits_otoha_top1 + excluded.hits_otoha_top1,
               hits_otoha_alt = hits_otoha_alt + excluded.hits_otoha_alt,
               hits_otoha_word = hits_otoha_word + excluded.hits_otoha_word,
               hits_rime_fallback = hits_rime_fallback + excluded.hits_rime_fallback,
               hits_user_phrase = hits_user_phrase + excluded.hits_user_phrase,
               hits_utility = hits_utility + excluded.hits_utility,
               keystrokes_total = keystrokes_total + excluded.keystrokes_total,
               backspaces_total = backspaces_total + excluded.backspaces_total,
               aborts_total = aborts_total + excluded.aborts_total,
               punct_commits_total = punct_commits_total + excluded.punct_commits_total,
               peak_cpm_x10 = MAX(peak_cpm_x10, excluded.peak_cpm_x10),
               peak_kpm_x10 = MAX(peak_kpm_x10, excluded.peak_kpm_x10),
               hint_shown_total = hint_shown_total + excluded.hint_shown_total,
               tab_cycles_total = tab_cycles_total + excluded.tab_cycles_total,
               tab_rescues_total = tab_rescues_total + excluded.tab_rescues_total,
               len_b0 = len_b0 + excluded.len_b0,
               len_b1 = len_b1 + excluded.len_b1,
               len_b2 = len_b2 + excluded.len_b2,
               len_b3 = len_b3 + excluded.len_b3,
               len_b4 = len_b4 + excluded.len_b4,
               len_b5 = len_b5 + excluded.len_b5",
            params![
                day,
                hour,
                model,
                sch,
                ev.chars as i64,
                ev.syllables as i64,
                active_ms,
                h_top1,
                h_alt,
                h_word,
                h_fall,
                h_user,
                h_util,
                keystrokes as i64,
                ev.backspaces as i64,
                ev.aborts as i64,
                if ev.punct_auto_commit { 1i64 } else { 0i64 },
                peak_cpm_x10,
                peak_kpm_x10,
                if ev.hint_shown { 1i64 } else { 0i64 },
                ev.tab_cycles as i64,
                if ev.tab_rescued { 1i64 } else { 0i64 },
                len_buckets[0],
                len_buckets[1],
                len_buckets[2],
                len_buckets[3],
                len_buckets[4],
                len_buckets[5],
            ],
        );
        let _ = g.conn.execute_batch("COMMIT;");
        maybe_checkpoint_wal(&mut g);
    }

    /// 兼容旧调用签名（单元测试用）。
    pub fn record_commit(
        &self,
        model_id: &str,
        scheme: &str,
        chars: u64,
        syllables: u64,
        source: &str,
        candidate_index: usize,
    ) {
        self.record_commit_event(
            model_id,
            &CommitStatsEvent {
                session: 0,
                chars,
                syllables,
                source: source.to_owned(),
                candidate_index,
                input_scheme: scheme.to_owned(),
                app: None,
                keystrokes: 0,
                backspaces: 0,
                aborts: 0,
                punct_auto_commit: false,
                tab_cycles: 0,
                tab_rescued: false,
                hint_shown: false,
            },
        );
    }

    pub fn reset_all(&self) -> Result<()> {
        self.pending.lock().unwrap().clear();
        let mut g = self.state.lock().unwrap();
        g.last_commit = None;
        g.burst_window.clear();
        g.conn.execute("DELETE FROM hourly_stats", [])?;
        let _ = g.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        g.flushes_since_ckpt = 0;
        Ok(())
    }

    /// 按时间窗口查询完整 v2 聚合报表。
    pub fn query_report(&self, range: &str) -> Result<StatsReport> {
        self.flush_pending();
        let (min_day, norm_range) = match range {
            "today" => (local_day_hour_offset(0).0, "today"),
            "7d" => (local_day_hour_offset(6).0, "7d"),
            "30d" => (local_day_hour_offset(29).0, "30d"),
            _ => ("0000-01-01".to_owned(), "all"),
        };
        let g = self.state.lock().unwrap();

        let (
            commits_total,
            chars_total,
            syllables_total,
            active_ms,
            h_top1,
            h_alt,
            h_word,
            h_rime,
            h_user,
            h_util,
            predict_calls,
            cache_hits,
            multipath_calls,
            latency_sum_ms,
            keystrokes_total,
            backspaces_total,
            aborts_total,
            punct_commits_total,
            peak_cpm_x10,
            peak_kpm_x10,
            margin_sum,
            margin_samples,
            hint_shown_total,
            tab_cycles_total,
            tab_rescues_total,
            beam_steps_total,
            beam_steps_pruned,
            lat_hist,
            margin_hist,
            len_hist,
        ) = g.conn.query_row(
            "SELECT
               COALESCE(SUM(commits_total),0),
               COALESCE(SUM(chars_total),0),
               COALESCE(SUM(syllables_total),0),
               COALESCE(SUM(active_ms),0),
               COALESCE(SUM(hits_otoha_top1),0),
               COALESCE(SUM(hits_otoha_alt),0),
               COALESCE(SUM(hits_otoha_word),0),
               COALESCE(SUM(hits_rime_fallback),0),
               COALESCE(SUM(hits_user_phrase),0),
               COALESCE(SUM(hits_utility),0),
               COALESCE(SUM(predict_calls),0),
               COALESCE(SUM(cache_hits),0),
               COALESCE(SUM(multipath_calls),0),
               COALESCE(SUM(latency_sum_ms),0.0),
               COALESCE(SUM(keystrokes_total),0),
               COALESCE(SUM(backspaces_total),0),
               COALESCE(SUM(aborts_total),0),
               COALESCE(SUM(punct_commits_total),0),
               COALESCE(MAX(peak_cpm_x10),0),
               COALESCE(MAX(peak_kpm_x10),0),
               COALESCE(SUM(margin_sum),0.0),
               COALESCE(SUM(margin_samples),0),
               COALESCE(SUM(hint_shown_total),0),
               COALESCE(SUM(tab_cycles_total),0),
               COALESCE(SUM(tab_rescues_total),0),
               COALESCE(SUM(beam_steps_total),0),
               COALESCE(SUM(beam_steps_pruned),0),
               COALESCE(SUM(lat_b0),0), COALESCE(SUM(lat_b1),0), COALESCE(SUM(lat_b2),0),
               COALESCE(SUM(lat_b3),0), COALESCE(SUM(lat_b4),0), COALESCE(SUM(lat_b5),0),
               COALESCE(SUM(lat_b6),0), COALESCE(SUM(lat_b7),0), COALESCE(SUM(lat_b8),0),
               COALESCE(SUM(lat_b9),0), COALESCE(SUM(lat_b10),0), COALESCE(SUM(lat_b11),0),
               COALESCE(SUM(margin_b0),0), COALESCE(SUM(margin_b1),0), COALESCE(SUM(margin_b2),0),
               COALESCE(SUM(margin_b3),0), COALESCE(SUM(margin_b4),0), COALESCE(SUM(margin_b5),0),
               COALESCE(SUM(margin_b6),0), COALESCE(SUM(margin_b7),0),
               COALESCE(SUM(len_b0),0), COALESCE(SUM(len_b1),0), COALESCE(SUM(len_b2),0),
               COALESCE(SUM(len_b3),0), COALESCE(SUM(len_b4),0), COALESCE(SUM(len_b5),0)
             FROM hourly_stats WHERE day >= ?1",
            params![min_day],
            |r| {
                let mut lh = [0u64; 12];
                for i in 0..12 {
                    lh[i] = r.get::<_, i64>(27 + i)? as u64;
                }
                let mut mh = [0u64; 8];
                for i in 0..8 {
                    mh[i] = r.get::<_, i64>(39 + i)? as u64;
                }
                let mut lenh = [0u64; 6];
                for i in 0..6 {
                    lenh[i] = r.get::<_, i64>(47 + i)? as u64;
                }
                Ok((
                    r.get::<_, i64>(0)? as u64,
                    r.get::<_, i64>(1)? as u64,
                    r.get::<_, i64>(2)? as u64,
                    r.get::<_, i64>(3)? as u64,
                    r.get::<_, i64>(4)? as u64,
                    r.get::<_, i64>(5)? as u64,
                    r.get::<_, i64>(6)? as u64,
                    r.get::<_, i64>(7)? as u64,
                    r.get::<_, i64>(8)? as u64,
                    r.get::<_, i64>(9)? as u64,
                    r.get::<_, i64>(10)? as u64,
                    r.get::<_, i64>(11)? as u64,
                    r.get::<_, i64>(12)? as u64,
                    r.get::<_, f64>(13)?,
                    r.get::<_, i64>(14)? as u64,
                    r.get::<_, i64>(15)? as u64,
                    r.get::<_, i64>(16)? as u64,
                    r.get::<_, i64>(17)? as u64,
                    r.get::<_, i64>(18)? as u64,
                    r.get::<_, i64>(19)? as u64,
                    r.get::<_, f64>(20)?,
                    r.get::<_, i64>(21)? as u64,
                    r.get::<_, i64>(22)? as u64,
                    r.get::<_, i64>(23)? as u64,
                    r.get::<_, i64>(24)? as u64,
                    r.get::<_, i64>(25)? as u64,
                    r.get::<_, i64>(26)? as u64,
                    lh,
                    mh,
                    lenh,
                ))
            },
        )?;

        // 计算全局活跃天数与截至今日（或昨日）的连续打字天数
        let mut day_stmt = g.conn.prepare(
            "SELECT DISTINCT day FROM hourly_stats WHERE chars_total > 0 ORDER BY day DESC",
        )?;
        let active_day_set: HashSet<String> = day_stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .filter_map(|r| r.ok())
            .collect();
        let active_days = active_day_set.len() as u64;
        let mut streak_days = 0u64;
        let start_offset = if active_day_set.contains(&local_day_hour_offset(0).0) {
            0i64
        } else {
            1i64
        };
        for off in start_offset..3650 {
            if active_day_set.contains(&local_day_hour_offset(off).0) {
                streak_days += 1;
            } else {
                break;
            }
        }

        let pct = |a: u64, b: u64| -> f64 {
            if b == 0 {
                0.0
            } else {
                ((a as f64 / b as f64) * 10_000.0).round() / 100.0
            }
        };
        let active_seconds = (active_ms as f64) / 1000.0;
        let cpm = if active_seconds > 0.1 {
            ((chars_total as f64 / active_seconds) * 600.0).round() / 10.0
        } else {
            0.0
        };
        let kpm = if active_seconds > 0.1 {
            ((keystrokes_total as f64 / active_seconds) * 600.0).round() / 10.0
        } else {
            0.0
        };
        let avg_code_length = if chars_total > 0 {
            ((keystrokes_total as f64 / chars_total as f64) * 100.0).round() / 100.0
        } else {
            0.0
        };
        let non_cache_calls = predict_calls.saturating_sub(cache_hits);
        let avg_latency_ms = if non_cache_calls > 0 {
            ((latency_sum_ms / non_cache_calls as f64) * 100.0).round() / 100.0
        } else {
            0.0
        };
        let avg_margin = if margin_samples > 0 {
            ((margin_sum / margin_samples as f64) * 100.0).round() / 100.0
        } else {
            0.0
        };

        let overview = StatsOverview {
            commits_total,
            chars_total,
            syllables_total,
            keystrokes_total,
            backspaces_total,
            aborts_total,
            punct_commits_total,
            active_seconds: (active_seconds * 10.0).round() / 10.0,
            cpm,
            kpm,
            peak_cpm: (peak_cpm_x10 as f64) / 10.0,
            peak_kpm: (peak_kpm_x10 as f64) / 10.0,
            avg_code_length,
            backspace_rate_pct: pct(backspaces_total, keystrokes_total.max(1)),
            abort_rate_pct: pct(aborts_total, commits_total + aborts_total),
            punct_commit_rate_pct: pct(punct_commits_total, commits_total),
            top1_hit_rate_pct: pct(h_top1, commits_total),
            neural_assist_rate_pct: pct(h_top1 + h_alt + h_word, commits_total),
            avg_margin,
            hint_shown_total,
            tab_cycles_total,
            tab_rescues_total,
            tab_rescue_rate_pct: pct(tab_rescues_total, tab_cycles_total),
            predict_calls,
            cache_hits,
            cache_hit_rate_pct: pct(cache_hits, predict_calls),
            multipath_calls,
            multipath_rate_pct: pct(multipath_calls, predict_calls),
            avg_latency_ms,
            p50_latency_ms: percentile_from_hist(&lat_hist, 0.50),
            p90_latency_ms: percentile_from_hist(&lat_hist, 0.90),
            p95_latency_ms: percentile_from_hist(&lat_hist, 0.95),
            p99_latency_ms: percentile_from_hist(&lat_hist, 0.99),
            beam_steps_total,
            beam_steps_pruned,
            beam_pruned_pct: pct(beam_steps_pruned, beam_steps_total),
            active_days,
            streak_days,
        };

        let sources = SourceBreakdown {
            otoha_top1: h_top1,
            otoha_alt: h_alt,
            otoha_word: h_word,
            user_phrase: h_user,
            utility: h_util,
            rime_fallback: h_rime,
        };

        // 按天趋势
        let mut daily = Vec::new();
        let mut stmt = g.conn.prepare(
            "SELECT day, SUM(chars_total), SUM(commits_total), SUM(active_ms),
                    SUM(hits_otoha_top1), SUM(predict_calls), SUM(cache_hits), SUM(latency_sum_ms)
             FROM hourly_stats WHERE day >= ?1
             GROUP BY day ORDER BY day ASC",
        )?;
        let rows = stmt.query_map(params![min_day], |r| {
            let day: String = r.get(0)?;
            let chars = r.get::<_, i64>(1)? as u64;
            let commits = r.get::<_, i64>(2)? as u64;
            let act_ms = r.get::<_, i64>(3)? as u64;
            let top1 = r.get::<_, i64>(4)? as u64;
            let pcalls = r.get::<_, i64>(5)? as u64;
            let chits = r.get::<_, i64>(6)? as u64;
            let lsum = r.get::<_, f64>(7)?;
            let nc = pcalls.saturating_sub(chits);
            let day_cpm = if act_ms > 100 {
                ((chars as f64 / (act_ms as f64 / 1000.0)) * 600.0).round() / 10.0
            } else {
                0.0
            };
            Ok(DailyPoint {
                day,
                chars,
                commits,
                cpm: day_cpm,
                top1_hit_rate_pct: pct(top1, commits),
                avg_latency_ms: if nc > 0 {
                    ((lsum / nc as f64) * 100.0).round() / 100.0
                } else {
                    0.0
                },
            })
        })?;
        for row in rows {
            daily.push(row?);
        }

        // 24 小时活跃分布
        let mut hourly_map = [(0u64, 0u64); 24];
        let mut hstmt = g.conn.prepare(
            "SELECT hour, SUM(chars_total), SUM(commits_total)
             FROM hourly_stats WHERE day >= ?1 GROUP BY hour",
        )?;
        let hrows = hstmt.query_map(params![min_day], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)? as u64,
                r.get::<_, i64>(2)? as u64,
            ))
        })?;
        for row in hrows {
            let (hr, c, m) = row?;
            if (0..24).contains(&hr) {
                hourly_map[hr as usize] = (c, m);
            }
        }
        let hourly = (0..24)
            .map(|h| HourlyPoint {
                hour: h as u32,
                chars: hourly_map[h].0,
                commits: hourly_map[h].1,
            })
            .collect();

        // 模型包个人实测横评
        let mut models = Vec::new();
        let mut mstmt = g.conn.prepare(
            "SELECT model_id, SUM(commits_total), SUM(chars_total),
                    SUM(hits_otoha_top1), SUM(hits_otoha_alt), SUM(hits_otoha_word),
                    SUM(margin_sum), SUM(margin_samples),
                    SUM(lat_b0), SUM(lat_b1), SUM(lat_b2), SUM(lat_b3), SUM(lat_b4), SUM(lat_b5),
                    SUM(lat_b6), SUM(lat_b7), SUM(lat_b8), SUM(lat_b9), SUM(lat_b10), SUM(lat_b11)
             FROM hourly_stats WHERE day >= ?1
             GROUP BY model_id ORDER BY SUM(chars_total) DESC, SUM(predict_calls) DESC",
        )?;
        let mrows = mstmt.query_map(params![min_day], |r| {
            let model_id: String = r.get(0)?;
            let commits = r.get::<_, i64>(1)? as u64;
            let chars = r.get::<_, i64>(2)? as u64;
            let t1 = r.get::<_, i64>(3)? as u64;
            let alt = r.get::<_, i64>(4)? as u64;
            let word = r.get::<_, i64>(5)? as u64;
            let msum = r.get::<_, f64>(6)?;
            let mcnt = r.get::<_, i64>(7)? as u64;
            let mut mh = [0u64; 12];
            for i in 0..12 {
                mh[i] = r.get::<_, i64>(8 + i)? as u64;
            }
            Ok(ModelStatsRow {
                model_id,
                commits,
                chars,
                top1_hit_rate_pct: pct(t1, commits),
                neural_assist_rate_pct: pct(t1 + alt + word, commits),
                avg_margin: if mcnt > 0 {
                    ((msum / mcnt as f64) * 100.0).round() / 100.0
                } else {
                    0.0
                },
                p50_latency_ms: percentile_from_hist(&mh, 0.50),
                p95_latency_ms: percentile_from_hist(&mh, 0.95),
            })
        })?;
        for row in mrows {
            models.push(row?);
        }

        // 输入方案（全拼 vs 各双拼）个人效率对比
        let mut schemes = Vec::new();
        let mut sstmt = g.conn.prepare(
            "SELECT scheme, SUM(commits_total), SUM(chars_total), SUM(keystrokes_total),
                    SUM(active_ms), SUM(hits_otoha_top1)
             FROM hourly_stats WHERE day >= ?1 AND commits_total > 0
             GROUP BY scheme ORDER BY SUM(chars_total) DESC",
        )?;
        let srows = sstmt.query_map(params![min_day], |r| {
            let scheme: String = r.get(0)?;
            let commits = r.get::<_, i64>(1)? as u64;
            let chars = r.get::<_, i64>(2)? as u64;
            let keys = r.get::<_, i64>(3)? as u64;
            let act_ms = r.get::<_, i64>(4)? as u64;
            let t1 = r.get::<_, i64>(5)? as u64;
            let act_s = (act_ms as f64) / 1000.0;
            Ok(SchemeStatsRow {
                scheme,
                commits,
                chars,
                cpm: if act_s > 0.1 {
                    ((chars as f64 / act_s) * 600.0).round() / 10.0
                } else {
                    0.0
                },
                kpm: if act_s > 0.1 {
                    ((keys as f64 / act_s) * 600.0).round() / 10.0
                } else {
                    0.0
                },
                avg_code_length: if chars > 0 {
                    ((keys as f64 / chars as f64) * 100.0).round() / 100.0
                } else {
                    0.0
                },
                top1_hit_rate_pct: pct(t1, commits),
            })
        })?;
        for row in srows {
            schemes.push(row?);
        }

        Ok(StatsReport {
            range: norm_range.to_owned(),
            overview,
            sources,
            latency_histogram: lat_hist,
            margin_histogram: margin_hist,
            length_histogram: len_hist,
            daily,
            hourly,
            models,
            schemes,
        })
    }

    /// 导出严格脱敏的纯数值统计报表（支持 JSON 或 CSV）。
    pub fn export_report(&self, range: &str, format: &str) -> Result<String> {
        let rep = self.query_report(range)?;
        if format.eq_ignore_ascii_case("csv") {
            let mut csv = String::from("day,chars,commits,cpm,top1_hit_rate_pct,avg_latency_ms\n");
            for d in &rep.daily {
                csv.push_str(&format!(
                    "{},{},{},{:.1},{:.2},{:.2}\n",
                    d.day, d.chars, d.commits, d.cpm, d.top1_hit_rate_pct, d.avg_latency_ms
                ));
            }
            Ok(csv)
        } else {
            Ok(serde_json::to_string_pretty(&rep)?)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_v2_stats_without_storing_plaintext() {
        let dir = std::env::temp_dir().join(format!("otoha-stats-v2-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("stats.sqlite3");
        let store = StatsStore::open(&db).unwrap();
        store.record_predict_ext("m-v2", "flypy", 4.5, false, true, Some(0.85), 25, 10);
        store.record_predict_ext("m-v2", "flypy", 0.2, true, false, Some(3.2), 0, 0);
        store.record_commit_event(
            "m-v2",
            &CommitStatsEvent {
                session: 1,
                chars: 6,
                syllables: 6,
                source: "otoha".into(),
                candidate_index: 0,
                input_scheme: "flypy".into(),
                app: None,
                keystrokes: 13,
                backspaces: 1,
                aborts: 0,
                punct_auto_commit: true,
                tab_cycles: 1,
                tab_rescued: false,
                hint_shown: true,
            },
        );
        store.record_commit_event(
            "m-v2",
            &CommitStatsEvent {
                session: 1,
                chars: 4,
                syllables: 4,
                source: "otoha_alt".into(),
                candidate_index: 0,
                input_scheme: "full_pinyin".into(),
                app: None,
                keystrokes: 14,
                backspaces: 0,
                aborts: 0,
                punct_auto_commit: false,
                tab_cycles: 1,
                tab_rescued: true,
                hint_shown: true,
            },
        );
        let rep = store.query_report("today").unwrap();
        assert_eq!(rep.overview.commits_total, 2);
        assert_eq!(rep.overview.chars_total, 10);
        assert_eq!(rep.overview.keystrokes_total, 27);
        assert_eq!(rep.overview.punct_commits_total, 1);
        assert_eq!(rep.overview.tab_rescues_total, 1);
        assert!((rep.overview.beam_pruned_pct - 40.0).abs() < 0.01);
        assert_eq!(rep.schemes.len(), 2);
        assert!(rep.margin_histogram[2] >= 1); // 0.85 落在 [0.5, 1.0)
        assert!(rep.length_histogram[3] >= 2); // 6字与4字落在 4-6字桶

        let csv = store.export_report("today", "csv").unwrap();
        assert!(csv.contains("day,chars,commits,cpm"));

        store.reset_all().unwrap();
        assert_eq!(store.query_report("all").unwrap().overview.commits_total, 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
