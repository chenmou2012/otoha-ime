//! 科学算术表达式求值器、进制转换与无空格离线单位换算器。
//!
//! 许可证：GPL-3.0-or-later

use super::ToolCandidate;

/// 格式化计算结果：接近整数且在精确范围内输出整数，否则最多保留 8 位小数并去除尾部零。
pub fn format_number(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.8}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        if trimmed.is_empty() || trimmed == "-0" {
            "0".to_owned()
        } else {
            trimmed.to_owned()
        }
    }
}

/// 格式化单位换算数值（最多保留 4 位小数，去除尾部零，避免冗长浮点尾数）。
fn format_unit_number(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.4}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        if trimmed.is_empty() || trimmed == "-0" {
            "0".to_owned()
        } else {
            trimmed.to_owned()
        }
    }
}

/// 判断表达式中是否包含 `0x` / `0b` / `0o` 进制字面量。
pub fn has_radix_literal(expr: &str) -> bool {
    let bytes = expr.as_bytes();
    for i in 0..bytes.len().saturating_sub(2) {
        if bytes[i] == b'0' && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let p = bytes[i + 1].to_ascii_lowercase();
            let next = bytes[i + 2];
            if (p == b'x' && next.is_ascii_hexdigit())
                || (p == b'b' && (next == b'0' || next == b'1'))
                || (p == b'o' && (b'0'..=b'7').contains(&next))
            {
                return true;
            }
        }
    }
    false
}

/// 将可精确表示为 `i64` 的浮点结果格式化为指定进制字符串。
pub fn format_i64_radix(v: f64, radix: u32, with_prefix: bool) -> Option<String> {
    if !v.is_finite() || (v - v.round()).abs() >= 1e-9 || v.abs() >= 9e15 {
        return None;
    }
    let n = v.round() as i64;
    let sign = if n < 0 { "-" } else { "" };
    let mag = n.unsigned_abs();
    let body = match radix {
        16 => {
            if with_prefix {
                format!("0x{mag:X}")
            } else {
                format!("{mag:x}")
            }
        }
        2 => {
            if with_prefix {
                format!("0b{mag:b}")
            } else {
                format!("{mag:b}")
            }
        }
        8 => {
            if with_prefix {
                format!("0o{mag:o}")
            } else {
                format!("{mag:o}")
            }
        }
        _ => return None,
    };
    Some(format!("{sign}{body}"))
}

/// 为 `=hex(expr)` / `=bin(expr)` / `=oct(expr)` 生成进制转换候选。
pub fn format_radix_candidates(raw: &str, mode: &str, expr: &str) -> Vec<ToolCandidate> {
    let Some(val) = eval_arithmetic(expr) else {
        return Vec::new();
    };
    let (radix, label) = match mode {
        "hex" => (16, "十六进制"),
        "bin" => (2, "二进制"),
        "oct" => (8, "八进制"),
        _ => return Vec::new(),
    };
    let (Some(prefixed), Some(plain)) = (
        format_i64_radix(val, radix, true),
        format_i64_radix(val, radix, false),
    ) else {
        return Vec::new();
    };
    vec![
        ToolCandidate {
            text: prefixed,
            comment: label.to_owned(),
            preedit: raw.to_owned(),
        },
        ToolCandidate {
            text: plain,
            comment: format!("{label}（无前缀）"),
            preedit: raw.to_owned(),
        },
        ToolCandidate {
            text: format_number(val),
            comment: "十进制".into(),
            preedit: raw.to_owned(),
        },
    ]
}

