//! 跨三端统一的本地同步 IPC 防死锁安全阀与退避策略。
//!
//! 设计原则：
//! - 取消 20–150 ms 业务短超时，避免 CPU 高压调度抖动被误判为「OtohaRuntime 离线」；
//! - 保留足够长的防死锁安全阀（compose/forget 默认 5000 ms，get_config/app_mode_query 默认 2000 ms）；
//! - 允许通过 `OTOHA_SYNC_TIMEOUT_MS` 覆盖（不再强加 250 ms 硬顶；设为 `0` 表示无限等待）。
//!
//! 许可证：GPL-3.0-or-later

pub const DEFAULT_COMPOSE_TIMEOUT_MS: i32 = 5000;
pub const DEFAULT_CONFIG_TIMEOUT_MS: i32 = 2000;
pub const DEFAULT_WRITE_TIMEOUT_MS: i32 = 1000;
pub const DEFAULT_CONNECT_TIMEOUT_MS: i32 = 200;
pub const DEFAULT_DISCONNECT_COOLDOWN_US: u64 = 250_000;

/// 解析 `OTOHA_SYNC_TIMEOUT_MS` 环境变量（为空或非法返回 `None`；`0` 表示禁用超时无限等待）。
pub fn parse_env_timeout_ms(env_override: Option<&str>) -> Option<i32> {
    let raw = env_override?.trim();
    if raw.is_empty() {
        return None;
    }
    let val = raw.parse::<i64>().ok()?;
    if val < 0 {
        return None;
    }
    if val == 0 {
        return Some(0);
    }
    // 防止极端配置造成 32 位毫秒溢出（上限 10 分钟 = 600_000 ms）
    Some(val.clamp(5, 600_000) as i32)
}

pub fn compose_timeout_ms(env_override: Option<&str>) -> i32 {
    parse_env_timeout_ms(env_override).unwrap_or(DEFAULT_COMPOSE_TIMEOUT_MS)
}

pub fn config_timeout_ms(env_override: Option<&str>) -> i32 {
    match parse_env_timeout_ms(env_override) {
        Some(0) => 0,
        Some(v) => v.min(DEFAULT_CONFIG_TIMEOUT_MS),
        None => DEFAULT_CONFIG_TIMEOUT_MS,
    }
}

pub fn write_timeout_ms(total_timeout_ms: i32) -> i32 {
    if total_timeout_ms <= 0 {
        DEFAULT_WRITE_TIMEOUT_MS
    } else {
        total_timeout_ms.clamp(1, DEFAULT_WRITE_TIMEOUT_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_policy_defaults_and_overrides_work() {
        assert_eq!(compose_timeout_ms(None), 5000);
        assert_eq!(compose_timeout_ms(Some("")), 5000);
        assert_eq!(compose_timeout_ms(Some("0")), 0);
        assert_eq!(compose_timeout_ms(Some("120")), 120);
        assert_eq!(compose_timeout_ms(Some("8000")), 8000);
        assert_eq!(compose_timeout_ms(Some("invalid")), 5000);

        assert_eq!(config_timeout_ms(None), 2000);
        assert_eq!(config_timeout_ms(Some("0")), 0);
        assert_eq!(config_timeout_ms(Some("150")), 150);
        assert_eq!(config_timeout_ms(Some("8000")), 2000);

        assert_eq!(write_timeout_ms(0), 1000);
        assert_eq!(write_timeout_ms(5000), 1000);
        assert_eq!(write_timeout_ms(120), 120);
    }
}
