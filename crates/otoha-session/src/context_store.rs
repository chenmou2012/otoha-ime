//! 跨平台前端共享前文管理与三态置信度状态机（纯内存、定长零重分配、集中物理擦除）。
//!
//! 实现架构规范的全部核心机制：
//! 1. 以复合键 `(app_id, ic_scope)` 隔离的 256 槽 LRU 固定内存池（总占内存严格 `<= 200 KiB`）；
//! 2. 每槽两段式纯文本缓冲：`submitted_history`（已发送/换行轮次，`<TURN>` 分隔）+ `current_draft`；
//! 3. 宿主多行/充足正文独占规则与统一前文拼接公式；
//! 4. 4 条确定性双源仲裁规则（黑洞控件、宿主空框自动归档、Wayland 滞后与短代理截断、真实同步）；
//! 5. 事件驱动三态置信度机（`Exact` / `Loose` / `Empty`）、含休眠时间超时与 `Loose` 连续未命中安全阀。
//!
//! 许可证：GPL-3.0-or-later

use crate::clock::{try_lock_memory, try_unlock_memory, volatile_zero_bytes};

/// 前端共享前文槽位上限（LRU 淘汰，单块定长内存池总占用 `<= 200 KiB`）。
pub const MAX_CONTEXT_SLOTS: usize = 256;
/// 协议单次前文上送字节上限（字符由运行时折叠后再截断至末尾 64 token）。
pub const MAX_SEND_CONTEXT_BYTES: usize = 512;

/// 单槽 `submitted_history` 固定字节容量（约 2–3 轮 / 74+ 汉字，含 `<TURN>`）。
const HISTORY_CAP: usize = 224;
/// 单槽 `submitted_history` 最大保留轮次数（有宿主回显槽位）。
const MAX_HISTORY_TURNS: usize = 3;
/// 无宿主回显槽位（如 QQ / 微信等黑洞控件）`submitted_history` 最大保留轮次数。
const NO_HOST_MAX_HISTORY_TURNS: usize = 2;
/// 单槽 `current_draft` 固定字节容量（约 120 汉字 / 至多 200 混合字符）。
const DRAFT_CAP: usize = 360;
/// 单槽 `current_draft` 字符数上限。
const MAX_DRAFT_CHARS: usize = 200;
/// 单槽 `last_committed` 固定字节容量（用于 `< 500 ms` Wayland 异步滞后判定）。
const LAST_COMMIT_CAP: usize = 64;
/// 单槽 `app_id` 固定字节容量（归一化小写存储）。
const APP_ID_CAP: usize = 48;

/// Wayland 异步滞后 1 步判定窗口（毫秒）。
pub const WAYLAND_LAG_WINDOW_MS: u64 = 500;
/// 纯键盘缓冲无宿主校验时的原地降级停顿门限（20 秒，落于 15–30s 规范区间）。
pub const DEFAULT_PAUSE_LOOSE_MS: u64 = 20_000;
/// 无宿主回显槽位停顿裁切历史至最多 1 轮的门限（60 秒）。
pub const NO_HOST_HISTORY_TRIM_MS: u64 = 60_000;
/// 无宿主回显槽位停顿清空历史与草稿退回 `0-ctx` 的门限（3 分钟）。
pub const NO_HOST_EXPIRE_MS: u64 = 3 * 60 * 1000;
/// 计入休眠时间的闲置整槽擦除门限（20 分钟，落于 15–30min 规范区间）。
pub const DEFAULT_IDLE_EXPIRE_MS: u64 = 20 * 60 * 1000;
/// 上屏后立即整词删回判定为隐性后悔的时间窗口（5 秒）。
pub const REGRET_BACKSPACE_WINDOW_MS: u64 = 5_000;
/// 参与隐性后悔判定的刚上屏中文词最小/最大字数。
const REGRET_MIN_COMMIT_CHARS: u8 = 2;
const REGRET_MAX_COMMIT_CHARS: u8 = 6;
/// 裸 BackSpace 连续删除达到该次数后降级为 `Loose`。
const BACKSPACE_LOOSE_STREAK: u8 = 6;
/// `Loose` 态或连续后悔/非首选触发重置的次数阈值。
const LOOSE_MISS_RESET_STREAK: u8 = 2;

const TURN_TAG: &str = "<TURN>";

/// 当前未提交草稿的置信度三态。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftState {
    Empty = 0,
    Loose = 1,
    Exact = 2,
}

impl DraftState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Loose => "loose",
            Self::Exact => "exact",
        }
    }
}

/// 起拼双源仲裁规则标识（供加密诊断语料采集还原前文来源决策）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextArbitrationRule {
    None = 0,
    NoHost = 1,
    Blackhole = 2,
    HostEmptyArchive = 3,
    WaylandLag = 4,
    ShortProxy = 5,
    ExactMatch = 6,
    HostOverwrite = 7,
    HostExclusive = 8,
}

impl ContextArbitrationRule {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::NoHost => "no_host",
            Self::Blackhole => "blackhole",
            Self::HostEmptyArchive => "host_empty_archive",
            Self::WaylandLag => "wayland_lag",
            Self::ShortProxy => "short_proxy",
            Self::ExactMatch => "exact_match",
            Self::HostOverwrite => "host_overwrite",
            Self::HostExclusive => "host_exclusive",
        }
    }
}

/// 最近一次起拼双源仲裁诊断快照（纯内存定长，仅在显式开启诊断采集时填充，关闭态零拷贝）。
#[derive(Clone)]
pub struct SentenceTraceSnapshot {
    pub valid: bool,
    pub has_host_param: bool,
    pub host_ever_echoed: bool,
    pub draft_state_before: DraftState,
    pub draft_state_after: DraftState,
    pub arbitration_rule: ContextArbitrationRule,
    pub bs_streak: u8,
    pub miss_streak: u8,
    host_surrounding_raw: FixedUtf8<MAX_SEND_CONTEXT_BYTES>,
    ring_history_before: FixedUtf8<HISTORY_CAP>,
    ring_draft_before: FixedUtf8<DRAFT_CAP>,
    ring_history_after: FixedUtf8<HISTORY_CAP>,
    ring_draft_after: FixedUtf8<DRAFT_CAP>,
}

impl SentenceTraceSnapshot {
    const fn empty() -> Self {
        Self {
            valid: false,
            has_host_param: false,
            host_ever_echoed: false,
            draft_state_before: DraftState::Empty,
            draft_state_after: DraftState::Empty,
            arbitration_rule: ContextArbitrationRule::None,
            bs_streak: 0,
            miss_streak: 0,
            host_surrounding_raw: FixedUtf8::new(),
            ring_history_before: FixedUtf8::new(),
            ring_draft_before: FixedUtf8::new(),
            ring_history_after: FixedUtf8::new(),
            ring_draft_after: FixedUtf8::new(),
        }
    }

    pub fn wipe_full(&mut self) {
        self.valid = false;
        self.has_host_param = false;
        self.host_ever_echoed = false;
        self.draft_state_before = DraftState::Empty;
        self.draft_state_after = DraftState::Empty;
        self.arbitration_rule = ContextArbitrationRule::None;
        self.bs_streak = 0;
        self.miss_streak = 0;
        self.host_surrounding_raw.wipe_full();
        self.ring_history_before.wipe_full();
        self.ring_draft_before.wipe_full();
        self.ring_history_after.wipe_full();
        self.ring_draft_after.wipe_full();
    }

    pub fn host_surrounding_raw(&self) -> &str {
        self.host_surrounding_raw.as_str()
    }

    pub fn ring_history_before(&self) -> &str {
        self.ring_history_before.as_str()
    }

    pub fn ring_draft_before(&self) -> &str {
        self.ring_draft_before.as_str()
    }

    pub fn ring_history_after(&self) -> &str {
        self.ring_history_after.as_str()
    }

    pub fn ring_draft_after(&self) -> &str {
        self.ring_draft_after.as_str()
    }
}

/// 固定容量、零重分配、缩容即物理擦尾的 UTF-8 文本缓冲。
#[derive(Clone)]
struct FixedUtf8<const N: usize> {
    buf: [u8; N],
    len: u16,
}

impl<const N: usize> FixedUtf8<N> {
    const fn new() -> Self {
        Self {
            buf: [0u8; N],
            len: 0,
        }
    }

