//! 离线农历（1900–2100）、天干地支生肖、二十四节气与 Unix 时间戳解码器。
//!
//! 许可证：GPL-3.0-or-later

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone, Utc};

use super::ToolCandidate;

/// 1900–2100 年（共 201 项）经典紧凑农历位表（基准日：1900-01-31 为庚子年正月初一）。
/// - bits 0..=3：闰月月份（0 表示无闰月，1..=12 表示闰几月）
/// - bits 4..=15：农历 1..=12 月大小（bit `15 - (m - 1)` 为 1 表示 30 天，0 表示 29 天）
/// - bit 16：闰月大小（1 表示 30 天，0 表示 29 天）
const LUNAR_INFO: [u32; 201] = [
    0x04bd8, 0x04ae0, 0x0a570, 0x054d5, 0x0d260, 0x0d950, 0x16554, 0x056a0, 0x09ad0, 0x055d2,
    0x04ae0, 0x0a5b6, 0x0a4d0, 0x0d250, 0x1d255, 0x0b540, 0x0d6a0, 0x0ada2, 0x095b0, 0x14977,
    0x04970, 0x0a4b0, 0x0b4b5, 0x06a50, 0x06d40, 0x1ab54, 0x02b60, 0x09570, 0x052f2, 0x04970,
    0x06566, 0x0d4a0, 0x0ea50, 0x06e95, 0x05ad0, 0x02b60, 0x186e3, 0x092e0, 0x1c8d7, 0x0c950,
    0x0d4a0, 0x1d8a6, 0x0b550, 0x056a0, 0x1a5b4, 0x025d0, 0x092d0, 0x0d2b2, 0x0a950, 0x0b557,
    0x06ca0, 0x0b550, 0x15355, 0x04da0, 0x0a5b0, 0x14573, 0x052b0, 0x0a9a8, 0x0e950, 0x06aa0,
    0x0aea6, 0x0ab50, 0x04b60, 0x0aae4, 0x0a570, 0x05260, 0x0f263, 0x0d950, 0x05b57, 0x056a0,
    0x096d0, 0x04dd5, 0x04ad0, 0x0a4d0, 0x0d4d4, 0x0d250, 0x0d558, 0x0b540, 0x0b6a0, 0x195a6,
    0x095b0, 0x049b0, 0x0a974, 0x0a4b0, 0x0b27a, 0x06a50, 0x06d40, 0x0af46, 0x0ab60, 0x09570,
    0x04af5, 0x04970, 0x064b0, 0x074a3, 0x0ea50, 0x06b58, 0x05ac0, 0x0ab60, 0x096d5, 0x092e0,
    0x0c960, 0x0d954, 0x0d4a0, 0x0da50, 0x07552, 0x056a0, 0x0abb7, 0x025d0, 0x092d0, 0x0cab5,
    0x0a950, 0x0b4a0, 0x0baa4, 0x0ad50, 0x055d9, 0x04ba0, 0x0a5b0, 0x15176, 0x052b0, 0x0a930,
    0x07954, 0x06aa0, 0x0ad50, 0x05b52, 0x04b60, 0x0a6e6, 0x0a4e0, 0x0d260, 0x0ea65, 0x0d530,
    0x05aa0, 0x076a3, 0x096d0, 0x04afb, 0x04ad0, 0x0a4d0, 0x1d0b6, 0x0d250, 0x0d520, 0x0dd45,
    0x0b5a0, 0x056d0, 0x055b2, 0x049b0, 0x0a577, 0x0a4b0, 0x0aa50, 0x1b255, 0x06d20, 0x0ada0,
    0x14b63, 0x09370, 0x049f8, 0x04970, 0x064b0, 0x168a6, 0x0ea50, 0x06b20, 0x1a6c4, 0x0aae0,
    0x092e0, 0x0d2e3, 0x0c960, 0x0d557, 0x0d4a0, 0x0da50, 0x05d55, 0x056a0, 0x0a6d0, 0x055d4,
    0x052d0, 0x0a9b8, 0x0a950, 0x0b4a0, 0x0b6a6, 0x0ad50, 0x055a0, 0x0aba4, 0x0a5b0, 0x052b0,
    0x0b273, 0x06930, 0x07337, 0x06aa0, 0x0ad50, 0x14b55, 0x04b60, 0x0a570, 0x054e4, 0x0d160,
    0x0e968, 0x0d520, 0x0daa0, 0x16aa6, 0x056d0, 0x04ae0, 0x0a9d4, 0x0a2d0, 0x0d150, 0x0f252,
    0x0d520,
];

