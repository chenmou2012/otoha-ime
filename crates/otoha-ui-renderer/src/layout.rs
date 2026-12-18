//! 基于 cosmic-text 的候选框排版与精确逐字几何测算（支持横排/竖排与命中测试）。

use std::collections::HashMap;

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight};

use crate::tokens::{
    ITEM_GAP_H, ITEM_GAP_V, ITEM_PAD_LEFT, ITEM_PAD_RIGHT, ITEM_PAD_Y, LABEL_TEXT_GAP,
    PAGER_BTN_H, PAGER_BTN_W, PANEL_PAD_X, PANEL_PAD_Y, PREEDIT_PAD_X, PREEDIT_PAD_Y,
    SHADOW_BOTTOM, SHADOW_LEFT, SHADOW_RIGHT, SHADOW_TOP, TEXT_COMMENT_GAP, VERTICAL_MIN_W,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct LogicalRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl LogicalRect {
    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Debug, Clone)]
pub struct CandidateInput {
    pub label: String,
    pub text: String,
    pub comment: String,
    pub underline_start: usize,
    pub underline_end: usize,
}

#[derive(Debug, Clone, Default)]
pub struct PanelSnapshot {
    pub preedit: String,
    pub preedit_cursor: Option<usize>,
    pub aux_up: String,
    pub aux_down: String,
    pub candidates: Vec<CandidateInput>,
    pub cursor_index: Option<usize>,
    pub has_prev_page: bool,
    pub has_next_page: bool,
    pub visible: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct RenderConfig {
    pub theme: crate::tokens::ThemeMode,
    pub layout_vertical: bool,
    pub reduced_motion: bool,
    pub show_preedit: bool,
    pub font_size_px: f32,
    pub scale_factor: f32,
}

/// 启动期探测并锁定的字体回退链（简体中文优先 + 西文无衬线 + 等宽数字序号）。
#[derive(Debug, Clone, Default)]
pub struct ResolvedFonts {
    pub cjk_sc: Option<String>,
    pub latin_sans: Option<String>,
    pub label_mono: Option<String>,
}

const SC_FONT_PRIORITY: &[&str] = &[
    "Noto Sans CJK SC",
    "Noto Sans SC",
    "Source Han Sans SC",
    "Source Han Sans CN",
    "MiSans",
    "HarmonyOS Sans SC",
    "PingFang SC",
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "WenQuanYi Micro Hei",
    "WenQuanYi Zen Hei",
];

const LATIN_SANS_PRIORITY: &[&str] = &[
    "Inter",
    "Geist",
    "Noto Sans",
    "Segoe UI",
    "SF Pro Text",
    "Roboto",
    "DejaVu Sans",
    "Liberation Sans",
];

const LABEL_MONO_PRIORITY: &[&str] = &[
    "Geist Mono",
    "JetBrains Mono",
    "JetBrains Mono NL",
    "Noto Sans Mono",
    "Cascadia Mono",
    "DejaVu Sans Mono",
    "Liberation Mono",
];

impl ResolvedFonts {
    /// 扫描已加载的系统字体库，按简体优先链锁定默认 sans-serif，彻底避免回退至 JP/TC 字形。
    pub fn detect_and_lock(font_system: &mut FontSystem) -> Self {
        let mut available: HashMap<String, String> = HashMap::new();
        for face in font_system.db().faces() {
            for (fam, _) in &face.families {
                available
                    .entry(fam.to_ascii_lowercase())
                    .or_insert_with(|| fam.clone());
            }
        }
        let pick = |list: &[&str]| -> Option<String> {
            list.iter()
                .find_map(|name| available.get(&name.to_ascii_lowercase()).cloned())
        };

        let cjk_sc = pick(SC_FONT_PRIORITY);
        let latin_sans = pick(LATIN_SANS_PRIORITY);
        let label_mono = pick(LABEL_MONO_PRIORITY);

        if let Some(sc) = &cjk_sc {
            font_system.db_mut().set_sans_serif_family(sc.clone());
        }
        if let Some(mono) = &label_mono {
            font_system.db_mut().set_monospace_family(mono.clone());
        }

        Self {
            cjk_sc,
            latin_sans,
            label_mono,
        }
    }