    #[inline]
    fn len(&self) -> usize {
        self.len as usize
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    fn as_str(&self) -> &str {
        // SAFETY: 全部写入路径严格维护合法 UTF-8 边界。
        unsafe { std::str::from_utf8_unchecked(&self.buf[..self.len()]) }
    }

    /// 物理清零当前有效区间并重置长度为 0。
    fn clear_zeroize(&mut self) {
        let cur = self.len();
        if cur > 0 {
            volatile_zero_bytes(&mut self.buf[..cur]);
            self.len = 0;
        }
    }

    /// 整块容量全量物理清零（用于 Drop 与总清理）。
    fn wipe_full(&mut self) {
        volatile_zero_bytes(&mut self.buf);
        self.len = 0;
    }

    /// 覆写为新字符串尾部（若超 `N` 字节或超 `max_chars` 字符，按 UTF-8 边界裁切头部保留尾部）。
    fn set_tail(&mut self, s: &str, max_chars: usize) {
        let tail = slice_utf8_tail(s, N, max_chars);
        let new_len = tail.len();
        let old_len = self.len();
        self.buf[..new_len].copy_from_slice(tail.as_bytes());
        if old_len > new_len {
            volatile_zero_bytes(&mut self.buf[new_len..old_len]);
        }
        self.len = new_len as u16;
    }

    /// 在末尾追加文本，超出容量或字符上限时从头部按 UTF-8 边界平滑裁切并物理擦除释放尾部。
    fn append_tail(&mut self, add: &str, max_chars: usize) {
        if add.is_empty() {
            return;
        }
        if add.len() >= N {
            self.set_tail(add, max_chars);
            return;
        }
        let cur_len = self.len();
        let total_bytes = cur_len + add.len();
        let cur_chars = self.as_str().chars().count();
        let add_chars = add.chars().count();

        if total_bytes <= N && cur_chars + add_chars <= max_chars {
            self.buf[cur_len..total_bytes].copy_from_slice(add.as_bytes());
            self.len = total_bytes as u16;
            return;
        }

        // 需要从当前头部丢弃若干字节/字符以腾出空间
        let need_drop_bytes = total_bytes.saturating_sub(N);
        let need_drop_chars = (cur_chars + add_chars).saturating_sub(max_chars);
        let mut drop_at = 0usize;
        for (dropped_chars, (idx, ch)) in self.as_str().char_indices().enumerate() {
            if drop_at >= need_drop_bytes && dropped_chars >= need_drop_chars {
                break;
            }
            drop_at = idx + ch.len_utf8();
        }
        if drop_at >= cur_len {
            self.set_tail(add, max_chars);
            return;
        }
        let remain = cur_len - drop_at;
        self.buf.copy_within(drop_at..cur_len, 0);
        self.buf[remain..remain + add.len()].copy_from_slice(add.as_bytes());
        let new_len = remain + add.len();
        if cur_len > new_len {
            volatile_zero_bytes(&mut self.buf[new_len..cur_len]);
        }
        self.len = new_len as u16;
    }

    /// 弹出末尾 1 个 UTF-8 字符并立即物理擦除被弹出的尾部字节。
    fn pop_last_char(&mut self) -> bool {
        let cur = self.len();
        if cur == 0 {
            return false;
        }
        let mut cut = cur - 1;
        while cut > 0 && (self.buf[cut] & 0b1100_0000) == 0b1000_0000 {
            cut -= 1;
        }
        volatile_zero_bytes(&mut self.buf[cut..cur]);
        self.len = cut as u16;
        true
    }
}

/// 单个 `(app_id, ic_scope)` 会话的两段式轻文本前文槽位。
#[derive(Clone)]
struct SessionContextSlot {
    in_use: bool,
    draft_state: DraftState,
    host_ever_echoed: bool,
    just_cleared_by_user: bool,
    bs_streak: u8,
    miss_streak: u8,
    last_committed_chars: u8,
    regret_counted: bool,
    app_id: FixedUtf8<APP_ID_CAP>,
    ic_scope: u64,
    lru_tick: u64,
    last_active_ms: u64,
    last_commit_ms: u64,
    submitted_history: FixedUtf8<HISTORY_CAP>,
    current_draft: FixedUtf8<DRAFT_CAP>,
    last_committed: FixedUtf8<LAST_COMMIT_CAP>,
}

impl SessionContextSlot {
    const fn empty() -> Self {
        Self {
            in_use: false,
            draft_state: DraftState::Empty,
            host_ever_echoed: false,
            just_cleared_by_user: false,
            bs_streak: 0,
            miss_streak: 0,
            last_committed_chars: 0,
            regret_counted: false,
            app_id: FixedUtf8::new(),
            ic_scope: 0,
            lru_tick: 0,
            last_active_ms: 0,
            last_commit_ms: 0,
            submitted_history: FixedUtf8::new(),
            current_draft: FixedUtf8::new(),
            last_committed: FixedUtf8::new(),
        }
    }

    fn matches_key(&self, norm_app: &str, ic_scope: u64) -> bool {
        self.in_use && self.ic_scope == ic_scope && self.app_id.as_str() == norm_app
    }

    /// 彻底擦除本槽全部敏感文本与状态（保留槽位结构供复用）。
    fn wipe_all(&mut self) {
        self.submitted_history.wipe_full();
        self.current_draft.wipe_full();
        self.last_committed.wipe_full();
        self.app_id.wipe_full();
        self.in_use = false;
        self.draft_state = DraftState::Empty;
        self.host_ever_echoed = false;
        self.just_cleared_by_user = false;
        self.bs_streak = 0;
        self.miss_streak = 0;
        self.last_committed_chars = 0;
        self.regret_counted = false;
        self.ic_scope = 0;
        self.lru_tick = 0;
        self.last_active_ms = 0;
        self.last_commit_ms = 0;
    }

    /// 擦除本槽全部文本并退回 `Empty`，但保留槽位绑定键（用于超时或连续未命中安全阀）。
    fn reset_content_keep_key(&mut self, now_ms: u64) {
        self.submitted_history.clear_zeroize();
        self.current_draft.clear_zeroize();
        self.last_committed.clear_zeroize();
        self.draft_state = DraftState::Empty;
        self.just_cleared_by_user = false;
        self.bs_streak = 0;
        self.miss_streak = 0;
        self.last_committed_chars = 0;
        self.regret_counted = false;
        self.last_commit_ms = 0;
        self.last_active_ms = now_ms;
    }

    /// 将 `submitted_history` 裁切至最多保留最近 `max_turns` 轮（`0` 表示清空）。
    fn trim_history_to_last_turns(&mut self, max_turns: usize) {
        if max_turns == 0 {
            self.submitted_history.clear_zeroize();
            return;
        }
        if self.submitted_history.is_empty() {
            return;
        }
        let hist = self.submitted_history.as_str();
        let turn_count = hist.matches(TURN_TAG).count() + 1;
        if turn_count <= max_turns {
            return;
        }
        let drop_turns = turn_count - max_turns;
        let mut seen = 0usize;
        let mut search_from = 0usize;
        while seen < drop_turns {
            if let Some(rel) = hist[search_from..].find(TURN_TAG) {
                search_from += rel + TURN_TAG.len();
                seen += 1;
            } else {
                break;
            }
        }
        let mut tmp = [0u8; HISTORY_CAP];
        let keep = &hist.as_bytes()[search_from..];
        let keep_len = keep.len().min(tmp.len());
        tmp[..keep_len].copy_from_slice(&keep[..keep_len]);
        // SAFETY: `search_from` 位于 `<TURN>` 结尾字符边界，且 `keep_len == keep.len()`。
        let kept_str = unsafe { std::str::from_utf8_unchecked(&tmp[..keep_len]) };
        self.submitted_history.set_tail(kept_str, 100);
        volatile_zero_bytes(&mut tmp[..keep_len]);
    }

    /// 仅当本轮有效汉字数 `>= 2` 时将 `current_draft` 归档进 `submitted_history`，然后清空草稿。
    fn archive_draft_if_qualifies(&mut self) {
        let draft = self.current_draft.as_str().trim();
        if count_hanzi(draft) >= 2 {
            // 先拼装进固定栈缓冲，按最近 MAX_HISTORY_TURNS 轮与 HISTORY_CAP 裁切
            let mut tmp = [0u8; HISTORY_CAP + DRAFT_CAP + 16];
            let mut pos = 0usize;
            let hist = self.submitted_history.as_str();
            if !hist.is_empty() {
                tmp[..hist.len()].copy_from_slice(hist.as_bytes());
                pos += hist.len();
                tmp[pos..pos + TURN_TAG.len()].copy_from_slice(TURN_TAG.as_bytes());
                pos += TURN_TAG.len();
            }
            let copy_len = draft.len().min(tmp.len() - pos);
            let valid_copy = clamp_utf8_down(draft, copy_len);
            tmp[pos..pos + valid_copy].copy_from_slice(&draft.as_bytes()[..valid_copy]);
            pos += valid_copy;

            // 限制保留最近轮数：无宿主槽位收紧至 2 轮，有宿主槽位保持 3 轮
            let max_turns = if self.host_ever_echoed {
                MAX_HISTORY_TURNS
            } else {
                NO_HOST_MAX_HISTORY_TURNS
            };
            let combined = unsafe { std::str::from_utf8_unchecked(&tmp[..pos]) };
            let mut start = 0usize;
            let turn_count = combined.matches(TURN_TAG).count() + 1;
            if turn_count > max_turns {
                let drop_turns = turn_count - max_turns;
                let mut seen = 0usize;
                let mut search_from = 0usize;
                while seen < drop_turns {
                    if let Some(rel) = combined[search_from..].find(TURN_TAG) {
                        search_from += rel + TURN_TAG.len();
                        seen += 1;
                    } else {
                        break;
                    }
                }
                start = search_from;
            }

            let trimmed_turns = &combined[start..];
            // 若仍超出 HISTORY_CAP，优先丢弃最旧整轮；若单轮超限则保留尾部
            let mut final_slice = trimmed_turns;
            while final_slice.len() > HISTORY_CAP {
                if let Some(rel) = final_slice.find(TURN_TAG) {
                    final_slice = &final_slice[rel + TURN_TAG.len()..];
                } else {
                    final_slice = slice_utf8_tail(final_slice, HISTORY_CAP, 100);
                    break;
                }
            }
            self.submitted_history.set_tail(final_slice, 100);
            volatile_zero_bytes(&mut tmp[..pos]);
        }
        self.current_draft.clear_zeroize();
        self.last_committed.clear_zeroize();
        self.draft_state = DraftState::Empty;
        self.bs_streak = 0;
        self.last_committed_chars = 0;
        self.regret_counted = false;
        self.just_cleared_by_user = false;
    }
}

/// 连续定长槽池（单次堆分配，支持整块 `mlock` 防换出且永不触发 `realloc`）。
type SlotSlab = [SessionContextSlot; MAX_CONTEXT_SLOTS];

/// 跨平台前端统一前文总结构体（集中持有全部 256 槽纯文本缓冲、当前句冻结快照与清理入口）。
pub struct SessionContextStore {
    slab: Box<SlotSlab>,
    locked_in_ram: bool,
    tick: u64,
    pause_loose_ms: u64,
    idle_expire_ms: u64,
    active_frozen_slot: Option<usize>,
    frozen_snapshot: FixedUtf8<MAX_SEND_CONTEXT_BYTES>,
    scratch_host: FixedUtf8<MAX_SEND_CONTEXT_BYTES>,
    last_trace: SentenceTraceSnapshot,
}

impl Default for SessionContextStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionContextStore {
    /// 创建 256 槽定长内存池并尽力锁定物理页（防止换出至 Swap）。
    pub fn new() -> Self {
        // 使用 Vec + try_into 在堆上直接构造，避免大数组经由栈拷贝导致栈溢出
        let mut vec = Vec::with_capacity(MAX_CONTEXT_SLOTS);
        for _ in 0..MAX_CONTEXT_SLOTS {
            vec.push(SessionContextSlot::empty());
        }
        let slab: Box<SlotSlab> = vec
            .into_boxed_slice()
            .try_into()
            .ok()
            .expect("固定槽数量恒为 256");
        let locked_in_ram = try_lock_memory(
            (slab.as_ptr()).cast::<u8>(),
            std::mem::size_of::<SlotSlab>(),
        );
        Self {
            slab,
            locked_in_ram,
            tick: 0,
            pause_loose_ms: DEFAULT_PAUSE_LOOSE_MS,
            idle_expire_ms: DEFAULT_IDLE_EXPIRE_MS,
            active_frozen_slot: None,
            frozen_snapshot: FixedUtf8::new(),
            scratch_host: FixedUtf8::new(),
            last_trace: SentenceTraceSnapshot::empty(),
        }
    }

