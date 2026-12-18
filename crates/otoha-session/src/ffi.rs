//! C99 ABI 导出层（与 `include/otoha_session.h` 严格一一对应）。
//!
//! 所有接口均采用调用方提供缓冲区或返回静态只读 NUL 结尾字符串，不跨语言分配堆内存，
//! 并对空指针、长度为 0 与非法 UTF-8 做显式防护，保证绝不跨 FFI 边界发生 panic。
//!
//! 许可证：GPL-3.0-or-later

#![allow(clippy::missing_safety_doc)]

use crate::{
    clock::sleep_aware_now_ms,
    context_store::SessionContextStore,
    en_turn::{OtohaEnTurnKeyKind, OtohaEnTurnState, flush_en_turn, on_en_turn_key},
    policy::{
        DEFAULT_CONNECT_TIMEOUT_MS, DEFAULT_DISCONNECT_COOLDOWN_US, compose_timeout_ms,
        config_timeout_ms, write_timeout_ms,
    },
    punct::{
        OtohaBracePunctMode, OtohaQuoteState, is_auto_commit_punct_key, is_protocol_colon_prefix,
        map_cn_punctuation, map_cn_punctuation_with_brace_mode, record_recent_ascii_tail,
    },
    session_fsm::{
        FsmCandidate, FsmCommitKind, FsmConfig, FsmKeyEvent, FsmOutcome, SessionFsm,
        auto_commit_punct_bit,
    },
    text::{
        app_id_matches, clamp_utf8_boundary, compute_preedit_display_and_cursor, has_any_hanzi,
        is_calc_char, is_eq_symbol_panel, is_hex_char, is_neural_source, is_readonly_notice_type,
        normalize_cycle_key,
        scheme_display_name, utf8_count, utf8_first_char, utf8_last_char, utf8_prefix_to_utf16_len,
    },
};
use std::{borrow::Cow, ffi::c_char, ptr, slice};

#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct OtohaPreeditCursorResult {
    pub display_len: usize,
    pub mapped_cursor: usize,
    pub used_display_tail: bool,
}

unsafe fn bytes_from_raw<'a>(ptr: *const c_char, len: usize) -> &'a [u8] {
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(ptr.cast::<u8>(), len) }
    }
}

