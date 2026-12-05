//! 计入系统休眠时间的跨平台时钟与内存防换出辅助（零第三方依赖）。
//!
//! 许可证：GPL-3.0-or-later

#[cfg(not(target_os = "windows"))]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{Ordering, compiler_fence};

/// 使用易失写入加编译器屏障物理清零字节切片，防止编译器优化抹除擦除操作。
#[inline]
pub fn volatile_zero_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: `b` 指向合法可写内存，单字节易失写入无对齐隐患。
        unsafe {
            std::ptr::write_volatile(b, 0);
        }
    }
    compiler_fence(Ordering::SeqCst);
}

/// 返回计入系统休眠时间的单调毫秒时间戳：
/// - Linux：`CLOCK_BOOTTIME`（合盖休眠期间照常递增，防止隔夜上下文残留）；
/// - Windows：`GetTickCount64`（覆盖挂起时长）；
/// - macOS 及其他平台：`SystemTime` 配合原子高水位防回拨保护。
pub fn sleep_aware_now_ms() -> u64 {
    #[cfg(target_os = "linux")]
    {
        #[repr(C)]
        struct Timespec {
            tv_sec: i64,
            tv_nsec: i64,
        }
        // Linux ABI：`CLOCK_BOOTTIME = 7`
        const CLOCK_BOOTTIME: i32 = 7;
        unsafe extern "C" {
            fn clock_gettime(clk_id: i32, tp: *mut Timespec) -> i32;
        }
        let mut ts = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let rc = unsafe { clock_gettime(CLOCK_BOOTTIME, &mut ts) };
        if rc == 0 && ts.tv_sec >= 0 && ts.tv_nsec >= 0 {
            return (ts.tv_sec as u64)
                .saturating_mul(1000)
                .saturating_add((ts.tv_nsec as u64) / 1_000_000);
        }
        fallback_system_time_ms()
    }

    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetTickCount64() -> u64;
        }
        unsafe { GetTickCount64() }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        fallback_system_time_ms()
    }
}

#[cfg(not(target_os = "windows"))]
fn fallback_system_time_ms() -> u64 {
    static LAST_MS: AtomicU64 = AtomicU64::new(0);
    let raw = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let mut prev = LAST_MS.load(Ordering::Relaxed);
    loop {
        let next = raw.max(prev);
        match LAST_MS.compare_exchange_weak(prev, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(cur) => prev = cur,
        }
    }
}

/// 尽力对纯文本前文缓存 slab 施加物理内存锁定（防换出到 Swap / 分页文件，失败时静默忽略）。
pub fn try_lock_memory(ptr: *const u8, len: usize) -> bool {
    if ptr.is_null() || len == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn mlock(addr: *const core::ffi::c_void, len: usize) -> i32;
        }
        unsafe { mlock(ptr.cast(), len) == 0 }
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn VirtualLock(addr: *const core::ffi::c_void, size: usize) -> i32;
        }
        unsafe { VirtualLock(ptr.cast(), len) != 0 }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (ptr, len);
        false
    }
}

/// 释放此前施加的物理内存锁定（在 `Drop` 物理擦除之后调用）。
pub fn try_unlock_memory(ptr: *const u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn munlock(addr: *const core::ffi::c_void, len: usize) -> i32;
        }
        unsafe {
            let _ = munlock(ptr.cast(), len);
        }
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn VirtualUnlock(addr: *const core::ffi::c_void, size: usize) -> i32;
        }
        unsafe {
            let _ = VirtualUnlock(ptr.cast(), len);
        }
    }
}
