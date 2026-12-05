//! 预编辑展示光标映射、UTF-8/UTF-16 边界工具、应用标识匹配与方案/字符分类。
//!
//! 许可证：GPL-3.0-or-later

/// 计算预编辑尾段的展示串与视觉光标字节偏移。
///
/// - 光标位于编码末尾时，原样保留后端格式化后的预编辑（全拼分节撇号或双拼展开全拼）；
/// - 光标位于编码中部时，若展示文本除插入的 `'` 外与原始编码逐字节一致（全拼场景），
///   则精确映射光标至带撇号的对应位置；若为双拼展开等非等长展示，则临时回退展示原始编码串，
///   确保左右移光标、插入与删除时所见即所得。
pub fn compute_preedit_display_and_cursor<'a>(
    tail: &'a [u8],
    display_tail: &'a [u8],
    rel_cursor: usize,
) -> (&'a [u8], usize, bool) {
    let clamped = rel_cursor.min(tail.len());
    if display_tail.is_empty() {
        return (tail, clamped, false);
    }
    if clamped == tail.len() {
        return (display_tail, display_tail.len(), true);
    }
    let mut i = 0usize;
    let mut j = 0usize;
    let mut mapped_cursor = 0usize;
    let mut cursor_recorded = false;
    while i < tail.len() || j < display_tail.len() {
        if !cursor_recorded && i == clamped {
            mapped_cursor = j;
            cursor_recorded = true;
        }
        if j < display_tail.len()
            && display_tail[j] == b'\''
            && (i >= tail.len() || tail[i] != b'\'')
        {
            j += 1;
            continue;
        }
        if i >= tail.len() || j >= display_tail.len() || tail[i] != display_tail[j] {
            return (tail, clamped, false);
        }
        i += 1;
        j += 1;
    }
    if !cursor_recorded {
        mapped_cursor = j;
    }
    (display_tail, mapped_cursor, true)
}

/// 将字节偏移向下对齐至合法 UTF-8 字符起始边界。
pub fn clamp_utf8_boundary(text: &[u8], byte_limit: usize) -> usize {
    let mut clamped = byte_limit.min(text.len());
    while clamped > 0 && clamped < text.len() && (text[clamped] & 0xC0) == 0x80 {
        clamped -= 1;
    }
    clamped
}

/// 将 UTF-8 字符串前 `byte_len` 字节转换为 UTF-16 码元个数（供 Windows DirectWrite / macOS NSRange 使用）。
pub fn utf8_prefix_to_utf16_len(text: &[u8], byte_len: usize) -> usize {
    let limit = clamp_utf8_boundary(text, byte_len);
    let mut i = 0usize;
    let mut u16_len = 0usize;
    while i < limit {
        let c = text[i];
        if c < 0x80 {
            i += 1;
            u16_len += 1;
        } else if (c & 0xE0) == 0xC0 {
            i += 2;
            u16_len += 1;
        } else if (c & 0xF0) == 0xE0 {
            i += 3;
            u16_len += 1;
        } else if (c & 0xF8) == 0xF0 {
            i += 4;
            u16_len += 2;
        } else {
            i += 1;
            u16_len += 1;
        }
    }
    u16_len
}

/// 统计 UTF-8 字节串中的 Unicode 码点个数。
pub fn utf8_count(text: &[u8]) -> usize {
    text.iter().filter(|&&b| (b & 0xC0) != 0x80).count()
}

/// 提取 UTF-8 首字符字节切片（用于 `[` 以词定字）。
pub fn utf8_first_char(text: &[u8]) -> &[u8] {
    if text.is_empty() {
        return &[];
    }
    let mut i = 1usize;
    while i < text.len() && (text[i] & 0xC0) == 0x80 {
        i += 1;
    }
    &text[..i]
}

