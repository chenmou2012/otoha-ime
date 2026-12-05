//! 离线实用工具箱单元测试。
//!
//! 许可证：GPL-3.0-or-later

use chrono::NaiveDate;

use super::*;
use crate::storage::config::ToolsConfig;

#[test]
fn arithmetic_and_basic_tools_work() {
    assert_eq!(eval_arithmetic("128*64"), Some(8192.0));
    assert_eq!(eval_arithmetic("(2+3)^3 - 5"), Some(120.0));
    assert_eq!(eval_arithmetic("10/0"), None);
    // 深度一元符号与幂链不得触发栈溢出
    let deep_unary = format!("{}1", "-".repeat(5000));
    assert_eq!(eval_arithmetic(&deep_unary), None);
    let deep_power = format!("{}1", "2^".repeat(5000));
    assert_eq!(eval_arithmetic(&deep_power), None);
    let deep_unary_short = format!("{}1", "-".repeat(80));
    assert_eq!(eval_arithmetic(&deep_unary_short), None);
    let deep_power_short = format!("{}1", "2^".repeat(80));
    assert_eq!(eval_arithmetic(&deep_power_short), None);

    let cfg = ToolsConfig::default();
    let calc_cands = evaluate_tools("=2^10", &cfg);
    assert_eq!(calc_cands[0].text, "1024");
    assert_eq!(calc_cands[2].text, "壹仟零贰拾肆元整");
    assert!(!evaluate_tools("date", &cfg).is_empty());
    assert!(!evaluate_tools("time", &cfg).is_empty());
    assert!(!evaluate_tools("datetime", &cfg).is_empty());
    assert!(!evaluate_tools("timestamp", &cfg).is_empty());
    assert!(!evaluate_tools("utc", &cfg).is_empty());
    assert!(!evaluate_tools("lunar", &cfg).is_empty());
    assert!(!evaluate_tools("uuid", &cfg).is_empty());
    let hex_cands = evaluate_tools("hex", &cfg);
    assert_eq!(hex_cands.len(), 2);
    assert_eq!(hex_cands[0].text.len(), 32);
    assert_eq!(hex_cands[1].text.len(), 64);
    assert_eq!(evaluate_tools("u+4e2d", &cfg)[0].text, "中");

    // 极小负数小数不得格式化为 "-0"；除零/模零/非有限幂与超长表达式返回 None
    assert_eq!(calc::format_number(-4e-9), "0");
    assert_eq!(calc::format_number(4e-9), "0");
    assert_eq!(calc::format_number(-0.0), "0");
    assert_eq!(calc::format_number(1.25), "1.25");
    assert_eq!(eval_arithmetic("10%0"), None);
    assert_eq!(eval_arithmetic("10/2"), Some(5.0));
    assert_eq!(eval_arithmetic("1.5 + 2.25"), Some(3.75));
    assert_eq!(eval_arithmetic("."), None);
    assert_eq!(eval_arithmetic("1..2"), None);
    assert_eq!(eval_arithmetic(&format!("{}1", " ".repeat(255))), Some(1.0));
    assert_eq!(eval_arithmetic(&format!("{}1", " ".repeat(256))), None);
    assert_eq!(eval_arithmetic("(-2)^0.5"), None);
    assert_eq!(eval_arithmetic(&"1+".repeat(130)), None);
    assert_eq!(eval_arithmetic("+(-5) * 2 + 10 % 3"), Some(-9.0));
    assert!(evaluate_tools("=1/0", &cfg).is_empty());
    assert_eq!(evaluate_tools("=", &cfg)[0].text, "=");
    assert!(evaluate_tools("u+0007", &cfg).is_empty());
    assert!(evaluate_tools("u+110000", &cfg).is_empty());
}