    pub fn cjk_family(&self) -> Family<'_> {
        self.cjk_sc
            .as_deref()
            .map(Family::Name)
            .unwrap_or(Family::SansSerif)
    }

    pub fn preedit_family(&self, text: &str) -> Family<'_> {
        if text.is_ascii()
            && let Some(latin) = self.latin_sans.as_deref()
        {
            return Family::Name(latin);
        }
        self.cjk_family()
    }

    pub fn label_family(&self) -> Family<'_> {
        self.label_mono
            .as_deref()
            .map(Family::Name)
            .unwrap_or(Family::Monospace)
    }
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            theme: crate::tokens::ThemeMode::Dark,
            layout_vertical: false,
            reduced_motion: false,
            show_preedit: true,
            font_size_px: 17.5,
            scale_factor: 1.0,
        }
    }
}

pub struct ShapedText {
    pub buffer: Buffer,
    pub width: f32,
    pub height: f32,
}

pub struct PreeditRowLayout {
    pub preedit: Option<ShapedText>,
    pub preedit_x: f32,
    pub preedit_y: f32,
    pub caret_x: Option<f32>,
    pub aux_up: Option<ShapedText>,
    pub aux_up_x: f32,
    pub aux_up_y: f32,
    pub divider_y: f32,
    pub row_h: f32,
}

pub struct CandidateLayout {
    pub index: usize,
    pub rect: LogicalRect,
    pub label: Option<ShapedText>,
    pub label_x: f32,
    pub label_y: f32,
    pub text: ShapedText,
    pub text_x: f32,
    pub text_y: f32,
    pub comment: Option<ShapedText>,
    pub comment_x: f32,
    pub comment_y: f32,
    /// 相对 text_x 的神经下划线区间 (x0, x1)
    pub underline_x: Option<(f32, f32)>,
    pub text_raw: String,
}

pub struct AuxDownLayout {
    pub text: ShapedText,
    pub x: f32,
    pub y: f32,
    pub divider_y: f32,
}

pub struct PanelLayout {
    /// 面板卡片自身逻辑宽高（不含阴影外边距）
    pub panel_w: f32,
    pub panel_h: f32,
    /// 整个弹窗表面逻辑宽高（含阴影外边距）
    pub total_w: f32,
    pub total_h: f32,
    pub preedit_row: Option<PreeditRowLayout>,
    pub candidates: Vec<CandidateLayout>,
    pub cursor_index: Option<usize>,
    pub prev_btn: Option<LogicalRect>,
    pub next_btn: Option<LogicalRect>,
    pub has_prev_page: bool,
    pub has_next_page: bool,
    pub aux_down: Option<AuxDownLayout>,
}

impl PanelLayout {
    pub fn empty() -> Self {
        Self {
            panel_w: 0.0,
            panel_h: 0.0,
            total_w: 0.0,
            total_h: 0.0,
            preedit_row: None,
            candidates: Vec::new(),
            cursor_index: None,
            prev_btn: None,
            next_btn: None,
            has_prev_page: false,
            has_next_page: false,
            aux_down: None,
        }
    }

    pub fn active_pill_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let idx = self.cursor_index?;
        let item = self.candidates.get(idx)?;
        Some((item.rect.x, item.rect.y, item.rect.w, item.rect.h))
    }

    pub fn hit_test(&self, logical_x: f32, logical_y: f32) -> i32 {
        // 转换到面板内部坐标系（扣除阴影外边距）
        let px = logical_x - SHADOW_LEFT;
        let py = logical_y - SHADOW_TOP;
        if let Some(r) = self.prev_btn
            && r.contains(px, py)
        {
            return -2;
        }
        if let Some(r) = self.next_btn
            && r.contains(px, py)
        {
            return -3;
        }
        for c in &self.candidates {
            if c.rect.contains(px, py) {
                return c.index as i32;
            }
        }
        -1
    }
}

