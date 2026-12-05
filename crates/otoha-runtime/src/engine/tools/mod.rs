//! 纯 Rust 离线实用输入工具箱（科学计算、单位与进制换算、人民币大写、农历/节气、时间戳解码、随机串与分类符号面板）。
//!
//! 裸关键词工具仅保留 8 个完整英文词（`date`/`time`/`datetime`/`timestamp`/`utc`/`lunar`/`uuid`/`hex`），
//! 不设 2~4 字母拼音简写别名，避免在双拼（尤其是小鹤双拼）下误触发。
//!
//! 许可证：GPL-3.0-or-later

mod calc;
mod calendar;
mod numeral;
mod random_gen;
mod symbols;

#[cfg(test)]
mod tests;

pub use calc::eval_arithmetic;
pub use symbols::lookup_builtin_symbols;

use crate::storage::config::ToolsConfig;
use chrono::{Datelike, Duration, Local, Utc};

/// 工具触发候选条目。
#[derive(Debug, Clone)]
pub struct ToolCandidate {
    pub text: String,
    pub comment: String,
    pub preedit: String,
}

/// 解析形如 `func(inner)` 的单括号包裹参数（前缀忽略大小写）。
fn strip_call<'a>(expr: &'a str, name: &str) -> Option<&'a str> {
    if expr.len() <= name.len() + 2 {
        return None;
    }
    let prefix = expr.get(..name.len())?;
    if !prefix.eq_ignore_ascii_case(name) {
        return None;
    }
    let rest = expr[name.len()..].trim();
    rest.strip_prefix('(')?.strip_suffix(')').map(str::trim)
}

/// 根据当前编码串与工具开关生成原生实用候选（不命中时返回空）。
pub fn evaluate_tools(raw: &str, cfg: &ToolsConfig) -> Vec<ToolCandidate> {
    if raw.is_empty() {
        return Vec::new();
    }

    // 1. `=` 前缀工具箱（与拼音/双拼零冲突）
    if cfg.any_eq_tool_enabled()
        && let Some(expr) = raw.strip_prefix('=')
    {
        return evaluate_eq_tools(raw, expr.trim(), cfg);
    }

    // 2. Unicode 码位直出：`u+4e2d` / `U+1f600`
    if cfg.unicode
        && let Some(hex) = raw
            .strip_prefix("u+")
            .or_else(|| raw.strip_prefix("U+"))
        && (2..=6).contains(&hex.len())
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
        && let Ok(cp) = u32::from_str_radix(hex, 16)
        && let Some(ch) = char::from_u32(cp)
        && !ch.is_control()
    {
        return vec![ToolCandidate {
            text: ch.to_string(),
            comment: format!("U+{:04X}", cp),
            preedit: raw.to_owned(),
        }];
    }

    // 3. 裸英文关键词工具（仅保留 8 个明确无双拼冲突的全词，禁用一切缩写别名）
    match raw {
        "date" if cfg.datetime => {
            let now = Local::now();
            return vec![
                ToolCandidate {
                    text: now.format("%Y-%m-%d").to_string(),
                    comment: "日期".into(),
                    preedit: raw.to_owned(),
                },
                ToolCandidate {
                    text: now.format("%Y年%m月%d日").to_string(),
                    comment: "中文日期".into(),
                    preedit: raw.to_owned(),
                },
                ToolCandidate {
                    text: now.format("%Y/%m/%d").to_string(),
                    comment: "斜杠日期".into(),
                    preedit: raw.to_owned(),
                },
            ];
        }
        "time" if cfg.datetime => {
            let now = Local::now();
            return vec![
                ToolCandidate {
                    text: now.format("%H:%M:%S").to_string(),
                    comment: "时间".into(),
                    preedit: raw.to_owned(),
                },
                ToolCandidate {
                    text: now.format("%H:%M").to_string(),
                    comment: "时分".into(),
                    preedit: raw.to_owned(),
                },
            ];
        }
        "datetime" if cfg.datetime => {
            let now = Local::now();
            return vec![
                ToolCandidate {
                    text: now.format("%Y-%m-%d %H:%M:%S").to_string(),
                    comment: "日期时间".into(),
                    preedit: raw.to_owned(),
                },
                ToolCandidate {
                    text: now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
                    comment: "ISO 8601".into(),
                    preedit: raw.to_owned(),
                },
            ];
        }
        "timestamp" if cfg.datetime => {
            let now = Local::now();
            return vec![
                ToolCandidate {
                    text: now.timestamp().to_string(),
                    comment: "秒级时间戳".into(),
                    preedit: raw.to_owned(),
                },
                ToolCandidate {
                    text: now.timestamp_millis().to_string(),
                    comment: "毫秒时间戳".into(),
                    preedit: raw.to_owned(),
                },
            ];
        }
        "utc" if cfg.datetime => {
            let now_utc = Utc::now();
            return vec![
                ToolCandidate {
                    text: now_utc.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
                    comment: "UTC ISO 8601".into(),
                    preedit: raw.to_owned(),
                },
                ToolCandidate {
                    text: now_utc.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
                    comment: "UTC 时间".into(),
                    preedit: raw.to_owned(),
                },
            ];
        }
        "lunar" if cfg.lunar => {
            let today = Local::now().date_naive();
            return calendar::lunar_candidates_for_date(raw, today);
        }
        "uuid" if cfg.uuid => {
            let u = uuid::Uuid::new_v4();
            return vec![
                ToolCandidate {
                    text: u.to_string(),
                    comment: "UUID v4".into(),
                    preedit: raw.to_owned(),
                },
                ToolCandidate {
                    text: u.simple().to_string(),
                    comment: "紧凑 UUID".into(),
                    preedit: raw.to_owned(),
                },
            ];
        }
        "hex" if cfg.random => {
            return vec![
                ToolCandidate {
                    text: random_gen::generate_hex_token(16),
                    comment: "随机 Hex（16 字节）".into(),
                    preedit: raw.to_owned(),
                },
                ToolCandidate {
                    text: random_gen::generate_hex_token(32),
                    comment: "随机 Hex（32 字节）".into(),
                    preedit: raw.to_owned(),
                },
            ];
        }
        _ => {}
    }

    Vec::new()
}

