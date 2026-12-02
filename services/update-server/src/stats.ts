/**
 * D1 匿名活跃度写入、每日预聚合（DAU/WAU/MAU 与 D1/D7/D30 群组留存）及管理查询。
 * 许可证：GPL-3.0-or-later
 */

import type { D1DatabaseLike, DailySummaryRow, HeartbeatPayload } from "./types.js";

/** 返回给定 Date 的 UTC 日期字符串（YYYY-MM-DD）。 */
export function formatUtcDay(date: Date): string {
  return date.toISOString().slice(0, 10);
}

/** 对 YYYY-MM-DD 执行天数加减（UTC）。 */
export function shiftUtcDay(day: string, deltaDays: number): string {
  const dt = new Date(`${day}T00:00:00Z`);
  dt.setUTCDate(dt.getUTCDate() + deltaDays);
  return formatUtcDay(dt);
}

/**
 * 写入单次匿名活跃心跳。
 * 每名用户每 UTC 自然日在 daily_active 中仅占 1 行（INSERT OR IGNORE），
 * 同时在 clients 表维护 first_seen_day / last_seen_day 以支持群组留存计算。
 */
export async function recordHeartbeat(
  db: D1DatabaseLike,
  data: HeartbeatPayload,
  utcDay: string,
): Promise<{ recorded: boolean; degraded: boolean }> {
  try {
    await db.batch([
      db
        .prepare(
          `INSERT INTO clients (client_id, first_seen_day, last_seen_day, os, arch, app_version, model_id, channel)
           VALUES (?1, ?2, ?2, ?3, ?4, ?5, ?6, ?7)
           ON CONFLICT(client_id) DO UPDATE SET
             last_seen_day = CASE WHEN excluded.last_seen_day > clients.last_seen_day THEN excluded.last_seen_day ELSE clients.last_seen_day END,
             os = excluded.os,
             arch = excluded.arch,
             app_version = excluded.app_version,
             model_id = excluded.model_id,
             channel = excluded.channel
           WHERE clients.last_seen_day < excluded.last_seen_day
              OR clients.os != excluded.os
              OR clients.arch != excluded.arch
              OR clients.app_version != excluded.app_version
              OR clients.model_id != excluded.model_id
              OR clients.channel != excluded.channel`,
        )
        .bind(
          data.client_id,
          utcDay,
          data.os,
          data.arch,
          data.app_version,
          data.model_id,
          data.channel,
        ),
      db
        .prepare(
          `INSERT OR IGNORE INTO daily_active (day, client_id, os, arch, app_version, model_id, channel)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)`,
        )
        .bind(
          utcDay,
          data.client_id,
          data.os,
          data.arch,
          data.app_version,
          data.model_id,
          data.channel,
        ),
    ]);
    return { recorded: true, degraded: false };
  } catch {
    // 免费版 D1 触达当日行写上限或瞬时抖动时优雅降级，不阻断客户端。
    return { recorded: false, degraded: true };
  }
}

async function computeCohortRetention(
  db: D1DatabaseLike,
  cohortDay: string,
  targetDay: string,
): Promise<number | null> {
  const totalRow = await db
    .prepare(`SELECT COUNT(*) AS cnt FROM clients WHERE first_seen_day = ?1`)
    .bind(cohortDay)
    .first<{ cnt: number }>();
  const cohortSize = Number(totalRow?.cnt ?? 0);
  if (cohortSize === 0) return null;

  const retainedRow = await db
    .prepare(
      `SELECT COUNT(*) AS cnt
       FROM daily_active da
       INNER JOIN clients c ON c.client_id = da.client_id
       WHERE da.day = ?1 AND c.first_seen_day = ?2`,
    )
    .bind(targetDay, cohortDay)
    .first<{ cnt: number }>();
  const retained = Number(retainedRow?.cnt ?? 0);
  return Math.round((retained / cohortSize) * 10000) / 100;
}

async function groupCount(
  db: D1DatabaseLike,
  day: string,
  column: "os" | "app_version" | "model_id",
): Promise<Record<string, number>> {
  const res = await db
    .prepare(`SELECT ${column} AS k, COUNT(*) AS cnt FROM daily_active WHERE day = ?1 GROUP BY ${column}`)
    .bind(day)
    .all<{ k: string; cnt: number }>();
  const out: Record<string, number> = {};
  for (const row of res.results) {
    out[row.k] = Number(row.cnt);
  }
  return out;
}

