//! WinUI 3 / Fluent 2 临界阻尼物理弹簧、极速呼出/退场与 Tab 差异字状态机。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Easing {
    /// WinUI 3 Decelerate: cubic-bezier(0.1, 0.9, 0.2, 1.0)
    FluentDecel,
    /// Fluent Spring Glide: cubic-bezier(0.16, 1.0, 0.3, 1.0)
    FluentSpring,
    /// 平滑衰减（用于青蓝柔光淡出）
    EaseOutQuad,
    /// WinUI 3 极短退场加速曲线（Accelerate）
    EaseInQuad,
}

impl Easing {
    pub fn sample(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        if t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        match self {
            Self::FluentDecel => solve_cubic_bezier(0.1, 0.9, 0.2, 1.0, t),
            Self::FluentSpring => solve_cubic_bezier(0.16, 1.0, 0.3, 1.0, t),
            Self::EaseOutQuad => 1.0 - (1.0 - t) * (1.0 - t),
            Self::EaseInQuad => t * t,
        }
    }
}

/// 求解以 (0,0)-(x1,y1)-(x2,y2)-(1,1) 定义的三次贝塞尔时间曲线 y(x=t)。
fn solve_cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, target_x: f32) -> f32 {
    let sample_x = |u: f32| -> f32 {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * x1 + 3.0 * inv * u * u * x2 + u * u * u
    };
    let sample_dx = |u: f32| -> f32 {
        let inv = 1.0 - u;
        3.0 * inv * inv * x1 + 6.0 * inv * u * (x2 - x1) + 3.0 * u * u * (1.0 - x2)
    };
    let sample_y = |u: f32| -> f32 {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * y1 + 3.0 * inv * u * u * y2 + u * u * u
    };

    let mut u = target_x;
    for _ in 0..6 {
        let err = sample_x(u) - target_x;
        if err.abs() < 1e-5 {
            break;
        }
        let d = sample_dx(u);
        if d.abs() < 1e-5 {
            break;
        }
        u = (u - err / d).clamp(0.0, 1.0);
    }
    // 兜底二分精修保证单调收敛
    if (sample_x(u) - target_x).abs() > 1e-4 {
        let mut lo = 0.0_f32;
        let mut hi = 1.0_f32;
        for _ in 0..10 {
            let mid = 0.5 * (lo + hi);
            if sample_x(mid) < target_x {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        u = 0.5 * (lo + hi);
    }
    sample_y(u).clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Copy)]
pub struct Tween {
    from: f32,
    to: f32,
    start_ms: u64,
    duration_ms: u64,
    easing: Easing,
}

impl Tween {
    pub const fn constant(v: f32) -> Self {
        Self {
            from: v,
            to: v,
            start_ms: 0,
            duration_ms: 0,
            easing: Easing::FluentDecel,
        }
    }

    pub fn snap(&mut self, v: f32) {
        self.from = v;
        self.to = v;
        self.duration_ms = 0;
    }

    pub fn value(&self, now_ms: u64) -> f32 {
        if self.duration_ms == 0 || (self.to - self.from).abs() < 1e-3 {
            return self.to;
        }
        let elapsed = now_ms.saturating_sub(self.start_ms);
        if elapsed >= self.duration_ms {
            return self.to;
        }
        let p = self.easing.sample(elapsed as f32 / self.duration_ms as f32);
        self.from + (self.to - self.from) * p
    }

    pub fn is_active(&self, now_ms: u64) -> bool {
        if self.duration_ms == 0 || (self.to - self.from).abs() < 1e-3 {
            return false;
        }
        now_ms.saturating_sub(self.start_ms) < self.duration_ms
    }

    pub fn start(&mut self, from: f32, to: f32, now_ms: u64, duration_ms: u64, easing: Easing) {
        if duration_ms == 0 || (to - from).abs() < 1e-3 {
            self.snap(to);
            return;
        }
        self.from = from;
        self.to = to;
        self.start_ms = now_ms;
        self.duration_ms = duration_ms;
        self.easing = easing;
    }
}

/// 解析解临界阻尼弹簧（ζ = 1.0，零过冲、速度守恒、任意 dt 数值稳定）。
/// 连打或快速选词切换目标时保留当前动量，彻底消除贝塞尔重启带来的顿挫感。
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pos: f32,
    vel: f32,
    target: f32,
    omega: f32,
    last_ms: u64,
    active: bool,
}