fn evaluate_eq_tools(raw: &str, trimmed: &str, cfg: &ToolsConfig) -> Vec<ToolCandidate> {
    if trimmed.is_empty() {
        return vec![ToolCandidate {
            text: "=".into(),
            comment: "工具箱：=算式 · =100km>mi · =rmb(123) · =fh · =help".into(),
            preedit: "=".into(),
        }];
    }

    let lower = trimmed.to_ascii_lowercase();

    // 1. 分类符号快选面板（=fh/=sx/=jt/=xh/=lm/=xl/=sb/=xb/=dw/=bq/=help）
    if cfg.symbols {
        let panel = symbols::lookup_eq_symbol_panel(raw, &lower);
        if !panel.is_empty() {
            return panel;
        }
    }

    // 2. 人民币大写与中文数字（=rmb(...) / =cn(...)）
    if cfg.converter {
        if let Some(inner) = strip_call(trimmed, "rmb")
            && let Some(val) = eval_arithmetic(inner)
            && let Some(upper) = numeral::format_rmb_uppercase(val)
        {
            let mut out = vec![ToolCandidate {
                text: upper,
                comment: "人民币大写".into(),
                preedit: raw.to_owned(),
            }];
            if let Some(curr) = numeral::format_rmb_currency(val) {
                out.push(ToolCandidate {
                    text: curr,
                    comment: "千分位金额".into(),
                    preedit: raw.to_owned(),
                });
            }
            return out;
        }
        if let Some(inner) = strip_call(trimmed, "cn")
            && let Some(val) = eval_arithmetic(inner)
            && let Some(cn) = numeral::format_cn_number(val)
        {
            return vec![ToolCandidate {
                text: cn,
                comment: "中文数字".into(),
                preedit: raw.to_owned(),
            }];
        }
    }

    // 3. 进制转换（=hex(...) / =bin(...) / =oct(...)）
    if cfg.converter || cfg.calculator {
        for mode in ["hex", "bin", "oct"] {
            if let Some(inner) = strip_call(trimmed, mode) {
                let cands = calc::format_radix_candidates(raw, mode, inner);
                if !cands.is_empty() {
                    return cands;
                }
            }
        }
    }

    // 4. 日历与时间戳辅助（=ts(...) / =week / =date+N / =date-N）
    if cfg.datetime {
        if let Some(inner) = strip_call(trimmed, "ts") {
            let cands = calendar::decode_timestamp_candidates(raw, inner);
            if !cands.is_empty() {
                return cands;
            }
        }
        if lower == "week" {
            let now = Local::now();
            let (wd_full, wd_short) = calendar::weekday_zh_pair(now.weekday());
            let iso_week = now.iso_week().week();
            return vec![
                ToolCandidate {
                    text: wd_full.to_owned(),
                    comment: format!("第 {iso_week} 周"),
                    preedit: raw.to_owned(),
                },
                ToolCandidate {
                    text: wd_short.to_owned(),
                    comment: "星期简称".into(),
                    preedit: raw.to_owned(),
                },
                ToolCandidate {
                    text: format!("第{iso_week}周"),
                    comment: "ISO 周数".into(),
                    preedit: raw.to_owned(),
                },
            ];
        }
        if let Some(offset_str) = lower.strip_prefix("date")
            && (offset_str.starts_with('+') || offset_str.starts_with('-'))
            && let Ok(delta) = offset_str.parse::<i64>()
            && delta.abs() <= 36_500
        {
            let target = Local::now().date_naive() + Duration::days(delta);
            let (wd_full, _) = calendar::weekday_zh_pair(target.weekday());
            let mut out = vec![
                ToolCandidate {
                    text: target.format("%Y-%m-%d").to_string(),
                    comment: format!("{wd_full}（{offset_str} 天）"),
                    preedit: raw.to_owned(),
                },
                ToolCandidate {
                    text: target.format("%Y年%m月%d日").to_string(),
                    comment: "中文日期".into(),
                    preedit: raw.to_owned(),
                },
            ];
            if cfg.lunar
                && let Some(ld) = calendar::solar_to_lunar(target)
            {
                out.push(ToolCandidate {
                    text: ld.format_ganzhi_short(),
                    comment: format!("对应农历 · {}年", ld.zodiac),
                    preedit: raw.to_owned(),
                });
            }
            return out;
        }
    }

    // 5. 带参随机串生成（=ulid / =pwd / =pwd(N) / =rhex / =rhex(N)）
    if cfg.random {
        if lower == "ulid" {
            return vec![ToolCandidate {
                text: random_gen::generate_ulid(),
                comment: "ULID".into(),
                preedit: raw.to_owned(),
            }];
        }
        if lower == "pwd" {
            return vec![
                ToolCandidate {
                    text: random_gen::generate_password(16, true),
                    comment: "随机强密码（16 位）".into(),
                    preedit: raw.to_owned(),
                },
                ToolCandidate {
                    text: random_gen::generate_password(16, false),
                    comment: "字母数字密码（16 位）".into(),
                    preedit: raw.to_owned(),
                },
            ];
        }
        if let Some(inner) = strip_call(trimmed, "pwd")
            && let Ok(req_len) = inner.parse::<usize>()
        {
            let n = req_len.clamp(8, 64);
            return vec![
                ToolCandidate {
                    text: random_gen::generate_password(n, true),
                    comment: format!("随机强密码（{n} 位）"),
                    preedit: raw.to_owned(),
                },
                ToolCandidate {
                    text: random_gen::generate_password(n, false),
                    comment: format!("字母数字密码（{n} 位）"),
                    preedit: raw.to_owned(),
                },
            ];
        }
        if lower == "rhex" {
            return vec![ToolCandidate {
                text: random_gen::generate_hex_token(16),
                comment: "随机 Hex（16 字节）".into(),
                preedit: raw.to_owned(),
            }];
        }
        if let Some(inner) = strip_call(trimmed, "rhex")
            && let Ok(req_bytes) = inner.parse::<usize>()
        {
            let n = req_bytes.clamp(4, 64);
            return vec![ToolCandidate {
                text: random_gen::generate_hex_token(n),
                comment: format!("随机 Hex（{n} 字节）"),
                preedit: raw.to_owned(),
            }];
        }
    }

    // 6. 无空格离线单位换算（如 =100km>mi、=37c>f、=16gb>mib、=100km）
    if cfg.converter {
        let converted = calc::try_unit_convert(raw, trimmed);
        if !converted.is_empty() {
            return converted;
        }
    }

    // 7. 科学计算器（四则、幂、括号、函数、常量与进制字面量）
    if cfg.calculator
        && let Some(val) = eval_arithmetic(trimmed)
    {
        let formatted = calc::format_number(val);
        let mut out = vec![
            ToolCandidate {
                text: formatted.clone(),
                comment: "计算结果".into(),
                preedit: raw.to_owned(),
            },
            ToolCandidate {
                text: format!("{trimmed}={formatted}"),
                comment: "含算式".into(),
                preedit: raw.to_owned(),
            },
        ];
        if calc::has_radix_literal(trimmed) {
            if let Some(hex_s) = calc::format_i64_radix(val, 16, true) {
                out.push(ToolCandidate {
                    text: hex_s,
                    comment: "十六进制".into(),
                    preedit: raw.to_owned(),
                });
            }
            if let Some(bin_s) = calc::format_i64_radix(val, 2, true) {
                out.push(ToolCandidate {
                    text: bin_s,
                    comment: "二进制".into(),
                    preedit: raw.to_owned(),
                });
            }
        } else if cfg.converter
            && val > 0.0
            && val < 1e12
            && !matches!(lower.as_str(), "pi" | "e")
            && let Some(rmb) = numeral::format_rmb_uppercase(val)
        {
            out.push(ToolCandidate {
                text: rmb,
                comment: "人民币大写".into(),
                preedit: raw.to_owned(),
            });
        }
        return out;
    }

    Vec::new()
}

