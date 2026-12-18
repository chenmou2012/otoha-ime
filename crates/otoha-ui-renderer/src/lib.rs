//! Otoha 纯 Rust Fluent 2 候选框动效、排版与光栅化引擎（C99 FFI + Rust API）。

pub mod layout;
pub mod motion;
pub mod paint;
pub mod tokens;

use std::slice;

use cosmic_text::{FontSystem, SwashCache, fontdb};
use tiny_skia::Pixmap;

use crate::layout::{CandidateInput, PanelLayout, PanelSnapshot, RenderConfig, ResolvedFonts, build_layout};
use crate::motion::MotionState;
use crate::paint::{copy_rgba_to_bgra, render_frame_pixmap};
use crate::tokens::{
    DEFAULT_MAX_LOGICAL_W, SHADOW_BOTTOM, SHADOW_LEFT, SHADOW_RIGHT, SHADOW_TOP, ThemeMode,
};

/// C99 ABI 结构体定义（与 `include/otoha_ui_renderer.h` 逐字段对齐）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct OtohaUiConfig {
    pub theme: u8,
    pub reduced_motion: u8,
    pub font_size_px: f32,
    pub scale_factor: f32,
    pub max_logical_w: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct OtohaUiCandidateInput {
    pub label_ptr: *const u8,
    pub label_len: usize,
    pub text_ptr: *const u8,
    pub text_len: usize,
    pub comment_ptr: *const u8,
    pub comment_len: usize,
    pub underline_start: usize,
    pub underline_end: usize,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct OtohaUiSnapshotInput {
    pub preedit_ptr: *const u8,
    pub preedit_len: usize,
    pub preedit_cursor: i32,
    pub aux_up_ptr: *const u8,
    pub aux_up_len: usize,
    pub aux_down_ptr: *const u8,
    pub aux_down_len: usize,
    pub candidates: *const OtohaUiCandidateInput,
    pub candidate_count: usize,
    pub cursor_index: i32,
    pub page_index: i32,
    pub has_prev_page: u8,
    pub has_next_page: u8,
    pub visible: u8,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct OtohaUiFrameMetrics {
    pub logical_w: u32,
    pub logical_h: u32,
    pub buffer_w: u32,
    pub buffer_h: u32,
    pub anchor_offset_x: i32,
    pub anchor_offset_y: i32,
    pub visible: u8,
    pub needs_next_frame: u8,
}

pub struct OtohaUiRenderer {
    font_system: FontSystem,
    fonts: ResolvedFonts,
    swash_cache: SwashCache,
    config: RenderConfig,
    snapshot: PanelSnapshot,
    layout: PanelLayout,
    motion: MotionState,
    pixmap: Option<Pixmap>,
    layout_dirty: bool,
    hovered_hit: i32,
}

impl OtohaUiRenderer {
    pub fn new() -> Self {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let mut font_system = FontSystem::new_with_locale_and_db("zh-CN".to_string(), db);
        let fonts = ResolvedFonts::detect_and_lock(&mut font_system);
        Self {
            font_system,
            fonts,
            swash_cache: SwashCache::new(),
            config: RenderConfig::default(),
            snapshot: PanelSnapshot::default(),
            layout: PanelLayout::empty(),
            motion: MotionState::default(),
            pixmap: None,
            layout_dirty: false,
            hovered_hit: -1,
        }
    }

    pub fn resolved_fonts(&self) -> &ResolvedFonts {
        &self.fonts
    }

    pub fn set_config(&mut self, cfg: RenderConfig) {
        let changed = self.config.theme != cfg.theme
            || self.config.reduced_motion != cfg.reduced_motion
            || (self.config.font_size_px - cfg.font_size_px).abs() > 0.05
            || (self.config.scale_factor - cfg.scale_factor).abs() > 0.005
            || (self.config.max_logical_w - cfg.max_logical_w).abs() > 1.0;
        self.config = cfg;
        if changed && self.snapshot.visible {
            self.layout_dirty = true;
        }
    }

    /// 更新当前指针悬停目标（取值同 `hit_test`）；仅在目标变化且窗口可交互时返回 `true` 提示重绘 1 帧。
    pub fn set_hover(&mut self, hit_index: i32) -> bool {
        let normalized = if !self.motion.is_interactive() {
            -1
        } else if hit_index >= 0 {
            if (hit_index as usize) < self.layout.candidates.len() {
                hit_index
            } else {
                -1
            }
        } else if (hit_index == -2 && self.layout.has_prev_page)
            || (hit_index == -3 && self.layout.has_next_page)
        {
            hit_index
        } else {
            -1
        };
        if self.hovered_hit == normalized {
            return false;
        }
        self.hovered_hit = normalized;
        true
    }

    /// 立即重置隐藏（跳过 75ms 退场淡出，用于 suspend 切换回 classicui 或 Wayland 上屏防位移）。
    pub fn reset_immediate(&mut self) {
        self.snapshot = PanelSnapshot::default();
        self.layout = PanelLayout::empty();
        self.motion.hide_immediate();
        self.layout_dirty = false;
        self.hovered_hit = -1;
    }

    pub fn update_snapshot(&mut self, snap: PanelSnapshot, now_ms: u64) {
        let has_content = snap.visible
            && (!snap.candidates.is_empty()
                || !snap.preedit.is_empty()
                || !snap.aux_up.is_empty()
                || !snap.aux_down.is_empty());

        if !has_content {
            self.snapshot = PanelSnapshot::default();
            self.layout_dirty = false;
            self.hovered_hit = -1;
            if self.config.reduced_motion || self.layout.panel_w <= 0.0 || self.layout.panel_h <= 0.0 {
                self.layout = PanelLayout::empty();
                self.motion.hide_immediate();
            } else {
                // 保留上一帧 layout 进行 75ms 极短淡出，与唤起呼应且随时可 0ms 打断
                self.motion.begin_exit(now_ms, false);
            }
            return;
        }

        self.snapshot = snap;
        self.rebuild_layout(now_ms);
    }

    fn rebuild_layout(&mut self, now_ms: u64) {
        self.layout = build_layout(&mut self.font_system, &self.fonts, &self.snapshot, &self.config);
        let top1 = self.snapshot.candidates.first().map(|c| c.text.as_str());
        let target_caret_x = self.layout.preedit_row.as_ref().and_then(|p| p.caret_x);
        // 布局重建后校验当前悬停下标仍有效，避免候选数缩小后悬停错位
        if (self.hovered_hit >= 0 && (self.hovered_hit as usize) >= self.layout.candidates.len())
            || (self.hovered_hit == -2 && !self.layout.has_prev_page)
            || (self.hovered_hit == -3 && !self.layout.has_next_page)
        {
            self.hovered_hit = -1;
        }
        self.motion.on_layout_updated(
            self.layout.panel_w,
            self.layout.panel_h,
            self.layout.active_pill_rect(),
            target_caret_x,
            self.layout.cursor_index,
            self.snapshot.page_index,
            &self.snapshot.preedit,
            top1,
            now_ms,
            self.config.reduced_motion,
        );
        self.layout_dirty = false;
    }

    pub fn measure(&mut self, now_ms: u64) -> OtohaUiFrameMetrics {
        if self.layout_dirty && self.snapshot.visible {
            self.rebuild_layout(now_ms);
        }
        self.motion.sync_phase(now_ms);
        if !self.motion.is_drawable(now_ms) || self.layout.panel_w <= 0.0 || self.layout.panel_h <= 0.0 {
            if !self.motion.is_drawable(now_ms) && !self.snapshot.visible {
                self.layout = PanelLayout::empty();
            }
            return OtohaUiFrameMetrics::default();
        }
        let cur_w = self.motion.panel_w.value(now_ms).max(self.layout.panel_w);
        let cur_h = self.motion.panel_h.value(now_ms).max(self.layout.panel_h);
        let logical_w = (cur_w + SHADOW_LEFT + SHADOW_RIGHT).ceil().max(1.0) as u32;
        let logical_h = (cur_h + SHADOW_TOP + SHADOW_BOTTOM + 8.0).ceil().max(1.0) as u32;
        let scale = self.config.scale_factor.clamp(0.75, 4.0);
        let buffer_w = ((logical_w as f32) * scale).ceil().max(1.0) as u32;
        let buffer_h = ((logical_h as f32) * scale).ceil().max(1.0) as u32;

        OtohaUiFrameMetrics {
            logical_w,
            logical_h,
            buffer_w,
            buffer_h,
            anchor_offset_x: SHADOW_LEFT.round() as i32,
            anchor_offset_y: SHADOW_TOP.round() as i32,
            visible: 1,
            needs_next_frame: u8::from(self.motion.needs_next_frame(now_ms)),
        }
    }

    pub fn render_rgba(&mut self, now_ms: u64) -> Option<&Pixmap> {
        let m = self.measure(now_ms);
        if m.visible == 0 || m.buffer_w == 0 || m.buffer_h == 0 {
            return None;
        }
        let need_alloc = self
            .pixmap
            .as_ref()
            .is_none_or(|p| p.width() != m.buffer_w || p.height() != m.buffer_h);
        if need_alloc {
            self.pixmap = Pixmap::new(m.buffer_w, m.buffer_h);
        }
        let pix = self.pixmap.as_mut()?;
        render_frame_pixmap(
            pix,
            &mut self.font_system,
            &mut self.swash_cache,
            &self.layout,
            &self.motion,
            &self.config,
            self.hovered_hit,
            now_ms,
        );
        self.pixmap.as_ref()
    }

    pub fn render_bgra(
        &mut self,
        now_ms: u64,
        dst: &mut [u8],
        width: u32,
        height: u32,
        stride_bytes: u32,
    ) -> bool {
        if self.layout_dirty && self.snapshot.visible {
            self.rebuild_layout(now_ms);
        }
        self.motion.sync_phase(now_ms);
        if !self.motion.is_drawable(now_ms) || width == 0 || height == 0 {
            dst.fill(0);
            return false;
        }
        let need_alloc = self
            .pixmap
            .as_ref()
            .is_none_or(|p| p.width() != width || p.height() != height);
        if need_alloc {
            self.pixmap = Pixmap::new(width, height);
        }
        if let Some(pix) = self.pixmap.as_mut() {
            render_frame_pixmap(
                pix,
                &mut self.font_system,
                &mut self.swash_cache,
                &self.layout,
                &self.motion,
                &self.config,
                self.hovered_hit,
                now_ms,
            );
            copy_rgba_to_bgra(pix, dst, width, height, stride_bytes);
        }
        self.motion.needs_next_frame(now_ms)
    }

    pub fn hit_test(&self, logical_x: f32, logical_y: f32) -> i32 {
        if !self.motion.is_interactive() {
            return -1;
        }
        self.layout.hit_test(logical_x, logical_y)
    }
}

impl Default for OtohaUiRenderer {
    fn default() -> Self {
        Self::new()
    }
}

fn c_utf8_lossy(ptr: *const u8, len: usize) -> String {
    if ptr.is_null() || len == 0 {
        return String::new();
    }
    // SAFETY: 调用方保证 ptr 在 len 字节内可读。
    let bytes = unsafe { slice::from_raw_parts(ptr, len) };
    String::from_utf8_lossy(bytes).into_owned()
}

#[unsafe(no_mangle)]
pub extern "C" fn otoha_ui_new() -> *mut OtohaUiRenderer {
    Box::into_raw(Box::new(OtohaUiRenderer::new()))
}

/// # Safety
/// `ui` 必须由 `otoha_ui_new()` 返回，或为 NULL；释放后不得再使用。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ui_free(ui: *mut OtohaUiRenderer) {
    if !ui.is_null() {
        // SAFETY: `ui` 由 `Box::into_raw` 创建。
        unsafe {
            drop(Box::from_raw(ui));
        }
    }
}

/// # Safety
/// `ui` 与 `cfg` 必须为有效指针（任一为 NULL 时安全无操作）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ui_set_config(
    ui: *mut OtohaUiRenderer,
    cfg: *const OtohaUiConfig,
) {
    if ui.is_null() || cfg.is_null() {
        return;
    }
    // SAFETY: 指针非空且有效。
    let (renderer, c) = unsafe { (&mut *ui, &*cfg) };
    renderer.set_config(RenderConfig {
        theme: if c.theme == 1 {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        reduced_motion: c.reduced_motion != 0,
        font_size_px: if c.font_size_px.is_finite() && c.font_size_px > 0.0 {
            c.font_size_px.clamp(11.0, 28.0)
        } else {
            17.5
        },
        scale_factor: if c.scale_factor.is_finite() && c.scale_factor > 0.0 {
            c.scale_factor.clamp(0.75, 4.0)
        } else {
            1.0
        },
        max_logical_w: if c.max_logical_w > 0 {
            (c.max_logical_w as f32).clamp(320.0, 2400.0)
        } else {
            DEFAULT_MAX_LOGICAL_W
        },
    });
}

/// # Safety
/// `ui` 与 `snap` 及内部指针在本次调用期间必须有效。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ui_update_snapshot(
    ui: *mut OtohaUiRenderer,
    snap: *const OtohaUiSnapshotInput,
    now_ms: u64,
) {
    if ui.is_null() || snap.is_null() {
        return;
    }
    // SAFETY: 指针非空且有效。
    let (renderer, s) = unsafe { (&mut *ui, &*snap) };
    let mut candidates = Vec::with_capacity(s.candidate_count.min(32));
    if !s.candidates.is_null() && s.candidate_count > 0 {
        // SAFETY: 调用方保证数组长度至少为 candidate_count。
        let slice_cands = unsafe { slice::from_raw_parts(s.candidates, s.candidate_count.min(32)) };
        for c in slice_cands {
            candidates.push(CandidateInput {
                label: c_utf8_lossy(c.label_ptr, c.label_len),
                text: c_utf8_lossy(c.text_ptr, c.text_len),
                comment: c_utf8_lossy(c.comment_ptr, c.comment_len),
                underline_start: c.underline_start,
                underline_end: c.underline_end,
            });
        }
    }

    let cursor_index = if s.cursor_index >= 0 && (s.cursor_index as usize) < candidates.len() {
        Some(s.cursor_index as usize)
    } else {
        None
    };

    renderer.update_snapshot(
        PanelSnapshot {
            preedit: c_utf8_lossy(s.preedit_ptr, s.preedit_len),
            preedit_cursor: if s.preedit_cursor >= 0 {
                Some(s.preedit_cursor as usize)
            } else {
                None
            },
            aux_up: c_utf8_lossy(s.aux_up_ptr, s.aux_up_len),
            aux_down: c_utf8_lossy(s.aux_down_ptr, s.aux_down_len),
            candidates,
            cursor_index,
            page_index: if s.page_index >= 0 {
                Some(s.page_index)
            } else {
                None
            },
            has_prev_page: s.has_prev_page != 0,
            has_next_page: s.has_next_page != 0,
            visible: s.visible != 0,
        },
        now_ms,
    );
}

