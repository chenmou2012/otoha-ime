//! 零明文统计报表聚合查询与 JSON / CSV 导出。
//!
//! 许可证：GPL-3.0-or-later

use super::{StatsStore, local_day_hour_offset, percentile_from_hist};
use anyhow::Result;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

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


#[inline]
fn nonneg_u64(v: i64) -> u64 {
    v.max(0) as u64
}

impl StatsStore {
    pub fn query_report(&self, range: &str) -> Result<StatsReport> {
        self.flush_pending();
        let (min_day, norm_range) = match range {
            "today" => (local_day_hour_offset(0).0, "today"),
            "7d" => (local_day_hour_offset(6).0, "7d"),
            "30d" => (local_day_hour_offset(29).0, "30d"),
            _ => ("0000-01-01".to_owned(), "all"),
        };
        let g = self.state.lock().unwrap_or_else(|e| e.into_inner());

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
                for (i, slot) in lh.iter_mut().enumerate() {
                    *slot = nonneg_u64(r.get::<_, i64>(27 + i)?);
                }
                let mut mh = [0u64; 8];
                for (i, slot) in mh.iter_mut().enumerate() {
                    *slot = nonneg_u64(r.get::<_, i64>(39 + i)?);
                }
                let mut lenh = [0u64; 6];
                for (i, slot) in lenh.iter_mut().enumerate() {
                    *slot = nonneg_u64(r.get::<_, i64>(47 + i)?);
                }
                Ok((
                    nonneg_u64(r.get::<_, i64>(0)?),
                    nonneg_u64(r.get::<_, i64>(1)?),
                    nonneg_u64(r.get::<_, i64>(2)?),
                    nonneg_u64(r.get::<_, i64>(3)?),
                    nonneg_u64(r.get::<_, i64>(4)?),
                    nonneg_u64(r.get::<_, i64>(5)?),
                    nonneg_u64(r.get::<_, i64>(6)?),
                    nonneg_u64(r.get::<_, i64>(7)?),
                    nonneg_u64(r.get::<_, i64>(8)?),
                    nonneg_u64(r.get::<_, i64>(9)?),
                    nonneg_u64(r.get::<_, i64>(10)?),
                    nonneg_u64(r.get::<_, i64>(11)?),
                    nonneg_u64(r.get::<_, i64>(12)?),
                    r.get::<_, f64>(13)?,
                    nonneg_u64(r.get::<_, i64>(14)?),
                    nonneg_u64(r.get::<_, i64>(15)?),
                    nonneg_u64(r.get::<_, i64>(16)?),
                    nonneg_u64(r.get::<_, i64>(17)?),
                    nonneg_u64(r.get::<_, i64>(18)?),
                    nonneg_u64(r.get::<_, i64>(19)?),
                    r.get::<_, f64>(20)?,
                    nonneg_u64(r.get::<_, i64>(21)?),
                    nonneg_u64(r.get::<_, i64>(22)?),
                    nonneg_u64(r.get::<_, i64>(23)?),
                    nonneg_u64(r.get::<_, i64>(24)?),
                    nonneg_u64(r.get::<_, i64>(25)?),
                    nonneg_u64(r.get::<_, i64>(26)?),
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
        let avg_latency_ms = if non_cache_calls > 0 && latency_sum_ms.is_finite() {
            ((latency_sum_ms.max(0.0) / non_cache_calls as f64) * 100.0).round() / 100.0
        } else {
            0.0
        };
        let avg_margin = if margin_samples > 0 && margin_sum.is_finite() {
            ((margin_sum.max(0.0) / margin_samples as f64) * 100.0).round() / 100.0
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
            abort_rate_pct: pct(aborts_total, commits_total.saturating_add(aborts_total)),
            punct_commit_rate_pct: pct(punct_commits_total, commits_total),
            top1_hit_rate_pct: pct(h_top1, commits_total),
            neural_assist_rate_pct: pct(
                h_top1.saturating_add(h_alt).saturating_add(h_word),
                commits_total,
            ),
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
            let chars = nonneg_u64(r.get::<_, i64>(1)?);
            let commits = nonneg_u64(r.get::<_, i64>(2)?);
            let act_ms = nonneg_u64(r.get::<_, i64>(3)?);
            let top1 = nonneg_u64(r.get::<_, i64>(4)?);
            let pcalls = nonneg_u64(r.get::<_, i64>(5)?);
            let chits = nonneg_u64(r.get::<_, i64>(6)?);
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
                avg_latency_ms: if nc > 0 && lsum.is_finite() {
                    ((lsum.max(0.0) / nc as f64) * 100.0).round() / 100.0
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
                nonneg_u64(r.get::<_, i64>(1)?),
                nonneg_u64(r.get::<_, i64>(2)?),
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
            let commits = nonneg_u64(r.get::<_, i64>(1)?);
            let chars = nonneg_u64(r.get::<_, i64>(2)?);
            let t1 = nonneg_u64(r.get::<_, i64>(3)?);
            let alt = nonneg_u64(r.get::<_, i64>(4)?);
            let word = nonneg_u64(r.get::<_, i64>(5)?);
            let msum = r.get::<_, f64>(6)?;
            let mcnt = nonneg_u64(r.get::<_, i64>(7)?);
            let mut mh = [0u64; 12];
            for (i, slot) in mh.iter_mut().enumerate() {
                *slot = nonneg_u64(r.get::<_, i64>(8 + i)?);
            }
            Ok(ModelStatsRow {
                model_id,
                commits,
                chars,
                top1_hit_rate_pct: pct(t1, commits),
                neural_assist_rate_pct: pct(
                    t1.saturating_add(alt).saturating_add(word),
                    commits,
                ),
                avg_margin: if mcnt > 0 && msum.is_finite() {
                    ((msum.max(0.0) / mcnt as f64) * 100.0).round() / 100.0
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
            let commits = nonneg_u64(r.get::<_, i64>(1)?);
            let chars = nonneg_u64(r.get::<_, i64>(2)?);
            let keys = nonneg_u64(r.get::<_, i64>(3)?);
            let act_ms = nonneg_u64(r.get::<_, i64>(4)?);
            let t1 = nonneg_u64(r.get::<_, i64>(5)?);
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