    /// 调整停顿降级与闲置擦除门限（主要用于单元测试验证超时行为）。
    pub fn set_timeouts(&mut self, pause_loose_ms: u64, idle_expire_ms: u64) {
        self.pause_loose_ms = pause_loose_ms;
        self.idle_expire_ms = idle_expire_ms;
    }

    /// 焦点切入（`FocusIn` / `activateServer`）：检查闲置过期并返回可异步预热的前文片段。
    pub fn on_focus_in(
        &mut self,
        app_id: &str,
        ic_scope: u64,
        now_ms: u64,
        out_buf: &mut [u8],
    ) -> usize {
        let Some(idx) = self.find_slot(app_id, ic_scope) else {
            return 0;
        };
        if self.expire_if_idle(idx, now_ms) {
            return 0;
        }
        if self.decay_no_host_if_stale(idx, now_ms) {
            return 0;
        }
        self.touch_lru(idx);
        let slot = &self.slab[idx];
        assemble_standard(
            slot.submitted_history.as_str(),
            slot.current_draft.as_str(),
            slot.draft_state,
            out_buf,
        )
    }

    /// 焦点切出（`FocusOut` / `deactivateServer`）：保留两段文本不清空，仅将 `Exact` 降级为 `Loose`。
    pub fn on_focus_out(&mut self, app_id: &str, ic_scope: u64, now_ms: u64) {
        if let Some(idx) = self.find_slot(app_id, ic_scope) {
            let slot = &mut self.slab[idx];
            if slot.draft_state == DraftState::Exact {
                slot.draft_state = DraftState::Loose;
            }
            slot.bs_streak = 0;
            slot.last_active_ms = now_ms;
            if self.active_frozen_slot == Some(idx) {
                self.frozen_snapshot.clear_zeroize();
                self.active_frozen_slot = None;
            }
        }
    }

    /// 整句起拼采样（仅在 `seg_start == 0` 且 preedit 从空变非空的第一键调用）。
    ///
    /// 执行闲置擦除、纯键盘停顿降级、4 条双源仲裁与宿主多行独占拼接，并冻结为本句快照。
    /// 返回写入 `out_buf` 的 UTF-8 字节数（`<= MAX_SEND_CONTEXT_BYTES`）。
    pub fn begin_sentence_snapshot(
        &mut self,
        app_id: &str,
        ic_scope: u64,
        host_ctx: Option<&str>,
        now_ms: u64,
        out_buf: &mut [u8],
    ) -> usize {
        self.begin_sentence_snapshot_ex(app_id, ic_scope, host_ctx, now_ms, false, out_buf)
    }

    /// 带可选诊断快照采集的整句起拼采样；`capture_trace == false` 时不记录任何诊断字段。
    pub fn begin_sentence_snapshot_ex(
        &mut self,
        app_id: &str,
        ic_scope: u64,
        host_ctx: Option<&str>,
        now_ms: u64,
        capture_trace: bool,
        out_buf: &mut [u8],
    ) -> usize {
        let idx = self.get_or_alloc_slot(app_id, ic_scope, now_ms);
        let _ = self.expire_if_idle(idx, now_ms);

        // 1. 清洗宿主前文中的零宽字符并暂存至定长 scratch_host
        self.scratch_host.clear_zeroize();
        let has_host_param = host_ctx.is_some();
        if let Some(raw_host) = host_ctx {
            strip_zero_width_tail(raw_host, &mut self.scratch_host);
        }
        let host_clean_len = self.scratch_host.len();
        let host_non_empty = host_clean_len > 0;

        if capture_trace {
            let slot = &self.slab[idx];
            self.last_trace.wipe_full();
            self.last_trace.has_host_param = has_host_param;
            if host_non_empty {
                self.last_trace
                    .host_surrounding_raw
                    .set_tail(self.scratch_host.as_str(), MAX_DRAFT_CHARS);
            }
            self.last_trace
                .ring_history_before
                .set_tail(slot.submitted_history.as_str(), 100);
            self.last_trace
                .ring_draft_before
                .set_tail(slot.current_draft.as_str(), MAX_DRAFT_CHARS);
            self.last_trace.draft_state_before = slot.draft_state;
        } else if self.last_trace.valid {
            self.last_trace.wipe_full();
        }

        // 2. 无宿主槽位时间衰减（>= 3min 清空退回 0-ctx，>= 60s 历史裁切至最多 1 轮，覆盖 Empty 态）
        //    与纯键盘停顿 15–30s 降级（当本轮未能通过宿主校验为 Exact 且已有停顿）。
        let _ = self.decay_no_host_if_stale(idx, now_ms);
        if !host_non_empty {
            let slot = &mut self.slab[idx];
            if slot.draft_state == DraftState::Exact
                && slot.last_active_ms > 0
                && now_ms.saturating_sub(slot.last_active_ms) >= self.pause_loose_ms
            {
                slot.draft_state = DraftState::Loose;
            }
        }

        // 3. 四条确定性双源仲裁（仅更新 current_draft，不破坏 submitted_history）
        let mut host_exclusive = false;
        let arb_rule: ContextArbitrationRule;
        {
            let slot = &mut self.slab[idx];
            let host_str = self.scratch_host.as_str();
            if !host_non_empty {
                if has_host_param
                    && slot.host_ever_echoed
                    && !slot.current_draft.is_empty()
                    && !slot.just_cleared_by_user
                {
                    // 规则 2：宿主明确回报空框且此前曾回显有效前文 -> 推断刚被鼠标点击发送/清空
                    slot.archive_draft_if_qualifies();
                    arb_rule = ContextArbitrationRule::HostEmptyArchive;
                } else if has_host_param {
                    // 规则 1：黑洞控件（host_ever_echoed == false）或用户主动清空后空框 -> 保持 current_draft
                    arb_rule = ContextArbitrationRule::Blackhole;
                } else {
                    arb_rule = ContextArbitrationRule::NoHost;
                }
            } else {
                // 检查宿主多行 / 充足正文独占规则（§3.1）
                host_exclusive = is_host_exclusive(host_str, slot.submitted_history.as_str());

                let cur_draft = slot.current_draft.as_str();
                let is_wayland_lag = !slot.last_committed.is_empty()
                    && slot.last_commit_ms > 0
                    && now_ms.saturating_sub(slot.last_commit_ms) < WAYLAND_LAG_WINDOW_MS
                    && cur_draft.len() == host_str.len() + slot.last_committed.len()
                    && cur_draft.starts_with(host_str)
                    && cur_draft.ends_with(slot.last_committed.as_str());
                let is_short_proxy =
                    host_str.len() < cur_draft.len() && cur_draft.ends_with(host_str);

                if is_wayland_lag || is_short_proxy {
                    // 规则 3：Wayland 异步滞后 1 步或短代理框截断 -> 保持更完整的本地 current_draft
                    slot.host_ever_echoed = true;
                    slot.just_cleared_by_user = false;
                    // 若此前被宿主独占判定仅因字数，以更完整的本地 draft 走常规拼接或独占
                    if host_exclusive && !cur_draft.contains('\n') && effective_char_count(cur_draft) < 32 {
                        host_exclusive = false;
                    }
                    arb_rule = if is_wayland_lag {
                        ContextArbitrationRule::WaylandLag
                    } else {
                        ContextArbitrationRule::ShortProxy
                    };
                } else if host_str == cur_draft {
                    // 双源完全一致：确认精确对齐
                    slot.host_ever_echoed = true;
                    slot.draft_state = DraftState::Exact;
                    slot.just_cleared_by_user = false;
                    slot.miss_streak = 0;
                    arb_rule = if host_exclusive {
                        ContextArbitrationRule::HostExclusive
                    } else {
                        ContextArbitrationRule::ExactMatch
                    };
                } else {
                    // 规则 4：真实光标跳转 / 粘贴 / 多行同步 -> 用宿主覆写 current_draft 并置 Exact
                    slot.current_draft.set_tail(host_str, MAX_DRAFT_CHARS);
                    slot.host_ever_echoed = true;
                    slot.draft_state = DraftState::Exact;
                    slot.just_cleared_by_user = false;
                    slot.bs_streak = 0;
                    slot.miss_streak = 0;
                    slot.last_committed_chars = 0;
                    slot.regret_counted = false;
                    arb_rule = if host_exclusive {
                        ContextArbitrationRule::HostExclusive
                    } else {
                        ContextArbitrationRule::HostOverwrite
                    };
                }
            }
            slot.last_active_ms = now_ms;
        }

        if capture_trace {
            let slot = &self.slab[idx];
            self.last_trace
                .ring_history_after
                .set_tail(slot.submitted_history.as_str(), 100);
            self.last_trace
                .ring_draft_after
                .set_tail(slot.current_draft.as_str(), MAX_DRAFT_CHARS);
            self.last_trace.draft_state_after = slot.draft_state;
            self.last_trace.host_ever_echoed = slot.host_ever_echoed;
            self.last_trace.bs_streak = slot.bs_streak;
            self.last_trace.miss_streak = slot.miss_streak;
            self.last_trace.arbitration_rule = arb_rule;
            self.last_trace.valid = true;
        }

        // 4. 按统一拼接公式或宿主独占规则组装并冻结快照
        let mut tmp = [0u8; MAX_SEND_CONTEXT_BYTES];
        let assembled_len = if host_exclusive && host_non_empty {
            let slot = &self.slab[idx];
            // 宿主多行 / >=32 字 / 含历史尾 8 字：仅以宿主/对齐正文作为唯一权威前文，绝不叠拼 submitted_history
            let src = if slot.current_draft.len() > self.scratch_host.len()
                && slot.current_draft.as_str().ends_with(self.scratch_host.as_str())
            {
                slot.current_draft.as_str()
            } else {
                self.scratch_host.as_str()
            };
            copy_utf8_tail_to_slice(src, &mut tmp)
        } else {
            let slot = &self.slab[idx];
            assemble_standard(
                slot.submitted_history.as_str(),
                slot.current_draft.as_str(),
                slot.draft_state,
                &mut tmp,
            )
        };

        let assembled_str = unsafe { std::str::from_utf8_unchecked(&tmp[..assembled_len]) };
        self.frozen_snapshot
            .set_tail(assembled_str, MAX_SEND_CONTEXT_BYTES);
        self.active_frozen_slot = Some(idx);
        volatile_zero_bytes(&mut tmp[..assembled_len]);
        self.scratch_host.clear_zeroize();

        self.copy_frozen_to(out_buf)
    }

