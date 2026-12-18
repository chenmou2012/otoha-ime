//! WinUI 3 / Fluent 2 可打断动效状态机与 Tab 差异字区间计算。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Easing {
    /// WinUI 3 Decelerate: cubic-bezier(0.1, 0.9, 0.2, 1.0)
    FluentDecel,
    /// Fluent Spring Glide: cubic-bezier(0.16, 1.0, 0.3, 1.0)
    FluentSpring,
    /// 平滑衰减（用于青蓝柔光淡出）
    EaseOutQuad,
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

    /// 可打断平滑重定位：从当前实时插值位置无缝转向新目标值。
    pub fn retarget(&mut self, new_to: f32, now_ms: u64, duration_ms: u64, easing: Easing) {
        if (self.to - new_to).abs() < 0.25 {
            self.to = new_to;
            return;
        }
        if duration_ms == 0 {
            self.snap(new_to);
            return;
        }
        let current = self.value(now_ms);
        self.from = current;
        self.to = new_to;
        self.start_ms = now_ms;
        self.duration_ms = duration_ms;
        self.easing = easing;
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
        4.0 * (1.0 - p)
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
        0.35 + 0.65 * p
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

pub const ENTRANCE_MS: u64 = 150;
pub const RESIZE_MS: u64 = 140;
pub const PILL_GLIDE_MS: u64 = 180;
pub const DIFF_LIFT_MS: u64 = 160;
pub const DIFF_GLOW_MS: u64 = 320;

#[derive(Debug, Clone)]
pub struct MotionState {
    pub visible: bool,
    pub entrance: Tween,
    pub panel_w: Tween,
    pub panel_h: Tween,
    pub pill_x: Tween,
    pub pill_y: Tween,
    pub pill_w: Tween,
    pub pill_h: Tween,
    pub pill_visible: bool,
    pub diff_anim: Option<DiffSpanAnim>,
    pub prev_top1: String,
    pub prev_preedit_len: usize,
}

impl Default for MotionState {
    fn default() -> Self {
        Self {
            visible: false,
            entrance: Tween::constant(0.0),
            panel_w: Tween::constant(0.0),
            panel_h: Tween::constant(0.0),
            pill_x: Tween::constant(0.0),
            pill_y: Tween::constant(0.0),
            pill_w: Tween::constant(0.0),
            pill_h: Tween::constant(0.0),
            pill_visible: false,
            diff_anim: None,
            prev_top1: String::new(),
            prev_preedit_len: 0,
        }
    }
}

impl MotionState {
    pub fn hide(&mut self) {
        self.visible = false;
        self.entrance.snap(0.0);
        self.pill_visible = false;
        self.diff_anim = None;
        self.prev_top1.clear();
        self.prev_preedit_len = 0;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn on_layout_updated(
        &mut self,
        target_w: f32,
        target_h: f32,
        target_pill: Option<(f32, f32, f32, f32)>,
        preedit_len: usize,
        top1_text: Option<&str>,
        now_ms: u64,
        reduced_motion: bool,
    ) {
        let was_visible = self.visible;
        self.visible = true;

        if !was_visible {
            // 首次呼出：尺寸与胶囊直接落位，只做整体呼出上浮 + 淡入
            self.panel_w.snap(target_w);
            self.panel_h.snap(target_h);
            if let Some((px, py, pw, ph)) = target_pill {
                self.pill_x.snap(px);
                self.pill_y.snap(py);
                self.pill_w.snap(pw);
                self.pill_h.snap(ph);
                self.pill_visible = true;
            } else {
                self.pill_visible = false;
            }
            if reduced_motion {
                self.entrance.snap(1.0);
            } else {
                self.entrance = Tween {
                    from: 0.0,
                    to: 1.0,
                    start_ms: now_ms,
                    duration_ms: ENTRANCE_MS,
                    easing: Easing::FluentDecel,
                };
            }
            self.diff_anim = None;
        } else {
            // 持续显示期间：平滑形变 + 焦点胶囊跟随
            let resize_dur = if reduced_motion { 0 } else { RESIZE_MS };
            self.panel_w
                .retarget(target_w, now_ms, resize_dur, Easing::FluentSpring);
            self.panel_h
                .retarget(target_h, now_ms, resize_dur, Easing::FluentSpring);

            if let Some((px, py, pw, ph)) = target_pill {
                if !self.pill_visible || reduced_motion {
                    self.pill_x.snap(px);
                    self.pill_y.snap(py);
                    self.pill_w.snap(pw);
                    self.pill_h.snap(ph);
                } else {
                    self.pill_x
                        .retarget(px, now_ms, PILL_GLIDE_MS, Easing::FluentSpring);
                    self.pill_y
                        .retarget(py, now_ms, PILL_GLIDE_MS, Easing::FluentSpring);
                    self.pill_w
                        .retarget(pw, now_ms, PILL_GLIDE_MS, Easing::FluentSpring);
                    self.pill_h
                        .retarget(ph, now_ms, PILL_GLIDE_MS, Easing::FluentSpring);
                }
                self.pill_visible = true;
            } else {
                self.pill_visible = false;
            }

            // Tab 整句轮换或原地候选取词替换：仅当预编辑音节长度一致且候选 #0 文本发生变化时触发
            if !reduced_motion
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
            } else if preedit_len != self.prev_preedit_len {
                self.diff_anim = None;
            }
        }

        self.prev_preedit_len = preedit_len;
        self.prev_top1.clear();
        if let Some(t) = top1_text {
            self.prev_top1.push_str(t);
        }
    }

    pub fn needs_next_frame(&self, now_ms: u64) -> bool {
        if !self.visible {
            return false;
        }
        self.entrance.is_active(now_ms)
            || self.panel_w.is_active(now_ms)
            || self.panel_h.is_active(now_ms)
            || (self.pill_visible
                && (self.pill_x.is_active(now_ms)
                    || self.pill_y.is_active(now_ms)
                    || self.pill_w.is_active(now_ms)
                    || self.pill_h.is_active(now_ms)))
            || self.diff_anim.is_some_and(|d| d.is_active(now_ms))
    }

    pub fn entrance_alpha(&self, now_ms: u64) -> f32 {
        self.entrance.value(now_ms).clamp(0.0, 1.0)
    }

    pub fn entrance_offset_y(&self, now_ms: u64) -> f32 {
        6.0 * (1.0 - self.entrance.value(now_ms).clamp(0.0, 1.0))
    }
}