/** 预聚合指定 UTC 日期的完整活跃与留存指标并写入 daily_summary，同时清理超过 95 天的日明细。 */
export async function aggregateDaySummary(
  db: D1DatabaseLike,
  day: string,
  nowIso: string = new Date().toISOString(),
): Promise<DailySummaryRow> {
  const wauStart = shiftUtcDay(day, -6);
  const mauStart = shiftUtcDay(day, -29);
  const pruneBefore = shiftUtcDay(day, -95);

  const [dauRow, wauRow, mauRow, newRow, byOs, byApp, byModel, d1, d7, d30] = await Promise.all([
    db.prepare(`SELECT COUNT(*) AS cnt FROM daily_active WHERE day = ?1`).bind(day).first<{ cnt: number }>(),
    db
      .prepare(`SELECT COUNT(DISTINCT client_id) AS cnt FROM daily_active WHERE day >= ?1 AND day <= ?2`)
      .bind(wauStart, day)
      .first<{ cnt: number }>(),
    db
      .prepare(`SELECT COUNT(DISTINCT client_id) AS cnt FROM daily_active WHERE day >= ?1 AND day <= ?2`)
      .bind(mauStart, day)
      .first<{ cnt: number }>(),
    db.prepare(`SELECT COUNT(*) AS cnt FROM clients WHERE first_seen_day = ?1`).bind(day).first<{ cnt: number }>(),
    groupCount(db, day, "os"),
    groupCount(db, day, "app_version"),
    groupCount(db, day, "model_id"),
    computeCohortRetention(db, shiftUtcDay(day, -1), day),
    computeCohortRetention(db, shiftUtcDay(day, -7), day),
    computeCohortRetention(db, shiftUtcDay(day, -30), day),
  ]);

  const summary: DailySummaryRow = {
    day,
    dau: Number(dauRow?.cnt ?? 0),
    wau: Number(wauRow?.cnt ?? 0),
    mau: Number(mauRow?.cnt ?? 0),
    new_clients: Number(newRow?.cnt ?? 0),
    by_os: byOs,
    by_app: byApp,
    by_model: byModel,
    retention: { d1_pct: d1, d7_pct: d7, d30_pct: d30 },
    computed_at: nowIso,
  };

  await db
    .prepare(
      `INSERT INTO daily_summary (day, dau, wau, mau, new_clients, by_os_json, by_app_json, by_model_json, retention_json, computed_at)
       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
       ON CONFLICT(day) DO UPDATE SET
         dau = excluded.dau,
         wau = excluded.wau,
         mau = excluded.mau,
         new_clients = excluded.new_clients,
         by_os_json = excluded.by_os_json,
         by_app_json = excluded.by_app_json,
         by_model_json = excluded.by_model_json,
         retention_json = excluded.retention_json,
         computed_at = excluded.computed_at`,
    )
    .bind(
      summary.day,
      summary.dau,
      summary.wau,
      summary.mau,
      summary.new_clients,
      JSON.stringify(summary.by_os),
      JSON.stringify(summary.by_app),
      JSON.stringify(summary.by_model),
      JSON.stringify(summary.retention),
      summary.computed_at,
    )
    .run();

  // 滚动裁剪 95 天前的原始活跃记录，保证 D1 体积长期控制在免费配额内。
  await db.prepare(`DELETE FROM daily_active WHERE day < ?1`).bind(pruneBefore).run();

  return summary;
}

/** 查询最近 N 天的预聚合统计摘要（外加当日实时概览）。 */
export async function queryAdminStats(
  db: D1DatabaseLike,
  days: number,
  todayUtc: string,
): Promise<{
  today_live: { day: string; dau: number; new_clients: number; by_os: Record<string, number> };
  summaries: DailySummaryRow[];
}> {
  const clampedDays = Math.min(Math.max(Math.trunc(days), 1), 90);
  const startDay = shiftUtcDay(todayUtc, -(clampedDays - 1));

  const [todayDau, todayNew, todayOs, rows] = await Promise.all([
    db.prepare(`SELECT COUNT(*) AS cnt FROM daily_active WHERE day = ?1`).bind(todayUtc).first<{ cnt: number }>(),
    db.prepare(`SELECT COUNT(*) AS cnt FROM clients WHERE first_seen_day = ?1`).bind(todayUtc).first<{ cnt: number }>(),
    groupCount(db, todayUtc, "os"),
    db
      .prepare(
        `SELECT day, dau, wau, mau, new_clients, by_os_json, by_app_json, by_model_json, retention_json, computed_at
         FROM daily_summary
         WHERE day >= ?1
         ORDER BY day DESC`,
      )
      .bind(startDay)
      .all<{
        day: string;
        dau: number;
        wau: number;
        mau: number;
        new_clients: number;
        by_os_json: string;
        by_app_json: string;
        by_model_json: string;
        retention_json: string;
        computed_at: string;
      }>(),
  ]);

  const summaries: DailySummaryRow[] = rows.results.map((r) => ({
    day: r.day,
    dau: Number(r.dau),
    wau: Number(r.wau),
    mau: Number(r.mau),
    new_clients: Number(r.new_clients),
    by_os: JSON.parse(r.by_os_json) as Record<string, number>,
    by_app: JSON.parse(r.by_app_json) as Record<string, number>,
    by_model: JSON.parse(r.by_model_json) as Record<string, number>,
    retention: JSON.parse(r.retention_json) as DailySummaryRow["retention"],
    computed_at: r.computed_at,
  }));

  return {
    today_live: {
      day: todayUtc,
      dau: Number(todayDau?.cnt ?? 0),
      new_clients: Number(todayNew?.cnt ?? 0),
      by_os: todayOs,
    },
    summaries,
  };
}