/// 展开自定义短语中的动态日期/时间/农历/UTC/UUID/ULID 占位符（不含 `$` 时零拷贝直接返回）。
///
/// 支持占位符：`$date`、`$zhdate`、`$time`、`$hm`、`$datetime`、`$week`、`$lunar`、`$utc`、
/// `$year`、`$month`、`$day`、`$ts`、`$uuid`、`$ulid`，以及 `$$` 转义为字面量 `$`。
pub fn expand_phrase_template(template: &str) -> String {
    if !template.contains('$') {
        return template.to_owned();
    }
    let now = Local::now();
    let (weekday_zh, _) = calendar::weekday_zh_pair(now.weekday());

    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len() + 16);
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            let rest = &template[i + 1..];
            if rest.starts_with('$') {
                out.push('$');
                i += 2;
                continue;
            }
            // 按前缀长度从长到短匹配，避免 `$datetime` 被 `$date` 截断
            let matched: Option<(&str, String)> = if rest.starts_with("datetime") {
                Some(("datetime", now.format("%Y-%m-%d %H:%M:%S").to_string()))
            } else if rest.starts_with("zhdate") {
                Some(("zhdate", now.format("%Y年%m月%d日").to_string()))
            } else if rest.starts_with("month") {
                Some(("month", now.format("%m").to_string()))
            } else if rest.starts_with("lunar") {
                calendar::solar_to_lunar(now.date_naive())
                    .map(|ld| ("lunar", ld.format_ganzhi_short()))
            } else if rest.starts_with("date") {
                Some(("date", now.format("%Y-%m-%d").to_string()))
            } else if rest.starts_with("time") {
                Some(("time", now.format("%H:%M:%S").to_string()))
            } else if rest.starts_with("week") {
                Some(("week", weekday_zh.to_owned()))
            } else if rest.starts_with("year") {
                Some(("year", now.format("%Y").to_string()))
            } else if rest.starts_with("uuid") {
                Some(("uuid", uuid::Uuid::new_v4().to_string()))
            } else if rest.starts_with("ulid") {
                Some(("ulid", random_gen::generate_ulid()))
            } else if rest.starts_with("day") {
                Some(("day", now.format("%d").to_string()))
            } else if rest.starts_with("utc") {
                Some(("utc", Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()))
            } else if rest.starts_with("hm") {
                Some(("hm", now.format("%H:%M").to_string()))
            } else if rest.starts_with("ts") {
                Some(("ts", now.timestamp().to_string()))
            } else {
                None
            };
            if let Some((kw, val)) = matched {
                // 若关键字后紧跟 ASCII 字母/数字/下划线，则视作普通标识符（如 `$date_v2`）不误替换
                let after = rest.as_bytes().get(kw.len()).copied();
                if !after.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_') {
                    out.push_str(&val);
                    i += 1 + kw.len();
                    continue;
                }
            }
        }
        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}