impl Spring {
    pub const fn constant(v: f32) -> Self {
        Self {
            pos: v,
            vel: 0.0,
            target: v,
            omega: 36.0,
            last_ms: 0,
            active: false,
        }
    }

    pub fn snap(&mut self, v: f32, now_ms: u64) {
        self.pos = v;
        self.vel = 0.0;
        self.target = v;
        self.last_ms = now_ms;
        self.active = false;
    }

    /// 精确推进至 `now_ms`（同毫秒重复调用幂等，无额外误差）。
    pub fn evaluate(&self, now_ms: u64) -> (f32, f32, bool) {
        if !self.active {
            return (self.target, 0.0, false);
        }
        let dt_ms = now_ms.saturating_sub(self.last_ms);
        if dt_ms == 0 {
            return (self.pos, self.vel, true);
        }
        if dt_ms >= 2000 {
            return (self.target, 0.0, false);
        }
        let dt = (dt_ms as f32) * 0.001;
        let w = self.omega;
        let x0 = self.pos - self.target;
        let v0 = self.vel;
        let exp = (-w * dt).exp();
        let coeff = v0 + w * x0;
        let x = (x0 + coeff * dt) * exp;
        let v = (v0 - coeff * w * dt) * exp;
        if x.abs() < 0.25 && v.abs() < 4.0 {
            (self.target, 0.0, false)
        } else {
            (self.target + x, v, true)
        }
    }

    pub fn advance(&mut self, now_ms: u64) {
        if !self.active || now_ms <= self.last_ms {
            return;
        }
        let (p, v, still_active) = self.evaluate(now_ms);
        self.pos = p;
        self.vel = v;
        self.active = still_active;
        self.last_ms = now_ms;
    }

    pub fn value(&self, now_ms: u64) -> f32 {
        self.evaluate(now_ms).0
    }

    pub fn is_active(&self, now_ms: u64) -> bool {
        self.evaluate(now_ms).2
    }

    /// 速度守恒重定位：先将弹簧推进到 `now_ms` 继承实时位置与速度，再无缝转向 `new_target`。
    pub fn retarget(&mut self, new_target: f32, now_ms: u64, omega: f32, immediate: bool) {
        if immediate || omega <= 0.0 {
            self.snap(new_target, now_ms);
            return;
        }
        self.advance(now_ms);
        if !self.active && (self.pos - new_target).abs() < 0.25 {
            self.snap(new_target, now_ms);
            return;
        }
        self.target = new_target;
        self.omega = omega;
        self.last_ms = now_ms;
        self.active = true;
    }
}

/// 候选 #0 原地替换（如 Tab 整句轮换）时的局部差异字动画状态。
#[derive(Debug, Clone, Copy)]
pub struct DiffSpanAnim {
    pub start_byte: usize,
    pub end_byte: usize,
    pub start_ms: u64,
    pub lift_duration_ms: u64,
    pub glow_duration_ms: u64,
}

impl DiffSpanAnim {
    pub fn lift_offset_y(&self, now_ms: u64) -> f32 {
        if self.lift_duration_ms == 0 {
            return 0.0;
        }
        let elapsed = now_ms.saturating_sub(self.start_ms);
        if elapsed >= self.lift_duration_ms {
            return 0.0;
        }
        let p = Easing::FluentDecel.sample(elapsed as f32 / self.lift_duration_ms as f32);
        3.5 * (1.0 - p)
    }