const TIANGAN: [&str; 10] = ["甲", "乙", "丙", "丁", "戊", "己", "庚", "辛", "壬", "癸"];
const DIZHI: [&str; 12] = ["子", "丑", "寅", "卯", "辰", "巳", "午", "未", "申", "酉", "戌", "亥"];
const ZODIAC: [&str; 12] = ["鼠", "牛", "虎", "兔", "龙", "蛇", "马", "羊", "猴", "鸡", "狗", "猪"];
const LUNAR_MONTHS: [&str; 12] = [
    "正", "二", "三", "四", "五", "六", "七", "八", "九", "十", "冬", "腊",
];
const LUNAR_DAYS: [&str; 30] = [
    "初一", "初二", "初三", "初四", "初五", "初六", "初七", "初八", "初九", "初十",
    "十一", "十二", "十三", "十四", "十五", "十六", "十七", "十八", "十九", "二十",
    "廿一", "廿二", "廿三", "廿四", "廿五", "廿六", "廿七", "廿八", "廿九", "三十",
];
const CN_YEAR_DIGITS: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];

/// 二十四节气自 1900-01-06 02:05 UTC 起的平均分钟偏移（紫金山天文台常用离线近似表）。
const SOLAR_TERM_NAMES: [&str; 24] = [
    "小寒", "大寒", "立春", "雨水", "惊蛰", "春分",
    "清明", "谷雨", "立夏", "小满", "芒种", "夏至",
    "小暑", "大暑", "立秋", "处暑", "白露", "秋分",
    "寒露", "霜降", "立冬", "小雪", "大雪", "冬至",
];
const SOLAR_TERM_INFO: [u64; 24] = [
    0, 21208, 42467, 63836, 85337, 107014, 128867, 150921,
    173149, 195551, 218072, 240693, 263343, 285989, 308563, 331033,
    353350, 375494, 397447, 419210, 440795, 462224, 483532, 504758,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LunarDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub is_leap: bool,
    pub ganzhi: String,
    pub zodiac: &'static str,
    pub solar_term: Option<&'static str>,
}

fn leap_month(year: i32) -> u8 {
    (LUNAR_INFO[(year - 1900) as usize] & 0xF) as u8
}

fn leap_days(year: i32) -> i64 {
    if leap_month(year) != 0 {
        if (LUNAR_INFO[(year - 1900) as usize] & 0x10000) != 0 {
            30
        } else {
            29
        }
    } else {
        0
    }
}

fn month_days(year: i32, month: u8) -> i64 {
    if (LUNAR_INFO[(year - 1900) as usize] & (0x10000 >> month)) != 0 {
        30
    } else {
        29
    }
}

fn year_days(year: i32) -> i64 {
    let mut sum = 348i64;
    let info = LUNAR_INFO[(year - 1900) as usize];
    let mut mask = 0x8000u32;
    while mask > 0x8 {
        if (info & mask) != 0 {
            sum += 1;
        }
        mask >>= 1;
    }
    sum + leap_days(year)
}

