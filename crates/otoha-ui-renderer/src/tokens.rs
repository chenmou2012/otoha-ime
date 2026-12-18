//! 与 Otoha Studio (`DESIGN.md` / `apps/studio/src/styles/tokens.css`) 对齐的候选窗视觉 Token。

use tiny_skia::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub fn with_alpha_mul(self, mul: f32) -> Self {
        Self {
            a: (self.a * mul).clamp(0.0, 1.0),
            ..self
        }
    }

    pub fn to_skia(self) -> Color {
        Color::from_rgba8(self.r, self.g, self.b, (self.a.clamp(0.0, 1.0) * 255.0).round() as u8)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// 96% 不透明 Mica 面板底色
    pub panel_bg: Rgba,
    /// 左上角极淡 Mica 环境青蓝微光
    pub mica_sheen: Rgba,
    /// 卡片常规边框
    pub border: Rgba,
    /// 方向性高光顶边（暗色亮 / 浅色轻）
    pub border_top: Rgba,
    /// 方向性压底边（暗色沉 / 浅色重）
    pub border_bottom: Rgba,
    /// 内部分隔线
    pub divider: Rgba,
    /// 选中候选焦点胶囊背景
    pub pill_bg: Rgba,
    /// 鼠标悬停轻质底纹（Magpie subtle hover）
    pub hover_bg: Rgba,
    /// 选中候选焦点胶囊边框
    pub pill_border: Rgba,
    /// 选中候选焦点胶囊顶边高光
    pub pill_highlight: Rgba,
    /// 主交互色（音羽青蓝）
    pub primary: Rgba,
    /// 神经预测下划线色
    pub neural_underline: Rgba,
    /// Tab 差异字青蓝柔光底纹峰值色
    pub diff_glow: Rgba,
    /// 常规正文色
    pub text: Rgba,
    /// 高亮候选正文色
    pub text_active: Rgba,
    /// 候选窗顶部预编辑文字色
    pub text_secondary: Rgba,
    /// 注释与弱化文字色
    pub text_muted: Rgba,
    /// 普通候选序号色
    pub label: Rgba,
    /// 高亮候选序号色
    pub label_active: Rgba,
    /// 翻页箭头可用色
    pub pager: Rgba,
    /// 翻页箭头禁用色
    pub pager_disabled: Rgba,
    /// 投影基准色
    pub shadow_rgb: (u8, u8, u8),
    /// 投影最大不透明度
    pub shadow_peak_alpha: f32,
}

impl Palette {
    pub fn for_theme(theme: ThemeMode) -> Self {
        match theme {
            ThemeMode::Dark => Self {
                panel_bg: Rgba::new(0x25, 0x28, 0x2f, 0.96),
                mica_sheen: Rgba::new(0x24, 0xc4, 0xb6, 0.055),
                border: Rgba::new(255, 255, 255, 0.085),
                border_top: Rgba::new(255, 255, 255, 0.14),
                border_bottom: Rgba::new(0, 0, 0, 0.36),
                divider: Rgba::new(255, 255, 255, 0.065),
                pill_bg: Rgba::new(0x32, 0x37, 0x42, 0.94),
                hover_bg: Rgba::new(255, 255, 255, 0.065),
                pill_border: Rgba::new(255, 255, 255, 0.09),
                pill_highlight: Rgba::new(255, 255, 255, 0.12),
                primary: Rgba::new(0x24, 0xc4, 0xb6, 1.0),
                neural_underline: Rgba::new(0x24, 0xc4, 0xb6, 0.72),
                diff_glow: Rgba::new(0x24, 0xc4, 0xb6, 0.28),
                text: Rgba::new(0xe6, 0xea, 0xf2, 1.0),
                text_active: Rgba::new(0xf7, 0xf9, 0xfc, 1.0),
                text_secondary: Rgba::new(0xb7, 0xbf, 0xcb, 1.0),
                text_muted: Rgba::new(0x8a, 0x94, 0xa3, 1.0),
                label: Rgba::new(0x7c, 0x86, 0x96, 1.0),
                label_active: Rgba::new(0x24, 0xc4, 0xb6, 1.0),
                pager: Rgba::new(0x9a, 0xa4, 0xb4, 0.9),
                pager_disabled: Rgba::new(0x64, 0x6e, 0x7d, 0.4),
                shadow_rgb: (0, 0, 0),
                shadow_peak_alpha: 0.34,
            },
            ThemeMode::Light => Self {
                panel_bg: Rgba::new(0xfa, 0xfb, 0xfd, 0.96),
                mica_sheen: Rgba::new(0x0d, 0x8a, 0x80, 0.045),
                border: Rgba::new(15, 23, 42, 0.085),
                border_top: Rgba::new(255, 255, 255, 0.90),
                border_bottom: Rgba::new(15, 23, 42, 0.16),
                divider: Rgba::new(15, 23, 42, 0.065),
                pill_bg: Rgba::new(0xec, 0xf1, 0xf6, 0.96),
                hover_bg: Rgba::new(15, 23, 42, 0.055),
                pill_border: Rgba::new(15, 23, 42, 0.075),
                pill_highlight: Rgba::new(255, 255, 255, 0.95),
                primary: Rgba::new(0x0d, 0x8a, 0x80, 1.0),
                neural_underline: Rgba::new(0x0d, 0x8a, 0x80, 0.65),
                diff_glow: Rgba::new(0x0d, 0x8a, 0x80, 0.18),
                text: Rgba::new(0x1f, 0x29, 0x37, 1.0),
                text_active: Rgba::new(0x0f, 0x17, 0x2a, 1.0),
                text_secondary: Rgba::new(0x4b, 0x55, 0x63, 1.0),
                text_muted: Rgba::new(0x64, 0x70, 0x82, 1.0),
                label: Rgba::new(0x6b, 0x72, 0x80, 1.0),
                label_active: Rgba::new(0x0d, 0x8a, 0x80, 1.0),
                pager: Rgba::new(0x4b, 0x55, 0x63, 0.85),
                pager_disabled: Rgba::new(0x9c, 0xa3, 0xaf, 0.45),
                shadow_rgb: (15, 23, 42),
                shadow_peak_alpha: 0.14,
            },
        }
    }
}

/// 几何与间距常量（逻辑像素）
pub const SHADOW_LEFT: f32 = 12.0;
pub const SHADOW_RIGHT: f32 = 12.0;
pub const SHADOW_TOP: f32 = 10.0;
pub const SHADOW_BOTTOM: f32 = 18.0;

pub const PANEL_RADIUS: f32 = 10.0;
pub const PILL_RADIUS: f32 = 6.5;

pub const PANEL_PAD_X: f32 = 7.0;
pub const PANEL_PAD_Y: f32 = 6.0;

pub const ITEM_PAD_LEFT: f32 = 11.0;
pub const ITEM_PAD_RIGHT: f32 = 10.0;
pub const ITEM_PAD_Y: f32 = 5.0;
pub const ITEM_GAP_H: f32 = 3.0;
pub const LABEL_TEXT_GAP: f32 = 5.0;
pub const TEXT_COMMENT_GAP: f32 = 6.0;
pub const ACCENT_BAR_W: f32 = 3.0;
pub const ACCENT_BAR_INSET_X: f32 = 3.0;
pub const PAGER_BTN_W: f32 = 22.0;
pub const PAGER_BTN_H: f32 = 24.0;
pub const PREEDIT_PAD_X: f32 = 8.0;
pub const PREEDIT_PAD_Y: f32 = 4.0;
pub const DEFAULT_MAX_LOGICAL_W: f32 = 920.0;