    /// 读取当前句已冻结的前文快照（句内后续击键、选词确认、翻页、Tab 轮换全程复用）。
    pub fn get_frozen_snapshot(&self, app_id: &str, ic_scope: u64, out_buf: &mut [u8]) -> usize {
        let Some(active_idx) = self.active_frozen_slot else {
            return 0;
        };
        let Some(idx) = self.find_slot(app_id, ic_scope) else {
            return 0;
        };
        if idx != active_idx {
            return 0;
        }
        self.copy_frozen_to(out_buf)
    }

    /// 正常上屏（中文整句、标点、英文或空格；繁体模式下调用方优先传入简体 `canonical_text`）。
    ///
    /// - `was_top1`：是否为首选命中（用于在 `Loose` 态下驱动连续 2 句未命中安全阀）；
    /// - `is_chinese_sentence`：仅在真实候选上屏时参与未命中计数（直出标点/空格不计为未命中）。
    pub fn on_commit(
        &mut self,
        app_id: &str,
        ic_scope: u64,
        committed_left: &str,
        was_top1: bool,
        is_chinese_sentence: bool,
        now_ms: u64,
    ) {
        if committed_left.is_empty() {
            return;
        }
        let idx = self.get_or_alloc_slot(app_id, ic_scope, now_ms);
        let _ = self.expire_if_idle(idx, now_ms);

        // 释放当前句冻结快照
        if self.active_frozen_slot == Some(idx) {
            self.frozen_snapshot.clear_zeroize();
            self.active_frozen_slot = None;
        }

        let slot = &mut self.slab[idx];
        let had_regret = slot.regret_counted;

        // 1. Loose 态连续 2 句未命中首选（非隐性后悔路径）：整槽擦除退回 0-ctx，防同窗口切对话长串台；
        // 2. 隐性后悔后紧接非首选，或带陈旧历史时连续 2 次非首选：清空陈旧 submitted_history，保留刚提交的新草稿；
        // 3. 若本轮为紧随隐性后悔后的首选提交，暂保留既有 miss_streak 供连续二次后悔判定，待下一次无后悔首选再清零。
        let stay_loose = if is_chinese_sentence {
            if !was_top1 {
                if slot.draft_state == DraftState::Loose && !had_regret {
                    slot.miss_streak = slot.miss_streak.saturating_add(1);
                    if slot.miss_streak >= LOOSE_MISS_RESET_STREAK {
                        slot.reset_content_keep_key(now_ms);
                        return;
                    }
                    true
                } else if had_regret || slot.miss_streak > 0 || !slot.submitted_history.is_empty() {
                    slot.miss_streak = slot.miss_streak.saturating_add(1);
                    if slot.miss_streak >= LOOSE_MISS_RESET_STREAK {
                        slot.submitted_history.clear_zeroize();
                        slot.miss_streak = 0;
                        false
                    } else {
                        slot.draft_state == DraftState::Loose
                    }
                } else {
                    false
                }
            } else {
                if !had_regret {
                    slot.miss_streak = 0;
                }
                false
            }
        } else {
            false
        };

        slot.current_draft
            .append_tail(committed_left, MAX_DRAFT_CHARS);
        slot.last_committed.set_tail(committed_left, 64);
        slot.last_committed_chars = if is_chinese_sentence {
            committed_left.chars().count().min(usize::from(u8::MAX)) as u8
        } else {
            0
        };
        slot.regret_counted = false;
        slot.last_commit_ms = now_ms;
        slot.last_active_ms = now_ms;
        slot.bs_streak = 0;
        slot.just_cleared_by_user = false;
        if !stay_loose {
            slot.draft_state = DraftState::Exact;
        }
    }

    /// 非预编辑态裸 `BackSpace`：仅弹出 `current_draft` 末尾 1 个 UTF-8 字符（缩容即擦尾），
    /// 并检测上屏后 5 秒内整词删回（2..=6 字）的隐性后悔信号。
    pub fn on_bare_backspace(&mut self, app_id: &str, ic_scope: u64, now_ms: u64) {
        let Some(idx) = self.find_slot(app_id, ic_scope) else {
            return;
        };
        if self.expire_if_idle(idx, now_ms) {
            return;
        }
        let slot = &mut self.slab[idx];
        slot.current_draft.pop_last_char();
        slot.last_committed.clear_zeroize();
        slot.last_active_ms = now_ms;
        slot.bs_streak = slot.bs_streak.saturating_add(1);

        let triggered_regret = !slot.regret_counted
            && slot.last_commit_ms > 0
            && now_ms.saturating_sub(slot.last_commit_ms) < REGRET_BACKSPACE_WINDOW_MS
            && (REGRET_MIN_COMMIT_CHARS..=REGRET_MAX_COMMIT_CHARS)
                .contains(&slot.last_committed_chars)
            && slot.bs_streak >= slot.last_committed_chars;

        if triggered_regret {
            slot.regret_counted = true;
            slot.miss_streak = slot.miss_streak.saturating_add(1);
            if slot.miss_streak >= LOOSE_MISS_RESET_STREAK {
                slot.submitted_history.clear_zeroize();
            } else {
                slot.trim_history_to_last_turns(1);
            }
        }

        if slot.current_draft.is_empty() {
            slot.draft_state = DraftState::Empty;
        } else if triggered_regret || slot.bs_streak >= BACKSPACE_LOOSE_STREAK {
            slot.draft_state = DraftState::Loose;
        }
    }

    /// `Enter` / `Ctrl+Enter` / `Shift+Enter`：满足汉字数 `>= 2` 则归档入 `submitted_history` 并清空草稿。
    pub fn on_enter(&mut self, app_id: &str, ic_scope: u64, now_ms: u64) {
        let Some(idx) = self.find_slot(app_id, ic_scope) else {
            return;
        };
        if self.active_frozen_slot == Some(idx) {
            self.frozen_snapshot.clear_zeroize();
            self.active_frozen_slot = None;
        }
        if self.expire_if_idle(idx, now_ms) {
            return;
        }
        let slot = &mut self.slab[idx];
        slot.archive_draft_if_qualifies();
        slot.last_active_ms = now_ms;
    }

    /// 光标移位/粘贴/撤销/`Ctrl+BackSpace`/`Ctrl+A+Del`/切出引擎：清空 `current_draft`，保留近期 `submitted_history`。
    pub fn on_cursor_break(
        &mut self,
        app_id: &str,
        ic_scope: u64,
        user_cleared_all: bool,
        now_ms: u64,
    ) {
        let Some(idx) = self.find_slot(app_id, ic_scope) else {
            return;
        };
        if self.active_frozen_slot == Some(idx) {
            self.frozen_snapshot.clear_zeroize();
            self.active_frozen_slot = None;
        }
        if self.expire_if_idle(idx, now_ms) {
            return;
        }
        let slot = &mut self.slab[idx];
        slot.current_draft.clear_zeroize();
        slot.last_committed.clear_zeroize();
        slot.draft_state = DraftState::Empty;
        slot.bs_streak = 0;
        slot.last_committed_chars = 0;
        slot.regret_counted = false;
        slot.just_cleared_by_user = user_cleared_all;
        slot.last_active_ms = now_ms;
    }

    /// 清除并物理擦除指定 `(app_id, ic_scope)` 会话槽位。
    pub fn clear_session(&mut self, app_id: &str, ic_scope: u64) {
        if let Some(idx) = self.find_slot(app_id, ic_scope) {
            if self.active_frozen_slot == Some(idx) {
                self.frozen_snapshot.clear_zeroize();
                self.active_frozen_slot = None;
            }
            self.last_trace.wipe_full();
            self.slab[idx].wipe_all();
        }
    }

    /// 清除并物理擦除全部 256 个槽位及冻结/临时缓冲（隐私模式开启、总开关关闭或退出时调用）。
    pub fn clear_all(&mut self) {
        for slot in self.slab.iter_mut() {
            slot.wipe_all();
        }
        self.frozen_snapshot.wipe_full();
        self.scratch_host.wipe_full();
        self.last_trace.wipe_full();
        self.active_frozen_slot = None;
        self.tick = 0;
    }

    /// 读取最近一次由 `begin_sentence_snapshot_ex(..., true)` 捕获的双源仲裁快照。
    pub fn last_trace(&self) -> Option<&SentenceTraceSnapshot> {
        self.last_trace.valid.then_some(&self.last_trace)
    }

