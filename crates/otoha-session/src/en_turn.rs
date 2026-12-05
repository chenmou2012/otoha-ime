//! 英文态回合计数状态机（按应用自动学习英文输入倾向，纯数字计数、零明文存储）。
//!
//! 许可证：GPL-3.0-or-later

/// 英文态连续击键之间判定为一个新回合的静默间隔（1.5 秒）。
pub const EN_TURN_IDLE_GAP_US: u64 = 1_500_000;

/// 单个英文回合达到该字符数即触发一次结算上报，避免长文英文输入一直不计入习惯统计。
pub const EN_TURN_MAX_CHARS: u32 = 24;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtohaEnTurnKeyKind {
    Printable = 0,
    Return = 1,
    Escape = 2,
    Space = 3,
    BackSpace = 4,
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct OtohaEnTurnState {
    pub chars: u32,
    pub last_us: u64,
}

/// 主动结算英文回合；若此前已累积至少 1 个非空白字符则返回 `true` 并清零。
pub fn flush_en_turn(state: &mut OtohaEnTurnState) -> bool {
    if state.chars == 0 {
        state.last_us = 0;
        return false;
    }
    state.chars = 0;
    state.last_us = 0;
    true
}

/// 在英文态收到普通按键（无 Ctrl/Alt/Super）时推进回合状态；返回 `true` 表示需要上报一次英文回合。
pub fn on_en_turn_key(state: &mut OtohaEnTurnState, kind: OtohaEnTurnKeyKind, now_us: u64) -> bool {
    match kind {
        OtohaEnTurnKeyKind::Return => flush_en_turn(state),
        OtohaEnTurnKeyKind::Escape => {
            state.chars = 0;
            state.last_us = 0;
            false
        }
        OtohaEnTurnKeyKind::Space => {
            if state.chars > 0 {
                state.last_us = now_us;
            }
            false
        }
        OtohaEnTurnKeyKind::BackSpace => {
            if state.chars > 0 {
                state.chars -= 1;
                if state.chars == 0 {
                    state.last_us = 0;
                }
            }
            false
        }
        OtohaEnTurnKeyKind::Printable => {
            let mut should_report = false;
            if state.chars > 0
                && state.last_us > 0
                && now_us >= state.last_us
                && now_us - state.last_us >= EN_TURN_IDLE_GAP_US
            {
                should_report = flush_en_turn(state);
            }
            state.chars = state.chars.saturating_add(1);
            state.last_us = now_us;
            if state.chars >= EN_TURN_MAX_CHARS {
                should_report = flush_en_turn(state) || should_report;
            }
            should_report
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn en_turn_flushes_on_return_idle_gap_and_24_chars() {
        let mut st = OtohaEnTurnState::default();
        assert!(!on_en_turn_key(&mut st, OtohaEnTurnKeyKind::Printable, 1_000));
        assert!(!on_en_turn_key(&mut st, OtohaEnTurnKeyKind::Printable, 2_000));
        assert!(on_en_turn_key(&mut st, OtohaEnTurnKeyKind::Return, 3_000));
        assert_eq!(st.chars, 0);

        // 超过 1.5s 静默间隔后新击键会先结算上一回合，再开始新回合
        assert!(!on_en_turn_key(&mut st, OtohaEnTurnKeyKind::Printable, 10_000));
        assert!(on_en_turn_key(
            &mut st,
            OtohaEnTurnKeyKind::Printable,
            10_000 + EN_TURN_IDLE_GAP_US + 1
        ));
        assert_eq!(st.chars, 1);

        // Escape 取消当前回合且不上报
        assert!(!on_en_turn_key(&mut st, OtohaEnTurnKeyKind::Escape, 20_000));
        assert_eq!(st.chars, 0);

        // 连续输入满 24 字符自动结算
        let mut flushed = false;
        for i in 0..EN_TURN_MAX_CHARS {
            flushed = on_en_turn_key(&mut st, OtohaEnTurnKeyKind::Printable, 100_000 + u64::from(i) * 1000);
        }
        assert!(flushed);
        assert_eq!(st.chars, 0);
    }

    #[test]
    fn en_turn_handles_space_backspace_exact_gap_and_empty_flush() {
        // 空态结算必须返回 false 并清零时间戳
        let mut st = OtohaEnTurnState {
            last_us: 1234,
            ..Default::default()
        };
        assert!(!flush_en_turn(&mut st));
        assert_eq!(st.last_us, 0);

        // 空态按空格不得刷新时间戳或触发上报
        assert!(!on_en_turn_key(&mut st, OtohaEnTurnKeyKind::Space, 5_000));
        assert_eq!(st.chars, 0);
        assert_eq!(st.last_us, 0);

        // 非空态按空格续命时间戳，避免误判静默超时
        assert!(!on_en_turn_key(&mut st, OtohaEnTurnKeyKind::Printable, 10_000));
        assert!(!on_en_turn_key(
            &mut st,
            OtohaEnTurnKeyKind::Space,
            10_000 + EN_TURN_IDLE_GAP_US - 100
        ));
        assert!(!on_en_turn_key(
            &mut st,
            OtohaEnTurnKeyKind::Printable,
            10_000 + EN_TURN_IDLE_GAP_US + 100
        ));
        assert_eq!(st.chars, 2);

        // 退格递减；删到 1 时保留时间戳，删到 0 时清空时间戳
        assert!(!on_en_turn_key(&mut st, OtohaEnTurnKeyKind::BackSpace, 2_000_000));
        assert_eq!(st.chars, 1);
        assert_ne!(st.last_us, 0);
        assert!(!on_en_turn_key(&mut st, OtohaEnTurnKeyKind::BackSpace, 2_000_100));
        assert_eq!(st.chars, 0);
        assert_eq!(st.last_us, 0);

        // 恰好等于 EN_TURN_IDLE_GAP_US 时触发结算；时钟倒退时不得下溢或误结算
        assert!(!on_en_turn_key(&mut st, OtohaEnTurnKeyKind::Printable, 50_000));
        assert!(!on_en_turn_key(&mut st, OtohaEnTurnKeyKind::Printable, 50_000));
        assert_eq!(st.chars, 2);
        assert!(!on_en_turn_key(&mut st, OtohaEnTurnKeyKind::Printable, 40_000));
        assert_eq!(st.chars, 3);
        assert!(on_en_turn_key(
            &mut st,
            OtohaEnTurnKeyKind::Printable,
            40_000 + EN_TURN_IDLE_GAP_US
        ));
        assert_eq!(st.chars, 1);
    }
}