/// # Safety
/// `ui` 必须有效或为 NULL。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ui_reset_immediate(ui: *mut OtohaUiRenderer) {
    if !ui.is_null() {
        // SAFETY: 非空指针。
        unsafe { (&mut *ui).reset_immediate() };
    }
}

/// # Safety
/// `ui` 必须有效或为 NULL。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ui_measure(
    ui: *mut OtohaUiRenderer,
    now_ms: u64,
) -> OtohaUiFrameMetrics {
    if ui.is_null() {
        return OtohaUiFrameMetrics::default();
    }
    // SAFETY: 非空指针。
    unsafe { (&mut *ui).measure(now_ms) }
}

/// # Safety
/// `ui` 必须有效，`dst_bgra` 必须至少可写 `stride_bytes * height` 字节。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ui_render_bgra(
    ui: *mut OtohaUiRenderer,
    now_ms: u64,
    dst_bgra: *mut u8,
    width: u32,
    height: u32,
    stride_bytes: u32,
) -> bool {
    if ui.is_null() || dst_bgra.is_null() || width == 0 || height == 0 || stride_bytes < width * 4 {
        return false;
    }
    let total_bytes = (stride_bytes as usize).saturating_mul(height as usize);
    // SAFETY: 调用方保证缓冲区容量满足 stride_bytes * height。
    let dst = unsafe { slice::from_raw_parts_mut(dst_bgra, total_bytes) };
    let renderer = unsafe { &mut *ui };
    renderer.render_bgra(now_ms, dst, width, height, stride_bytes)
}

