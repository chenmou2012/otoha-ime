//! 纯 Rust 原生实用输入工具（日期/时间/星期/时间戳/UUID/表达式计算器/Unicode）。
//!
//! 许可证：GPL-3.0-or-later

use crate::storage::config::ToolsConfig;
use chrono::{Datelike, Local};

/// 工具触发候选条目。
#[derive(Debug, Clone)]
pub struct ToolCandidate {
    pub text: String,
    pub comment: String,
    pub preedit: String,
}

/// 根据当前编码串与工具开关生成原生实用候选（不命中时返回空）。
pub fn evaluate_tools(raw: &str, cfg: &ToolsConfig) -> Vec<ToolCandidate> {
    if raw.is_empty() {
        return Vec::new();
    }

    // 1. 简易计算器：以 `=` 开头（如 `=128*64`、`=(1+2)^3`）
    if cfg.calculator && let Some(expr) = raw.strip_prefix('=') {
        let trimmed = expr.trim();
        if trimmed.is_empty() {
            return vec![ToolCandidate {
                text: "=".into(),
                comment: "计算器（输入如 =128*64）".into(),
                preedit: "=".into(),
            }];
        }
        if let Some(val) = eval_arithmetic(trimmed) {
            let formatted = format_number(val);
            return vec![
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
        }
        return Vec::new();
    }

    // 2. Unicode 码位直出：`u+4e2d` / `u+1f600`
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

    // 3. 日期 / 时间 / 星期 / 时间戳
    if cfg.datetime {
        let now = Local::now();
        let weekday_zh = match now.weekday() {
            chrono::Weekday::Mon => "星期一",
            chrono::Weekday::Tue => "星期二",
            chrono::Weekday::Wed => "星期三",
            chrono::Weekday::Thu => "星期四",
            chrono::Weekday::Fri => "星期五",
            chrono::Weekday::Sat => "星期六",
            chrono::Weekday::Sun => "星期日",
        };
        let weekday_zhou = match now.weekday() {
            chrono::Weekday::Mon => "周一",
            chrono::Weekday::Tue => "周二",
            chrono::Weekday::Wed => "周三",
            chrono::Weekday::Thu => "周四",
            chrono::Weekday::Fri => "周五",
            chrono::Weekday::Sat => "周六",
            chrono::Weekday::Sun => "周日",
        };
        match raw {
            "date" | "rq" => {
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
            "time" | "sj" => {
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
            "datetime" | "dt" => {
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
            "week" | "xq" => {
                return vec![
                    ToolCandidate {
                        text: weekday_zh.into(),
                        comment: "星期".into(),
                        preedit: raw.to_owned(),
                    },
                    ToolCandidate {
                        text: weekday_zhou.into(),
                        comment: "简称".into(),
                        preedit: raw.to_owned(),
                    },
                ];
            }
            "ts" | "timestamp" => {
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
            _ => {}
        }
    }

    // 4. UUID v4 生成
    if cfg.uuid && raw == "uuid" {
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

    Vec::new()
}

/// 离线内置常用符号、数学运算符、希腊字母、货币与 Emoji/颜文字联想表。
/// 作为 `.olex` 内置 Emoji 表的补充，按中文首选词触发并始终排在中文首选之后。
pub fn lookup_builtin_symbols(word: &str) -> &'static [&'static str] {
    match word {
        "箭头" => &["→", "←", "↑", "↓", "↔"],
        "右箭头" | "向右" => &["→", "➜", "⇒"],
        "左箭头" | "向左" => &["←", "⇐"],
        "上箭头" | "向上" => &["↑", "⇑"],
        "下箭头" | "向下" => &["↓", "⇓"],
        "双向箭头" => &["↔", "⇔"],
        "对号" | "对勾" | "勾" => &["✓", "✔", "✅"],
        "错号" | "叉号" | "叉" => &["✗", "✘", "❌"],
        "星星" | "五角星" => &["★", "☆", "⭐"],
        "爱心" | "心形" => &["♥", "❤️"],
        "乘号" => &["×", "·"],
        "除号" => &["÷"],
        "不等于" => &["≠"],
        "大于等于" => &["≥"],
        "小于等于" => &["≤"],
        "约等于" => &["≈"],
        "正负" | "正负号" => &["±"],
        "无穷" | "无穷大" => &["∞"],
        "根号" => &["√"],
        "求和" => &["∑"],
        "积分" => &["∫"],
        "因为" => &["∵"],
        "所以" => &["∴"],
        "度" | "度数" => &["°"],
        "摄氏度" => &["℃"],
        "华氏度" => &["℉"],
        "千分号" => &["‰"],
        "人民币" => &["¥", "￥"],
        "美元" => &["$"],
        "欧元" => &["€"],
        "英镑" => &["£"],
        "版权" => &["©"],
        "商标" => &["™"],
        "注册" => &["®"],
        "段落" => &["§"],
        "阿尔法" => &["α"],
        "贝塔" => &["β"],
        "伽马" => &["γ"],
        "德尔塔" => &["Δ", "δ"],
        "西格玛" => &["Σ", "σ"],
        "欧米伽" => &["Ω", "ω"],
        "派" => &["π"],
        "拉姆达" => &["λ"],
        "缪" => &["μ"],
        "开心" | "笑脸" => &["😊", "😄"],
        "笑哭" => &["😂"],
        "点赞" | "棒" => &["👍"],
        "鼓掌" => &["👏"],
        "加油" => &["💪"],
        "感谢" | "谢谢" => &["🙏"],
        "无奈" => &["🤷", "¯\\_(ツ)_/¯"],
        "火" | "热门" => &["🔥"],
        "灵感" | "灯泡" => &["💡"],
        "警告" | "注意" => &["⚠️"],
        "火箭" | "发布" => &["🚀"],
        _ => &[],
    }
}

/// 展开自定义短语中的动态日期/时间/UUID 占位符（不含 `$` 时零拷贝直接返回）。
///
/// 支持占位符：`$date`、`$zhdate`、`$time`、`$hm`、`$datetime`、`$week`、
/// `$year`、`$month`、`$day`、`$ts`、`$uuid`，以及 `$$` 转义为字面量 `$`。
pub fn expand_phrase_template(template: &str) -> String {
    if !template.contains('$') {
        return template.to_owned();
    }
    let now = Local::now();
    let weekday_zh = match now.weekday() {
        chrono::Weekday::Mon => "星期一",
        chrono::Weekday::Tue => "星期二",
        chrono::Weekday::Wed => "星期三",
        chrono::Weekday::Thu => "星期四",
        chrono::Weekday::Fri => "星期五",
        chrono::Weekday::Sat => "星期六",
        chrono::Weekday::Sun => "星期日",
    };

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
            } else if rest.starts_with("day") {
                Some(("day", now.format("%d").to_string()))
            } else if rest.starts_with("hm") {
                Some(("hm", now.format("%H:%M").to_string()))
            } else if rest.starts_with("ts") {
                Some(("ts", now.timestamp().to_string()))
            } else {
                None
            };
            if let Some((kw, val)) = matched {
                // 若关键字后紧跟 ASCII 字母/下划线，则视作普通标识符（如 `$date_v2`）不误替换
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

fn format_number(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.8}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// 手写安全递归下降算术表达式求值器（支持 `+ - * / % ^` 与括号，零动态执行风险）。
pub fn eval_arithmetic(input: &str) -> Option<f64> {
    struct Parser<'a> {
        bytes: &'a [u8],
        pos: usize,
        depth: usize,
    }

    impl<'a> Parser<'a> {
        fn skip_ws(&mut self) {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
        }
        fn peek(&mut self) -> Option<u8> {
            self.skip_ws();
            self.bytes.get(self.pos).copied()
        }
        fn parse_expr(&mut self) -> Option<f64> {
            let mut v = self.parse_term()?;
            loop {
                match self.peek() {
                    Some(b'+') => {
                        self.pos += 1;
                        v += self.parse_term()?;
                    }
                    Some(b'-') => {
                        self.pos += 1;
                        v -= self.parse_term()?;
                    }
                    _ => break,
                }
            }
            Some(v)
        }
        fn parse_term(&mut self) -> Option<f64> {
            let mut v = self.parse_power()?;
            loop {
                match self.peek() {
                    Some(b'*') => {
                        self.pos += 1;
                        v *= self.parse_power()?;
                    }
                    Some(b'/') => {
                        self.pos += 1;
                        let r = self.parse_power()?;
                        if r == 0.0 {
                            return None;
                        }
                        v /= r;
                    }
                    Some(b'%') => {
                        self.pos += 1;
                        let r = self.parse_power()?;
                        if r == 0.0 {
                            return None;
                        }
                        v %= r;
                    }
                    _ => break,
                }
            }
            Some(v)
        }
        fn parse_power(&mut self) -> Option<f64> {
            let base = self.parse_unary()?;
            if self.peek() == Some(b'^') {
                self.pos += 1;
                let exp = self.parse_power()?;
                Some(base.powf(exp))
            } else {
                Some(base)
            }
        }
        fn parse_unary(&mut self) -> Option<f64> {
            match self.peek() {
                Some(b'+') => {
                    self.pos += 1;
                    self.parse_unary()
                }
                Some(b'-') => {
                    self.pos += 1;
                    Some(-self.parse_unary()?)
                }
                _ => self.parse_primary(),
            }
        }
        fn parse_primary(&mut self) -> Option<f64> {
            if self.depth > 32 {
                return None;
            }
            if self.peek() == Some(b'(') {
                self.pos += 1;
                self.depth += 1;
                let v = self.parse_expr()?;
                self.depth -= 1;
                if self.peek() != Some(b')') {
                    return None;
                }
                self.pos += 1;
                return Some(v);
            }
            self.skip_ws();
            let start = self.pos;
            let mut saw_digit = false;
            let mut saw_dot = false;
            while self.pos < self.bytes.len() {
                let c = self.bytes[self.pos];
                if c.is_ascii_digit() {
                    saw_digit = true;
                    self.pos += 1;
                } else if c == b'.' && !saw_dot {
                    saw_dot = true;
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if !saw_digit {
                return None;
            }
            std::str::from_utf8(&self.bytes[start..self.pos])
                .ok()?
                .parse::<f64>()
                .ok()
        }
    }

    let mut p = Parser {
        bytes: input.as_bytes(),
        pos: 0,
        depth: 0,
    };
    let val = p.parse_expr()?;
    p.skip_ws();
    if p.pos != p.bytes.len() || !val.is_finite() {
        return None;
    }
    Some(val)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic_and_tools_work() {
        assert_eq!(eval_arithmetic("128*64"), Some(8192.0));
        assert_eq!(eval_arithmetic("(2+3)^3 - 5"), Some(120.0));
        assert_eq!(eval_arithmetic("10/0"), None);

        let cfg = ToolsConfig::default();
        let calc = evaluate_tools("=2^10", &cfg);
        assert_eq!(calc[0].text, "1024");
        assert!(!evaluate_tools("date", &cfg).is_empty());
        assert!(!evaluate_tools("uuid", &cfg).is_empty());
        assert_eq!(evaluate_tools("u+4e2d", &cfg)[0].text, "中");

        // 符号与动态短语模板回归
        assert!(lookup_builtin_symbols("箭头").contains(&"→"));
        assert!(lookup_builtin_symbols("不等于").contains(&"≠"));
        assert!(lookup_builtin_symbols("阿尔法").contains(&"α"));
        assert_eq!(expand_phrase_template("纯静态文本"), "纯静态文本");
        let expanded = expand_phrase_template("日期:$date\n时间:$hm\n价格:$$100\n保留:$date_raw");
        assert!(expanded.contains("价格:$100"));
        assert!(expanded.contains("保留:$date_raw"));
        assert!(!expanded.contains("日期:$date"));
        assert!(expanded.contains('\n'));
    }
}
