//! 中文大写金额（遵循《会计基础工作规范》）与中文数字格式化。
//!
//! 许可证：GPL-3.0-or-later

const UPPER_DIGITS: [&str; 10] = ["零", "壹", "贰", "叁", "肆", "伍", "陆", "柒", "捌", "玖"];
const UPPER_SMALL_UNITS: [&str; 4] = ["", "拾", "佰", "仟"];
const LOWER_DIGITS: [&str; 10] = ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
const LOWER_SMALL_UNITS: [&str; 4] = ["", "十", "百", "千"];
const BIG_UNITS: [&str; 3] = ["", "万", "亿"];

/// 将 4 位（`0..10000`）整数分组转为中文数字（`is_head` 控制小写模式下 `10..19` 是否省略首字「一」）。
fn format_4digits(n: u64, upper: bool, is_head: bool) -> String {
    let digits = if upper { &UPPER_DIGITS } else { &LOWER_DIGITS };
    let units = if upper {
        &UPPER_SMALL_UNITS
    } else {
        &LOWER_SMALL_UNITS
    };
    let d = [
        ((n / 1000) % 10) as usize,
        ((n / 100) % 10) as usize,
        ((n / 10) % 10) as usize,
        (n % 10) as usize,
    ];
    let mut out = String::new();
    let mut need_zero = false;
    for (idx, &val) in d.iter().enumerate() {
        let unit_idx = 3 - idx;
        if val == 0 {
            if !out.is_empty() {
                need_zero = true;
            }
        } else {
            if need_zero {
                out.push_str(digits[0]);
                need_zero = false;
            }
            // 小写中文数字最高组为 10..19 时习惯写作「十」「十五」，财务大写则始终保留「壹拾」
            if !upper && is_head && unit_idx == 1 && val == 1 && out.is_empty() {
                out.push_str(units[unit_idx]);
            } else {
                out.push_str(digits[val]);
                out.push_str(units[unit_idx]);
            }
        }
    }
    out
}

/// 将非负整数（`0..1_000_000_000_000`）转为中文整数串。
fn format_int_cn(n: u64, upper: bool) -> Option<String> {
    if n >= 1_000_000_000_000 {
        return None;
    }
    if n == 0 {
        return Some("零".to_owned());
    }
    let groups = [n / 100_000_000, (n / 10_000) % 10_000, n % 10_000];
    let mut out = String::new();
    let mut prev_nonzero = false;
    let mut pending_zero = false;
    for (idx, &g) in groups.iter().enumerate() {
        let big_idx = 2 - idx;
        if g == 0 {
            if prev_nonzero {
                pending_zero = true;
            }
            continue;
        }
        if prev_nonzero && (pending_zero || g < 1000) {
            out.push('零');
        }
        let part = format_4digits(g, upper, !prev_nonzero);
        out.push_str(&part);
        out.push_str(BIG_UNITS[big_idx]);
        prev_nonzero = true;
        pending_zero = false;
    }
    Some(out)
}

/// 将金额数值转为标准财务人民币大写（精确到分，支持 `0.00 .. 999_999_999_999.99`）。
pub fn format_rmb_uppercase(val: f64) -> Option<String> {
    if !val.is_finite() || !(0.0..1e12).contains(&val) {
        return None;
    }
    let cents = (val * 100.0).round() as u64;
    if cents >= 100_000_000_000_000 {
        return None;
    }
    let yuan = cents / 100;
    let jiao = ((cents / 10) % 10) as usize;
    let fen = (cents % 10) as usize;

    if cents == 0 {
        return Some("零元整".to_owned());
    }

    let mut out = String::new();
    if yuan > 0 {
        out.push_str(&format_int_cn(yuan, true)?);
        out.push('元');
    }
    match (jiao, fen) {
        (0, 0) => out.push('整'),
        (j, 0) => {
            out.push_str(UPPER_DIGITS[j]);
            out.push_str("角整");
        }
        (0, f) => {
            if yuan > 0 {
                out.push('零');
            }
            out.push_str(UPPER_DIGITS[f]);
            out.push('分');
        }
        (j, f) => {
            out.push_str(UPPER_DIGITS[j]);
            out.push('角');
            out.push_str(UPPER_DIGITS[f]);
            out.push('分');
        }
    }
    Some(out)
}

/// 将金额格式化为带千分位逗号的 `¥1,234.56` 字符串。
pub fn format_rmb_currency(val: f64) -> Option<String> {
    if !val.is_finite() || !(0.0..1e12).contains(&val) {
        return None;
    }
    let cents = (val * 100.0).round() as u64;
    let yuan = cents / 100;
    let frac = cents % 100;
    let s = yuan.to_string();
    let mut with_commas = String::with_capacity(s.len() + s.len() / 3 + 4);
    with_commas.push('¥');
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            with_commas.push(',');
        }
        with_commas.push(ch);
    }
    with_commas.push_str(&format!(".{frac:02}"));
    Some(with_commas)
}

/// 将有限实数转为小写中文数字（如 `-1234.56` → `负一千二百三十四点五六`）。
pub fn format_cn_number(val: f64) -> Option<String> {
    if !val.is_finite() || val.abs() >= 1e12 {
        return None;
    }
    let neg = val < -1e-9;
    let abs_v = val.abs();
    // 格式化为最多 8 位小数并去除尾部零，避免浮点表示噪音
    let rounded = if (abs_v - abs_v.round()).abs() < 1e-9 {
        format!("{}", abs_v.round() as u64)
    } else {
        let s = format!("{abs_v:.8}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    let (int_str, frac_str) = rounded.split_once('.').unwrap_or((&rounded, ""));
    let int_val = int_str.parse::<u64>().ok()?;
    let mut out = String::new();
    if neg {
        out.push('负');
    }
    out.push_str(&format_int_cn(int_val, false)?);
    if !frac_str.is_empty() {
        out.push('点');
        for b in frac_str.bytes() {
            if b.is_ascii_digit() {
                out.push_str(LOWER_DIGITS[(b - b'0') as usize]);
            }
        }
    }
    Some(out)
}