    /// 读取指定槽位当前状态（供诊断与单元测试核验）。
    pub fn draft_state(&self, app_id: &str, ic_scope: u64) -> DraftState {
        self.find_slot(app_id, ic_scope)
            .map(|i| self.slab[i].draft_state)
            .unwrap_or(DraftState::Empty)
    }

    fn copy_frozen_to(&self, out_buf: &mut [u8]) -> usize {
        let s = self.frozen_snapshot.as_str();
        copy_utf8_tail_to_slice(s, out_buf)
    }

    fn touch_lru(&mut self, idx: usize) {
        self.tick = self.tick.wrapping_add(1);
        self.slab[idx].lru_tick = self.tick;
    }

    fn expire_if_idle(&mut self, idx: usize, now_ms: u64) -> bool {
        let last = self.slab[idx].last_active_ms;
        if last > 0 && now_ms.saturating_sub(last) >= self.idle_expire_ms {
            self.slab[idx].reset_content_keep_key(now_ms);
            if self.active_frozen_slot == Some(idx) {
                self.frozen_snapshot.clear_zeroize();
                self.active_frozen_slot = None;
            }
            return true;
        }
        false
    }

    /// 无宿主回显槽位（`!host_ever_echoed`）时间衰减：
    /// - 停顿 `>= 3min`：清空本槽历史与草稿退回 `0-ctx`，返回 `true`；
    /// - 停顿 `>= 60s`：将 `submitted_history` 裁切至最多保留最近 `1` 轮（不限 `draft_state`），返回 `false`。
    fn decay_no_host_if_stale(&mut self, idx: usize, now_ms: u64) -> bool {
        let slot = &mut self.slab[idx];
        if slot.host_ever_echoed || slot.last_active_ms == 0 {
            return false;
        }
        let elapsed = now_ms.saturating_sub(slot.last_active_ms);
        if elapsed >= NO_HOST_EXPIRE_MS {
            slot.reset_content_keep_key(now_ms);
            if self.active_frozen_slot == Some(idx) {
                self.frozen_snapshot.clear_zeroize();
                self.active_frozen_slot = None;
            }
            return true;
        }
        if elapsed >= NO_HOST_HISTORY_TRIM_MS {
            slot.trim_history_to_last_turns(1);
        }
        false
    }

    fn find_slot(&self, app_id: &str, ic_scope: u64) -> Option<usize> {
        let mut norm = FixedUtf8::<APP_ID_CAP>::new();
        normalize_app_key(app_id, &mut norm);
        let key = norm.as_str();
        self.slab
            .iter()
            .position(|s| s.matches_key(key, ic_scope))
    }

    fn get_or_alloc_slot(&mut self, app_id: &str, ic_scope: u64, now_ms: u64) -> usize {
        let mut norm = FixedUtf8::<APP_ID_CAP>::new();
        normalize_app_key(app_id, &mut norm);
        let key = norm.as_str();
        if let Some(pos) = self
            .slab
            .iter()
            .position(|s| s.matches_key(key, ic_scope))
        {
            self.touch_lru(pos);
            return pos;
        }
        let target = if let Some(free) = self.slab.iter().position(|s| !s.in_use) {
            free
        } else {
            let victim = self
                .slab
                .iter()
                .enumerate()
                .min_by_key(|(_, s)| s.lru_tick)
                .map(|(i, _)| i)
                .unwrap_or(0);
            if self.active_frozen_slot == Some(victim) {
                self.frozen_snapshot.clear_zeroize();
                self.active_frozen_slot = None;
            }
            self.slab[victim].wipe_all();
            victim
        };

        self.tick = self.tick.wrapping_add(1);
        let slot = &mut self.slab[target];
        slot.in_use = true;
        slot.app_id.set_tail(key, APP_ID_CAP);
        slot.ic_scope = ic_scope;
        slot.lru_tick = self.tick;
        slot.last_active_ms = now_ms;
        target
    }
}

impl Drop for SessionContextStore {
    fn drop(&mut self) {
        self.clear_all();
        if self.locked_in_ram {
            try_unlock_memory(
                (self.slab.as_ptr()).cast::<u8>(),
                std::mem::size_of::<SlotSlab>(),
            );
            self.locked_in_ram = false;
        }
    }
}

/// 归一化应用键（去首尾空白 + ASCII 转小写，截断至 `APP_ID_CAP` 字节）。
fn normalize_app_key(raw: &str, out: &mut FixedUtf8<APP_ID_CAP>) {
    out.clear_zeroize();
    let trimmed = raw.trim();
    let mut tmp = [0u8; APP_ID_CAP];
    let mut len = 0usize;
    for ch in trimmed.chars() {
        let lower = if ch.is_ascii_uppercase() {
            ch.to_ascii_lowercase()
        } else {
            ch
        };
        let mut enc = [0u8; 4];
        let s = lower.encode_utf8(&mut enc);
        if len + s.len() > APP_ID_CAP {
            break;
        }
        tmp[len..len + s.len()].copy_from_slice(s.as_bytes());
        len += s.len();
    }
    let s = unsafe { std::str::from_utf8_unchecked(&tmp[..len]) };
    out.set_tail(s, APP_ID_CAP);
}

/// 统计字符串中的 CJK 汉字数量（用于过滤纯英文命令、纯数字与无意义空回车）。
pub fn count_hanzi(s: &str) -> usize {
    s.chars()
        .filter(|&c| {
            let cp = c as u32;
            (0x4E00..=0x9FFF).contains(&cp)
                || (0x3400..=0x4DBF).contains(&cp)
                || (0xF900..=0xFAFF).contains(&cp)
        })
        .count()
}

/// 统计有效非空白字符数（用于判定宿主正文是否达到 `>= 32` 字独占阈值）。
fn effective_char_count(s: &str) -> usize {
    s.chars().filter(|c| !c.is_whitespace()).count()
}

/// 剔除零宽字符（`\u200b` / `\u200c` / `\u200d` / `\ufeff`）并保留尾部至定长缓冲。
fn strip_zero_width_tail<const N: usize>(raw: &str, dst: &mut FixedUtf8<N>) {
    dst.clear_zeroize();
    let mut buf = [0u8; N];
    let mut len = 0usize;
    // 为避免长文本超出缓冲，先取尾部最多 N + 64 字节（零宽字符只减不增）
    let window = slice_utf8_tail(raw, N.saturating_add(64), MAX_DRAFT_CHARS + 32);
    for ch in window.chars() {
        if matches!(ch, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}') {
            continue;
        }
        let mut enc = [0u8; 4];
        let s = ch.encode_utf8(&mut enc);
        if len + s.len() > N {
            // 头部腾出空间
            let need = (len + s.len()) - N;
            let mut cut = 0usize;
            while cut < len && cut < need {
                cut += 1;
                while cut < len && (buf[cut] & 0b1100_0000) == 0b1000_0000 {
                    cut += 1;
                }
            }
            let remain = len.saturating_sub(cut);
            buf.copy_within(cut..len, 0);
            len = remain;
        }
        if len + s.len() <= N {
            buf[len..len + s.len()].copy_from_slice(s.as_bytes());
            len += s.len();
        }
    }
    let cleaned = unsafe { std::str::from_utf8_unchecked(&buf[..len]) };
    dst.set_tail(cleaned, MAX_DRAFT_CHARS);
    volatile_zero_bytes(&mut buf);
}

/// 判定宿主前文是否触发「宿主多行 / 充足正文独占规则」（§3.1）。
fn is_host_exclusive(host_ctx: &str, submitted_history: &str) -> bool {
    if host_ctx.contains('\n') || effective_char_count(host_ctx) >= 32 {
        return true;
    }
    if submitted_history.is_empty() {
        return false;
    }
    // 提取 submitted_history 去除 `<TURN>` 与空白后的末尾 8 个非空白字符
    let mut tail8 = ['\0'; 8];
    let mut count = 0usize;
    for part in submitted_history.split(TURN_TAG) {
        for ch in part.chars() {
            if ch.is_whitespace() {
                continue;
            }
            if count < 8 {
                tail8[count] = ch;
                count += 1;
            } else {
                tail8.copy_within(1..8, 0);
                tail8[7] = ch;
            }
        }
    }
    if count < 8 {
        return false;
    }
    let mut needle_buf = [0u8; 32];
    let mut nlen = 0usize;
    for ch in tail8 {
        let mut enc = [0u8; 4];
        let s = ch.encode_utf8(&mut enc);
        needle_buf[nlen..nlen + s.len()].copy_from_slice(s.as_bytes());
        nlen += s.len();
    }
    let needle = unsafe { std::str::from_utf8_unchecked(&needle_buf[..nlen]) };
    // 在 host_ctx 去空白视图或原文中查找该 8 字尾部
    if host_ctx.contains(needle) {
        volatile_zero_bytes(&mut needle_buf[..nlen]);
        return true;
    }
    // 兼容宿主正文内夹杂空格的场景
    let mut compact_buf = [0u8; MAX_SEND_CONTEXT_BYTES];
    let mut clen = 0usize;
    for ch in host_ctx.chars() {
        if ch.is_whitespace() {
            continue;
        }
        let mut enc = [0u8; 4];
        let s = ch.encode_utf8(&mut enc);
        if clen + s.len() > compact_buf.len() {
            break;
        }
        compact_buf[clen..clen + s.len()].copy_from_slice(s.as_bytes());
        clen += s.len();
    }
    let compact = unsafe { std::str::from_utf8_unchecked(&compact_buf[..clen]) };
    let matched = compact.contains(needle);
    volatile_zero_bytes(&mut compact_buf[..clen]);
    volatile_zero_bytes(&mut needle_buf[..nlen]);
    matched
}