/// 手写安全递归下降科学算术表达式求值器（支持 `+ - * / % ^`、括号、进制字面量、`pi/e` 与常用数学函数，零动态执行风险）。
pub fn eval_arithmetic(input: &str) -> Option<f64> {
    const MAX_EXPR_BYTES: usize = 256;
    const MAX_PARSE_DEPTH: usize = 64;

    if input.len() > MAX_EXPR_BYTES {
        return None;
    }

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
                if self.depth >= MAX_PARSE_DEPTH {
                    return None;
                }
                self.pos += 1;
                self.depth += 1;
                let exp = self.parse_power()?;
                self.depth -= 1;
                Some(base.powf(exp))
            } else {
                Some(base)
            }
        }
        fn parse_unary(&mut self) -> Option<f64> {
            match self.peek() {
                Some(b'+') => {
                    if self.depth >= MAX_PARSE_DEPTH {
                        return None;
                    }
                    self.pos += 1;
                    self.depth += 1;
                    let v = self.parse_unary()?;
                    self.depth -= 1;
                    Some(v)
                }
                Some(b'-') => {
                    if self.depth >= MAX_PARSE_DEPTH {
                        return None;
                    }
                    self.pos += 1;
                    self.depth += 1;
                    let v = self.parse_unary()?;
                    self.depth -= 1;
                    Some(-v)
                }
                _ => self.parse_primary(),
            }
        }
        fn parse_primary(&mut self) -> Option<f64> {
            if self.depth >= MAX_PARSE_DEPTH {
                return None;
            }
            let first = self.peek()?;
            if first == b'(' {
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
            if first.is_ascii_alphabetic() {
                return self.parse_ident_or_call();
            }
            self.parse_number()
        }
        fn parse_ident_or_call(&mut self) -> Option<f64> {
            self.skip_ws();
            let start = self.pos;
            while self.pos < self.bytes.len()
                && (self.bytes[self.pos].is_ascii_alphanumeric() || self.bytes[self.pos] == b'_')
            {
                self.pos += 1;
            }
            let ident = std::str::from_utf8(&self.bytes[start..self.pos])
                .ok()?
                .to_ascii_lowercase();

            if self.peek() == Some(b'(') {
                self.pos += 1;
                self.depth += 1;
                let arg1 = self.parse_expr()?;
                let arg2 = if self.peek() == Some(b',') {
                    self.pos += 1;
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                self.depth -= 1;
                if self.peek() != Some(b')') {
                    return None;
                }
                self.pos += 1;
                return eval_function(&ident, arg1, arg2);
            }

            match ident.as_str() {
                "pi" => Some(std::f64::consts::PI),
                "e" => Some(std::f64::consts::E),
                _ => None,
            }
        }
        fn parse_number(&mut self) -> Option<f64> {
            self.skip_ws();
            // 检查 0x / 0b / 0o 进制整数字面量
            if self.pos + 1 < self.bytes.len() && self.bytes[self.pos] == b'0' {
                let prefix = self.bytes[self.pos + 1].to_ascii_lowercase();
                if matches!(prefix, b'x' | b'b' | b'o') {
                    let radix = match prefix {
                        b'x' => 16,
                        b'b' => 2,
                        _ => 8,
                    };
                    self.pos += 2;
                    let start = self.pos;
                    while self.pos < self.bytes.len()
                        && (self.bytes[self.pos].is_ascii_alphanumeric()
                            || self.bytes[self.pos] == b'_')
                    {
                        self.pos += 1;
                    }
                    let slice = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
                    let cleaned: String = slice.chars().filter(|&c| c != '_').collect();
                    if cleaned.is_empty() {
                        return None;
                    }
                    let val = u64::from_str_radix(&cleaned, radix).ok()?;
                    return Some(val as f64);
                }
            }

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

fn eval_function(name: &str, a: f64, b: Option<f64>) -> Option<f64> {
    let val = match (name, b) {
        ("sqrt", None) => {
            if a < 0.0 {
                return None;
            }
            a.sqrt()
        }
        ("abs", None) => a.abs(),
        ("sin", None) => a.sin(),
        ("cos", None) => a.cos(),
        ("tan", None) => a.tan(),
        ("asin", None) => a.asin(),
        ("acos", None) => a.acos(),
        ("atan", None) => a.atan(),
        ("ln" | "log", None) => a.ln(),
        ("log", Some(base)) => a.log(base),
        ("log10", None) => a.log10(),
        ("log2", None) => a.log2(),
        ("exp", None) => a.exp(),
        ("floor", None) => a.floor(),
        ("ceil", None) => a.ceil(),
        ("round", None) => a.round(),
        ("min", Some(rhs)) => a.min(rhs),
        ("max", Some(rhs)) => a.max(rhs),
        ("pow", Some(rhs)) => a.powf(rhs),
        _ => return None,
    };
    val.is_finite().then_some(val)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnitKind {
    Length,
    Mass,
    Temperature,
    Data,
    Area,
    Speed,
}

#[derive(Debug, Clone, Copy)]
struct UnitDef {
    kind: UnitKind,
    canonical: &'static str,
    display: &'static str,
    zh_name: &'static str,
    /// 非温度单位：换算到同类基准单位的乘数；温度单位不使用该字段。
    to_base: f64,
}

fn lookup_unit(name: &str) -> Option<UnitDef> {
    let u = match name {
        // 长度（基准：米）
        "mm" => UnitDef { kind: UnitKind::Length, canonical: "mm", display: "mm", zh_name: "毫米", to_base: 0.001 },
        "cm" => UnitDef { kind: UnitKind::Length, canonical: "cm", display: "cm", zh_name: "厘米", to_base: 0.01 },
        "m" => UnitDef { kind: UnitKind::Length, canonical: "m", display: "m", zh_name: "米", to_base: 1.0 },
        "km" => UnitDef { kind: UnitKind::Length, canonical: "km", display: "km", zh_name: "千米", to_base: 1000.0 },
        "in" | "inch" => UnitDef { kind: UnitKind::Length, canonical: "in", display: "in", zh_name: "英寸", to_base: 0.0254 },
        "ft" | "foot" => UnitDef { kind: UnitKind::Length, canonical: "ft", display: "ft", zh_name: "英尺", to_base: 0.3048 },
        "yd" => UnitDef { kind: UnitKind::Length, canonical: "yd", display: "yd", zh_name: "码", to_base: 0.9144 },
        "mi" | "mile" => UnitDef { kind: UnitKind::Length, canonical: "mi", display: "mi", zh_name: "英里", to_base: 1609.344 },
        "nmi" => UnitDef { kind: UnitKind::Length, canonical: "nmi", display: "nmi", zh_name: "海里", to_base: 1852.0 },
        "cun" => UnitDef { kind: UnitKind::Length, canonical: "cun", display: "寸", zh_name: "市寸", to_base: 1.0 / 30.0 },
        "chi" => UnitDef { kind: UnitKind::Length, canonical: "chi", display: "尺", zh_name: "市尺", to_base: 1.0 / 3.0 },
        "li" => UnitDef { kind: UnitKind::Length, canonical: "li", display: "里", zh_name: "市里", to_base: 500.0 },

        // 质量（基准：克）
        "mg" => UnitDef { kind: UnitKind::Mass, canonical: "mg", display: "mg", zh_name: "毫克", to_base: 0.001 },
        "g" => UnitDef { kind: UnitKind::Mass, canonical: "g", display: "g", zh_name: "克", to_base: 1.0 },
        "kg" => UnitDef { kind: UnitKind::Mass, canonical: "kg", display: "kg", zh_name: "千克", to_base: 1000.0 },
        "t" | "ton" => UnitDef { kind: UnitKind::Mass, canonical: "t", display: "t", zh_name: "吨", to_base: 1_000_000.0 },
        "oz" => UnitDef { kind: UnitKind::Mass, canonical: "oz", display: "oz", zh_name: "盎司", to_base: 28.349523125 },
        "lb" | "lbs" => UnitDef { kind: UnitKind::Mass, canonical: "lb", display: "lb", zh_name: "磅", to_base: 453.59237 },
        "jin" => UnitDef { kind: UnitKind::Mass, canonical: "jin", display: "斤", zh_name: "市斤", to_base: 500.0 },
        "liang" => UnitDef { kind: UnitKind::Mass, canonical: "liang", display: "两", zh_name: "市两", to_base: 50.0 },

        // 温度（基准：摄氏度）
        "c" | "celsius" => UnitDef { kind: UnitKind::Temperature, canonical: "c", display: "°C", zh_name: "摄氏度", to_base: 1.0 },
        "f" | "fahrenheit" => UnitDef { kind: UnitKind::Temperature, canonical: "f", display: "°F", zh_name: "华氏度", to_base: 1.0 },
        "k" | "kelvin" => UnitDef { kind: UnitKind::Temperature, canonical: "k", display: "K", zh_name: "开尔文", to_base: 1.0 },

        // 数据存储（基准：字节）
        "bit" => UnitDef { kind: UnitKind::Data, canonical: "bit", display: "bit", zh_name: "比特", to_base: 0.125 },
        "b" | "byte" => UnitDef { kind: UnitKind::Data, canonical: "b", display: "B", zh_name: "字节", to_base: 1.0 },
        "kb" => UnitDef { kind: UnitKind::Data, canonical: "kb", display: "KB", zh_name: "千字节(10³)", to_base: 1e3 },
        "mb" => UnitDef { kind: UnitKind::Data, canonical: "mb", display: "MB", zh_name: "兆字节(10⁶)", to_base: 1e6 },
        "gb" => UnitDef { kind: UnitKind::Data, canonical: "gb", display: "GB", zh_name: "吉字节(10⁹)", to_base: 1e9 },
        "tb" => UnitDef { kind: UnitKind::Data, canonical: "tb", display: "TB", zh_name: "太字节(10¹²)", to_base: 1e12 },
        "kib" => UnitDef { kind: UnitKind::Data, canonical: "kib", display: "KiB", zh_name: "二进制千字节", to_base: 1024.0 },
        "mib" => UnitDef { kind: UnitKind::Data, canonical: "mib", display: "MiB", zh_name: "二进制兆字节", to_base: 1_048_576.0 },
        "gib" => UnitDef { kind: UnitKind::Data, canonical: "gib", display: "GiB", zh_name: "二进制吉字节", to_base: 1_073_741_824.0 },
        "tib" => UnitDef { kind: UnitKind::Data, canonical: "tib", display: "TiB", zh_name: "二进制太字节", to_base: 1_099_511_627_776.0 },

        // 面积（基准：平方米）
        "cm2" => UnitDef { kind: UnitKind::Area, canonical: "cm2", display: "cm²", zh_name: "平方厘米", to_base: 1e-4 },
        "m2" | "sqm" => UnitDef { kind: UnitKind::Area, canonical: "m2", display: "m²", zh_name: "平方米", to_base: 1.0 },
        "km2" => UnitDef { kind: UnitKind::Area, canonical: "km2", display: "km²", zh_name: "平方千米", to_base: 1e6 },
        "ha" => UnitDef { kind: UnitKind::Area, canonical: "ha", display: "ha", zh_name: "公顷", to_base: 1e4 },
        "acre" => UnitDef { kind: UnitKind::Area, canonical: "acre", display: "acre", zh_name: "英亩", to_base: 4046.8564224 },
        "sqft" | "ft2" => UnitDef { kind: UnitKind::Area, canonical: "sqft", display: "ft²", zh_name: "平方英尺", to_base: 0.09290304 },
        "mu" => UnitDef { kind: UnitKind::Area, canonical: "mu", display: "亩", zh_name: "市亩", to_base: 2000.0 / 3.0 },

        // 速度（基准：米/秒）
        "mps" => UnitDef { kind: UnitKind::Speed, canonical: "mps", display: "m/s", zh_name: "米/秒", to_base: 1.0 },
        "kmh" | "kph" => UnitDef { kind: UnitKind::Speed, canonical: "kmh", display: "km/h", zh_name: "千米/时", to_base: 1000.0 / 3600.0 },
        "mph" => UnitDef { kind: UnitKind::Speed, canonical: "mph", display: "mph", zh_name: "英里/时", to_base: 1609.344 / 3600.0 },
        "kn" | "kt" | "knot" => UnitDef { kind: UnitKind::Speed, canonical: "kn", display: "kn", zh_name: "节", to_base: 1852.0 / 3600.0 },
        _ => return None,
    };
    Some(u)
}

fn convert_unit_value(val: f64, from: UnitDef, to: UnitDef) -> Option<f64> {
    if from.kind != to.kind {
        return None;
    }
    let res = if from.kind == UnitKind::Temperature {
        let celsius = match from.canonical {
            "c" => val,
            "f" => (val - 32.0) * 5.0 / 9.0,
            "k" => val - 273.15,
            _ => return None,
        };
        match to.canonical {
            "c" => celsius,
            "f" => celsius * 9.0 / 5.0 + 32.0,
            "k" => celsius + 273.15,
            _ => return None,
        }
    } else {
        (val * from.to_base) / to.to_base
    };
    res.is_finite().then_some(res)
}

fn default_targets_for(canonical: &str) -> &'static [&'static str] {
    match canonical {
        "km" => &["mi", "m"],
        "mi" => &["km", "m"],
        "m" => &["ft", "cm"],
        "cm" => &["in", "m"],
        "mm" => &["in", "cm"],
        "in" => &["cm", "mm"],
        "ft" => &["m", "cm"],
        "yd" => &["m", "ft"],
        "nmi" => &["km", "mi"],
        "chi" => &["cm", "m"],
        "cun" => &["cm", "mm"],
        "li" => &["km", "m"],
        "kg" => &["jin", "lb", "g"],
        "g" => &["oz", "kg"],
        "mg" => &["g"],
        "t" => &["kg", "lb"],
        "lb" => &["kg", "jin"],
        "oz" => &["g", "lb"],
        "jin" => &["kg", "lb"],
        "liang" => &["g", "jin"],
        "c" => &["f", "k"],
        "f" => &["c", "k"],
        "k" => &["c", "f"],
        "gb" => &["mib", "mb", "gib"],
        "gib" => &["gb", "mib"],
        "mb" => &["kib", "gb", "mib"],
        "mib" => &["mb", "gib"],
        "kb" => &["b", "kib"],
        "kib" => &["b", "kb"],
        "tb" => &["gb", "gib", "tib"],
        "tib" => &["tb", "gib"],
        "b" => &["kb", "kib"],
        "bit" => &["b", "kb"],
        "m2" => &["sqft", "mu"],
        "km2" => &["ha", "mu", "acre"],
        "ha" => &["m2", "mu", "acre"],
        "mu" => &["m2", "ha"],
        "acre" => &["m2", "mu", "ha"],
        "sqft" => &["m2"],
        "cm2" => &["m2"],
        "kmh" => &["mps", "mph"],
        "mps" => &["kmh", "mph"],
        "mph" => &["kmh", "mps"],
        "kn" => &["kmh", "mph"],
        _ => &[],
    }
}

/// 尝试将无空格单位换算表达式（如 `100km>mi`、`100km:mi`、`37c>f` 或单单位自动推荐 `100km`）转为候选。
pub fn try_unit_convert(raw: &str, expr: &str) -> Vec<ToolCandidate> {
    let trimmed = expr.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Vec::new();
    }
    let bytes = trimmed.as_bytes();
    let mut i = 0usize;
    if matches!(bytes[0], b'+' | b'-') {
        i = 1;
    }
    let mut saw_digit = false;
    let mut saw_dot = false;
    while i < bytes.len() {
        let c = bytes[i];
        if c.is_ascii_digit() {
            saw_digit = true;
            i += 1;
        } else if c == b'.' && !saw_dot {
            saw_dot = true;
            i += 1;
        } else {
            break;
        }
    }
    if !saw_digit || i >= bytes.len() {
        return Vec::new();
    }
    let Ok(val) = trimmed[..i].parse::<f64>() else {
        return Vec::new();
    };
    if !val.is_finite() {
        return Vec::new();
    }

    let unit_part = trimmed[i..].trim();
    if unit_part.is_empty() {
        return Vec::new();
    }

    let (from_raw, to_raw_opt) = if let Some((a, b)) = unit_part.split_once('>') {
        (a.trim(), Some(b.trim()))
    } else if let Some((a, b)) = unit_part.split_once(':') {
        (a.trim(), Some(b.trim()))
    } else {
        (unit_part, None)
    };

    let from_lower = from_raw.to_ascii_lowercase();
    let Some(from_u) = lookup_unit(&from_lower) else {
        return Vec::new();
    };
    let val_str = format_unit_number(val);

    if let Some(to_raw) = to_raw_opt {
        if to_raw.is_empty() {
            return Vec::new();
        }
        let to_lower = to_raw.to_ascii_lowercase();
        let Some(to_u) = lookup_unit(&to_lower) else {
            return Vec::new();
        };
        let Some(converted) = convert_unit_value(val, from_u, to_u) else {
            return Vec::new();
        };
        let num_str = format_unit_number(converted);
        return vec![
            ToolCandidate {
                text: format!("{num_str} {}", to_u.display),
                comment: format!("{val_str} {} → {}", from_u.display, to_u.zh_name),
                preedit: raw.to_owned(),
            },
            ToolCandidate {
                text: num_str,
                comment: "纯数值".into(),
                preedit: raw.to_owned(),
            },
        ];
    }

    let mut out = Vec::new();
    for &target_key in default_targets_for(from_u.canonical) {
        if let Some(to_u) = lookup_unit(target_key)
            && let Some(converted) = convert_unit_value(val, from_u, to_u)
        {
            let num_str = format_unit_number(converted);
            out.push(ToolCandidate {
                text: format!("{num_str} {}", to_u.display),
                comment: format!("{val_str} {} → {}", from_u.display, to_u.zh_name),
                preedit: raw.to_owned(),
            });
        }
    }
    out
}
