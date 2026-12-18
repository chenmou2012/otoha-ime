//! 基于 SQLite WAL 的零明文隐私安全本地统计引擎（v2）。
//!
//! 许可证：GPL-3.0-or-later
//! 隐私红线：绝不落盘任何汉字、拼音、原始按键字符或应用正文；仅按
//! `(day, hour, model_id, scheme)` 聚合纯数值计数、分位桶与统计摘要。

mod db;
mod report;

pub use report::{
    DailyPoint, HourlyPoint, ModelStatsRow, SchemeStatsRow, SourceBreakdown, StatsOverview,
    StatsReport,
};

use otoha_protocol::messages::CommitStatsEvent;
use anyhow::Result;
use chrono::{Datelike, Duration as ChronoDuration, Local, Timelike};
use db::{PendingKey, PendingPredict, State, apply_pending_batch, init_connection, maybe_checkpoint_wal, wal_path_for};
use rusqlite::{TransactionBehavior, params};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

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


fn merge_pending_batch(
    dst: &mut HashMap<PendingKey, PendingPredict>,
    batch: HashMap<PendingKey, PendingPredict>,
) {
    for (k, v) in batch {
        let entry = dst.entry(k).or_default();
        entry.predict_calls = entry.predict_calls.saturating_add(v.predict_calls);
        entry.cache_hits = entry.cache_hits.saturating_add(v.cache_hits);
        entry.multipath_calls = entry.multipath_calls.saturating_add(v.multipath_calls);
        entry.latency_sum_ms += v.latency_sum_ms;
        for (d, s) in entry.hist.iter_mut().zip(v.hist.iter()) {
            *d = d.saturating_add(*s);
        }
        entry.margin_sum += v.margin_sum;
        entry.margin_samples = entry.margin_samples.saturating_add(v.margin_samples);
        for (d, s) in entry.margin_hist.iter_mut().zip(v.margin_hist.iter()) {
            *d = d.saturating_add(*s);
        }
        entry.beam_steps_total = entry.beam_steps_total.saturating_add(v.beam_steps_total);
        entry.beam_steps_pruned = entry.beam_steps_pruned.saturating_add(v.beam_steps_pruned);
    }
}

pub(super) fn local_day_hour_offset(days_ago: i64) -> (String, i64) {
    let dt = Local::now() - ChronoDuration::days(days_ago);
    let day = format!("{:04}-{:02}-{:02}", dt.year(), dt.month(), dt.day());
    (day, dt.hour() as i64)
}

/// 线程安全的零明文本地统计存储句柄。
pub struct StatsStore {
    pending: Mutex<HashMap<PendingKey, PendingPredict>>,
    state: Mutex<State>,
}

impl Drop for StatsStore {
    fn drop(&mut self) {
        self.shutdown_flush();
    }
}

/// 默认零明文统计 SQLite 路径（`~/.local/share/otoha/stats.sqlite3` 或 `%LOCALAPPDATA%\Otoha\stats.sqlite3`）。
pub fn default_stats_path() -> PathBuf {
    if let Ok(p) = std::env::var("OTOHA_STATS_PATH")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    crate::paths::default_data_dir().join("stats.sqlite3")
}

impl StatsStore {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = init_connection(path)?;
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
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let entry = pending.entry(key).or_default();
        entry.predict_calls += 1;
        if cache_hit {
            entry.cache_hits += 1;
        } else {
            let safe_ms = if elapsed_ms.is_finite() {
                elapsed_ms.clamp(0.0, 60_000.0)
            } else {
                0.0
            };
            entry.hist[latency_bucket(safe_ms)] += 1;
            entry.latency_sum_ms += safe_ms;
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

    /// 简化推理统计写入（无需分差与剪枝指标时使用）。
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

    /// 将内存中聚合的推理增量批量刷入 SQLite（事务失败时将增量并回待刷缓冲区，避免丢失）。
    pub fn flush_pending(&self) {
        let batch = {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if pending.is_empty() {
                return;
            }
            std::mem::take(&mut *pending)
        };
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let committed = match g
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(tx) => {
                apply_pending_batch(&tx, &batch);
                tx.commit().is_ok()
            }
            Err(_) => false,
        };
        if !committed {
            drop(g);
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            merge_pending_batch(&mut pending, batch);
            return;
        }
        maybe_checkpoint_wal(&mut g);
    }