pub fn shape_single_line(
    font_system: &mut FontSystem,
    text: &str,
    font_size: f32,
    line_height: f32,
    weight: Weight,
    family: Family<'_>,
) -> ShapedText {
    let mut buffer = Buffer::new(font_system, Metrics::new(font_size, line_height));
    buffer.set_size(font_system, None, None);
    let attrs = Attrs::new().family(family).weight(weight);
    buffer.set_text(font_system, text, attrs, Shaping::Advanced);
    buffer.shape_until_scroll(font_system, false);

    let mut width = 0.0_f32;
    for run in buffer.layout_runs() {
        width = width.max(run.line_w);
    }
    ShapedText {
        buffer,
        width: width.ceil(),
        height: line_height,
    }
}

/// 在单行 cosmic-text Buffer 内求指定 UTF-8 字节区间 `[start_byte, end_byte)` 的精确 X 像素区间。
pub fn byte_range_x_span(buffer: &Buffer, start_byte: usize, end_byte: usize) -> Option<(f32, f32)> {
    if start_byte >= end_byte {
        return None;
    }
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            if glyph.end > start_byte && glyph.start < end_byte {
                min_x = min_x.min(glyph.x);
                max_x = max_x.max(glyph.x + glyph.w);
            }
        }
    }
    if min_x.is_finite() && max_x.is_finite() && max_x > min_x {
        Some((min_x, max_x))
    } else {
        None
    }
}

/// 在单行 Buffer 内求指定 UTF-8 字节偏移处的光标 X 坐标。
pub fn cursor_byte_to_x(buffer: &Buffer, byte_offset: usize) -> f32 {
    if byte_offset == 0 {
        return 0.0;
    }
    let mut end_x = 0.0_f32;
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            if byte_offset <= glyph.start {
                return glyph.x;
            }
            if byte_offset < glyph.end {
                let frac = (byte_offset - glyph.start) as f32
                    / (glyph.end - glyph.start).max(1) as f32;
                return glyph.x + glyph.w * frac;
            }
            end_x = end_x.max(glyph.x + glyph.w);
        }
    }
    end_x
}