#[test]
fn bare_keyword_short_aliases_are_strictly_disabled() {
    let cfg = ToolsConfig::default();
    for forbidden in [
        "rq", "sj", "dt", "xq", "ts", "week", "nl", "zt", "mt", "ulid", "pwd", "fh", "sx",
    ] {
        assert!(
            evaluate_tools(forbidden, &cfg).is_empty(),
            "裸缩写 `{forbidden}` 不应触发工具（避免双拼冲突）"
        );
    }
}

#[test]
fn scientific_calc_and_radix_work() {
    assert_eq!(eval_arithmetic("sqrt(144)"), Some(12.0));
    assert_eq!(eval_arithmetic("sqrt(-1)"), None);
    assert_eq!(eval_arithmetic("abs(-42.5)"), Some(42.5));
    assert!((eval_arithmetic("sin(pi/2)").unwrap() - 1.0).abs() < 1e-12);
    assert!((eval_arithmetic("cos(0)").unwrap() - 1.0).abs() < 1e-12);
    assert!((eval_arithmetic("ln(e)").unwrap() - 1.0).abs() < 1e-12);
    assert_eq!(eval_arithmetic("log2(1024)"), Some(10.0));
    assert_eq!(eval_arithmetic("log10(1000)"), Some(3.0));
    assert_eq!(eval_arithmetic("floor(3.9)"), Some(3.0));
    assert_eq!(eval_arithmetic("ceil(3.1)"), Some(4.0));
    assert_eq!(eval_arithmetic("round(3.5)"), Some(4.0));
    assert_eq!(eval_arithmetic("min(7, 3)"), Some(3.0));
    assert_eq!(eval_arithmetic("max(7, 3)"), Some(7.0));
    assert_eq!(eval_arithmetic("0xff + 1"), Some(256.0));
    assert_eq!(eval_arithmetic("0b1010 * 2"), Some(20.0));
    assert_eq!(eval_arithmetic("0o755"), Some(493.0));
    assert_eq!(eval_arithmetic("0xGG"), None);
    assert_eq!(eval_arithmetic("0b12"), None);

    let cfg = ToolsConfig::default();
    let h = evaluate_tools("=hex(255)", &cfg);
    assert_eq!(h[0].text, "0xFF");
    assert_eq!(h[1].text, "ff");
    assert_eq!(h[2].text, "255");

    let b = evaluate_tools("=bin(42)", &cfg);
    assert_eq!(b[0].text, "0b101010");
    assert_eq!(b[1].text, "101010");

    let o = evaluate_tools("=oct(493)", &cfg);
    assert_eq!(o[0].text, "0o755");

    let r = evaluate_tools("=0xff+1", &cfg);
    assert_eq!(r[0].text, "256");
    assert!(r.iter().any(|c| c.text == "0x100"));
    assert!(r.iter().any(|c| c.text == "0b100000000"));
}

#[test]
fn unit_converter_works_across_six_domains() {
    let cfg = ToolsConfig::default();

    // 长度
    let len = evaluate_tools("=100km>mi", &cfg);
    assert_eq!(len[0].text, "62.1371 mi");
    assert_eq!(len[1].text, "62.1371");

    // 冒号语法
    let len_colon = evaluate_tools("=100km:m", &cfg);
    assert_eq!(len_colon[0].text, "100000 m");

    // 温度（含负温）
    assert_eq!(evaluate_tools("=37c>f", &cfg)[0].text, "98.6 °F");
    assert_eq!(evaluate_tools("=-40c>f", &cfg)[0].text, "-40 °F");
    assert_eq!(evaluate_tools("=0c>k", &cfg)[0].text, "273.15 K");

    // 质量
    assert_eq!(evaluate_tools("=65kg>jin", &cfg)[0].text, "130 斤");

    // 存储（SI 与 IEC）
    assert_eq!(evaluate_tools("=16gib>mib", &cfg)[0].text, "16384 MiB");
    assert_eq!(evaluate_tools("=16gb>mib", &cfg)[0].text, "15258.7891 MiB");

    // 面积与速度
    assert_eq!(evaluate_tools("=1ha>mu", &cfg)[0].text, "15 亩");
    assert_eq!(evaluate_tools("=36kmh>mps", &cfg)[0].text, "10 m/s");

    // 单单位自动推荐
    let auto = evaluate_tools("=100km", &cfg);
    assert!(auto.iter().any(|c| c.text == "62.1371 mi"));
    assert!(auto.iter().any(|c| c.text == "100000 m"));

    // 跨类转换失败返回空
    assert!(evaluate_tools("=100km>kg", &cfg).is_empty());
}