    pub fn glyph_alpha(&self, now_ms: u64) -> f32 {
        if self.lift_duration_ms == 0 {
            return 1.0;
        }
        let elapsed = now_ms.saturating_sub(self.start_ms);
        if elapsed >= self.lift_duration_ms {
            return 1.0;
        }
        let p = Easing::FluentDecel.sample(elapsed as f32 / self.lift_duration_ms as f32);
        0.45 + 0.55 * p
    }

    pub fn glow_intensity(&self, now_ms: u64) -> f32 {
        if self.glow_duration_ms == 0 {
            return 0.0;
        }
        let elapsed = now_ms.saturating_sub(self.start_ms);
        if elapsed >= self.glow_duration_ms {
            return 0.0;
        }
        let t = elapsed as f32 / self.glow_duration_ms as f32;
        // 前 18% 快速亮起，后 82% 平滑衰减至 0
        if t < 0.18 {
            Easing::FluentDecel.sample(t / 0.18)
        } else {
            1.0 - Easing::EaseOutQuad.sample((t - 0.18) / 0.82)
        }
    }

    pub fn is_active(&self, now_ms: u64) -> bool {
        let total = self.lift_duration_ms.max(self.glow_duration_ms);
        total > 0 && now_ms.saturating_sub(self.start_ms) < total
    }
}

/// 精确计算 `curr` 相对于 `prev` 的最小 Unicode 标量差异字节区间 `[start_byte, end_byte)`。
/// 仅在存在实质变化且非全句完全无关时返回（用于 Tab 局部差异微动效）。
pub fn compute_utf8_diff_span(prev: &str, curr: &str) -> Option<(usize, usize)> {
    if prev.is_empty() || curr.is_empty() || prev == curr {
        return None;
    }
    let prev_chars: Vec<(usize, char)> = prev.char_indices().collect();
    let curr_chars: Vec<(usize, char)> = curr.char_indices().collect();

    let mut prefix = 0usize;
    while prefix < prev_chars.len()
        && prefix < curr_chars.len()
        && prev_chars[prefix].1 == curr_chars[prefix].1
    {
        prefix += 1;
    }

    let mut prev_tail = prev_chars.len();
    let mut curr_tail = curr_chars.len();
    while prev_tail > prefix
        && curr_tail > prefix
        && prev_chars[prev_tail - 1].1 == curr_chars[curr_tail - 1].1
    {
        prev_tail -= 1;
        curr_tail -= 1;
    }

    if prefix >= curr_tail {
        return None;
    }

    let start_byte = curr_chars[prefix].0;
    let end_byte = if curr_tail < curr_chars.len() {
        curr_chars[curr_tail].0
    } else {
        curr.len()
    };

    if start_byte < end_byte {
        Some((start_byte, end_byte))
    } else {
        None
    }
}

pub const ENTRANCE_MS: u64 = 135;
pub const ENTRANCE_INITIAL_ALPHA: f32 = 0.35;
pub const EXIT_MS: u64 = 75;
pub const PANEL_SPRING_OMEGA: f32 = 38.0;
pub const PILL_SWITCH_OMEGA: f32 = 30.0;
pub const PILL_TYPING_OMEGA: f32 = 46.0;
pub const CARET_SPRING_OMEGA: f32 = 50.0;
pub const PAGE_GLIDE_MS: u64 = 90;
pub const DIFF_LIFT_MS: u64 = 145;
pub const DIFF_GLOW_MS: u64 = 280;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisibilityPhase {
    Hidden,
    Visible,
    Exiting,
}

#[derive(Debug, Clone)]
pub struct MotionState {
    pub phase: VisibilityPhase,
    pub entrance: Tween,
    pub exit_y: Tween,
    pub panel_w: Spring,
    pub panel_h: Spring,
    pub pill_x: Spring,
    pub pill_y: Spring,
    pub pill_w: Spring,
    pub pill_h: Spring,
    pub pill_visible: bool,
    pub caret_x: Spring,
    pub caret_visible: bool,
    pub page_slide_x: Tween,
    pub page_alpha: Tween,
    pub diff_anim: Option<DiffSpanAnim>,
    pub prev_top1: String,
    pub prev_preedit: String,
    pub prev_preedit_len: usize,
    pub prev_cursor_index: Option<usize>,
    pub prev_page_index: Option<i32>,
}

