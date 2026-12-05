//! 按应用初始中英文模式（10 分钟纯内存手动留存、固定钉选覆盖与自动学习统计）。
//!
//! 许可证：GPL-3.0-or-later

use super::{
    LearningStore, MANUAL_APP_MODE_RETENTION, db,
    db::PendingDelta,
    types::unix_now_secs,
};
use crate::storage::config::RuntimeConfig;
use anyhow::Result;
use otoha_protocol::types::AppModeEntry;
use std::{sync::atomic::Ordering, time::Instant};

impl LearningStore {
    /// 记录用户在指定应用内手动切换后的临时中英文态（纯内存 10 分钟留存，绝不落盘）。
    pub fn record_manual_app_mode(&self, app: &str, is_en: bool, cfg: &RuntimeConfig) {
        if cfg.privacy_mode || self.privacy_blocked.load(Ordering::Acquire) {
            return;
        }
        let app_trimmed = app.trim();
        if app_trimmed.is_empty() || app_trimmed.len() > 128 || cfg.is_excluded(app_trimmed) {
            return;
        }
        if let Ok(mut guard) = self.manual_app_modes.lock() {
            let now = Instant::now();
            guard.retain(|_, (_, ts)| now.saturating_duration_since(*ts) <= MANUAL_APP_MODE_RETENTION);
            guard.insert(app_trimmed.to_owned(), (is_en, now));
        }
    }

    /// 清空全部应用的 10 分钟手动切态留存（进入隐私模式或全局重置时调用）。
    pub fn clear_manual_app_modes(&self) {
        if let Ok(mut guard) = self.manual_app_modes.lock() {
            guard.clear();
        }
    }

    /// 驱逐匹配指定应用规则的 10 分钟手动切态留存（面板/CLI 修改 `app_mode_overrides` 或单应用重置时调用）。
    pub fn evict_manual_app_modes_matching(&self, rule: &str) {
        let r = rule.trim();
        if r.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.manual_app_modes.lock() {
            guard.retain(|app, _| !otoha_protocol::types::app_id_matches(r, app));
        }
    }

    /// 查询指定应用的初始中英文模式建议（按 10 分钟手动留存 > 手动钉选 > 自动学习 > 默认中文决策，纯内存零磁盘 I/O）。
    pub fn query_app_mode(&self, app: &str, cfg: &RuntimeConfig) -> (&'static str, &'static str) {
        let app_trimmed = app.trim();
        if app_trimmed.is_empty() || cfg.is_excluded(app_trimmed) {
            return ("zh", "default");
        }
        if !cfg.privacy_mode
            && !self.privacy_blocked.load(Ordering::Acquire)
            && let Ok(mut guard) = self.manual_app_modes.lock()
            && let Some(&(is_en, updated_at)) = guard.get(app_trimmed)
        {
            if Instant::now().saturating_duration_since(updated_at) <= MANUAL_APP_MODE_RETENTION {
                return (if is_en { "en" } else { "zh" }, "manual");
            }
            guard.remove(app_trimmed);
        }
        if let Some(ov) = cfg.app_mode_override(app_trimmed) {
            return (if ov == "en" { "en" } else { "zh" }, "override");
        }
        if !cfg.auto_app_mode_active() || self.privacy_blocked.load(Ordering::Acquire) {
            return ("zh", "default");
        }
        let now_ts = unix_now_secs();
        if let Ok(idx) = self.index.read()
            && let Some(learned) = idx.query_learned_app_mode(app_trimmed, now_ts)
        {
            return (learned, "learned");
        }
        ("zh", "default")
    }

    /// 记录一次按应用的中英文回合或刚切入应用时的强纠偏信号（零明文、后台批量落盘）。
    pub fn record_app_mode_event(&self, app: &str, is_en: bool, strong: bool) {
        if self.privacy_blocked.load(Ordering::Acquire) {
            return;
        }
        let app_trimmed = app.trim();
        if app_trimmed.is_empty() || app_trimmed.len() > 128 {
            return;
        }
        let now_ts = unix_now_secs();
        let _maint = self.maintenance_lock.lock().unwrap();
        if self.privacy_blocked.load(Ordering::Acquire) {
            return;
        }
        let snap = {
            let mut idx = self
                .index
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            idx.record_app_mode_signal(app_trimmed, is_en, strong, now_ts)
        };
        if let Some(rec) = snap {
            self.enqueue_deltas(vec![PendingDelta::SyncAppMode(rec)]);
        }
    }