/// 统一前文拼接公式（§3.2）：任一段为空自动省略多余 `<TURN>`，输出按 UTF-8 尾部截断至 `out_buf` 容量。
fn assemble_standard(
    history: &str,
    draft: &str,
    state: DraftState,
    out_buf: &mut [u8],
) -> usize {
    if out_buf.is_empty() {
        return 0;
    }
    let has_h = !history.is_empty();
    let has_d = !draft.is_empty();
    if !has_h && !has_d {
        return 0;
    }
    let mut tmp = [0u8; HISTORY_CAP + DRAFT_CAP + 24];
    let mut pos = 0usize;
    let push = |buf: &mut [u8], p: &mut usize, s: &str| {
        let n = s.len().min(buf.len() - *p);
        let valid = clamp_utf8_down(s, n);
        buf[*p..*p + valid].copy_from_slice(&s.as_bytes()[..valid]);
        *p += valid;
    };

    match (has_h, has_d) {
        (true, true) => {
            push(&mut tmp, &mut pos, history);
            push(&mut tmp, &mut pos, TURN_TAG);
            push(&mut tmp, &mut pos, draft);
            if state == DraftState::Loose {
                push(&mut tmp, &mut pos, TURN_TAG);
            }
        }
        (false, true) => {
            push(&mut tmp, &mut pos, draft);
            if state == DraftState::Loose {
                push(&mut tmp, &mut pos, TURN_TAG);
            }
        }
        (true, false) => {
            push(&mut tmp, &mut pos, history);
            push(&mut tmp, &mut pos, TURN_TAG);
        }
        (false, false) => return 0,
    }
    let assembled = unsafe { std::str::from_utf8_unchecked(&tmp[..pos]) };
    let written = copy_utf8_tail_to_slice(assembled, out_buf);
    volatile_zero_bytes(&mut tmp[..pos]);
    written
}

fn clamp_utf8_down(s: &str, byte_limit: usize) -> usize {
    let mut end = byte_limit.min(s.len());
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    end
}

fn slice_utf8_tail(s: &str, max_bytes: usize, max_chars: usize) -> &str {
    if s.is_empty() || max_bytes == 0 || max_chars == 0 {
        return "";
    }
    let mut start = if s.len() > max_bytes {
        let mut idx = s.len() - max_bytes;
        while idx < s.len() && !s.is_char_boundary(idx) {
            idx += 1;
        }
        idx
    } else {
        0
    };
    let tail = &s[start..];
    let ch_count = tail.chars().count();
    if ch_count > max_chars {
        let drop_n = ch_count - max_chars;
        if let Some((off, _)) = tail.char_indices().nth(drop_n) {
            start += off;
        }
    }
    &s[start..]
}