    /// 进程优雅退出前强制刷盘并执行一次完整的 WAL 截断检查点。
    pub fn shutdown_flush(&self) {
        self.flush_pending();
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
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
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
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
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *pending)
        };
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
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

        let committed = match g
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
        {
            Ok(tx) => {
                apply_pending_batch(&tx, &batch);
                let _ = tx.execute(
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
                tx.commit().is_ok()
            }
            Err(_) => false,
        };
        if !committed && !batch.is_empty() {
            drop(g);
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            merge_pending_batch(&mut pending, batch);
            return;
        }
        maybe_checkpoint_wal(&mut g);
    }

    /// 简化上屏统计写入（供单元测试构造最小事件）。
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
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        g.last_commit = None;
        g.burst_window.clear();
        g.conn.execute("DELETE FROM hourly_stats", [])?;
        let _ = g.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        g.flushes_since_ckpt = 0;
        Ok(())
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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

    #[cfg(unix)]
    #[test]
    fn symlinked_parent_dir_succeeds_but_leaf_symlink_fails() {
        use std::os::unix::fs::symlink;
        use std::time::{SystemTime, UNIX_EPOCH};

        let base = std::env::temp_dir().join(format!(
            "otoha_stats_symlink_{}_{}",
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

        // 祖先目录为符号链接时应正常建库与查询（兼容软链 $HOME 或 /tmp）
        let via_link_db = link_home.join("otoha").join("stats.sqlite3");
        let store = StatsStore::open(&via_link_db).expect("祖先目录为符号链接时应允许打开统计库");
        assert_eq!(store.query_report("all").unwrap().overview.commits_total, 0);
        drop(store);

        // 末级数据库文件本身为符号链接时必须拒绝打开
        let leaf_link = link_home.join("otoha").join("evil.sqlite3");
        symlink(real_dir.join("stats.sqlite3"), &leaf_link).unwrap();
        assert!(
            StatsStore::open(&leaf_link).is_err(),
            "末级符号链接统计库文件必须被拒绝"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn non_finite_latency_does_not_poison_stats_report() {
        let dir = std::env::temp_dir().join(format!("otoha_stats_nan_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let store = StatsStore::open(&dir.join("stats.sqlite3")).unwrap();

        store.record_predict_ext("m-v2", "full_pinyin", f64::NAN, false, false, Some(f32::INFINITY), 0, 0);
        store.record_predict_ext("m-v2", "full_pinyin", f64::INFINITY, false, false, Some(f32::NAN), 0, 0);
        store.record_predict_ext("m-v2", "full_pinyin", -5.0, false, false, None, 0, 0);
        store.record_predict_ext("m-v2", "full_pinyin", 12.0, false, false, Some(1.5), 0, 0);
        store.flush_pending();

        let rep = store.query_report("today").unwrap();
        assert!(rep.overview.avg_latency_ms.is_finite());
        assert!(rep.overview.avg_latency_ms >= 0.0);
        assert!(rep.overview.avg_margin.is_finite());
        assert!((rep.overview.avg_margin - 1.5).abs() < 1e-6);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn negative_sqlite_aggregates_clamp_to_zero_without_wraparound() {
        let dir = std::env::temp_dir().join(format!(
            "otoha_stats_neg_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("stats.sqlite3");
        let store = StatsStore::open(&db).unwrap();
        {
            let g = store.state.lock().unwrap_or_else(|e| e.into_inner());
            let (day, hour) = local_day_hour_offset(0);
            g.conn
                .execute(
                    "INSERT INTO hourly_stats (day, hour, model_id, scheme, commits_total, chars_total, keystrokes_total, aborts_total)
                     VALUES (?1, ?2, 'm-neg', 'full_pinyin', -5, -10, -20, -1)",
                    params![day, hour],
                )
                .unwrap();
        }
        let rep = store.query_report("today").unwrap();
        assert_eq!(rep.overview.commits_total, 0);
        assert_eq!(rep.overview.chars_total, 0);
        assert_eq!(rep.overview.keystrokes_total, 0);
        assert_eq!(rep.overview.aborts_total, 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
