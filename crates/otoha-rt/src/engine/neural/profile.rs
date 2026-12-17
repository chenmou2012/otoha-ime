//! 神经推理算子级微秒剖面统计（默认关闭，关闭态仅单次原子布尔判断，零分配零开销）。
//!
//! 仅由基准工具（`benchmark --breakdown`）显式开启，用于量化各阶段与各算子真实耗时占比。
//!
//! 许可证：GPL-3.0-or-later

use serde::Serialize;
use std::{
    cell::RefCell,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

static PROFILE_ENABLED: AtomicBool = AtomicBool::new(false);

/// 单线程推理分桶耗时统计（单位：纳秒）。
#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct NeuralProfileSnapshot {
    pub context_enc_ns: u64,
    pub enc_total_ns: u64,
    pub enc_qlinear_ns: u64,
    pub enc_sdpa_ns: u64,
    pub enc_conv_ns: u64,
    pub enc_engram_ns: u64,
    pub enc_ctx_inj_ns: u64,
    pub dec_total_ns: u64,
    pub dec_qlinear_ns: u64,
    pub dec_sdpa_ns: u64,
    pub dec_engram_ns: u64,
    pub dec_ctx_inj_ns: u64,
    pub dec_reorder_ns: u64,
    pub lm_head_ns: u64,
    pub beam_select_ns: u64,
}

#[derive(Debug, Clone, Copy)]
pub enum ProfileBucket {
    ContextEnc,
    EncTotal,
    EncQLinear,
    EncSdpa,
    EncConv,
    EncEngram,
    EncCtxInj,
    DecTotal,
    DecQLinear,
    DecSdpa,
    DecEngram,
    DecCtxInj,
    DecReorder,
    LmHead,
    BeamSelect,
}

thread_local! {
    static TLS_PROFILE: RefCell<NeuralProfileSnapshot> = RefCell::new(NeuralProfileSnapshot::default());
}

/// 启用或关闭算子级剖面计时。
pub fn set_enabled(enabled: bool) {
    PROFILE_ENABLED.store(enabled, Ordering::Relaxed);
}

#[inline(always)]
pub fn is_enabled() -> bool {
    PROFILE_ENABLED.load(Ordering::Relaxed)
}

/// 清零当前线程的剖面计数。
pub fn reset() {
    TLS_PROFILE.with(|cell| {
        *cell.borrow_mut() = NeuralProfileSnapshot::default();
    });
}

/// 读取当前线程累计的剖面快照。
pub fn snapshot() -> NeuralProfileSnapshot {
    TLS_PROFILE.with(|cell| *cell.borrow())
}

#[inline(always)]
pub fn start_timer() -> Option<Instant> {
    if is_enabled() {
        Some(Instant::now())
    } else {
        None
    }
}

#[inline(always)]
pub fn record(bucket: ProfileBucket, start: Option<Instant>) {
    if let Some(t0) = start {
        let elapsed = t0.elapsed().as_nanos() as u64;
        TLS_PROFILE.with(|cell| {
            let mut s = cell.borrow_mut();
            match bucket {
                ProfileBucket::ContextEnc => s.context_enc_ns += elapsed,
                ProfileBucket::EncTotal => s.enc_total_ns += elapsed,
                ProfileBucket::EncQLinear => s.enc_qlinear_ns += elapsed,
                ProfileBucket::EncSdpa => s.enc_sdpa_ns += elapsed,
                ProfileBucket::EncConv => s.enc_conv_ns += elapsed,
                ProfileBucket::EncEngram => s.enc_engram_ns += elapsed,
                ProfileBucket::EncCtxInj => s.enc_ctx_inj_ns += elapsed,
                ProfileBucket::DecTotal => s.dec_total_ns += elapsed,
                ProfileBucket::DecQLinear => s.dec_qlinear_ns += elapsed,
                ProfileBucket::DecSdpa => s.dec_sdpa_ns += elapsed,
                ProfileBucket::DecEngram => s.dec_engram_ns += elapsed,
                ProfileBucket::DecCtxInj => s.dec_ctx_inj_ns += elapsed,
                ProfileBucket::DecReorder => s.dec_reorder_ns += elapsed,
                ProfileBucket::LmHead => s.lm_head_ns += elapsed,
                ProfileBucket::BeamSelect => s.beam_select_ns += elapsed,
            }
        });
    }
}
