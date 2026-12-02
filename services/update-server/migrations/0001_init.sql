-- Otoha 更新目录、公告与匿名活跃度统计 D1 数据库初始结构
-- 许可证：GPL-3.0-or-later
-- 隐私约定：全库不包含任何 IP 地址、主机名、User-Agent 或输入文本字段。

-- 1. 已签名目录历史快照（支持审计、单调递增防回放与历史回溯）
CREATE TABLE IF NOT EXISTS catalog_snapshots (
  seq INTEGER PRIMARY KEY,
  sig_format TEXT NOT NULL DEFAULT 'ed25519',
  key_id TEXT NOT NULL,
  payload TEXT NOT NULL,
  signature TEXT NOT NULL,
  published_at TEXT NOT NULL,
  created_at TEXT NOT NULL
);

-- 2. 匿名客户端首见/末见表（仅存用户同意后生成的可重置随机 UUIDv4，用于计算群组留存率）
CREATE TABLE IF NOT EXISTS clients (
  client_id TEXT PRIMARY KEY,
  first_seen_day TEXT NOT NULL,
  last_seen_day TEXT NOT NULL,
  os TEXT NOT NULL,
  arch TEXT NOT NULL,
  app_version TEXT NOT NULL,
  model_id TEXT NOT NULL,
  channel TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_clients_first_seen_day ON clients(first_seen_day);
CREATE INDEX IF NOT EXISTS idx_clients_last_seen_day ON clients(last_seen_day);

-- 3. 每日活跃去重表（单用户每 UTC 自然日至多写入 1 行，由 Cron 滚动保留最近 95 天）
CREATE TABLE IF NOT EXISTS daily_active (
  day TEXT NOT NULL,
  client_id TEXT NOT NULL,
  os TEXT NOT NULL,
  arch TEXT NOT NULL,
  app_version TEXT NOT NULL,
  model_id TEXT NOT NULL,
  channel TEXT NOT NULL,
  PRIMARY KEY (day, client_id)
);

CREATE INDEX IF NOT EXISTS idx_daily_active_day ON daily_active(day);

-- 4. 每日预聚合统计摘要（由定时任务生成，确保后台统计查询在免费版 CPU 限额内极速返回）
CREATE TABLE IF NOT EXISTS daily_summary (
  day TEXT PRIMARY KEY,
  dau INTEGER NOT NULL,
  wau INTEGER NOT NULL,
  mau INTEGER NOT NULL,
  new_clients INTEGER NOT NULL,
  by_os_json TEXT NOT NULL,
  by_app_json TEXT NOT NULL,
  by_model_json TEXT NOT NULL,
  retention_json TEXT NOT NULL,
  computed_at TEXT NOT NULL
);