/// 计算指定公历日期的当日节气（若当天恰好为二十四节气之一则返回节气名）。
fn solar_term_of_date(date: NaiveDate) -> Option<&'static str> {
    let y = date.year();
    if !(1900..=2100).contains(&y) {
        return None;
    }
    // 基准时刻：1900-01-06 02:05:00 UTC（东八区 10:05:00）
    let base_utc = Utc.with_ymd_and_hms(1900, 1, 6, 2, 5, 0).single()?;
    let m = date.month(); // 1..=12
    // 每公历月对应 2 个节气索引：2*(m-1) 与 2*(m-1)+1
    let idx0 = ((m - 1) * 2) as usize;
    for idx in [idx0, idx0 + 1] {
        let mins = ((31556925.9747 * f64::from(y - 1900)) / 60.0) + (SOLAR_TERM_INFO[idx] as f64);
        let dt_utc = base_utc + Duration::seconds((mins * 60.0).round() as i64);
        // 转换为北京时间（UTC+8）判定节气公历日
        let bj = dt_utc + Duration::hours(8);
        if bj.date_naive() == date {
            return Some(SOLAR_TERM_NAMES[idx]);
        }
    }
    None
}

/// 将 1900-01-31 至 2100-12-31 内的公历日期转换为离线农历日期。
pub fn solar_to_lunar(date: NaiveDate) -> Option<LunarDate> {
    let base = NaiveDate::from_ymd_opt(1900, 1, 31)?;
    let max_date = NaiveDate::from_ymd_opt(2100, 12, 31)?;
    if date < base || date > max_date {
        return None;
    }
    let mut offset = (date - base).num_days();
    let mut year = 1900i32;
    while year <= 2100 {
        let yd = year_days(year);
        if offset < yd {
            break;
        }
        offset -= yd;
        year += 1;
    }
    if year > 2100 {
        return None;
    }

    let leap = leap_month(year);
    let mut is_leap = false;
    let mut month = 1u8;
    while month <= 12 {
        let md = if is_leap {
            leap_days(year)
        } else {
            month_days(year, month)
        };
        if offset < md {
            break;
        }
        offset -= md;
        if leap > 0 && month == leap && !is_leap {
            is_leap = true;
        } else {
            if is_leap {
                is_leap = false;
            }
            month += 1;
        }
    }
    let day = (offset + 1) as u8;
    let gz_idx = (year - 1864).rem_euclid(60) as usize;
    let ganzhi = format!("{}{}", TIANGAN[gz_idx % 10], DIZHI[gz_idx % 12]);
    let zodiac = ZODIAC[gz_idx % 12];
    Some(LunarDate {
        year,
        month,
        day,
        is_leap,
        ganzhi,
        zodiac,
        solar_term: solar_term_of_date(date),
    })
}

impl LunarDate {
    /// 如 `丙午年冬月初五` 或 `庚子年闰四月初一`。
    pub fn format_ganzhi_short(&self) -> String {
        let leap_prefix = if self.is_leap { "闰" } else { "" };
        let m_str = LUNAR_MONTHS
            .get((self.month as usize).saturating_sub(1))
            .copied()
            .unwrap_or("正");
        let d_str = LUNAR_DAYS
            .get((self.day as usize).saturating_sub(1))
            .copied()
            .unwrap_or("初一");
        format!("{}年{}{}月{}", self.ganzhi, leap_prefix, m_str, d_str)
    }

    /// 如 `二〇二六年农历冬月初五`。
    pub fn format_cn_full(&self) -> String {
        let mut y_cn = String::with_capacity(12);
        for ch in self.year.to_string().chars() {
            if let Some(d) = ch.to_digit(10) {
                y_cn.push(CN_YEAR_DIGITS[d as usize]);
            }
        }
        let leap_prefix = if self.is_leap { "闰" } else { "" };
        let m_str = LUNAR_MONTHS
            .get((self.month as usize).saturating_sub(1))
            .copied()
            .unwrap_or("正");
        let d_str = LUNAR_DAYS
            .get((self.day as usize).saturating_sub(1))
            .copied()
            .unwrap_or("初一");
        format!("{y_cn}年农历{leap_prefix}{m_str}月{d_str}")
    }
}