/// 提取 UTF-8 尾字符字节切片（用于 `]` 以词定字）。
pub fn utf8_last_char(text: &[u8]) -> &[u8] {
    if text.is_empty() {
        return &[];
    }
    let mut i = text.len() - 1;
    while i > 0 && (text[i] & 0xC0) == 0x80 {
        i -= 1;
    }
    &text[i..]
}

/// 判断 UTF-8 字节串是否包含任意 CJK 汉字（覆盖扩展区与 `〇`）。
pub fn has_any_hanzi(text: &[u8]) -> bool {
    let mut i = 0usize;
    while i < text.len() {
        let b0 = text[i];
        let (cp, len) = if b0 < 0x80 {
            (u32::from(b0), 1usize)
        } else if (b0 & 0xE0) == 0xC0 && i + 1 < text.len() {
            (
                (u32::from(b0 & 0x1F) << 6) | u32::from(text[i + 1] & 0x3F),
                2usize,
            )
        } else if (b0 & 0xF0) == 0xE0 && i + 2 < text.len() {
            (
                (u32::from(b0 & 0x0F) << 12)
                    | (u32::from(text[i + 1] & 0x3F) << 6)
                    | u32::from(text[i + 2] & 0x3F),
                3usize,
            )
        } else if (b0 & 0xF8) == 0xF0 && i + 3 < text.len() {
            (
                (u32::from(b0 & 0x07) << 18)
                    | (u32::from(text[i + 1] & 0x3F) << 12)
                    | (u32::from(text[i + 2] & 0x3F) << 6)
                    | u32::from(text[i + 3] & 0x3F),
                4usize,
            )
        } else {
            (0u32, 1usize)
        };
        if (0x4E00..=0x9FFF).contains(&cp)
            || (0x3400..=0x4DBF).contains(&cp)
            || (0xF900..=0xFAFF).contains(&cp)
            || (0x20000..=0x323AF).contains(&cp)
            || (0x2F800..=0x2FA1F).contains(&cp)
            || cp == 0x3007
        {
            return true;
        }
        i += len;
    }
    false
}

fn strip_exe_suffix(s: &str) -> &str {
    let b = s.as_bytes();
    if b.len() > 4 && b[b.len() - 4..].eq_ignore_ascii_case(b".exe") {
        &s[..s.len() - 4]
    } else {
        s
    }
}

/// 跨平台应用标识归一化匹配（忽略 ASCII 大小写，兼容 `.exe` 后缀与 macOS Bundle ID 末段）。
pub fn app_id_matches(rule: &str, app: &str) -> bool {
    let r = rule.trim();
    let a = app.trim();
    if r.is_empty() || a.is_empty() {
        return false;
    }
    if r.eq_ignore_ascii_case(a) {
        return true;
    }
    let r_base = strip_exe_suffix(r);
    let a_base = strip_exe_suffix(a);
    if !r_base.is_empty() && r_base.eq_ignore_ascii_case(a_base) {
        return true;
    }
    if !r.contains('.')
        && let Some(dot) = a.rfind('.')
        && dot + 1 < a.len()
    {
        let tail = strip_exe_suffix(&a[dot + 1..]);
        if !tail.is_empty() && r_base.eq_ignore_ascii_case(tail) {
            return true;
        }
    }
    false
}

/// 判断字节是否属于 `=` 工具模式可接受的表达式/函数/单位换算字符。
pub fn is_calc_char(ch: i32) -> bool {
    matches!(
        ch,
        0x30..=0x39
            | 0x41..=0x5A
            | 0x61..=0x7A
            | 0x2B // +
            | 0x2D // -
            | 0x2A // *
            | 0x2F // /
            | 0x5E // ^
            | 0x28 // (
            | 0x29 // )
            | 0x25 // %
            | 0x2E // .
            | 0x2C // ,
            | 0x5F // _
            | 0x3A // :
            | 0x3E // >
    )
}