pub fn build_layout(
    font_system: &mut FontSystem,
    fonts: &ResolvedFonts,
    snap: &PanelSnapshot,
    cfg: &RenderConfig,
) -> PanelLayout {
    let base_fs = cfg.font_size_px.clamp(11.0, 28.0);
    let base_lh = (base_fs * 1.38).round();
    let label_fs = (base_fs * 0.82).round().max(11.0);
    let label_lh = (label_fs * 1.35).round();
    let comment_fs = (base_fs * 0.72).round().max(10.0);
    let comment_lh = (comment_fs * 1.35).round();
    let preedit_fs = (base_fs * 0.90).round().max(12.0);
    let preedit_lh = (preedit_fs * 1.36).round();

    let show_preedit_str = cfg.show_preedit && !snap.preedit.is_empty();
    let show_aux_up = !snap.aux_up.is_empty();
    let has_header = show_preedit_str || show_aux_up;

    let mut cur_y = PANEL_PAD_Y;
    let mut max_content_w = 0.0_f32;

    // 1. 顶部预编辑 / AuxUp 行
    let preedit_row = if has_header {
        let mut x = PANEL_PAD_X + PREEDIT_PAD_X;
        let y = cur_y + PREEDIT_PAD_Y;

        let aux_shaped = if show_aux_up {
            let st = shape_single_line(
                font_system,
                &snap.aux_up,
                preedit_fs,
                preedit_lh,
                Weight::NORMAL,
                fonts.cjk_family(),
            );
            let ax = x;
            x += st.width + if show_preedit_str { 8.0 } else { 0.0 };
            Some((st, ax))
        } else {
            None
        };

        let (pre_shaped, pre_x, caret_x) = if show_preedit_str {
            let st = shape_single_line(
                font_system,
                &snap.preedit,
                preedit_fs,
                preedit_lh,
                Weight::MEDIUM,
                fonts.preedit_family(&snap.preedit),
            );
            let px = x;
            let cx = snap
                .preedit_cursor
                .map(|c| px + cursor_byte_to_x(&st.buffer, c.min(snap.preedit.len())));
            x += st.width + 2.0;
            (Some(st), px, cx)
        } else {
            (None, x, None)
        };

        let header_w = x + PREEDIT_PAD_X - PANEL_PAD_X;
        max_content_w = max_content_w.max(header_w);

        let row_h = preedit_lh + PREEDIT_PAD_Y * 2.0;
        let divider_y = cur_y + row_h + 2.0;
        cur_y = divider_y + if snap.candidates.is_empty() { 0.0 } else { 5.0 };

        let (aux_up, aux_up_x) = match aux_shaped {
            Some((st, ax)) => (Some(st), ax),
            None => (None, 0.0),
        };

        Some(PreeditRowLayout {
            preedit: pre_shaped,
            preedit_x: pre_x,
            preedit_y: y,
            caret_x,
            aux_up,
            aux_up_x,
            aux_up_y: y,
            divider_y,
            row_h,
        })
    } else {
        None
    };

    // 2. 候选词排版
    let show_pager = snap.has_prev_page || snap.has_next_page;
    let pager_total_w = if show_pager { PAGER_BTN_W * 2.0 + 4.0 } else { 0.0 };

    let mut candidates = Vec::with_capacity(snap.candidates.len());
    let mut prev_btn = None;
    let mut next_btn = None;

    if !snap.candidates.is_empty() {
        let item_h = base_lh + ITEM_PAD_Y * 2.0;

        if cfg.layout_vertical {
            // 竖排：测量每行自然宽度后统一拉齐
            struct RowDraft {
                idx: usize,
                label: Option<ShapedText>,
                text: ShapedText,
                comment: Option<ShapedText>,
                underline_x: Option<(f32, f32)>,
                text_raw: String,
                min_w: f32,
            }

            let mut drafts = Vec::with_capacity(snap.candidates.len());
            let mut max_label_w = 0.0_f32;
            for (idx, c) in snap.candidates.iter().enumerate() {
                let is_active = snap.cursor_index == Some(idx);
                let label_trim = c.label.trim();
                let label = if !label_trim.is_empty() {
                    let st = shape_single_line(
                        font_system,
                        label_trim,
                        label_fs,
                        label_lh,
                        if is_active { Weight::SEMIBOLD } else { Weight::MEDIUM },
                        fonts.label_family(),
                    );
                    max_label_w = max_label_w.max(st.width);
                    Some(st)
                } else {
                    None
                };
                let text = shape_single_line(
                    font_system,
                    &c.text,
                    base_fs,
                    base_lh,
                    if is_active { Weight::MEDIUM } else { Weight::NORMAL },
                    fonts.cjk_family(),
                );
                let underline_x = if c.underline_end > c.underline_start {
                    byte_range_x_span(&text.buffer, c.underline_start, c.underline_end)
                } else {
                    None
                };
                let comment = if !c.comment.is_empty() {
                    Some(shape_single_line(
                        font_system,
                        &c.comment,
                        comment_fs,
                        comment_lh,
                        Weight::NORMAL,
                        fonts.cjk_family(),
                    ))
                } else {
                    None
                };
                drafts.push(RowDraft {
                    idx,
                    label,
                    text,
                    comment,
                    underline_x,
                    text_raw: c.text.clone(),
                    min_w: 0.0,
                });
            }

            let mut col_w = VERTICAL_MIN_W.max(max_content_w);
            for d in &mut drafts {
                let mut w = ITEM_PAD_LEFT + ITEM_PAD_RIGHT + d.text.width;
                if max_label_w > 0.0 {
                    w += max_label_w + LABEL_TEXT_GAP + 2.0;
                }
                if let Some(cm) = &d.comment {
                    w += TEXT_COMMENT_GAP + 8.0 + cm.width;
                }
                d.min_w = w;
                col_w = col_w.max(w);
            }
            max_content_w = max_content_w.max(col_w);

            for d in drafts {
                let rect = LogicalRect {
                    x: PANEL_PAD_X,
                    y: cur_y,
                    w: col_w,
                    h: item_h,
                };
                let mut x = rect.x + ITEM_PAD_LEFT;
                let label_x = x;
                let label_y = rect.y + (item_h - label_lh) * 0.5;
                if max_label_w > 0.0 {
                    x += max_label_w + LABEL_TEXT_GAP + 2.0;
                }
                let text_x = x;
                let text_y = rect.y + (item_h - base_lh) * 0.5;
                let (comment_x, comment_y) = if let Some(cm) = &d.comment {
                    (
                        (rect.x + rect.w - ITEM_PAD_RIGHT - cm.width).max(text_x + d.text.width + TEXT_COMMENT_GAP),
                        rect.y + (item_h - comment_lh) * 0.5,
                    )
                } else {
                    (0.0, 0.0)
                };

                candidates.push(CandidateLayout {
                    index: d.idx,
                    rect,
                    label: d.label,
                    label_x,
                    label_y,
                    text: d.text,
                    text_x,
                    text_y,
                    comment: d.comment,
                    comment_x,
                    comment_y,
                    underline_x: d.underline_x,
                    text_raw: d.text_raw,
                });
                cur_y += item_h + ITEM_GAP_V;
            }
            cur_y -= ITEM_GAP_V;

            if show_pager {
                let py = cur_y + 4.0;
                let rx = PANEL_PAD_X + col_w;
                next_btn = Some(LogicalRect {
                    x: rx - PAGER_BTN_W,
                    y: py,
                    w: PAGER_BTN_W,
                    h: PAGER_BTN_H,
                });
                prev_btn = Some(LogicalRect {
                    x: rx - PAGER_BTN_W * 2.0 - 2.0,
                    y: py,
                    w: PAGER_BTN_W,
                    h: PAGER_BTN_H,
                });
                cur_y = py + PAGER_BTN_H;
            }
        } else {
            // 横排：单行紧凑展开
            let mut cur_x = PANEL_PAD_X;
            for (idx, c) in snap.candidates.iter().enumerate() {
                let is_active = snap.cursor_index == Some(idx);
                let label_trim = c.label.trim();
                let label = if !label_trim.is_empty() {
                    Some(shape_single_line(
                        font_system,
                        label_trim,
                        label_fs,
                        label_lh,
                        if is_active { Weight::SEMIBOLD } else { Weight::MEDIUM },
                        fonts.label_family(),
                    ))
                } else {
                    None
                };
                let text = shape_single_line(
                    font_system,
                    &c.text,
                    base_fs,
                    base_lh,
                    if is_active { Weight::MEDIUM } else { Weight::NORMAL },
                    fonts.cjk_family(),
                );
                let underline_x = if c.underline_end > c.underline_start {
                    byte_range_x_span(&text.buffer, c.underline_start, c.underline_end)
                } else {
                    None
                };
                let comment = if !c.comment.is_empty() {
                    Some(shape_single_line(
                        font_system,
                        &c.comment,
                        comment_fs,
                        comment_lh,
                        Weight::NORMAL,
                        fonts.cjk_family(),
                    ))
                } else {
                    None
                };

                let mut inner_x = cur_x + ITEM_PAD_LEFT;
                let label_x = inner_x;
                let label_y = cur_y + (item_h - label_lh) * 0.5;
                if let Some(lb) = &label {
                    inner_x += lb.width + LABEL_TEXT_GAP;
                }
                let text_x = inner_x;
                let text_y = cur_y + (item_h - base_lh) * 0.5;
                inner_x += text.width;

                let (comment_x, comment_y) = if let Some(cm) = &comment {
                    inner_x += TEXT_COMMENT_GAP;
                    let cx = inner_x;
                    inner_x += cm.width;
                    (cx, cur_y + (item_h - comment_lh) * 0.5)
                } else {
                    (0.0, 0.0)
                };

                let item_w = (inner_x + ITEM_PAD_RIGHT) - cur_x;
                candidates.push(CandidateLayout {
                    index: idx,
                    rect: LogicalRect {
                        x: cur_x,
                        y: cur_y,
                        w: item_w,
                        h: item_h,
                    },
                    label,
                    label_x,
                    label_y,
                    text,
                    text_x,
                    text_y,
                    comment,
                    comment_x,
                    comment_y,
                    underline_x,
                    text_raw: c.text.clone(),
                });
                cur_x += item_w + ITEM_GAP_H;
            }
            if !candidates.is_empty() {
                cur_x -= ITEM_GAP_H;
            }
            let row_w = (cur_x - PANEL_PAD_X) + if show_pager { 6.0 + pager_total_w } else { 0.0 };
            max_content_w = max_content_w.max(row_w);

            if show_pager {
                let pager_y = cur_y + (item_h - PAGER_BTN_H) * 0.5;
                let right_x = PANEL_PAD_X + max_content_w;
                next_btn = Some(LogicalRect {
                    x: right_x - PAGER_BTN_W,
                    y: pager_y,
                    w: PAGER_BTN_W,
                    h: PAGER_BTN_H,
                });
                prev_btn = Some(LogicalRect {
                    x: right_x - PAGER_BTN_W * 2.0 - 2.0,
                    y: pager_y,
                    w: PAGER_BTN_W,
                    h: PAGER_BTN_H,
                });
            }
            cur_y += item_h;
        }
    }

    // 3. 可选底部 AuxDown 提示行
    let aux_down = if !snap.aux_down.is_empty() {
        let divider_y = cur_y + 5.0;
        let st = shape_single_line(
            font_system,
            &snap.aux_down,
            comment_fs,
            comment_lh,
            Weight::NORMAL,
            fonts.cjk_family(),
        );
        max_content_w = max_content_w.max(st.width + PREEDIT_PAD_X * 2.0);
        let y = divider_y + 5.0;
        cur_y = y + st.height + 2.0;
        Some(AuxDownLayout {
            text: st,
            x: PANEL_PAD_X + PREEDIT_PAD_X,
            y,
            divider_y,
        })
    } else {
        None
    };

    let panel_w = (max_content_w + PANEL_PAD_X * 2.0).max(64.0).ceil();
    let panel_h = (cur_y + PANEL_PAD_Y).max(34.0).ceil();

    // 若横排有翻页按钮且 max_content_w 被 aux_down 撑宽，右对齐翻页按钮
    if !cfg.layout_vertical && show_pager {
        let right_x = panel_w - PANEL_PAD_X;
        if let Some(nb) = &mut next_btn {
            nb.x = right_x - PAGER_BTN_W;
        }
        if let Some(pb) = &mut prev_btn {
            pb.x = right_x - PAGER_BTN_W * 2.0 - 2.0;
        }
    }

    let total_w = (panel_w + SHADOW_LEFT + SHADOW_RIGHT).ceil();
    let total_h = (panel_h + SHADOW_TOP + SHADOW_BOTTOM).ceil();

    PanelLayout {
        panel_w,
        panel_h,
        total_w,
        total_h,
        preedit_row,
        candidates,
        cursor_index: snap.cursor_index,
        prev_btn,
        next_btn,
        has_prev_page: snap.has_prev_page,
        has_next_page: snap.has_next_page,
        aux_down,
    }
}