pub fn weekday_zh_pair(wd: chrono::Weekday) -> (&'static str, &'static str) {
    match wd {
        chrono::Weekday::Mon => ("星期一", "周一"),
        chrono::Weekday::Tue => ("星期二", "周二"),
        chrono::Weekday::Wed => ("星期三", "周三"),
        chrono::Weekday::Thu => ("星期四", "周四"),
        chrono::Weekday::Fri => ("星期五", "周五"),
        chrono::Weekday::Sat => ("星期六", "周六"),
        chrono::Weekday::Sun => ("星期日", "周日"),
    }
}

/// 生成当日农历候选列表（含干支短式、中文全式及当日节气提示）。
pub fn lunar_candidates_for_date(raw: &str, date: NaiveDate) -> Vec<ToolCandidate> {
    let Some(ld) = solar_to_lunar(date) else {
        return Vec::new();
    };
    let mut out = vec![
        ToolCandidate {
            text: ld.format_ganzhi_short(),
            comment: match ld.solar_term {
                Some(term) => format!("农历 · {}年 · {}", ld.zodiac, term),
                None => format!("农历 · {}年", ld.zodiac),
            },
            preedit: raw.to_owned(),
        },
        ToolCandidate {
            text: ld.format_cn_full(),
            comment: "农历全称".into(),
            preedit: raw.to_owned(),
        },
    ];
    if let Some(term) = ld.solar_term {
        out.push(ToolCandidate {
            text: term.to_owned(),
            comment: "今日节气".into(),
            preedit: raw.to_owned(),
        });
    }
    out
}

/// 解码 Unix 时间戳（自动识别秒/毫秒/微秒/纳秒）为本地时间、UTC ISO-8601 与对应农历。
pub fn decode_timestamp_candidates(raw: &str, arg: &str) -> Vec<ToolCandidate> {
    let trimmed = arg.trim();
    let Ok(v) = trimmed.parse::<i64>() else {
        return Vec::new();
    };
    let abs_v = v.unsigned_abs();
    let (secs, nanos, unit_label) = if abs_v >= 1_000_000_000_000_000_000 {
        // 19 位纳秒
        let s = v.div_euclid(1_000_000_000);
        let n = v.rem_euclid(1_000_000_000) as u32;
        (s, n, "纳秒")
    } else if abs_v >= 1_000_000_000_000_000 {
        // 16 位微秒
        let s = v.div_euclid(1_000_000);
        let n = (v.rem_euclid(1_000_000) * 1_000) as u32;
        (s, n, "微秒")
    } else if abs_v >= 100_000_000_000 {
        // 13 位毫秒
        let s = v.div_euclid(1_000);
        let n = (v.rem_euclid(1_000) * 1_000_000) as u32;
        (s, n, "毫秒")
    } else {
        (v, 0, "秒")
    };

    let Some(utc_dt) = DateTime::<Utc>::from_timestamp(secs, nanos) else {
        return Vec::new();
    };
    let local_dt: DateTime<Local> = utc_dt.with_timezone(&Local);
    let mut out = vec![
        ToolCandidate {
            text: local_dt.format("%Y-%m-%d %H:%M:%S").to_string(),
            comment: format!("本地时间（{unit_label}）"),
            preedit: raw.to_owned(),
        },
        ToolCandidate {
            text: utc_dt.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            comment: "UTC 时间".into(),
            preedit: raw.to_owned(),
        },
    ];
    if let Some(ld) = solar_to_lunar(local_dt.date_naive()) {
        out.push(ToolCandidate {
            text: ld.format_ganzhi_short(),
            comment: format!("对应农历 · {}年", ld.zodiac),
            preedit: raw.to_owned(),
        });
    }
    out
}