    /// 列出全部已观测或已手动钉选的应用初始中英文模式摘要（隐私模式下不读取自动统计，仅返回手动钉选）。
    pub fn list_app_modes(&self, cfg: &RuntimeConfig) -> Vec<AppModeEntry> {
        let now_ts = unix_now_secs();
        if cfg.privacy_mode || self.privacy_blocked.load(Ordering::Acquire) {
            return cfg
                .app_mode_overrides
                .iter()
                .map(|(app, ov)| AppModeEntry {
                    app: app.clone(),
                    zh_score: 0.0,
                    en_score: 0.0,
                    en_ratio: 0.0,
                    learned_mode: "neutral".to_owned(),
                    override_mode: Some(ov.clone()),
                    effective_mode: ov.clone(),
                    updated_at: 0,
                })
                .collect();
        }
        if let Ok(idx) = self.index.read() {
            idx.list_app_modes(&cfg.app_mode_overrides, cfg.auto_app_mode_enabled, now_ts)
        } else {
            Vec::new()
        }
    }

    /// 重置单个或全部应用的自动中英文模式学习统计（同步刷盘，保留 `config.json` 中的手动钉选）。
    pub fn reset_app_mode(&self, app: Option<&str>) -> Result<bool> {
        let _maint = self.maintenance_lock.lock().unwrap();
        let target_app = app.map(str::trim).filter(|s| !s.is_empty());
        {
            let mut st = self.flush_signal.0.lock().unwrap();
            let mut i = 0;
            while i < st.pending.len() {
                let drop_item = match (&st.pending[i], target_app) {
                    (PendingDelta::SyncAppMode(rec), Some(a)) => rec.app == a,
                    (PendingDelta::DeleteAppMode { app: pa }, Some(a)) => pa == a,
                    (
                        PendingDelta::SyncAppMode(_)
                        | PendingDelta::DeleteAppMode { .. }
                        | PendingDelta::ClearAllAppModes,
                        None,
                    ) => true,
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
        match target_app {
            Some(a) => self.evict_manual_app_modes_matching(a),
            None => self.clear_manual_app_modes(),
        }
        let removed_mem = if !self.privacy_blocked.load(Ordering::Acquire) {
            let mut idx = self
                .index
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match target_app {
                Some(a) => idx.remove_app_mode(a),
                None => idx.clear_app_modes(),
            }
        } else {
            false
        };
        let mut removed_disk = false;
        if std::fs::symlink_metadata(&self.db_path).is_ok() {
            let mut conn_guard = self.writer_conn.lock().unwrap();
            let op_res: Result<()> = (|| {
                if conn_guard.is_none() {
                    *conn_guard = Some(db::open_rw_database(&self.db_path)?);
                }
                if let Some(conn) = conn_guard.as_mut() {
                    let delta = match target_app {
                        Some(a) => {
                            let existed: i64 = conn
                                .query_row(
                                    "SELECT EXISTS(SELECT 1 FROM app_mode_stats WHERE app=?1)",
                                    rusqlite::params![a],
                                    |r| r.get(0),
                                )
                                .unwrap_or(0);
                            removed_disk = existed != 0;
                            PendingDelta::DeleteAppMode { app: a.to_owned() }
                        }
                        None => {
                            let count: i64 = conn
                                .query_row("SELECT count(*) FROM app_mode_stats", [], |r| r.get(0))
                                .unwrap_or(0);
                            removed_disk = count > 0;
                            PendingDelta::ClearAllAppModes
                        }
                    };
                    let _ = db::apply_deltas(conn, &[delta])?;
                }
                Ok(())
            })();
            // 隐私模式下即使写盘失败也必须立即释放连接句柄，避免滞留打开的数据库文件
            if self.privacy_blocked.load(Ordering::Acquire) {
                *conn_guard = None;
            }
            op_res?;
        }
        Ok(removed_mem || removed_disk)
    }
}