impl Default for MotionState {
    fn default() -> Self {
        Self {
            phase: VisibilityPhase::Hidden,
            entrance: Tween::constant(0.0),
            exit_y: Tween::constant(0.0),
            panel_w: Spring::constant(0.0),
            panel_h: Spring::constant(0.0),
            pill_x: Spring::constant(0.0),
            pill_y: Spring::constant(0.0),
            pill_w: Spring::constant(0.0),
            pill_h: Spring::constant(0.0),
            pill_visible: false,
            caret_x: Spring::constant(0.0),
            caret_visible: false,
            page_slide_x: Tween::constant(0.0),
            page_alpha: Tween::constant(1.0),
            diff_anim: None,
            prev_top1: String::new(),
            prev_preedit: String::new(),
            prev_preedit_len: 0,
            prev_cursor_index: None,
            prev_page_index: None,
        }
    }
}

impl MotionState {
    /// 是否仍处于可见或退场淡出绘制阶段。
    pub fn is_drawable(&self, now_ms: u64) -> bool {
        match self.phase {
            VisibilityPhase::Hidden => false,
            VisibilityPhase::Visible => true,
            VisibilityPhase::Exiting => {
                self.entrance.is_active(now_ms) && self.entrance.value(now_ms) > 0.004
            }
        }
    }

    pub fn is_interactive(&self) -> bool {
        self.phase == VisibilityPhase::Visible
    }

    /// 若退场动画已结束则收敛为 Hidden。
    pub fn sync_phase(&mut self, now_ms: u64) {
        if self.phase == VisibilityPhase::Exiting && !self.is_drawable(now_ms) {
            self.hide_immediate();
        }
    }

    /// 立即隐藏（跳过退场动画，用于 suspend 切回 classicui 或退场结束收敛）。
    pub fn hide_immediate(&mut self) {
        self.phase = VisibilityPhase::Hidden;
        self.entrance.snap(0.0);
        self.exit_y.snap(0.0);
        self.pill_visible = false;
        self.caret_visible = false;
        self.page_slide_x.snap(0.0);
        self.page_alpha.snap(1.0);
        self.diff_anim = None;
        self.prev_top1.clear();
        self.prev_preedit.clear();
        self.prev_preedit_len = 0;
        self.prev_cursor_index = None;
        self.prev_page_index = None;
    }