/// 判断当前 `=` 编码是否命中分类符号快选面板（命中时数字键 `1–9` 与 `-`/`=` 放行给选词与翻页）。
pub fn is_eq_symbol_panel(raw: &str) -> bool {
    let Some(rest) = raw.strip_prefix('=') else {
        return false;
    };
    matches!(
        rest.to_ascii_lowercase().as_str(),
        "sx" | "xh" | "lm" | "sb" | "xb" | "xl" | "jt" | "fh" | "dw" | "bq" | "help"
    )
}

pub fn is_hex_char(ch: i32) -> bool {
    matches!(ch, 0x30..=0x39 | 0x61..=0x66 | 0x41..=0x46)
}

pub fn is_neural_source(src: &str) -> bool {
    matches!(src, "otoha" | "otoha_partial" | "otoha_alt" | "otoha_word")
}

pub fn is_readonly_notice_type(typ: &str) -> bool {
    matches!(
        typ,
        "otoha_offline" | "otoha_busy" | "otoha_no_model" | "otoha_notice"
    )
}

pub fn normalize_cycle_key(raw: &str) -> &'static str {
    let cleaned: String = raw
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .map(|b| (b.to_ascii_lowercase()) as char)
        .collect();
    match cleaned.as_str() {
        "grave" => "grave",
        "off" => "off",
        _ => "tab",
    }
}