/// # Safety
/// `ui` 必须有效或为 NULL。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ui_hit_test(
    ui: *const OtohaUiRenderer,
    logical_x: f32,
    logical_y: f32,
) -> i32 {
    if ui.is_null() {
        return -1;
    }
    // SAFETY: 非空指针。
    unsafe { (&*ui).hit_test(logical_x, logical_y) }
}

/// # Safety
/// `ui` 必须有效或为 NULL。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ui_set_hover(ui: *mut OtohaUiRenderer, hit_index: i32) -> bool {
    if ui.is_null() {
        return false;
    }
    // SAFETY: 非空指针。
    unsafe { (&mut *ui).set_hover(hit_index) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::compute_utf8_diff_span;
    use std::fs::File;
    use std::io::BufWriter;
    use std::path::PathBuf;

    fn save_pixmap_png(pixmap: &Pixmap, name: &str) {
        let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        dir.push("../../target/test-renders");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(name);
        let file = File::create(path).expect("create test png");
        let mut encoder = png::Encoder::new(BufWriter::new(file), pixmap.width(), pixmap.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        // tiny-skia 为预乘 RGBA，导出 PNG 前还原为直通 RGBA 便于看图软件准确显示
        let mut straight = pixmap.data().to_vec();
        for px in straight.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            if a > 0 && a < 255 {
                px[0] = ((px[0] as u32 * 255) / a).min(255) as u8;
                px[1] = ((px[1] as u32 * 255) / a).min(255) as u8;
                px[2] = ((px[2] as u32 * 255) / a).min(255) as u8;
            }
        }
        writer.write_image_data(&straight).expect("write png");
    }

    fn sample_snapshot(top1: &str, comment: &str, cursor_idx: usize) -> PanelSnapshot {
        PanelSnapshot {
            preedit: "jin'tian'tian'qi'zhen'bu'cuo".into(),
            preedit_cursor: Some(28),
            aux_up: String::new(),
            aux_down: String::new(),
            candidates: vec![
                CandidateInput {
                    label: "1".into(),
                    text: top1.into(),
                    comment: comment.into(),
                    underline_start: 0,
                    underline_end: top1.len(),
                },
                CandidateInput {
                    label: "2".into(),
                    text: "今天".into(),
                    comment: String::new(),
                    underline_start: 0,
                    underline_end: 6,
                },
                CandidateInput {
                    label: "3".into(),
                    text: "今".into(),
                    comment: String::new(),
                    underline_start: 0,
                    underline_end: 0,
                },
                CandidateInput {
                    label: "4".into(),
                    text: "金".into(),
                    comment: String::new(),
                    underline_start: 0,
                    underline_end: 0,
                },
            ],
            cursor_index: Some(cursor_idx),
            page_index: Some(0),
            has_prev_page: false,
            has_next_page: true,
            visible: true,
        }
    }

    #[test]
    fn entrance_first_frame_visible_and_exit_fade_interruptible() {
        let mut ui = OtohaUiRenderer::new();
        ui.update_snapshot(sample_snapshot("今天天气真不错", "神经", 0), 1000);
        // 首帧 t=1000 必须立即有可见像素（alpha >= 0.35，不交白卷）
        let m0 = ui.measure(1000);
        assert_eq!(m0.visible, 1);
        let p0 = ui.render_rgba(1000).expect("first frame must render");
        assert!(p0.data().iter().skip(3).step_by(4).any(|&a| a >= 60));

        // 正常关闭进入 75ms 极短退场：中途可见但不可命中点击，结束后自动归零
        ui.update_snapshot(PanelSnapshot::default(), 1300);
        assert_eq!(ui.measure(1330).visible, 1);
        assert_eq!(ui.hit_test(40.0, 40.0), -1);
        assert_eq!(ui.measure(1385).visible, 0);

        // 退场中途 0ms 打断重开立即切回可见
        ui.update_snapshot(sample_snapshot("今天", "", 0), 2000);
        ui.update_snapshot(PanelSnapshot::default(), 2100);
        assert_eq!(ui.measure(2120).visible, 1);
        ui.update_snapshot(sample_snapshot("明天", "", 0), 2125);
        assert_eq!(ui.measure(2125).visible, 1);
        assert!(ui.motion.is_interactive());
    }

    #[test]
    fn resolved_fonts_locks_simplified_chinese_over_jp() {
        let ui = OtohaUiRenderer::new();
        let fonts = ui.resolved_fonts();
        if let Some(sc) = &fonts.cjk_sc {
            assert!(
                !sc.contains("JP") && !sc.contains("KR"),
                "cjk_sc 不应落入 JP/KR 字形: {sc}"
            );
        }
        assert!((RenderConfig::default().font_size_px - 17.5).abs() < 0.01);
    }

    #[test]
    fn diff_span_finds_exact_hanzi_range() {
        let span = compute_utf8_diff_span("今天天气真不错", "今天天汽真不错").unwrap();
        assert_eq!(&"今天天汽真不错"[span.0..span.1], "汽");

        let span2 = compute_utf8_diff_span("他们已经到达机场", "她们已经到达机场").unwrap();
        assert_eq!(&"她们已经到达机场"[span2.0..span2.1], "她");

        assert_eq!(compute_utf8_diff_span("相同句子", "相同句子"), None);
    }

    #[test]
    fn renders_dark_light_and_tab_diff_keyframes() {
        let mut r = OtohaUiRenderer::new();
        r.set_config(RenderConfig {
            theme: ThemeMode::Dark,
            reduced_motion: false,
            font_size_px: 17.5,
            scale_factor: 2.0,
            max_logical_w: DEFAULT_MAX_LOGICAL_W,
        });

        // 1. 首次呼出并在 t=200ms 收敛
        r.update_snapshot(sample_snapshot("今天天气真不错", "", 0), 0);
        let m0 = r.measure(0);
        assert_eq!(m0.visible, 1);
        assert_eq!(m0.needs_next_frame, 1);
        let m_settled = r.measure(200);
        assert_eq!(m_settled.needs_next_frame, 0);
        let pix_dark = r.render_rgba(200).expect("dark frame");
        assert!(pix_dark.data().iter().any(|&b| b > 0));
        save_pixmap_png(pix_dark, "candidate_dark_horizontal.png");

        // 验证命中测试能命中第一个候选和下一页按钮
        let first_rect = r.layout.candidates[0].rect;
        assert_eq!(
            r.hit_test(
                SHADOW_LEFT + first_rect.x + first_rect.w * 0.5,
                SHADOW_TOP + first_rect.y + first_rect.h * 0.5,
            ),
            0
        );
        let next_rect = r.layout.next_btn.expect("next pager");
        assert_eq!(
            r.hit_test(
                SHADOW_LEFT + next_rect.x + next_rect.w * 0.5,
                SHADOW_TOP + next_rect.y + next_rect.h * 0.5,
            ),
            -3
        );

        // 2. 模拟按 Tab 轮换整句（触发局部差异字微上浮 + 青蓝柔光）
        r.update_snapshot(sample_snapshot("今天天汽真不错", "2/3 · 气→汽", 0), 300);
        for dt in [0u64, 50, 120, 340] {
            let t = 300 + dt;
            let m = r.measure(t);
            if dt < 320 {
                assert_eq!(m.needs_next_frame, 1, "expected active animation at dt={dt}");
            } else {
                assert_eq!(m.needs_next_frame, 0, "expected settled animation at dt={dt}");
            }
            let pix = r.render_rgba(t).expect("tab frame");
            save_pixmap_png(pix, &format!("tab_diff_dark_{dt}ms.png"));
        }

        // 3. 浅色主题 + 减弱动态效果 + 高亮第 2 项
        r.set_config(RenderConfig {
            theme: ThemeMode::Light,
            reduced_motion: true,
            font_size_px: 17.5,
            scale_factor: 2.0,
            max_logical_w: DEFAULT_MAX_LOGICAL_W,
        });
        r.update_snapshot(sample_snapshot("今天天气真不错", "2/3 · 气→汽", 1), 800);
        let m_light = r.measure(800);
        assert_eq!(m_light.needs_next_frame, 0, "reduced_motion must settle immediately");
        let pix_light = r.render_rgba(800).expect("light frame");
        save_pixmap_png(pix_light, "candidate_light_horizontal.png");
    }

    #[test]
    fn hover_dedupes_and_long_preedit_scrolls_within_max_width() {
        let mut r = OtohaUiRenderer::new();
        r.set_config(RenderConfig {
            max_logical_w: 360.0,
            ..RenderConfig::default()
        });
        let mut snap = sample_snapshot("测试超长预编辑防溢出自动滚动窗口宽度约束", "", 0);
        snap.preedit = "ce'shi'chao'chang'yu'bian'ji'fang'yi'chu'zi'dong'gun'dong'chuang'kou'kuan'du'yue'shu"
            .into();
        snap.preedit_cursor = Some(snap.preedit.len());
        r.update_snapshot(snap, 100);

        let pre = r.layout.preedit_row.as_ref().expect("preedit row");
        assert!(
            pre.preedit_scroll_x > 0.0,
            "ultra-long preedit should scroll to keep caret visible"
        );
        let caret_x = pre.caret_x.expect("caret_x");
        assert!(
            caret_x <= r.layout.panel_w + 2.0,
            "caret_x={caret_x} should remain inside panel_w={}",
            r.layout.panel_w
        );

        // Hover 状态去重：同项不重绘，切项或离开时返回 true
        assert!(r.set_hover(1));
        assert!(!r.set_hover(1));
        assert!(r.set_hover(-3)); // next page button
        assert!(r.set_hover(-2)); // prev page disabled -> normalized to -1 (changed from -3 -> -1)
        assert!(!r.set_hover(-1)); // already -1
    }

    #[test]
    fn page_turn_triggers_subtle_glide_and_settles_quickly() {
        let mut r = OtohaUiRenderer::new();
        let mut s0 = sample_snapshot("今天", "", 0);
        s0.page_index = Some(0);
        r.update_snapshot(s0, 0);
        assert_eq!(r.measure(200).needs_next_frame, 0);

        let mut s1 = sample_snapshot("昨天", "", 0);
        s1.page_index = Some(1);
        s1.has_prev_page = true;
        r.update_snapshot(s1, 300);
        assert_eq!(r.measure(310).needs_next_frame, 1);
        assert!(r.motion.page_slide_x.value(310) > 0.0);
        // 90ms 翻页滑入 + 面板宽度弹簧在合理时间内收敛
        assert!((r.motion.page_slide_x.value(400)).abs() < 1e-3);
    }
}