    /// 启动与唤起呼应的极短微弱淡出（75ms ease-in + 3.5px 轻沉），随时可被新按键 0ms 打断。
    pub fn begin_exit(&mut self, now_ms: u64, reduced_motion: bool) {
        if reduced_motion || self.phase == VisibilityPhase::Hidden {
            self.hide_immediate();
            return;
        }
        if self.phase == VisibilityPhase::Exiting {
            return;
        }
        let cur_alpha = self.entrance.value(now_ms).clamp(0.0, 1.0);
        if cur_alpha <= 0.02 {
            self.hide_immediate();
            return;
        }
        let cur_y = self.entrance_offset_y(now_ms);
        self.panel_w.advance(now_ms);
        self.panel_h.advance(now_ms);
        self.pill_x.advance(now_ms);
        self.pill_y.advance(now_ms);
        self.pill_w.advance(now_ms);
        self.pill_h.advance(now_ms);
        self.caret_x.advance(now_ms);
        // 冻结尺寸与胶囊位置，仅做极短透明淡出与微沉
        let pw = self.panel_w.value(now_ms);
        let ph = self.panel_h.value(now_ms);
        self.panel_w.snap(pw, now_ms);
        self.panel_h.snap(ph, now_ms);
        let cx = self.caret_x.value(now_ms);
        self.caret_x.snap(cx, now_ms);
        self.page_slide_x.snap(0.0);
        self.page_alpha.snap(1.0);
        self.phase = VisibilityPhase::Exiting;
        self.entrance
            .start(cur_alpha, 0.0, now_ms, EXIT_MS, Easing::EaseInQuad);
        self.exit_y
            .start(cur_y, cur_y + 3.5, now_ms, EXIT_MS, Easing::EaseInQuad);
        self.diff_anim = None;
        self.prev_top1.clear();
        self.prev_preedit.clear();
        self.prev_preedit_len = 0;
        self.prev_cursor_index = None;
        self.prev_page_index = None;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn on_layout_updated(
        &mut self,
        target_w: f32,
        target_h: f32,
        target_pill: Option<(f32, f32, f32, f32)>,
        target_caret_x: Option<f32>,
        cursor_index: Option<usize>,
        page_index: Option<i32>,
        preedit: &str,
        top1_text: Option<&str>,
        now_ms: u64,
        reduced_motion: bool,
    ) {
        let prev_phase = self.phase;
        let preedit_len = preedit.chars().count();
        self.phase = VisibilityPhase::Visible;

        if prev_phase != VisibilityPhase::Visible {
            // 首次呼出或打断极速退场：尺寸、胶囊与光标直接落位，首帧即达 35% 透明度（不交白卷）
            self.panel_w.snap(target_w, now_ms);
            self.panel_h.snap(target_h, now_ms);
            if let Some((px, py, pw, ph)) = target_pill {
                self.pill_x.snap(px, now_ms);
                self.pill_y.snap(py, now_ms);
                self.pill_w.snap(pw, now_ms);
                self.pill_h.snap(ph, now_ms);
                self.pill_visible = true;
            } else {
                self.pill_visible = false;
            }
            if let Some(cx) = target_caret_x {
                self.caret_x.snap(cx, now_ms);
                self.caret_visible = true;
            } else {
                self.caret_visible = false;
            }
            self.page_slide_x.snap(0.0);
            self.page_alpha.snap(1.0);
            self.exit_y.snap(0.0);
            if reduced_motion {
                self.entrance.snap(1.0);
            } else {
                let start_alpha = if prev_phase == VisibilityPhase::Exiting {
                    self.entrance.value(now_ms).max(ENTRANCE_INITIAL_ALPHA)
                } else {
                    ENTRANCE_INITIAL_ALPHA
                };
                self.entrance
                    .start(start_alpha, 1.0, now_ms, ENTRANCE_MS, Easing::FluentDecel);
            }
            self.diff_anim = None;
        } else {
            // 持续显示期间：速度守恒临界阻尼弹簧平滑形变
            self.panel_w
                .retarget(target_w, now_ms, PANEL_SPRING_OMEGA, reduced_motion);
            self.panel_h
                .retarget(target_h, now_ms, PANEL_SPRING_OMEGA, reduced_motion);

            // 检测同句翻页（预编辑不变且页码发生变化），触发极轻 ±4px 方向滑入
            let page_dir: f32 = if !reduced_motion
                && preedit == self.prev_preedit
                && let (Some(curr_p), Some(prev_p)) = (page_index, self.prev_page_index)
                && curr_p != prev_p
            {
                if curr_p > prev_p { 1.0 } else { -1.0 }
            } else {
                0.0
            };

            if page_dir != 0.0 {
                self.page_slide_x
                    .start(4.0 * page_dir, 0.0, now_ms, PAGE_GLIDE_MS, Easing::FluentDecel);
                self.page_alpha
                    .start(0.65, 1.0, now_ms, PAGE_GLIDE_MS, Easing::FluentDecel);
            } else if preedit != self.prev_preedit {
                self.page_slide_x.snap(0.0);
                self.page_alpha.snap(1.0);
            }

            if let Some((px, py, pw, ph)) = target_pill {
                if !self.pill_visible || reduced_motion || page_dir != 0.0 {
                    // 翻页时焦点胶囊直接对齐新页首项，避免跨栏回飞
                    self.pill_x.snap(px, now_ms);
                    self.pill_y.snap(py, now_ms);
                    self.pill_w.snap(pw, now_ms);
                    self.pill_h.snap(ph, now_ms);
                } else {
                    // 选词切换用舒展弹簧，连打仅词长变化用更紧致的阻尼防止拖尾
                    let pill_omega = if cursor_index != self.prev_cursor_index {
                        PILL_SWITCH_OMEGA
                    } else {
                        PILL_TYPING_OMEGA
                    };
                    self.pill_x.retarget(px, now_ms, pill_omega, false);
                    self.pill_y.retarget(py, now_ms, pill_omega, false);
                    self.pill_w.retarget(pw, now_ms, pill_omega, false);
                    self.pill_h.retarget(ph, now_ms, pill_omega, false);
                }
                self.pill_visible = true;
            } else {
                self.pill_visible = false;
            }

            if let Some(cx) = target_caret_x {
                if !self.caret_visible || reduced_motion {
                    self.caret_x.snap(cx, now_ms);
                } else {
                    self.caret_x.retarget(cx, now_ms, CARET_SPRING_OMEGA, false);
                }
                self.caret_visible = true;
            } else {
                self.caret_visible = false;
            }

            // Tab 整句轮换或原地候选取词替换：仅当预编辑音节长度一致、未翻页且候选 #0 变化时触发
            if !reduced_motion
                && page_dir == 0.0
                && let Some(curr) = top1_text
                && !self.prev_top1.is_empty()
                && preedit_len == self.prev_preedit_len
                && curr != self.prev_top1
            {
                if let Some((start_byte, end_byte)) = compute_utf8_diff_span(&self.prev_top1, curr) {
                    self.diff_anim = Some(DiffSpanAnim {
                        start_byte,
                        end_byte,
                        start_ms: now_ms,
                        lift_duration_ms: DIFF_LIFT_MS,
                        glow_duration_ms: DIFF_GLOW_MS,
                    });
                }
            } else if preedit_len != self.prev_preedit_len || page_dir != 0.0 {
                self.diff_anim = None;
            }
        }

        self.prev_cursor_index = cursor_index;
        self.prev_page_index = page_index;
        self.prev_preedit.clear();
        self.prev_preedit.push_str(preedit);
        self.prev_preedit_len = preedit_len;
        self.prev_top1.clear();
        if let Some(t) = top1_text {
            self.prev_top1.push_str(t);
        }
    }

    pub fn needs_next_frame(&self, now_ms: u64) -> bool {
        match self.phase {
            VisibilityPhase::Hidden => false,
            VisibilityPhase::Exiting => self.is_drawable(now_ms),
            VisibilityPhase::Visible => {
                self.entrance.is_active(now_ms)
                    || self.panel_w.is_active(now_ms)
                    || self.panel_h.is_active(now_ms)
                    || (self.pill_visible
                        && (self.pill_x.is_active(now_ms)
                            || self.pill_y.is_active(now_ms)
                            || self.pill_w.is_active(now_ms)
                            || self.pill_h.is_active(now_ms)))
                    || (self.caret_visible && self.caret_x.is_active(now_ms))
                    || self.page_slide_x.is_active(now_ms)
                    || self.page_alpha.is_active(now_ms)
                    || self.diff_anim.is_some_and(|d| d.is_active(now_ms))
            }
        }
    }

    pub fn entrance_alpha(&self, now_ms: u64) -> f32 {
        if self.phase == VisibilityPhase::Hidden {
            return 0.0;
        }
        self.entrance.value(now_ms).clamp(0.0, 1.0)
    }

    pub fn entrance_offset_y(&self, now_ms: u64) -> f32 {
        match self.phase {
            VisibilityPhase::Hidden => 0.0,
            VisibilityPhase::Exiting => self.exit_y.value(now_ms),
            VisibilityPhase::Visible => {
                let a = self.entrance.value(now_ms).clamp(0.0, 1.0);
                let norm = ((a - ENTRANCE_INITIAL_ALPHA) / (1.0 - ENTRANCE_INITIAL_ALPHA))
                    .clamp(0.0, 1.0);
                4.5 * (1.0 - norm)
            }
        }
    }
}