unsafe fn copy_to_out_buf(src: &[u8], out_buf: *mut c_char, out_cap: usize) -> usize {
    if src.is_empty() || out_buf.is_null() || out_cap == 0 {
        return 0;
    }
    let n = clamp_utf8_boundary(src, out_cap);
    if n == 0 {
        return 0;
    }
    unsafe {
        ptr::copy_nonoverlapping(src.as_ptr(), out_buf.cast::<u8>(), n);
    }
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_map_cn_punctuation_ex(
    ascii_ch: u8,
    quotes: *mut OtohaQuoteState,
    brace_mode: u8,
    out_buf: *mut c_char,
    out_cap: usize,
) -> usize {
    let q = if quotes.is_null() {
        None
    } else {
        Some(unsafe { &mut *quotes })
    };
    match map_cn_punctuation_with_brace_mode(ascii_ch, q, OtohaBracePunctMode::from_u8(brace_mode))
    {
        Some(s) => unsafe { copy_to_out_buf(s.as_bytes(), out_buf, out_cap) },
        None => 0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_map_cn_punctuation(
    ascii_ch: u8,
    quotes: *mut OtohaQuoteState,
    out_buf: *mut c_char,
    out_cap: usize,
) -> usize {
    let q = if quotes.is_null() {
        None
    } else {
        Some(unsafe { &mut *quotes })
    };
    match map_cn_punctuation(ascii_ch, q) {
        Some(s) => unsafe { copy_to_out_buf(s.as_bytes(), out_buf, out_cap) },
        None => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn otoha_is_auto_commit_punct_key(ascii_ch: u8) -> bool {
    is_auto_commit_punct_key(ascii_ch)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_record_recent_ascii_tail(
    tail_buf: *mut c_char,
    tail_len: usize,
    tail_cap: usize,
    committed: *const c_char,
    committed_len: usize,
) -> usize {
    if tail_buf.is_null() || tail_cap == 0 {
        return 0;
    }
    let init_len = tail_len.min(tail_cap);
    let mut vec = unsafe { slice::from_raw_parts(tail_buf.cast::<u8>(), init_len) }.to_vec();
    let committed_bytes = unsafe { bytes_from_raw(committed, committed_len) };
    record_recent_ascii_tail(&mut vec, committed_bytes);
    let out_len = vec.len().min(tail_cap);
    if out_len > 0 {
        unsafe {
            ptr::copy_nonoverlapping(vec.as_ptr(), tail_buf.cast::<u8>(), out_len);
        }
    }
    out_len
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_is_protocol_colon_prefix(
    tail: *const c_char,
    tail_len: usize,
) -> bool {
    is_protocol_colon_prefix(unsafe { bytes_from_raw(tail, tail_len) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_compute_preedit_display_and_cursor(
    tail: *const c_char,
    tail_len: usize,
    display_tail: *const c_char,
    display_tail_len: usize,
    rel_cursor: usize,
    out_buf: *mut c_char,
    out_cap: usize,
) -> OtohaPreeditCursorResult {
    let tail_b = unsafe { bytes_from_raw(tail, tail_len) };
    let disp_b = unsafe { bytes_from_raw(display_tail, display_tail_len) };
    let (chosen, mapped_cursor, used_display_tail) =
        compute_preedit_display_and_cursor(tail_b, disp_b, rel_cursor);
    let written = unsafe { copy_to_out_buf(chosen, out_buf, out_cap) };
    OtohaPreeditCursorResult {
        display_len: written,
        mapped_cursor: mapped_cursor.min(written),
        used_display_tail,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_clamp_utf8_boundary(
    text: *const c_char,
    text_len: usize,
    byte_limit: usize,
) -> usize {
    clamp_utf8_boundary(unsafe { bytes_from_raw(text, text_len) }, byte_limit)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_utf8_prefix_to_utf16_len(
    text: *const c_char,
    text_len: usize,
    byte_len: usize,
) -> usize {
    utf8_prefix_to_utf16_len(unsafe { bytes_from_raw(text, text_len) }, byte_len)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_utf8_count(text: *const c_char, text_len: usize) -> usize {
    utf8_count(unsafe { bytes_from_raw(text, text_len) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_utf8_first_char(
    text: *const c_char,
    text_len: usize,
    out_buf: *mut c_char,
    out_cap: usize,
) -> usize {
    let first = utf8_first_char(unsafe { bytes_from_raw(text, text_len) });
    unsafe { copy_to_out_buf(first, out_buf, out_cap) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_utf8_last_char(
    text: *const c_char,
    text_len: usize,
    out_buf: *mut c_char,
    out_cap: usize,
) -> usize {
    let last = utf8_last_char(unsafe { bytes_from_raw(text, text_len) });
    unsafe { copy_to_out_buf(last, out_buf, out_cap) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_has_any_hanzi(text: *const c_char, text_len: usize) -> bool {
    has_any_hanzi(unsafe { bytes_from_raw(text, text_len) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_app_id_matches(
    rule: *const c_char,
    rule_len: usize,
    app: *const c_char,
    app_len: usize,
) -> bool {
    let r = String::from_utf8_lossy(unsafe { bytes_from_raw(rule, rule_len) });
    let a = String::from_utf8_lossy(unsafe { bytes_from_raw(app, app_len) });
    app_id_matches(&r, &a)
}

#[unsafe(no_mangle)]
pub extern "C" fn otoha_is_calc_char(ch: i32) -> bool {
    is_calc_char(ch)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_is_eq_symbol_panel(raw: *const c_char, raw_len: usize) -> bool {
    let s = String::from_utf8_lossy(unsafe { bytes_from_raw(raw, raw_len) });
    is_eq_symbol_panel(&s)
}

#[unsafe(no_mangle)]
pub extern "C" fn otoha_is_hex_char(ch: i32) -> bool {
    is_hex_char(ch)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_is_neural_source(src: *const c_char, src_len: usize) -> bool {
    let s = String::from_utf8_lossy(unsafe { bytes_from_raw(src, src_len) });
    is_neural_source(&s)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_is_readonly_notice_type(typ: *const c_char, typ_len: usize) -> bool {
    let s = String::from_utf8_lossy(unsafe { bytes_from_raw(typ, typ_len) });
    is_readonly_notice_type(&s)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_normalize_cycle_key(
    raw: *const c_char,
    raw_len: usize,
) -> *const c_char {
    let s = String::from_utf8_lossy(unsafe { bytes_from_raw(raw, raw_len) });
    match normalize_cycle_key(&s) {
        "grave" => c"grave".as_ptr(),
        "off" => c"off".as_ptr(),
        _ => c"tab".as_ptr(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_scheme_display_name(
    scheme_id: *const c_char,
    id_len: usize,
) -> *const c_char {
    let s = String::from_utf8_lossy(unsafe { bytes_from_raw(scheme_id, id_len) });
    match scheme_display_name(&s) {
        Some("全拼") => c"全拼".as_ptr(),
        Some("小鹤双拼") => c"小鹤双拼".as_ptr(),
        Some("自然码双拼") => c"自然码双拼".as_ptr(),
        Some("微软双拼") => c"微软双拼".as_ptr(),
        Some("搜狗双拼") => c"搜狗双拼".as_ptr(),
        Some("智能 ABC") => c"智能 ABC".as_ptr(),
        Some("紫光双拼") => c"紫光双拼".as_ptr(),
        Some("拼音加加") => c"拼音加加".as_ptr(),
        Some("自定义双拼") => c"自定义双拼".as_ptr(),
        _ => ptr::null(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_en_turn_on_key(
    state: *mut OtohaEnTurnState,
    kind: OtohaEnTurnKeyKind,
    now_us: u64,
) -> bool {
    if state.is_null() {
        return false;
    }
    on_en_turn_key(unsafe { &mut *state }, kind, now_us)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_en_turn_flush(state: *mut OtohaEnTurnState) -> bool {
    if state.is_null() {
        return false;
    }
    flush_en_turn(unsafe { &mut *state })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ipc_compose_timeout_ms(
    env_override: *const c_char,
    env_len: usize,
) -> i32 {
    if env_override.is_null() || env_len == 0 {
        return compose_timeout_ms(None);
    }
    let s = String::from_utf8_lossy(unsafe { bytes_from_raw(env_override, env_len) });
    compose_timeout_ms(Some(&s))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ipc_config_timeout_ms(
    env_override: *const c_char,
    env_len: usize,
) -> i32 {
    if env_override.is_null() || env_len == 0 {
        return config_timeout_ms(None);
    }
    let s = String::from_utf8_lossy(unsafe { bytes_from_raw(env_override, env_len) });
    config_timeout_ms(Some(&s))
}

#[unsafe(no_mangle)]
pub extern "C" fn otoha_ipc_write_timeout_ms(total_timeout_ms: i32) -> i32 {
    write_timeout_ms(total_timeout_ms)
}

#[unsafe(no_mangle)]
pub extern "C" fn otoha_ipc_connect_timeout_ms() -> i32 {
    DEFAULT_CONNECT_TIMEOUT_MS
}

#[unsafe(no_mangle)]
pub extern "C" fn otoha_ipc_disconnect_cooldown_us() -> u64 {
    DEFAULT_DISCONNECT_COOLDOWN_US
}

/* ============================================================================
 * 6. 跨平台前端共享前文管理总结构体（SessionContextStore，256 槽纯内存池）
 * ============================================================================ */

/// 不透明句柄，对应 Rust 侧集中式 `SessionContextStore`。
pub struct OtohaContextStore {
    inner: SessionContextStore,
}

unsafe fn str_from_raw<'a>(ptr: *const c_char, len: usize) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    if len == 0 {
        return Some("");
    }
    std::str::from_utf8(unsafe { slice::from_raw_parts(ptr.cast::<u8>(), len) }).ok()
}

#[unsafe(no_mangle)]
pub extern "C" fn otoha_ctx_store_new() -> *mut OtohaContextStore {
    Box::into_raw(Box::new(OtohaContextStore {
        inner: SessionContextStore::new(),
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ctx_store_free(store: *mut OtohaContextStore) {
    if !store.is_null() {
        // SAFETY: 由 `otoha_ctx_store_new` 创建；Drop 会自动物理擦除全部 256 槽并解锁内存页。
        let _ = unsafe { Box::from_raw(store) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn otoha_ctx_store_now_ms() -> u64 {
    sleep_aware_now_ms()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ctx_store_focus_in(
    store: *mut OtohaContextStore,
    app_id: *const c_char,
    app_len: usize,
    ic_scope: u64,
    now_ms: u64,
    out_buf: *mut c_char,
    out_cap: usize,
) -> usize {
    if store.is_null() || out_buf.is_null() || out_cap == 0 {
        return 0;
    }
    let app = unsafe { str_from_raw(app_id, app_len) }.unwrap_or("");
    let out = unsafe { slice::from_raw_parts_mut(out_buf.cast::<u8>(), out_cap) };
    let t = if now_ms == 0 { sleep_aware_now_ms() } else { now_ms };
    unsafe { (*store).inner.on_focus_in(app, ic_scope, t, out) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ctx_store_focus_out(
    store: *mut OtohaContextStore,
    app_id: *const c_char,
    app_len: usize,
    ic_scope: u64,
    now_ms: u64,
) {
    if store.is_null() {
        return;
    }
    let app = unsafe { str_from_raw(app_id, app_len) }.unwrap_or("");
    let t = if now_ms == 0 { sleep_aware_now_ms() } else { now_ms };
    unsafe { (*store).inner.on_focus_out(app, ic_scope, t) };
}

/// 将宿主传入的周围文本按 `has_host_ctx` 解码为可选字符串：
/// - `has_host_ctx == false` 返回 `None`；
/// - `host_ctx` 为空或 `host_len == 0` 返回 `Some("")`（真实空输入框）；
/// - 非空字节流若含截断/非法 UTF-8 字节，使用有损解码保留已提交中文，避免误判为空输入框触发 `HostEmptyArchive`。
unsafe fn host_ctx_from_raw<'a>(
    has_host_ctx: bool,
    host_ctx: *const c_char,
    host_len: usize,
) -> Option<Cow<'a, str>> {
    if !has_host_ctx {
        return None;
    }
    if host_ctx.is_null() || host_len == 0 {
        return Some(Cow::Borrowed(""));
    }
    let bytes = unsafe { slice::from_raw_parts(host_ctx.cast::<u8>(), host_len) };
    Some(String::from_utf8_lossy(bytes))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ctx_store_begin_sentence(
    store: *mut OtohaContextStore,
    app_id: *const c_char,
    app_len: usize,
    ic_scope: u64,
    has_host_ctx: bool,
    host_ctx: *const c_char,
    host_len: usize,
    now_ms: u64,
    out_buf: *mut c_char,
    out_cap: usize,
) -> usize {
    if store.is_null() || out_buf.is_null() || out_cap == 0 {
        return 0;
    }
    let app = unsafe { str_from_raw(app_id, app_len) }.unwrap_or("");
    let host = unsafe { host_ctx_from_raw(has_host_ctx, host_ctx, host_len) };
    let out = unsafe { slice::from_raw_parts_mut(out_buf.cast::<u8>(), out_cap) };
    let t = if now_ms == 0 { sleep_aware_now_ms() } else { now_ms };
    unsafe {
        (*store)
            .inner
            .begin_sentence_snapshot(app, ic_scope, host.as_deref(), t, out)
    }
}

#[repr(C)]
pub struct OtohaContextTraceOut {
    pub valid: bool,
    pub has_host_param: bool,
    pub host_ever_echoed: bool,
    pub draft_state_before: u8,
    pub draft_state_after: u8,
    pub arbitration_rule: u8,
    pub bs_streak: u8,
    pub miss_streak: u8,
    pub host_surrounding_len: usize,
    pub ring_history_before_len: usize,
    pub ring_draft_before_len: usize,
    pub ring_history_after_len: usize,
    pub ring_draft_after_len: usize,
    pub host_surrounding_raw: [c_char; 512],
    pub ring_history_before: [c_char; 224],
    pub ring_draft_before: [c_char; 360],
    pub ring_history_after: [c_char; 224],
    pub ring_draft_after: [c_char; 360],
}

fn copy_str_into_c_array<const N: usize>(src: &str, dst: &mut [c_char; N]) -> usize {
    let bytes = src.as_bytes();
    let n = clamp_utf8_boundary(bytes, N);
    if n == 0 {
        return 0;
    }
    // SAFETY: 源切片与目标定长数组内存不重叠，且已对齐至合法 UTF-8 字符边界。
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), dst.as_mut_ptr().cast::<u8>(), n);
    }
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ctx_store_begin_sentence_traced(
    store: *mut OtohaContextStore,
    app_id: *const c_char,
    app_len: usize,
    ic_scope: u64,
    has_host_ctx: bool,
    host_ctx: *const c_char,
    host_len: usize,
    now_ms: u64,
    out_buf: *mut c_char,
    out_cap: usize,
) -> usize {
    if store.is_null() || out_buf.is_null() || out_cap == 0 {
        return 0;
    }
    let app = unsafe { str_from_raw(app_id, app_len) }.unwrap_or("");
    let host = unsafe { host_ctx_from_raw(has_host_ctx, host_ctx, host_len) };
    let out = unsafe { slice::from_raw_parts_mut(out_buf.cast::<u8>(), out_cap) };
    let t = if now_ms == 0 { sleep_aware_now_ms() } else { now_ms };
    unsafe {
        (*store)
            .inner
            .begin_sentence_snapshot_ex(app, ic_scope, host.as_deref(), t, true, out)
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ctx_store_read_last_trace(
    store: *const OtohaContextStore,
    out: *mut OtohaContextTraceOut,
) -> bool {
    if store.is_null() || out.is_null() {
        return false;
    }
    let dst = unsafe { &mut *out };
    dst.valid = false;
    let Some(tr) = (unsafe { (*store).inner.last_trace() }) else {
        return false;
    };
    dst.valid = true;
    dst.has_host_param = tr.has_host_param;
    dst.host_ever_echoed = tr.host_ever_echoed;
    dst.draft_state_before = tr.draft_state_before as u8;
    dst.draft_state_after = tr.draft_state_after as u8;
    dst.arbitration_rule = tr.arbitration_rule as u8;
    dst.bs_streak = tr.bs_streak;
    dst.miss_streak = tr.miss_streak;
    dst.host_surrounding_len =
        copy_str_into_c_array(tr.host_surrounding_raw(), &mut dst.host_surrounding_raw);
    dst.ring_history_before_len =
        copy_str_into_c_array(tr.ring_history_before(), &mut dst.ring_history_before);
    dst.ring_draft_before_len =
        copy_str_into_c_array(tr.ring_draft_before(), &mut dst.ring_draft_before);
    dst.ring_history_after_len =
        copy_str_into_c_array(tr.ring_history_after(), &mut dst.ring_history_after);
    dst.ring_draft_after_len =
        copy_str_into_c_array(tr.ring_draft_after(), &mut dst.ring_draft_after);
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn otoha_draft_state_name(state: u8) -> *const c_char {
    match state {
        1 => c"loose".as_ptr(),
        2 => c"exact".as_ptr(),
        _ => c"empty".as_ptr(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn otoha_arbitration_rule_name(rule: u8) -> *const c_char {
    match rule {
        1 => c"no_host".as_ptr(),
        2 => c"blackhole".as_ptr(),
        3 => c"host_empty_archive".as_ptr(),
        4 => c"wayland_lag".as_ptr(),
        5 => c"short_proxy".as_ptr(),
        6 => c"exact_match".as_ptr(),
        7 => c"host_overwrite".as_ptr(),
        8 => c"host_exclusive".as_ptr(),
        _ => c"none".as_ptr(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ctx_store_get_frozen(
    store: *const OtohaContextStore,
    app_id: *const c_char,
    app_len: usize,
    ic_scope: u64,
    out_buf: *mut c_char,
    out_cap: usize,
) -> usize {
    if store.is_null() || out_buf.is_null() || out_cap == 0 {
        return 0;
    }
    let app = unsafe { str_from_raw(app_id, app_len) }.unwrap_or("");
    let out = unsafe { slice::from_raw_parts_mut(out_buf.cast::<u8>(), out_cap) };
    unsafe { (*store).inner.get_frozen_snapshot(app, ic_scope, out) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ctx_store_on_commit(
    store: *mut OtohaContextStore,
    app_id: *const c_char,
    app_len: usize,
    ic_scope: u64,
    committed: *const c_char,
    committed_len: usize,
    was_top1: bool,
    is_chinese_sentence: bool,
    now_ms: u64,
) {
    if store.is_null() {
        return;
    }
    let app = unsafe { str_from_raw(app_id, app_len) }.unwrap_or("");
    let Some(text) = (unsafe { str_from_raw(committed, committed_len) }) else {
        return;
    };
    let t = if now_ms == 0 { sleep_aware_now_ms() } else { now_ms };
    unsafe {
        (*store)
            .inner
            .on_commit(app, ic_scope, text, was_top1, is_chinese_sentence, t)
    };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ctx_store_on_bare_backspace(
    store: *mut OtohaContextStore,
    app_id: *const c_char,
    app_len: usize,
    ic_scope: u64,
    now_ms: u64,
) {
    if store.is_null() {
        return;
    }
    let app = unsafe { str_from_raw(app_id, app_len) }.unwrap_or("");
    let t = if now_ms == 0 { sleep_aware_now_ms() } else { now_ms };
    unsafe { (*store).inner.on_bare_backspace(app, ic_scope, t) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ctx_store_on_enter(
    store: *mut OtohaContextStore,
    app_id: *const c_char,
    app_len: usize,
    ic_scope: u64,
    now_ms: u64,
) {
    if store.is_null() {
        return;
    }
    let app = unsafe { str_from_raw(app_id, app_len) }.unwrap_or("");
    let t = if now_ms == 0 { sleep_aware_now_ms() } else { now_ms };
    unsafe { (*store).inner.on_enter(app, ic_scope, t) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ctx_store_on_cursor_break(
    store: *mut OtohaContextStore,
    app_id: *const c_char,
    app_len: usize,
    ic_scope: u64,
    user_cleared_all: bool,
    now_ms: u64,
) {
    if store.is_null() {
        return;
    }
    let app = unsafe { str_from_raw(app_id, app_len) }.unwrap_or("");
    let t = if now_ms == 0 { sleep_aware_now_ms() } else { now_ms };
    unsafe {
        (*store)
            .inner
            .on_cursor_break(app, ic_scope, user_cleared_all, t)
    };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ctx_store_clear_session(
    store: *mut OtohaContextStore,
    app_id: *const c_char,
    app_len: usize,
    ic_scope: u64,
) {
    if store.is_null() {
        return;
    }
    let app = unsafe { str_from_raw(app_id, app_len) }.unwrap_or("");
    unsafe { (*store).inner.clear_session(app, ic_scope) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_ctx_store_clear_all(store: *mut OtohaContextStore) {
    if store.is_null() {
        return;
    }
    unsafe { (*store).inner.clear_all() };
}

/* ============================================================================
 * 7. 跨平台前端共享核心交互状态机（SessionFsm，纯 std 零 IO）
 * ============================================================================ */

/// 不透明句柄，对应 Rust 侧单会话 `SessionFsm`。
pub struct OtohaSessionFsm {
    inner: SessionFsm,
}

/// 只读借用字符串视图（在下一次变更该 `OtohaSessionFsm` 或释放前有效，不以 NUL 结尾）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct OtohaStrView {
    pub ptr: *const c_char,
    pub len: usize,
}

impl Default for OtohaStrView {
    fn default() -> Self {
        Self {
            ptr: ptr::null(),
            len: 0,
        }
    }
}

fn str_to_view(s: &str) -> OtohaStrView {
    if s.is_empty() {
        OtohaStrView::default()
    } else {
        OtohaStrView {
            ptr: s.as_ptr().cast::<c_char>(),
            len: s.len(),
        }
    }
}

/// 发起 `compose` 前由状态机给出的请求参数。
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct OtohaFsmComposeReq {
    pub cycle_index: usize,
    pub allow_hint: bool,
}

/// 调用方向状态机灌入候选列表时的借用描述符。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct OtohaFsmCandidateInput {
    pub text: *const c_char,
    pub text_len: usize,
    pub canonical_text: *const c_char,
    pub canonical_text_len: usize,
    pub comment: *const c_char,
    pub comment_len: usize,
    pub preedit: *const c_char,
    pub preedit_len: usize,
    pub source: *const c_char,
    pub source_len: usize,
    pub start: usize,
    pub end: usize,
    pub underline_bytes: usize,
    pub learned_pinyin_key: *const c_char,
    pub learned_pinyin_key_len: usize,
    pub learned_word: *const c_char,
    pub learned_word_len: usize,
}

/// 状态机对外只读候选视图。
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct OtohaFsmCandidateView {
    pub text: OtohaStrView,
    pub canonical_text: OtohaStrView,
    pub comment: OtohaStrView,
    pub preedit: OtohaStrView,
    pub source: OtohaStrView,
    pub start: usize,
    pub end: usize,
    pub underline_bytes: usize,
    pub learned_pinyin_key: OtohaStrView,
    pub learned_word: OtohaStrView,
}

/// 状态机对外只读已锁定分段视图。
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct OtohaFsmPieceView {
    pub text: OtohaStrView,
    pub canonical_text: OtohaStrView,
    pub preedit: OtohaStrView,
    pub source: OtohaStrView,
    pub code_start: usize,
    pub code_end: usize,
    pub candidate_index: usize,
}

/// 状态机核心数值与标志位快照。
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct OtohaFsmStateSummary {
    pub is_composing: bool,
    pub readonly_notice: bool,
    pub ascii_mode: bool,
    pub ascii_punct: bool,
    pub seg_start: usize,
    pub cursor: usize,
    pub selected_idx: usize,
    pub page_size: usize,
    pub sentence_count: usize,
    pub cycle_index: usize,
    pub hint_eligible: bool,
    pub hint_revealed: bool,
    pub hint_delay_ms: i32,
    pub keystrokes: u64,
    pub backspaces: u64,
    pub tab_cycles: u64,
    pub saw_hint_shown: bool,
    pub last_abort_keystrokes: u64,
    pub last_abort_backspaces: u64,
    pub candidates_len: usize,
    pub confirmed_pieces_len: usize,
}

/// 最近一次上屏快照只读视图。
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct OtohaFsmCommitView {
    pub kind: FsmCommitKind,
    pub body_text: OtohaStrView,
    pub commit_text: OtohaStrView,
    pub canonical_text: OtohaStrView,
    pub trailing_punct: OtohaStrView,
    pub primary_source: OtohaStrView,
    pub has_candidate_index: bool,
    pub candidate_index: usize,
    pub was_top1: bool,
    pub punct_auto_commit: bool,
    pub pure_raw_ascii: bool,
    pub keystrokes: u64,
    pub backspaces: u64,
    pub tab_cycles: u64,
    pub saw_hint_shown: bool,
    pub pieces_len: usize,
    pub has_picked: bool,
}

fn fill_cand_view(c: &FsmCandidate) -> OtohaFsmCandidateView {
    OtohaFsmCandidateView {
        text: str_to_view(&c.text),
        canonical_text: str_to_view(&c.canonical_text),
        comment: str_to_view(&c.comment),
        preedit: str_to_view(&c.preedit),
        source: str_to_view(&c.source),
        start: c.start,
        end: c.end,
        underline_bytes: c.underline_bytes,
        learned_pinyin_key: str_to_view(&c.learned_pinyin_key),
        learned_word: str_to_view(&c.learned_word),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn otoha_fsm_new() -> *mut OtohaSessionFsm {
    Box::into_raw(Box::new(OtohaSessionFsm {
        inner: SessionFsm::new(),
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_free(fsm: *mut OtohaSessionFsm) {
    if !fsm.is_null() {
        let _ = unsafe { Box::from_raw(fsm) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn otoha_fsm_auto_commit_punct_bit(ascii_ch: u8) -> u8 {
    auto_commit_punct_bit(ascii_ch)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_clear_composition(fsm: *mut OtohaSessionFsm) {
    if !fsm.is_null() {
        unsafe { (*fsm).inner.clear_composition() };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_clear_session(fsm: *mut OtohaSessionFsm) -> bool {
    if fsm.is_null() {
        return false;
    }
    unsafe { (*fsm).inner.clear_session() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_clear_privacy_and_quotes(fsm: *mut OtohaSessionFsm) -> bool {
    if fsm.is_null() {
        return false;
    }
    unsafe { (*fsm).inner.clear_privacy_and_quotes() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_reset_quotes(fsm: *mut OtohaSessionFsm) {
    if !fsm.is_null() {
        unsafe { (*fsm).inner.quotes.reset() };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_reset_saw_ctrl_a(fsm: *mut OtohaSessionFsm) {
    if !fsm.is_null() {
        unsafe { (*fsm).inner.saw_ctrl_a = false };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_ascii_mode(fsm: *const OtohaSessionFsm) -> bool {
    if fsm.is_null() {
        return false;
    }
    unsafe { (*fsm).inner.ascii_mode }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_set_ascii_mode(fsm: *mut OtohaSessionFsm, ascii_mode: bool) {
    if !fsm.is_null() {
        unsafe { (*fsm).inner.ascii_mode = ascii_mode };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_ascii_punct(fsm: *const OtohaSessionFsm) -> bool {
    if fsm.is_null() {
        return false;
    }
    unsafe { (*fsm).inner.ascii_punct }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_set_ascii_punct(fsm: *mut OtohaSessionFsm, ascii_punct: bool) {
    if !fsm.is_null() {
        unsafe { (*fsm).inner.ascii_punct = ascii_punct };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_switch_ascii_mode(
    fsm: *mut OtohaSessionFsm,
    new_ascii_mode: bool,
    commit_raw: bool,
) -> FsmOutcome {
    if fsm.is_null() {
        return FsmOutcome::default();
    }
    unsafe { (*fsm).inner.switch_ascii_mode(new_ascii_mode, commit_raw) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_toggle_ascii_punct(fsm: *mut OtohaSessionFsm) {
    if !fsm.is_null() {
        unsafe { (*fsm).inner.toggle_ascii_punct() };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_flush_en_turn_chars(fsm: *mut OtohaSessionFsm) -> u32 {
    if fsm.is_null() {
        return 0;
    }
    unsafe { (*fsm).inner.flush_en_turn_chars() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_set_selected_idx(fsm: *mut OtohaSessionFsm, idx: usize) {
    if !fsm.is_null() {
        unsafe { (*fsm).inner.set_selected_idx(idx) };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_on_forget_succeeded(fsm: *mut OtohaSessionFsm) {
    if !fsm.is_null() {
        unsafe { (*fsm).inner.on_forget_succeeded() };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_on_key(
    fsm: *mut OtohaSessionFsm,
    ev: FsmKeyEvent,
    cfg: *const FsmConfig,
) -> FsmOutcome {
    if fsm.is_null() {
        return FsmOutcome::default();
    }
    let default_cfg = FsmConfig::default();
    let c = if cfg.is_null() {
        &default_cfg
    } else {
        unsafe { &*cfg }
    };
    unsafe { (*fsm).inner.on_key(ev, c) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_select_candidate(
    fsm: *mut OtohaSessionFsm,
    global_index: usize,
    trailing_punct: *const c_char,
    trailing_len: usize,
    punct_auto_commit: bool,
) -> FsmOutcome {
    if fsm.is_null() {
        return FsmOutcome::default();
    }
    let trailing = unsafe { str_from_raw(trailing_punct, trailing_len) }.unwrap_or("");
    unsafe {
        (*fsm)
            .inner
            .select_candidate(global_index, trailing, punct_auto_commit)
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_prepare_compose(
    fsm: *mut OtohaSessionFsm,
    is_cycle_or_hint: bool,
    cfg: *const FsmConfig,
) -> OtohaFsmComposeReq {
    if fsm.is_null() {
        return OtohaFsmComposeReq::default();
    }
    let default_cfg = FsmConfig::default();
    let c = if cfg.is_null() {
        &default_cfg
    } else {
        unsafe { &*cfg }
    };
    let (cycle_index, allow_hint) = unsafe { (*fsm).inner.prepare_compose_request(is_cycle_or_hint, c) };
    OtohaFsmComposeReq {
        cycle_index,
        allow_hint,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_apply_compose_response(
    fsm: *mut OtohaSessionFsm,
    has_display_preedit: bool,
    display_preedit: *const c_char,
    display_preedit_len: usize,
    has_prev_syllable_cut: bool,
    prev_syllable_cut: usize,
    candidates: *const OtohaFsmCandidateInput,
    candidates_len: usize,
    sentence_count: usize,
    hint_eligible: bool,
    hint_delay_ms: i32,
    is_cycle_or_hint: bool,
    cfg: *const FsmConfig,
) -> bool {
    if fsm.is_null() {
        return false;
    }
    let default_cfg = FsmConfig::default();
    let c = if cfg.is_null() {
        &default_cfg
    } else {
        unsafe { &*cfg }
    };
    let disp = if has_display_preedit {
        unsafe { str_from_raw(display_preedit, display_preedit_len) }.map(ToOwned::to_owned)
    } else {
        None
    };
    let prev_cut = if has_prev_syllable_cut {
        Some(prev_syllable_cut)
    } else {
        None
    };
    let mut cands = Vec::new();
    if !candidates.is_null() && candidates_len > 0 {
        let count = candidates_len.min(1024);
        cands.reserve(count);
        let items = unsafe { slice::from_raw_parts(candidates, count) };
        for item in items {
            let text = String::from_utf8_lossy(unsafe { bytes_from_raw(item.text, item.text_len) })
                .into_owned();
            if text.is_empty() {
                continue;
            }
            cands.push(FsmCandidate {
                text,
                canonical_text: String::from_utf8_lossy(unsafe {
                    bytes_from_raw(item.canonical_text, item.canonical_text_len)
                })
                .into_owned(),
                comment: String::from_utf8_lossy(unsafe {
                    bytes_from_raw(item.comment, item.comment_len)
                })
                .into_owned(),
                preedit: String::from_utf8_lossy(unsafe {
                    bytes_from_raw(item.preedit, item.preedit_len)
                })
                .into_owned(),
                source: String::from_utf8_lossy(unsafe {
                    bytes_from_raw(item.source, item.source_len)
                })
                .into_owned(),
                start: item.start,
                end: item.end,
                underline_bytes: item.underline_bytes,
                learned_pinyin_key: String::from_utf8_lossy(unsafe {
                    bytes_from_raw(item.learned_pinyin_key, item.learned_pinyin_key_len)
                })
                .into_owned(),
                learned_word: String::from_utf8_lossy(unsafe {
                    bytes_from_raw(item.learned_word, item.learned_word_len)
                })
                .into_owned(),
            });
        }
    }
    unsafe {
        (*fsm).inner.apply_compose_response(
            disp,
            prev_cut,
            cands,
            sentence_count,
            hint_eligible,
            hint_delay_ms,
            is_cycle_or_hint,
            c,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_apply_readonly_notice(
    fsm: *mut OtohaSessionFsm,
    label: *const c_char,
    label_len: usize,
    comment: *const c_char,
    comment_len: usize,
) {
    if fsm.is_null() {
        return;
    }
    let lbl = String::from_utf8_lossy(unsafe { bytes_from_raw(label, label_len) }).into_owned();
    let cmt = String::from_utf8_lossy(unsafe { bytes_from_raw(comment, comment_len) }).into_owned();
    unsafe { (*fsm).inner.apply_readonly_notice(lbl, cmt) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_on_hint_timer_fired(fsm: *mut OtohaSessionFsm) -> bool {
    if fsm.is_null() {
        return false;
    }
    unsafe { (*fsm).inner.on_hint_timer_fired() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_state_summary(
    fsm: *const OtohaSessionFsm,
    out: *mut OtohaFsmStateSummary,
) -> bool {
    if fsm.is_null() || out.is_null() {
        return false;
    }
    let inner = unsafe { &(*fsm).inner };
    unsafe {
        *out = OtohaFsmStateSummary {
            is_composing: inner.is_composing(),
            readonly_notice: inner.readonly_notice(),
            ascii_mode: inner.ascii_mode,
            ascii_punct: inner.ascii_punct,
            seg_start: inner.seg_start(),
            cursor: inner.cursor(),
            selected_idx: inner.selected_idx(),
            page_size: inner.page_size(),
            sentence_count: inner.sentence_count(),
            cycle_index: inner.cycle_index(),
            hint_eligible: inner.hint_eligible(),
            hint_revealed: inner.hint_revealed(),
            hint_delay_ms: inner.hint_delay_ms(),
            keystrokes: inner.keystrokes(),
            backspaces: inner.backspaces(),
            tab_cycles: inner.tab_cycles(),
            saw_hint_shown: inner.saw_hint_shown(),
            last_abort_keystrokes: inner.last_abort_keystrokes(),
            last_abort_backspaces: inner.last_abort_backspaces(),
            candidates_len: inner.candidates().len(),
            confirmed_pieces_len: inner.confirmed_pieces().len(),
        };
    }
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_raw_view(fsm: *const OtohaSessionFsm) -> OtohaStrView {
    if fsm.is_null() {
        return OtohaStrView::default();
    }
    str_to_view(unsafe { (*fsm).inner.raw() })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_tail_view(fsm: *const OtohaSessionFsm) -> OtohaStrView {
    if fsm.is_null() {
        return OtohaStrView::default();
    }
    str_to_view(unsafe { (*fsm).inner.tail() })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_confirmed_view(fsm: *const OtohaSessionFsm) -> OtohaStrView {
    if fsm.is_null() {
        return OtohaStrView::default();
    }
    str_to_view(unsafe { (*fsm).inner.confirmed() })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_display_preedit_view(
    fsm: *const OtohaSessionFsm,
) -> OtohaStrView {
    if fsm.is_null() {
        return OtohaStrView::default();
    }
    str_to_view(unsafe { (*fsm).inner.display_preedit() })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_candidate_at(
    fsm: *const OtohaSessionFsm,
    idx: usize,
    out: *mut OtohaFsmCandidateView,
) -> bool {
    if fsm.is_null() || out.is_null() {
        return false;
    }
    let Some(c) = (unsafe { (*fsm).inner.candidates().get(idx) }) else {
        return false;
    };
    unsafe {
        *out = fill_cand_view(c);
    }
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_confirmed_piece_at(
    fsm: *const OtohaSessionFsm,
    idx: usize,
    out: *mut OtohaFsmPieceView,
) -> bool {
    if fsm.is_null() || out.is_null() {
        return false;
    }
    let Some(p) = (unsafe { (*fsm).inner.confirmed_pieces().get(idx) }) else {
        return false;
    };
    unsafe {
        *out = OtohaFsmPieceView {
            text: str_to_view(&p.text),
            canonical_text: str_to_view(&p.canonical_text),
            preedit: str_to_view(&p.preedit),
            source: str_to_view(&p.source),
            code_start: p.code_start,
            code_end: p.code_end,
            candidate_index: p.candidate_index,
        };
    }
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_last_commit(
    fsm: *const OtohaSessionFsm,
    out: *mut OtohaFsmCommitView,
) -> bool {
    if fsm.is_null() || out.is_null() {
        return false;
    }
    let rec = unsafe { (*fsm).inner.last_commit() };
    unsafe {
        *out = OtohaFsmCommitView {
            kind: rec.kind,
            body_text: str_to_view(&rec.body_text),
            commit_text: str_to_view(&rec.commit_text),
            canonical_text: str_to_view(&rec.canonical_text),
            trailing_punct: str_to_view(&rec.trailing_punct),
            primary_source: str_to_view(&rec.primary_source),
            has_candidate_index: rec.candidate_index.is_some(),
            candidate_index: rec.candidate_index.unwrap_or(0),
            was_top1: rec.was_top1,
            punct_auto_commit: rec.punct_auto_commit,
            pure_raw_ascii: rec.pure_raw_ascii,
            keystrokes: rec.keystrokes,
            backspaces: rec.backspaces,
            tab_cycles: rec.tab_cycles,
            saw_hint_shown: rec.saw_hint_shown,
            pieces_len: rec.pieces.len(),
            has_picked: rec.picked.is_some(),
        };
    }
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_last_commit_piece_at(
    fsm: *const OtohaSessionFsm,
    idx: usize,
    out: *mut OtohaFsmPieceView,
) -> bool {
    if fsm.is_null() || out.is_null() {
        return false;
    }
    let Some(p) = (unsafe { (*fsm).inner.last_commit().pieces.get(idx) }) else {
        return false;
    };
    unsafe {
        *out = OtohaFsmPieceView {
            text: str_to_view(&p.text),
            canonical_text: str_to_view(&p.canonical_text),
            preedit: str_to_view(&p.preedit),
            source: str_to_view(&p.source),
            code_start: p.code_start,
            code_end: p.code_end,
            candidate_index: p.candidate_index,
        };
    }
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn otoha_fsm_last_commit_picked(
    fsm: *const OtohaSessionFsm,
    out: *mut OtohaFsmCandidateView,
) -> bool {
    if fsm.is_null() || out.is_null() {
        return false;
    }
    let Some(c) = (unsafe { (*fsm).inner.last_commit().picked.as_ref() }) else {
        return false;
    };
    unsafe {
        *out = fill_cand_view(c);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    #[test]
    fn ffi_handles_null_and_roundtrips_core_functions() {
        unsafe {
            let mut q = OtohaQuoteState::default();
            let mut buf = [0 as c_char; 16];
            let n1 = otoha_map_cn_punctuation(b'"', &mut q, buf.as_mut_ptr(), buf.len());
            assert_eq!(slice::from_raw_parts(buf.as_ptr().cast::<u8>(), n1), "“".as_bytes());
            let n2 = otoha_map_cn_punctuation(b'"', &mut q, buf.as_mut_ptr(), buf.len());
            assert_eq!(slice::from_raw_parts(buf.as_ptr().cast::<u8>(), n2), "”".as_bytes());

            // 空指针防护不应崩溃
            assert_eq!(otoha_map_cn_punctuation(b'"', ptr::null_mut(), ptr::null_mut(), 0), 0);
            assert!(!otoha_is_protocol_colon_prefix(ptr::null(), 0));
            assert!(!otoha_app_id_matches(ptr::null(), 0, ptr::null(), 0));
            assert!(!otoha_en_turn_flush(ptr::null_mut()));

            let name_ptr = otoha_scheme_display_name(c"flypy".as_ptr(), 5);
            assert!(!name_ptr.is_null());
            assert_eq!(CStr::from_ptr(name_ptr).to_str().unwrap(), "小鹤双拼");
            assert!(otoha_scheme_display_name(c"unknown".as_ptr(), 7).is_null());

            assert_eq!(otoha_ipc_compose_timeout_ms(ptr::null(), 0), 5000);
            assert_eq!(otoha_ipc_config_timeout_ms(ptr::null(), 0), 2000);
            assert_eq!(otoha_ipc_compose_timeout_ms(c"0".as_ptr(), 1), 0);

            // 前文总结构体 FFI 往返与空指针安全验证
            let store = otoha_ctx_store_new();
            assert!(!store.is_null());
            let app = b"wechat";
            let text = "化学实验室做".as_bytes();
            otoha_ctx_store_on_commit(
                store,
                app.as_ptr().cast(),
                app.len(),
                1,
                text.as_ptr().cast(),
                text.len(),
                true,
                true,
                1000,
            );
            let mut out = [0 as c_char; 512];
            let n = otoha_ctx_store_begin_sentence(
                store,
                app.as_ptr().cast(),
                app.len(),
                1,
                false,
                ptr::null(),
                0,
                1200,
                out.as_mut_ptr(),
                out.len(),
            );
            assert_eq!(
                slice::from_raw_parts(out.as_ptr().cast::<u8>(), n),
                "化学实验室做".as_bytes()
            );
            otoha_ctx_store_clear_all(store);
            let n_after = otoha_ctx_store_get_frozen(
                store,
                app.as_ptr().cast(),
                app.len(),
                1,
                out.as_mut_ptr(),
                out.len(),
            );
            assert_eq!(n_after, 0);
            otoha_ctx_store_free(store);
            otoha_ctx_store_free(ptr::null_mut());
        }
    }

    #[test]
    fn copy_helpers_never_split_utf8_characters() {
        let mut out = [0 as c_char; 5];
        // "你好" 占 6 字节，容量 5（含 NUL 有效 4 字节）只能完整拷贝 "你"（3 字节）
        let n = unsafe { copy_to_out_buf("你好".as_bytes(), out.as_mut_ptr(), out.len()) };
        assert_eq!(n, 3);
        let s = unsafe { CStr::from_ptr(out.as_ptr()) }.to_str().unwrap();
        assert_eq!(s, "你");

        let mut arr = [0 as c_char; 5];
        let n2 = copy_str_into_c_array("你好", &mut arr);
        assert_eq!(n2, 3);
        let s2 = unsafe { CStr::from_ptr(arr.as_ptr()) }.to_str().unwrap();
        assert_eq!(s2, "你");
    }

    #[test]
    fn fsm_ffi_roundtrip_and_null_guards() {
        unsafe {
            assert!(!otoha_fsm_clear_session(ptr::null_mut()));
            assert!(!otoha_fsm_ascii_mode(ptr::null()));
            assert_eq!(otoha_fsm_raw_view(ptr::null()).len, 0);

            let fsm = otoha_fsm_new();
            assert!(!fsm.is_null());
            let cfg = FsmConfig::default();

            let o1 = otoha_fsm_on_key(fsm, FsmKeyEvent::ascii(b'n', 0), &cfg);
            assert!(o1.consumed && o1.need_compose);
            let o2 = otoha_fsm_on_key(fsm, FsmKeyEvent::ascii(b'i', 0), &cfg);
            assert!(o2.consumed && o2.need_compose);

            let raw_v = otoha_fsm_raw_view(fsm);
            assert_eq!(
                slice::from_raw_parts(raw_v.ptr.cast::<u8>(), raw_v.len),
                b"ni"
            );

            let text = "你";
            let src = "otoha";
            let disp = "ni";
            let cand_in = OtohaFsmCandidateInput {
                text: text.as_ptr().cast(),
                text_len: text.len(),
                canonical_text: ptr::null(),
                canonical_text_len: 0,
                comment: ptr::null(),
                comment_len: 0,
                preedit: disp.as_ptr().cast(),
                preedit_len: disp.len(),
                source: src.as_ptr().cast(),
                source_len: src.len(),
                start: 0,
                end: 2,
                underline_bytes: text.len(),
                learned_pinyin_key: ptr::null(),
                learned_pinyin_key_len: 0,
                learned_word: ptr::null(),
                learned_word_len: 0,
            };
            let sched = otoha_fsm_apply_compose_response(
                fsm,
                true,
                disp.as_ptr().cast(),
                disp.len(),
                false,
                0,
                &cand_in,
                1,
                1,
                false,
                400,
                false,
                &cfg,
            );
            assert!(!sched);

            let sp = otoha_fsm_on_key(
                fsm,
                FsmKeyEvent::new(crate::session_fsm::FsmKeyCode::Space, 0, 0, 0),
                &cfg,
            );
            assert!(sp.consumed && sp.commit_kind == FsmCommitKind::Candidate);

            let mut cv = OtohaFsmCommitView::default();
            assert!(otoha_fsm_last_commit(fsm, &mut cv));
            assert_eq!(
                slice::from_raw_parts(cv.commit_text.ptr.cast::<u8>(), cv.commit_text.len),
                "你".as_bytes()
            );
            assert!(cv.was_top1);

            // candidates == NULL 且传入异常大长度时不应预分配或崩溃
            assert!(!otoha_fsm_apply_compose_response(
                fsm,
                false,
                ptr::null(),
                0,
                false,
                0,
                ptr::null(),
                usize::MAX,
                0,
                false,
                400,
                false,
                &cfg,
            ));

            otoha_fsm_free(fsm);
            otoha_fsm_free(ptr::null_mut());
        }
    }

    #[test]
    fn ffi_begin_sentence_invalid_utf8_host_ctx_does_not_false_archive() {
        let store = otoha_ctx_store_new();
        assert!(!store.is_null());
        unsafe {
            let app = "firefox";
            let text = "今天天气真好";
            otoha_ctx_store_on_commit(
                store,
                app.as_ptr().cast(),
                app.len(),
                1,
                text.as_ptr().cast(),
                text.len(),
                true,
                true,
                1000,
            );
            // 构造带尾部截断非法 UTF-8 字节的非空宿主周围文本
            let mut corrupted_host = "今天天气真好".as_bytes().to_vec();
            corrupted_host.push(0xE4);

            let mut out = [0 as c_char; 256];
            let n = otoha_ctx_store_begin_sentence(
                store,
                app.as_ptr().cast(),
                app.len(),
                1,
                true,
                corrupted_host.as_ptr().cast(),
                corrupted_host.len(),
                1100,
                out.as_mut_ptr(),
                out.len(),
            );
            let snap = std::str::from_utf8(slice::from_raw_parts(out.as_ptr().cast::<u8>(), n))
                .unwrap();
            assert!(
                snap.contains("今天天气真好"),
                "含非法 UTF-8 字节的非空宿主文本不应误判为空框清空草稿，实际={snap:?}"
            );
            otoha_ctx_store_free(store);
        }
    }
}