pub fn scheme_display_name(scheme_id: &str) -> Option<&'static str> {
    match scheme_id {
        "full_pinyin" => Some("全拼"),
        "flypy" => Some("小鹤双拼"),
        "zrm" => Some("自然码双拼"),
        "mspy" => Some("微软双拼"),
        "sogou" => Some("搜狗双拼"),
        "abc" => Some("智能 ABC"),
        "ziguang" => Some("紫光双拼"),
        "jiajia" => Some("拼音加加"),
        "custom" => Some("自定义双拼"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preedit_cursor_maps_apostrophes_and_falls_back_for_shuangpin() {
        let (vis, cur, used) =
            compute_preedit_display_and_cursor(b"nihao", b"ni'hao", 2);
        assert_eq!(vis, b"ni'hao");
        assert_eq!(cur, 2);
        assert!(used);

        let (vis2, cur2, used2) =
            compute_preedit_display_and_cursor(b"nihao", b"ni'hao", 3);
        assert_eq!(vis2, b"ni'hao");
        assert_eq!(cur2, 4);
        assert!(used2);

        // 双拼展开非等长展示在光标位于中部时回退原编码串
        let (vis3, cur3, used3) =
            compute_preedit_display_and_cursor(b"nh", b"ni'hao", 1);
        assert_eq!(vis3, b"nh");
        assert_eq!(cur3, 1);
        assert!(!used3);

        // 空展示串应回退且 used == false；光标位于末尾应直接返回展示串且 used == true
        let (vis_empty, cur_empty, used_empty) =
            compute_preedit_display_and_cursor(b"nihao", b"", 2);
        assert_eq!((vis_empty, cur_empty, used_empty), (b"nihao".as_slice(), 2, false));

        let (vis_end, cur_end, used_end) =
            compute_preedit_display_and_cursor(b"nh", b"ni'hao", 2);
        assert_eq!((vis_end, cur_end, used_end), (b"ni'hao".as_slice(), 6, true));

        // 展示串末尾多余撇号或不等长尾部须正确对齐/回退
        let (vis_trail, cur_trail, used_trail) =
            compute_preedit_display_and_cursor(b"ni", b"ni'", 1);
        assert_eq!((vis_trail, cur_trail, used_trail), (b"ni'".as_slice(), 1, true));
        let (vis_extra, cur_extra, used_extra) =
            compute_preedit_display_and_cursor(b"ni", b"nix", 1);
        assert_eq!((vis_extra, cur_extra, used_extra), (b"ni".as_slice(), 1, false));
        let (vis_short, cur_short, used_short) =
            compute_preedit_display_and_cursor(b"nix", b"ni", 1);
        assert_eq!((vis_short, cur_short, used_short), (b"nix".as_slice(), 1, false));
    }

    #[test]
    fn utf8_utf16_and_hanzi_helpers_work() {
        let s = "中文😀a";
        assert_eq!(utf8_count(s.as_bytes()), 4);
        assert_eq!(utf8_first_char(s.as_bytes()), "中".as_bytes());
        assert_eq!(utf8_last_char(s.as_bytes()), b"a");
        assert_eq!(utf8_last_char("你好".as_bytes()), "好".as_bytes());
        assert_eq!(utf8_last_char(&[0x80]), &[0x80]);
        // 截断到第二个汉字中间应向下对齐至第一个汉字末尾（3 字节）；首字节为孤立续字节时停在 0
        assert_eq!(clamp_utf8_boundary(s.as_bytes(), 4), 3);
        assert_eq!(clamp_utf8_boundary(&[0x80, b'a'], 0), 0);
        // 2 个 BMP 汉字 + 1 个 4 字节代理对 Emoji = 4 个 UTF-16 码元；含 2 字节拉丁字符与 0x80 非法字节
        assert_eq!(utf8_prefix_to_utf16_len(s.as_bytes(), 10), 4);
        assert_eq!(utf8_prefix_to_utf16_len("é中😀".as_bytes(), 9), 4);
        assert_eq!(utf8_prefix_to_utf16_len(&[0x80], 1), 1);

        assert!(has_any_hanzi(s.as_bytes()));
        assert!(!has_any_hanzi(b"hello 123"));
        assert!(has_any_hanzi("二〇二六".as_bytes()));
        assert!(has_any_hanzi("〇".as_bytes()));
        assert!(has_any_hanzi("\u{3400}".as_bytes()));
        assert!(has_any_hanzi("\u{F900}".as_bytes()));
        assert!(has_any_hanzi("\u{20000}".as_bytes()));
        assert!(has_any_hanzi("\u{2F800}".as_bytes()));
        // 截断的多字节序列与 0x80 字节不得误判为汉字或越界崩溃
        assert!(!has_any_hanzi(&[0x80]));
        assert!(!has_any_hanzi(&[0xC2]));
        assert!(!has_any_hanzi(&[0xE4, 0xB8]));
        assert!(!has_any_hanzi(&[0xF0, 0xA0, 0x80]));
    }

    #[test]
    fn app_id_matching_handles_exe_and_macos_bundle_ids() {
        assert!(app_id_matches("alacritty", "Alacritty.exe"));
        assert!(app_id_matches("Code.exe", "code"));
        assert!(app_id_matches("Terminal", "com.apple.Terminal"));
        assert!(!app_id_matches("com.apple.Safari", "com.apple.Terminal"));
        assert!(!app_id_matches("", "code"));
        assert!(!app_id_matches("code", ""));
        assert!(app_id_matches(".exe", ".exe"));
        assert!(!app_id_matches(".exe", ""));
        // 非 ASCII 应用名（字节长度减去 4 落在多字节字符内部）不应引发切片 panic
        assert!(app_id_matches("微信", "微信.exe"));
        assert!(app_id_matches("记事本", "记事本"));
        assert!(!app_id_matches("记事本", "微信应用"));
    }

    #[test]
    fn scheme_cycle_and_notice_helpers_work() {
        assert_eq!(normalize_cycle_key("  GRAVE "), "grave");
        assert_eq!(normalize_cycle_key("OFF"), "off");
        assert_eq!(normalize_cycle_key("unknown"), "tab");
        assert_eq!(scheme_display_name("flypy"), Some("小鹤双拼"));
        assert_eq!(scheme_display_name("unknown_scheme"), None);
        assert!(is_readonly_notice_type("otoha_busy"));
        assert!(is_readonly_notice_type("otoha_offline"));
        assert!(is_neural_source("otoha_alt"));
        assert!(!is_neural_source("otoha_lex"));
    }
}
