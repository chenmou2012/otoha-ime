//! 悬浮窗编码行统一格式化器与按音节退格切分点计算。
//!
//! 许可证：GPL-3.0-or-later
//! 规则：
//! - 全拼模式下按解析出的音节边界以 `'` 分隔用户原始键入字符，绝不补全或改写字母（如 `wshizgr → w'shi'z'g'r`）；
//! - 双拼模式下仅显示按音节边界以 `'` 分隔的展开全拼（如小鹤 `veuibuvgqtde` 展示为 `zhe'shi'bu'zheng'que'de`），不显示原始双拼键位；
//! - 未完尾段（如双拼单键 `jbt` 或全拼尾声母 `zhongguor`）在末尾拼接 `'` + 尾键（`jin't` / `zhong'guo'r`），避免逐键击打时闪烁；
//! - 同步返回 `prev_syllable_cut`（相对当前段 `raw` 的保留字节数），供 `Ctrl+BackSpace` 精准回退最后一个完整音节或未完尾段。

use crate::engine::pinyin::ParsedSyllable;

/// 根据当前未确认段原文、是否展开双拼全拼、解析音节路径与可选未完尾段，
/// 生成悬浮窗预编辑展示串及 `Ctrl+BackSpace` 按音节退格后的保留字节长度。
pub(super) fn format_preedit_display(
    raw: &str,
    seg_start: usize,
    expand_double_pinyin: bool,
    active_path: &[ParsedSyllable],
    tail_raw: &str,
) -> (String, usize) {
    if raw.is_empty() || active_path.is_empty() {
        return (raw.to_owned(), 0);
    }

    let mut parts: Vec<&str> = Vec::with_capacity(active_path.len() + 1);
    let mut covered_rel_end = 0usize;
    let mut last_syl_rel_start = 0usize;

    for syl in active_path {
        let rel_start = syl.start.saturating_sub(seg_start);
        let rel_end = syl.end.saturating_sub(seg_start);
        let raw_piece = if rel_start < rel_end
            && rel_end <= raw.len()
            && raw.is_char_boundary(rel_start)
            && raw.is_char_boundary(rel_end)
        {
            covered_rel_end = covered_rel_end.max(rel_end);
            last_syl_rel_start = rel_start;
            raw[rel_start..rel_end].trim_matches('\'')
        } else {
            ""
        };

        if expand_double_pinyin {
            if !syl.pinyin.is_empty() {
                parts.push(syl.pinyin.as_str());
            } else if !raw_piece.is_empty() {
                parts.push(raw_piece);
            }
        } else if !raw_piece.is_empty() {
            parts.push(raw_piece);
        }
    }

    if parts.is_empty() {
        return (raw.to_owned(), 0);
    }

    // 处理已成音节之后的剩余尾段（未完声母、尾随非法键或用户手打的末尾隔音符 `'`）
    let effective_tail = if !tail_raw.is_empty() {
        tail_raw
    } else if covered_rel_end < raw.len() && raw.is_char_boundary(covered_rel_end) {
        &raw[covered_rel_end..]
    } else {
        ""
    };
    let clean_tail = effective_tail.trim_matches('\'');
    let trailing_sep = clean_tail.is_empty() && effective_tail.ends_with('\'');

    let mut out = parts.join("'");
    if !clean_tail.is_empty() {
        out.push('\'');
        out.push_str(clean_tail);
    } else if trailing_sep {
        out.push('\'');
    }

    // 计算 `Ctrl+BackSpace` 保留字节数：
    // 若末尾存在未完尾键或末尾手打隔音符，先清尾段；否则删掉最后一个完整音节及其紧邻前置隔音符 `'`。
    let prev_cut = if !clean_tail.is_empty() || trailing_sep {
        let end = covered_rel_end.min(raw.len());
        if raw.is_char_boundary(end) {
            raw[..end].trim_end_matches('\'').len()
        } else {
            end
        }
    } else {
        let start = last_syl_rel_start.min(raw.len());
        if raw.is_char_boundary(start) {
            raw[..start].trim_end_matches('\'').len()
        } else {
            start
        }
    };

    (out, prev_cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn syl(pinyin: &str, start: usize, end: usize) -> ParsedSyllable {
        ParsedSyllable {
            pinyin: pinyin.to_owned(),
            lex_id: 1,
            start,
            end,
        }
    }

    #[test]
    fn full_pinyin_splits_with_apostrophe_and_computes_syllable_cut() {
        let path = vec![
            syl("wo", 0, 2),
            syl("xi", 2, 4),
            syl("huan", 4, 8),
            syl("ni", 8, 10),
        ];
        assert_eq!(
            format_preedit_display("woxihuanni", 0, false, &path, ""),
            ("wo'xi'huan'ni".to_owned(), 8)
        );

        // 全拼简全混拼：仅分割用户原字符，绝不补全成 `wo'shi'zhong'guo'ren`
        let abbr_path = vec![
            syl("wo", 0, 1),
            syl("shi", 1, 4),
            syl("zhong", 4, 5),
            syl("guo", 5, 6),
            syl("ren", 6, 7),
        ];
        assert_eq!(
            format_preedit_display("wshizgr", 0, false, &abbr_path, ""),
            ("w'shi'z'g'r".to_owned(), 6)
        );

        // 全拼模糊音：保留用户敲的 `zong`，不改写为 `zhong`
        let fuzzy_path = vec![syl("zhong", 0, 4), syl("guo", 4, 7)];
        assert_eq!(
            format_preedit_display("zongguo", 0, false, &fuzzy_path, ""),
            ("zong'guo".to_owned(), 4)
        );

        // 全拼未完尾段：退格先删未完尾键 `r` -> 保留 `zhongguo`(8)
        let partial_path = vec![syl("zhong", 0, 5), syl("guo", 5, 8)];
        assert_eq!(
            format_preedit_display("zhongguor", 0, false, &partial_path, "r"),
            ("zhong'guo'r".to_owned(), 8)
        );

        // 手打隔音符 `xi'an`：删掉 `an` 并一并去掉前置 `'` -> 保留 `xi`(2)
        let xian_path = vec![syl("xi", 0, 2), syl("an", 3, 5)];
        assert_eq!(
            format_preedit_display("xi'an", 0, false, &xian_path, ""),
            ("xi'an".to_owned(), 2)
        );
    }

    #[test]
    fn double_pinyin_displays_expanded_full_pinyin_and_computes_syllable_cut() {
        let raw = "woxihrninikeyihewozdyiqimamn";
        let pairs = [
            ("wo", 0),
            ("xi", 2),
            ("huan", 4),
            ("ni", 6),
            ("ni", 8),
            ("ke", 10),
            ("yi", 12),
            ("he", 14),
            ("wo", 16),
            ("zai", 18),
            ("yi", 20),
            ("qi", 22),
            ("ma", 24),
            ("miao", 26),
        ];
        let path: Vec<ParsedSyllable> = pairs.iter().map(|&(py, st)| syl(py, st, st + 2)).collect();
        assert_eq!(
            format_preedit_display(raw, 0, true, &path, ""),
            ("wo'xi'huan'ni'ni'ke'yi'he'wo'zai'yi'qi'ma'miao".to_owned(), 26)
        );

        // 未完单键尾段 `jbt` -> `jin't`，按音节退格先清 `t` 保留 `jb`(2)
        let p_part = vec![syl("jin", 0, 2)];
        assert_eq!(
            format_preedit_display("jbt", 0, true, &p_part, "t"),
            ("jin't".to_owned(), 2)
        );

        // 单个双拼音节 `jb` -> 按音节退格清空(0)
        assert_eq!(
            format_preedit_display("jb", 0, true, &p_part, ""),
            ("jin".to_owned(), 0)
        );

        // 首键单字母无已成音节 -> 原样返回，退格清空(0)
        assert_eq!(format_preedit_display("j", 0, true, &[], ""), ("j".to_owned(), 0));

        // 局部选词后 `seg_start > 0`
        let sub_path = vec![syl("zhong", 4, 6), syl("guo", 6, 8)];
        assert_eq!(
            format_preedit_display("vsgo", 4, true, &sub_path, ""),
            ("zhong'guo".to_owned(), 2)
        );

        // 双拼紧凑原码模式（expand_double_pinyin = false）：保持 `ve'ui'bu'vg'qt'de` 原码分段
        let compact_path = vec![
            syl("zhe", 0, 2),
            syl("shi", 2, 4),
            syl("bu", 4, 6),
            syl("zheng", 6, 8),
            syl("que", 8, 10),
            syl("de", 10, 12),
        ];
        assert_eq!(
            format_preedit_display("veuibuvgqtde", 0, false, &compact_path, ""),
            ("ve'ui'bu'vg'qt'de".to_owned(), 10)
        );
    }
}