fn copy_utf8_tail_to_slice(s: &str, out_buf: &mut [u8]) -> usize {
    if s.is_empty() || out_buf.is_empty() {
        return 0;
    }
    let cap = out_buf.len().min(MAX_SEND_CONTEXT_BYTES);
    let tail = slice_utf8_tail(s, cap, cap);
    let n = tail.len();
    out_buf[..n].copy_from_slice(tail.as_bytes());
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(store: &mut SessionContextStore, app: &str, ic: u64, host: Option<&str>, t: u64) -> String {
        let mut buf = [0u8; MAX_SEND_CONTEXT_BYTES];
        let n = store.begin_sentence_snapshot(app, ic, host, t, &mut buf);
        std::str::from_utf8(&buf[..n]).unwrap().to_owned()
    }

    fn focus_in(store: &mut SessionContextStore, app: &str, ic: u64, t: u64) -> String {
        let mut buf = [0u8; MAX_SEND_CONTEXT_BYTES];
        let n = store.on_focus_in(app, ic, t, &mut buf);
        std::str::from_utf8(&buf[..n]).unwrap().to_owned()
    }

    #[test]
    fn memory_footprint_strictly_under_200_kib() {
        let slab_bytes = std::mem::size_of::<SlotSlab>();
        assert!(
            slab_bytes <= 200 * 1024,
            "256 槽总内存超标：{slab_bytes} 字节 > 204800 字节"
        );
    }

    #[test]
    fn composite_key_isolates_wayland_shared_ic_across_apps() {
        let mut store = SessionContextStore::new();
        // 同一个 Wayland InputContext (ic_scope = 1) 切不同应用绝不串台
        store.on_commit("wechat", 1, "化学实验室做", true, true, 1000);
        store.on_commit("code", 1, "内存分配器接口", true, true, 1100);
        assert_eq!(snap(&mut store, "wechat", 1, None, 1200), "化学实验室做");
        assert_eq!(snap(&mut store, "code", 1, None, 1200), "内存分配器接口");
        // 同应用不同窗口同样隔离
        store.on_commit("wechat", 2, "周末一起吃火锅", true, true, 1300);
        assert_eq!(snap(&mut store, "wechat", 2, None, 1400), "周末一起吃火锅");
        assert_eq!(snap(&mut store, "wechat", 1, None, 1400), "化学实验室做");
    }

    #[test]
    fn host_exclusivity_prevents_long_doc_and_multiline_duplication() {
        let mut store = SessionContextStore::new();
        store.on_commit("libreoffice", 1, "第一段会议纪要已经整理完毕", true, true, 1000);
        store.on_enter("libreoffice", 1, 1100);

        // 1. 宿主含换行符 -> 独占不叠拼
        let s1 = snap(&mut store, "libreoffice", 1, Some("第一段\n第二段开头"), 1200);
        assert_eq!(s1, "第一段\n第二段开头");

        // 2. 宿主 >= 32 有效字 -> 独占不叠拼
        let long_host = "这是一段超过三十二个有效汉字的长文档光标左侧正文内容用来验证宿主独占规则不会重复拼接";
        let s2 = snap(&mut store, "libreoffice", 1, Some(long_host), 1300);
        assert_eq!(s2, long_host);

        // 3. 宿主包含 submitted_history 末尾 8 个非空白字符 -> 独占不叠拼
        let s3 = snap(
            &mut store,
            "libreoffice",
            1,
            Some("会议纪要已经整理完毕，接下来看"),
            1400,
        );
        assert_eq!(s3, "会议纪要已经整理完毕，接下来看");
    }

    #[test]
    fn dual_source_arbitration_covers_all_four_rules() {
        let mut store = SessionContextStore::new();
        // 规则 1：黑洞控件（host_ever_echoed == false）给空串时不覆盖本地草稿
        store.on_commit("electron-chat", 1, "誓词当成一生的", true, true, 1000);
        assert_eq!(
            snap(&mut store, "electron-chat", 1, Some("\u{200B}\u{FEFF}"), 1100),
            "誓词当成一生的"
        );

        // 规则 4：宿主首次回显有效正文 -> 置 host_ever_echoed=true & Exact
        assert_eq!(
            snap(&mut store, "electron-chat", 1, Some("实验室仪器"), 1200),
            "实验室仪器"
        );

        // 规则 3a：Wayland < 500ms 滞后 1 步（host 还没包含刚上屏的 "校准"）-> 保留本地完整草稿
        store.on_commit("electron-chat", 1, "校准", true, true, 1300);
        assert_eq!(
            snap(&mut store, "electron-chat", 1, Some("实验室仪器"), 1500),
            "实验室仪器校准"
        );

        // 规则 3b：短代理框仅回传尾部 4 字 -> 保留更完整的本地草稿
        assert_eq!(
            snap(&mut store, "electron-chat", 1, Some("仪器校准"), 2500),
            "实验室仪器校准"
        );

        // 规则 2：宿主明确回报空框（且非用户全选删）-> 自动归档并清空 current_draft
        assert_eq!(
            snap(&mut store, "electron-chat", 1, Some(""), 3000),
            "实验室仪器校准<TURN>"
        );
    }

    #[test]
    fn enter_archive_filters_commands_and_short_noise() {
        let mut store = SessionContextStore::new();
        // 纯英文终端命令不入 submitted_history
        store.on_commit("kitty", 1, "git status -sb", true, false, 1000);
        store.on_enter("kitty", 1, 1100);
        assert_eq!(snap(&mut store, "kitty", 1, None, 1200), "");

        // 单个汉字不入 submitted_history
        store.on_commit("kitty", 1, "好", true, true, 1300);
        store.on_enter("kitty", 1, 1400);
        assert_eq!(snap(&mut store, "kitty", 1, None, 1500), "");

        // >= 2 汉字正常归档
        store.on_commit("kitty", 1, "部署生产集群", true, true, 1600);
        store.on_enter("kitty", 1, 1700);
        assert_eq!(snap(&mut store, "kitty", 1, None, 1800), "部署生产集群<TURN>");
    }

    #[test]
    fn bare_backspace_focus_out_pause_idle_and_loose_miss_valve() {
        let mut store = SessionContextStore::new();
        store.set_timeouts(15_000, 600_000);

        store.on_commit("wechat", 1, "今天去化学实验室", true, true, 1000);
        // 1–2 次裸 BackSpace 弹尾保持 Exact
        store.on_bare_backspace("wechat", 1, 1100);
        assert_eq!(store.draft_state("wechat", 1), DraftState::Exact);
        assert_eq!(snap(&mut store, "wechat", 1, None, 1200), "今天去化学实验");

        // 连续 6 次裸 BackSpace 降级 Loose
        for i in 0..6 {
            store.on_bare_backspace("wechat", 1, 1300 + i * 50);
        }
        assert_eq!(store.draft_state("wechat", 1), DraftState::Loose);
        assert_eq!(snap(&mut store, "wechat", 1, None, 2000), "今<TURN>");

        // 新上屏恢复 Exact，FocusOut 保留文本并降级为 Loose，切回 FocusIn 立即产出预热文本
        store.on_commit("wechat", 1, "晚讨论方案", true, true, 3000);
        assert_eq!(store.draft_state("wechat", 1), DraftState::Exact);
        store.on_focus_out("wechat", 1, 3500);
        assert_eq!(store.draft_state("wechat", 1), DraftState::Loose);
        assert_eq!(focus_in(&mut store, "wechat", 1, 4000), "今晚讨论方案<TURN>");

        // Loose 态连续 2 句未命中首选 -> 整槽擦除退回 0-ctx（无需中途再次 FocusOut）
        store.on_commit("wechat", 1, "句子一", false, true, 5000);
        assert_eq!(store.draft_state("wechat", 1), DraftState::Loose);
        store.on_commit("wechat", 1, "句子二", false, true, 5200);
        assert_eq!(store.draft_state("wechat", 1), DraftState::Empty);
        assert_eq!(snap(&mut store, "wechat", 1, None, 5500), "");

        // 纯键盘停顿 >= 15s 原地降级为 Loose（保头不丢 LCP）
        store.on_commit("wechat", 1, "重构推理引擎", true, true, 10_000);
        assert_eq!(snap(&mut store, "wechat", 1, None, 30_000), "重构推理引擎<TURN>");

        // 含休眠时间闲置超时 >= 10min -> 整槽清空
        assert_eq!(snap(&mut store, "wechat", 1, None, 700_000), "");
    }

    #[test]
    fn cursor_break_ctrl_a_del_prevents_false_archive() {
        let mut store = SessionContextStore::new();
        assert_eq!(snap(&mut store, "notes", 1, Some("写错的草稿内容"), 1000), "写错的草稿内容");
        // 用户 Ctrl+A + Del 清空草稿
        store.on_cursor_break("notes", 1, true, 1100);
        // 宿主随之回报空框，不应误判为“点击发送”而归档进 submitted_history
        assert_eq!(snap(&mut store, "notes", 1, Some(""), 1200), "");
    }

    #[test]
    fn traced_snapshot_records_arbitration_and_wipes_when_disabled_or_cleared() {
        let mut store = SessionContextStore::new();
        let mut buf = [0u8; MAX_SEND_CONTEXT_BYTES];
        store.on_commit("wechat", 1, "化学实验室做", true, true, 1000);
        // 关闭追踪时不产生快照
        let _ = store.begin_sentence_snapshot("wechat", 1, None, 1100, &mut buf);
        assert!(store.last_trace().is_none());

        // 开启追踪时记录宿主覆写与仲裁前后双段缓冲
        let n = store.begin_sentence_snapshot_ex("wechat", 1, Some("新话题开始"), 1200, true, &mut buf);
        assert_eq!(std::str::from_utf8(&buf[..n]).unwrap(), "新话题开始");
        let tr = store.last_trace().expect("应捕获诊断快照");
        assert!(tr.has_host_param);
        assert_eq!(tr.host_surrounding_raw(), "新话题开始");
        assert_eq!(tr.ring_draft_before(), "化学实验室做");
        assert_eq!(tr.ring_draft_after(), "新话题开始");
        assert_eq!(tr.draft_state_before, DraftState::Exact);
        assert_eq!(tr.draft_state_after, DraftState::Exact);
        assert_eq!(tr.arbitration_rule, ContextArbitrationRule::HostOverwrite);

        // 宿主空框自动归档分支
        let _ = store.begin_sentence_snapshot_ex("wechat", 1, Some(""), 1500, true, &mut buf);
        let tr2 = store.last_trace().expect("应捕获归档快照");
        assert_eq!(tr2.arbitration_rule, ContextArbitrationRule::HostEmptyArchive);
        assert_eq!(tr2.ring_history_after(), "新话题开始");
        assert_eq!(tr2.ring_draft_after(), "");

        // clear_all 物理擦除
        store.clear_all();
        assert!(store.last_trace().is_none());
    }

    #[test]
    fn no_host_history_caps_at_two_turns_and_decays_at_60s_and_3min() {
        let mut store = SessionContextStore::new();

        // 1. 无宿主槽位（如 QQ/微信）：submitted_history 最多保留 2 轮，第 3 轮挤掉第 1 轮
        store.on_commit("qq", 1, "第一轮话题", true, true, 1_000);
        store.on_enter("qq", 1, 1_100);
        store.on_commit("qq", 1, "第二轮话题", true, true, 2_000);
        store.on_enter("qq", 1, 2_100);
        store.on_commit("qq", 1, "第三轮话题", true, true, 3_000);
        store.on_enter("qq", 1, 3_100);
        assert_eq!(store.draft_state("qq", 1), DraftState::Empty);
        assert_eq!(
            snap(&mut store, "qq", 1, None, 4_000),
            "第二轮话题<TURN>第三轮话题<TURN>"
        );

        // 2. 覆盖 Empty 态：停顿 >= 60s 时 FocusIn 与起拼均将历史裁切至最多 1 轮，且 FocusIn 不刷新活跃时间戳
        assert_eq!(
            focus_in(&mut store, "qq", 1, 4_000 + NO_HOST_HISTORY_TRIM_MS),
            "第三轮话题<TURN>"
        );
        // 距上次真实活跃（4_000）满 3 分钟后，即便中途有 FocusIn，起拼也应彻底清空退回 0-ctx
        assert_eq!(
            snap(&mut store, "qq", 1, None, 4_000 + NO_HOST_EXPIRE_MS),
            ""
        );

        // 3. 验证 FocusIn 在 >= 3min 时直接清空返回空串
        store.on_commit("qq", 2, "一段旧对话", true, true, 10_000);
        store.on_enter("qq", 2, 10_100);
        assert_eq!(
            focus_in(&mut store, "qq", 2, 10_100 + NO_HOST_EXPIRE_MS),
            ""
        );

        // 4. 有宿主回显槽位仍保持 3 轮上限且不受无宿主 3 分钟衰减影响
        let _ = snap(&mut store, "notes", 1, Some("宿主回显初始化"), 1_000);
        store.on_enter("notes", 1, 1_100);
        store.on_commit("notes", 1, "有宿主第一轮", true, true, 2_000);
        store.on_enter("notes", 1, 2_100);
        store.on_commit("notes", 1, "有宿主第二轮", true, true, 3_000);
        store.on_enter("notes", 1, 3_100);
        assert_eq!(
            snap(&mut store, "notes", 1, None, 3_100 + NO_HOST_EXPIRE_MS + 10_000),
            "宿主回显初始化<TURN>有宿主第一轮<TURN>有宿主第二轮<TURN>"
        );
    }

    #[test]
    fn regret_backspace_and_consecutive_misses_trim_and_clear_stale_history() {
        let mut store = SessionContextStore::new();

        // 构造 2 轮无宿主历史
        store.on_commit("qq", 1, "旧话题甲", true, true, 1_000);
        store.on_enter("qq", 1, 1_100);
        store.on_commit("qq", 1, "旧话题乙", true, true, 2_000);
        store.on_enter("qq", 1, 2_100);

        // 1. 先有草稿前缀，再上屏 3 字中文词并在 < 5s 内完整删回 -> 记 1 次隐性后悔：降级 Loose 且历史裁切至 1 轮
        store.on_commit("qq", 1, "前缀", true, true, 3_000);
        store.on_commit("qq", 1, "错词一", true, true, 3_500);
        store.on_bare_backspace("qq", 1, 3_800);
        store.on_bare_backspace("qq", 1, 3_900);
        assert_eq!(store.draft_state("qq", 1), DraftState::Exact);
        store.on_bare_backspace("qq", 1, 4_000);
        assert_eq!(store.draft_state("qq", 1), DraftState::Loose);
        // 继续多按一次退格（删前文）受 regret_counted 去重保护，不得重复触发第 2 次后悔而清空历史
        store.on_bare_backspace("qq", 1, 4_100);
        assert_eq!(snap(&mut store, "qq", 1, None, 4_200), "旧话题乙<TURN>前<TURN>");

        // 2. 紧接一次非首选改选 -> 累计第 2 次：清空陈旧 submitted_history，但保留刚提交的新草稿
        store.on_commit("qq", 1, "对词一", false, true, 4_500);
        assert_eq!(store.draft_state("qq", 1), DraftState::Exact);
        assert_eq!(snap(&mut store, "qq", 1, None, 4_600), "前对词一");

        // 3. 连续 2 次隐性后悔（两次均 was_top1=true 但都在 5s 内整词删回）也应清空陈旧历史
        store.on_enter("qq", 1, 5_000);
        store.on_commit("qq", 1, "另一旧轮", true, true, 5_500);
        store.on_enter("qq", 1, 5_600);
        store.on_commit("qq", 1, "错词甲", true, true, 6_000);
        store.on_bare_backspace("qq", 1, 6_200);
        store.on_bare_backspace("qq", 1, 6_300);
        store.on_bare_backspace("qq", 1, 6_400);
        assert_eq!(snap(&mut store, "qq", 1, None, 6_500), "另一旧轮<TURN>");
        store.on_commit("qq", 1, "错词乙", true, true, 7_000);
        store.on_bare_backspace("qq", 1, 7_200);
        store.on_bare_backspace("qq", 1, 7_300);
        store.on_bare_backspace("qq", 1, 7_400);
        assert_eq!(snap(&mut store, "qq", 1, None, 7_500), "");

        // 4. 超过 5s 后删词或单字删回不计入隐性后悔
        store.on_commit("qq", 2, "历史一", true, true, 1_000);
        store.on_enter("qq", 2, 1_100);
        store.on_commit("qq", 2, "历史二", true, true, 2_000);
        store.on_enter("qq", 2, 2_100);
        store.on_commit("qq", 2, "保留前缀", true, true, 3_000);
        store.on_commit("qq", 2, "两字", true, true, 3_500);
        store.on_bare_backspace("qq", 2, 3_500 + REGRET_BACKSPACE_WINDOW_MS);
        store.on_bare_backspace("qq", 2, 3_500 + REGRET_BACKSPACE_WINDOW_MS + 100);
        assert_eq!(store.draft_state("qq", 2), DraftState::Exact);
        assert_eq!(
            snap(&mut store, "qq", 2, None, 3_500 + REGRET_BACKSPACE_WINDOW_MS + 200),
            "历史一<TURN>历史二<TURN>保留前缀"
        );
    }

    #[test]
    fn mutation_boundary_focus_out_history_cap_pause_and_wayland_lag() {
        let mut store = SessionContextStore::new();
        let mut buf = [0u8; MAX_SEND_CONTEXT_BYTES];

        // 1. 失焦槽位 B 不得误清槽位 A 的活跃冻结快照；失焦槽位 A 必须清零冻结快照
        store.on_commit("app_a", 1, "窗口甲前文", true, true, 1_000);
        store.on_commit("app_b", 2, "窗口乙前文", true, true, 1_050);
        let n_a = store.begin_sentence_snapshot("app_a", 1, None, 1_100, &mut buf);
        assert_eq!(std::str::from_utf8(&buf[..n_a]).unwrap(), "窗口甲前文");
        store.on_focus_out("app_b", 2, 1_200);
        let n_a_still = store.get_frozen_snapshot("app_a", 1, &mut buf);
        assert_eq!(std::str::from_utf8(&buf[..n_a_still]).unwrap(), "窗口甲前文");
        store.on_focus_out("app_a", 1, 1_300);
        assert_eq!(store.get_frozen_snapshot("app_a", 1, &mut buf), 0);

        // 2. archive_draft_if_qualifies 精确 1 字 vs 2 字汉字门槛
        store.on_commit("min_han", 1, "单", true, true, 2_000);
        store.on_enter("min_han", 1, 2_100);
        assert_eq!(snap(&mut store, "min_han", 1, None, 2_200), "");
        store.on_commit("min_han", 1, "两字", true, true, 2_300);
        store.on_enter("min_han", 1, 2_400);
        assert_eq!(snap(&mut store, "min_han", 1, None, 2_500), "两字<TURN>");

        // 3. 多轮超长历史超过 HISTORY_CAP 时优先按整轮淘汰最旧轮，保证合法 UTF-8 与字节上限
        let long_turn_a = "甲".repeat(70);
        let long_turn_b = "乙".repeat(70);
        let long_turn_c = "丙".repeat(70);
        let _ = snap(&mut store, "cap_app", 1, Some("宿主初始化"), 3_000);
        store.on_enter("cap_app", 1, 3_100);
        store.on_commit("cap_app", 1, &long_turn_a, true, true, 3_200);
        store.on_enter("cap_app", 1, 3_300);
        store.on_commit("cap_app", 1, &long_turn_b, true, true, 3_400);
        store.on_enter("cap_app", 1, 3_500);
        store.on_commit("cap_app", 1, &long_turn_c, true, true, 3_600);
        store.on_enter("cap_app", 1, 3_700);
        let cap_out = snap(&mut store, "cap_app", 1, None, 3_800);
        assert!(cap_out.len() <= MAX_SEND_CONTEXT_BYTES);
        assert!(cap_out.contains(&long_turn_c));
        assert!(!cap_out.contains(&long_turn_a));

        // 4. pause_loose_ms 精确边界：差 1ms 保持 Exact，达到 pause_loose_ms 降级 Loose
        let mut s2 = SessionContextStore::new();
        s2.pause_loose_ms = 15_000;
        s2.on_commit("pause_app", 1, "停顿测试", true, true, 10_000);
        let _ = snap(&mut s2, "pause_app", 1, None, 24_999);
        assert_eq!(s2.draft_state("pause_app", 1), DraftState::Exact);
        s2.on_commit("pause_app", 2, "停顿边界", true, true, 10_000);
        let _ = snap(&mut s2, "pause_app", 2, None, 25_000);
        assert_eq!(s2.draft_state("pause_app", 2), DraftState::Loose);

        // 5. Wayland 滞后窗口精确边界与前缀不一致时不误判为滞后
        store.on_commit("wl_app", 1, "前文", true, true, 50_000);
        store.on_commit("wl_app", 1, "新增", true, true, 50_100);
        // 在 WAYLAND_LAG_WINDOW_MS 窗口内且 host 为严格前缀 -> 命中 WaylandLag，保留本地草稿
        let wl_keep = snap(
            &mut store,
            "wl_app",
            1,
            Some("前文"),
            50_100 + WAYLAND_LAG_WINDOW_MS - 1,
        );
        assert_eq!(wl_keep, "前文新增");
        // 达到 WAYLAND_LAG_WINDOW_MS 边界 -> 不再判定为 WaylandLag，以宿主为准
        let wl_expired = snap(
            &mut store,
            "wl_app",
            1,
            Some("前文"),
            50_100 + WAYLAND_LAG_WINDOW_MS,
        );
        assert_eq!(wl_expired, "前文");
        // 同长但前缀不同 -> 不得命中 WaylandLag
        store.on_commit("wl_app", 2, "前文", true, true, 60_000);
        store.on_commit("wl_app", 2, "新增", true, true, 60_100);
        let wl_mismatch = snap(&mut store, "wl_app", 2, Some("别文"), 60_150);
        assert_eq!(wl_mismatch, "别文");
    }

    #[test]
    fn deterministic_random_5k_multi_app_context_store_stress() {
        let mut store = SessionContextStore::new();
        let mut buf = [0u8; MAX_SEND_CONTEXT_BYTES];
        let mut rng: u64 = 0xD1B5_4A32_D192_ED03;
        let next_u64 = |s: &mut u64| -> u64 {
            *s ^= *s << 13;
            *s ^= *s >> 7;
            *s ^= *s << 17;
            *s
        };
        let apps: Vec<String> = (0..300).map(|i| format!("app_{i}")).collect();
        let snippets = [
            "今天天气真不错",
            "化学实验室做滴定",
            "第一行\n第二行测试多行宿主文本",
            "超长文本验证截断边界：这是一段超过三十二个有效汉字与标点的长段落内容用于验证字节截断与字符边界安全。",
            "ASCII & emoji 🚀 混合",
            "",
        ];
        let mut now_ms: u64 = 1_000;
        for step in 0..5_000usize {
            let r = next_u64(&mut rng);
            now_ms = now_ms.saturating_add(match r % 10 {
                0 => 20_000,
                1 => 700_000,
                _ => 150,
            });
            let app = &apps[(r as usize) % apps.len()];
            let scope = ((r >> 9) % 4) + 1;
            match (r >> 12) % 8 {
                0 => {
                    let host = if (r & 1) != 0 {
                        Some(snippets[((r >> 16) as usize) % snippets.len()])
                    } else {
                        None
                    };
                    let n = store.begin_sentence_snapshot_ex(
                        app,
                        scope,
                        host,
                        now_ms,
                        (r & 2) != 0,
                        &mut buf,
                    );
                    assert!(n <= MAX_SEND_CONTEXT_BYTES);
                    assert!(std::str::from_utf8(&buf[..n]).is_ok());
                }
                1 => {
                    let n = store.get_frozen_snapshot(app, scope, &mut buf);
                    assert!(n <= MAX_SEND_CONTEXT_BYTES);
                    assert!(std::str::from_utf8(&buf[..n]).is_ok());
                }
                2 => {
                    let txt = snippets[((r >> 16) as usize) % snippets.len()];
                    store.on_commit(app, scope, txt, (r & 1) != 0, (r & 2) != 0, now_ms);
                }
                3 => store.on_bare_backspace(app, scope, now_ms),
                4 => store.on_enter(app, scope, now_ms),
                5 => store.on_cursor_break(app, scope, (r & 1) != 0, now_ms),
                6 => {
                    let n = store.on_focus_in(app, scope, now_ms, &mut buf);
                    assert!(n <= MAX_SEND_CONTEXT_BYTES);
                    assert!(std::str::from_utf8(&buf[..n]).is_ok());
                }
                _ => {
                    if step % 97 == 0 {
                        store.clear_all();
                    } else {
                        store.clear_session(app, scope);
                    }
                }
            }
        }
    }

    #[test]
    fn fixed_utf8_boundaries_pop_last_char_and_trace_defaults() {
        // 1. 新建 store 的 last_trace 必须为 None，clear_all 后也必须回到无效态
        let mut store = SessionContextStore::new();
        assert!(store.last_trace().is_none());
        let mut out = [0u8; 256];
        let _ = store.begin_sentence_snapshot_ex("demo", 1, None, 1000, true, &mut out);
        let tr = store.last_trace().expect("capture_trace=true 应生成快照");
        assert!(!tr.has_host_param);
        assert!(!tr.host_ever_echoed);
        store.clear_all();
        assert!(store.last_trace().is_none());

        // 2. FixedUtf8 精确字节上限（N == 12）与字符上限独立触发裁切，以及 pop_last_char 多字节 UTF-8 安全弹出
        let mut ring = FixedUtf8::<12>::new();
        assert!(!ring.pop_last_char());
        // 4 个中文字符 = 12 字节，恰好等于容量上限
        ring.append_tail("一二三四", 10);
        assert_eq!(ring.as_str(), "一二三四");
        assert_eq!(ring.len(), 12);
        // 再追加 1 个中文字符（total_bytes=15 > 12，但 chars=5 <= 10）触发纯字节上限裁切
        ring.append_tail("五", 10);
        assert_eq!(ring.as_str(), "二三四五");
        // 追加恰好等于容量（12 字节）的新串触发 add.len() >= N 覆盖分支
        ring.append_tail("甲乙丙丁", 10);
        assert_eq!(ring.as_str(), "甲乙丙丁");
        // 追加 ASCII 使字符数超过 max_chars（total_bytes <= 12 但 chars > 3）触发纯字符数裁切
        let mut ring_c = FixedUtf8::<12>::new();
        ring_c.append_tail("ab", 3);
        ring_c.append_tail("cd", 3);
        assert_eq!(ring_c.as_str(), "bcd");
        // 弹出多字节汉字与单字节字符，验证返回值与剩余内容
        assert!(ring.pop_last_char());
        assert_eq!(ring.as_str(), "甲乙丙");
        assert!(ring.pop_last_char());
        assert!(ring.pop_last_char());
        assert!(ring.pop_last_char());
        assert_eq!(ring.as_str(), "");
        assert!(!ring.pop_last_char());
    }
}