#[test]
fn rmb_uppercase_and_cn_numeral_work() {
    assert_eq!(numeral::format_rmb_uppercase(0.0).as_deref(), Some("零元整"));
    assert_eq!(
        numeral::format_rmb_uppercase(10.0).as_deref(),
        Some("壹拾元整")
    );
    assert_eq!(
        numeral::format_rmb_uppercase(100.05).as_deref(),
        Some("壹佰元零伍分")
    );
    assert_eq!(
        numeral::format_rmb_uppercase(1234.56).as_deref(),
        Some("壹仟贰佰叁拾肆元伍角陆分")
    );
    assert_eq!(
        numeral::format_rmb_uppercase(10000.0).as_deref(),
        Some("壹万元整")
    );
    assert_eq!(
        numeral::format_rmb_uppercase(100500.3).as_deref(),
        Some("壹拾万零伍佰元叁角整")
    );
    assert_eq!(
        numeral::format_rmb_uppercase(0.05).as_deref(),
        Some("伍分")
    );
    assert_eq!(
        numeral::format_rmb_currency(1234567.89).as_deref(),
        Some("¥1,234,567.89")
    );

    assert_eq!(
        numeral::format_cn_number(1234.56).as_deref(),
        Some("一千二百三十四点五六")
    );
    assert_eq!(numeral::format_cn_number(15.0).as_deref(), Some("十五"));
    assert_eq!(
        numeral::format_cn_number(-102.5).as_deref(),
        Some("负一百零二点五")
    );

    let cfg = ToolsConfig::default();
    let rmb = evaluate_tools("=rmb(1234.56)", &cfg);
    assert_eq!(rmb[0].text, "壹仟贰佰叁拾肆元伍角陆分");
    assert_eq!(rmb[1].text, "¥1,234.56");
    let cn = evaluate_tools("=cn(1234.56)", &cfg);
    assert_eq!(cn[0].text, "一千二百三十四点五六");
}

#[test]
fn lunar_calendar_matches_known_historical_dates() {
    let cases = [
        ((1900, 1, 31), 1900, 1, 1, false, "庚子年正月初一", "鼠"),
        ((2020, 5, 23), 2020, 4, 1, true, "庚子年闰四月初一", "鼠"),
        ((2023, 11, 15), 2023, 10, 3, false, "癸卯年十月初三", "兔"),
        ((2024, 2, 10), 2024, 1, 1, false, "甲辰年正月初一", "龙"),
        ((2025, 1, 29), 2025, 1, 1, false, "乙巳年正月初一", "蛇"),
        ((2026, 2, 17), 2026, 1, 1, false, "丙午年正月初一", "马"),
        ((2026, 12, 13), 2026, 11, 5, false, "丙午年冬月初五", "马"),
    ];
    for ((y, m, d), ly, lm, ld, leap, short, zodiac) in cases {
        let dt = NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let res = calendar::solar_to_lunar(dt).unwrap();
        assert_eq!(
            (res.year, res.month, res.day, res.is_leap),
            (ly, lm, ld, leap),
            "date {y}-{m:02}-{d:02}"
        );
        assert_eq!(res.format_ganzhi_short(), short);
        assert_eq!(res.zodiac, zodiac);
    }

    // 二十四节气抽检（2026-02-04 立春、2026-12-22 冬至）
    let lichun = calendar::solar_to_lunar(NaiveDate::from_ymd_opt(2026, 2, 4).unwrap()).unwrap();
    assert_eq!(lichun.solar_term, Some("立春"));
    let dongzhi = calendar::solar_to_lunar(NaiveDate::from_ymd_opt(2026, 12, 22).unwrap()).unwrap();
    assert_eq!(dongzhi.solar_term, Some("冬至"));
}

