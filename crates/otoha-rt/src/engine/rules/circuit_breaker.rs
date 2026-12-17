//! ORP v1.0 脚本热路径熔断器（连续失败 5 次或 1 分钟内超时超过 10 次自动禁用）。
//!
//! 许可证：GPL-3.0-or-later

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// 连续失败自动熔断阈值。
pub const MAX_CONSECUTIVE_FAILURES: u32 = 5;
/// 60 秒滑窗内最大允许超时次数（超过 10 次即第 11 次触发熔断）。
pub const MAX_TIMEOUTS_PER_MINUTE: usize = 10;
const TIMEOUT_WINDOW: Duration = Duration::from_secs(60);

/// 单个 ORP 脚本运行健康状态与熔断记录。
#[derive(Debug, Clone)]
pub struct ScriptCircuitBreaker {
    consecutive_failures: u32,
    timeout_stamps: VecDeque<Instant>,
    tripped: bool,
    trip_reason: Option<String>,
}

impl Default for ScriptCircuitBreaker {
    fn default() -> Self {
        Self::new()
    }
}

impl ScriptCircuitBreaker {
    pub fn new() -> Self {
        Self {
            consecutive_failures: 0,
            timeout_stamps: VecDeque::new(),
            tripped: false,
            trip_reason: None,
        }
    }

    pub fn is_tripped(&self) -> bool {
        self.tripped
    }

    pub fn trip_reason(&self) -> Option<&str> {
        self.trip_reason.as_deref()
    }

    pub fn record_success(&mut self) {
        self.consecutive_failures = 0;
    }

    /// 记录一次失败（可标注是否为超时），若触达阈值则熔断。
    pub fn record_failure(&mut self, is_timeout: bool, reason: String) {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        if self.consecutive_failures >= MAX_CONSECUTIVE_FAILURES {
            self.tripped = true;
            self.trip_reason = Some(format!(
                "连续执行失败达 {} 次已自动熔断：{reason}",
                self.consecutive_failures
            ));
            return;
        }
        if is_timeout {
            let now = Instant::now();
            while let Some(&front) = self.timeout_stamps.front() {
                if now.saturating_duration_since(front) > TIMEOUT_WINDOW {
                    self.timeout_stamps.pop_front();
                } else {
                    break;
                }
            }
            self.timeout_stamps.push_back(now);
            if self.timeout_stamps.len() > MAX_TIMEOUTS_PER_MINUTE {
                self.tripped = true;
                self.trip_reason = Some(format!(
                    "1 分钟内超时超过 {} 次已自动熔断：{reason}",
                    MAX_TIMEOUTS_PER_MINUTE
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consecutive_failures_and_minute_timeout_thresholds_enforced() {
        // 连续失败 4 次后穿插 1 次成功会清零连续计数；连续 5 次触发熔断
        let mut cb = ScriptCircuitBreaker::new();
        for _ in 0..(MAX_CONSECUTIVE_FAILURES - 1) {
            cb.record_failure(false, "err".into());
            assert!(!cb.is_tripped());
        }
        cb.record_success();
        for _ in 0..(MAX_CONSECUTIVE_FAILURES - 1) {
            cb.record_failure(false, "err".into());
            assert!(!cb.is_tripped());
        }
        cb.record_failure(false, "err".into());
        assert!(cb.is_tripped());
        assert!(cb.trip_reason().is_some_and(|r| r.contains("连续执行失败")));

        // 1 分钟内交替超时+成功：第 10 次尚未熔断，第 11 次必须熔断
        let mut cb_to = ScriptCircuitBreaker::new();
        for _ in 0..MAX_TIMEOUTS_PER_MINUTE {
            cb_to.record_failure(true, "timeout".into());
            cb_to.record_success();
            assert!(!cb_to.is_tripped(), "第 <= {MAX_TIMEOUTS_PER_MINUTE} 次超时不应熔断");
        }
        cb_to.record_failure(true, "timeout".into());
        assert!(cb_to.is_tripped(), "超过 {MAX_TIMEOUTS_PER_MINUTE} 次超时必须熔断");
        assert!(cb_to.trip_reason().is_some_and(|r| r.contains("1 分钟内超时")));
    }
}