#[test]
fn timestamp_decoder_and_eq_date_helpers_work() {
    let cfg = ToolsConfig::default();

    // 秒 / 毫秒 / 微秒 / 纳秒自动识别（1700000000 = 2023-11-14T22:13:20Z）
    for input in [
        "=ts(1700000000)",
        "=ts(1700000000000)",
        "=ts(1700000000000000)",
        "=ts(1700000000000000000)",
    ] {
        let cands = evaluate_tools(input, &cfg);
        assert!(cands.len() >= 2, "{input}");
        assert_eq!(cands[1].text, "2023-11-14T22:13:20Z", "{input}");
    }

    assert!(!evaluate_tools("=week", &cfg).is_empty());
    let d_prev = evaluate_tools("=date-1", &cfg);
    assert!(d_prev.len() >= 2);
    let d_next = evaluate_tools("=date+7", &cfg);
    assert!(d_next.len() >= 2);
    assert!(evaluate_tools("=date+999999", &cfg).is_empty());
}

#[test]
fn random_generators_format_and_bounds_work() {
    let cfg = ToolsConfig::default();

    let ulid = evaluate_tools("=ulid", &cfg);
    assert_eq!(ulid.len(), 1);
    assert_eq!(ulid[0].text.len(), 26);
    assert!(ulid[0].text.bytes().all(|b| b.is_ascii_alphanumeric()));

    let pwd_default = evaluate_tools("=pwd", &cfg);
    assert_eq!(pwd_default.len(), 2);
    assert_eq!(pwd_default[0].text.len(), 16);
    assert_eq!(pwd_default[1].text.len(), 16);

    // 长度上下界钳制
    let pwd_small = evaluate_tools("=pwd(2)", &cfg);
    assert_eq!(pwd_small[0].text.len(), 8);
    let pwd_big = evaluate_tools("=pwd(128)", &cfg);
    assert_eq!(pwd_big[0].text.len(), 64);

    let rhex = evaluate_tools("=rhex(24)", &cfg);
    assert_eq!(rhex[0].text.len(), 48);
    assert!(rhex[0].text.bytes().all(|b| b.is_ascii_hexdigit()));
}

#[test]
fn symbol_panels_and_templates_work() {
    let cfg = ToolsConfig::default();
    for code in [
        "=fh", "=sx", "=jt", "=xh", "=lm", "=xl", "=sb", "=xb", "=dw", "=bq", "=help",
    ] {
        let panel = evaluate_tools(code, &cfg);
        assert!(!panel.is_empty(), "面板 {code} 不应为空");
    }
    assert_eq!(evaluate_tools("=fh", &cfg)[0].text, "「");
    assert_eq!(evaluate_tools("=fh", &cfg)[1].text, "」");

    // 符号联想与动态短语模板回归
    assert!(lookup_builtin_symbols("直角引号").contains(&"「」"));
    assert!(lookup_builtin_symbols("箭头").contains(&"→"));
    assert!(lookup_builtin_symbols("不等于").contains(&"≠"));
    assert!(lookup_builtin_symbols("阿尔法").contains(&"α"));

    assert_eq!(expand_phrase_template("纯静态文本"), "纯静态文本");
    let expanded = expand_phrase_template(
        "日期:$date\n时间:$hm\n农历:$lunar\nUTC:$utc\nULID:$ulid\n价格:$$100\n保留:$date_raw",
    );
    assert!(expanded.contains("价格:$100"));
    assert!(expanded.contains("保留:$date_raw"));
    assert!(!expanded.contains("$date\n"));
    assert!(!expanded.contains("$lunar"));
    assert!(!expanded.contains("$utc"));
    assert!(!expanded.contains("$ulid"));
    assert!(expanded.contains('年'));
    assert!(expanded.contains('Z'));
}
