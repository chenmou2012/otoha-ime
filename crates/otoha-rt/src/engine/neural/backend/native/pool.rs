//! 面向低延迟端侧推理的混合「自旋-休眠」用户态多核线程池。
//!
//! 设计要点：
//! - 静默与打字间隙：工作线程阻塞于操作系统条件变量（`Condvar::wait`），CPU 占用为 0%；
//! - 单次推理突发窗（`begin_burst` .. `end_burst`）：每句仅唤醒一次，算子间全程通过
//!   64 字节缓存行隔离的原子版本号（`epoch`/`done`）完成无锁分叉-汇合，无堆分配、无系统调用；
//! - 突发窗结束后保留 `300 µs` 尾窗承接连续推理，超时立即退回深度休眠；
//! - 默认线程数为 `min(4, max(1, 逻辑核数 / 2))`，可通过 `OTOHA_NATIVE_THREADS` 覆盖，
//!   为 `1` 时不创建任何后台线程。
//!
//! 许可证：GPL-3.0-or-later

use std::{
    cell::UnsafeCell,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// 退出推理突发窗后继续自旋等待后续任务的尾窗时长（微秒）。
const IDLE_SPIN_TAIL_US: u64 = 300;

/// 触发多核并行的最小乘加工作量门槛（约对应 `M=3, 256x256`）。
pub(super) const PARALLEL_MIN_OPS: usize = 196_608;

/// 解析原生后端生效线程数（优先 `OTOHA_NATIVE_THREADS`，缺省 `min(4, max(1, 逻辑核数 / 2))`）。
pub(super) fn resolve_native_threads() -> usize {
    if let Ok(raw) = std::env::var("OTOHA_NATIVE_THREADS")
        && let Ok(parsed) = raw.trim().parse::<usize>()
        && parsed >= 1
    {
        return parsed.clamp(1, 8);
    }
    let logical = thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1);
    (logical / 2).clamp(1, 4)
}

#[repr(align(64))]
struct CacheAlignedUsize(AtomicUsize);

#[derive(Clone, Copy)]
struct JobSlot {
    func: fn(*const (), usize, usize),
    data: *const (),
}

// 仅在主线程发布 epoch(Release) 至所有工作线程汇合 done(Acquire) 期间只读访问，
// 指向的栈上闭包由主线程在 dispatch 返回前保持存活。
unsafe impl Send for JobSlot {}
unsafe impl Sync for JobSlot {}

struct PoolShared {
    n_threads: usize,
    /// 缓存行 1：仅主线程写、工作线程只读的任务发布区。
    epoch: CacheAlignedUsize,
    job: UnsafeCell<Option<JobSlot>>,
    in_flight: AtomicBool,
    burst_active: AtomicBool,
    stop: AtomicBool,
    /// 缓存行 2：工作线程汇合计数与异常标志。
    done: CacheAlignedUsize,
    panic_flag: AtomicBool,
    /// 冷路径休眠与唤醒同步原语（热循环内不加锁）。
    park_lock: Mutex<()>,
    park_cv: Condvar,
}

unsafe impl Sync for PoolShared {}

/// 面向原生后端的持久化混合自旋-休眠多核池。
pub(super) struct HybridSpinPool {
    shared: Arc<PoolShared>,
    workers: Vec<JoinHandle<()>>,
}

impl HybridSpinPool {
    /// 按指定线程数构建多核池（`n_threads <= 1` 时零后台线程）。
    pub(super) fn new(n_threads: usize) -> Self {
        let n_threads = n_threads.clamp(1, 8);
        let shared = Arc::new(PoolShared {
            n_threads,
            epoch: CacheAlignedUsize(AtomicUsize::new(0)),
            job: UnsafeCell::new(None),
            in_flight: AtomicBool::new(false),
            burst_active: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            done: CacheAlignedUsize(AtomicUsize::new(0)),
            panic_flag: AtomicBool::new(false),
            park_lock: Mutex::new(()),
            park_cv: Condvar::new(),
        });

        let mut workers = Vec::with_capacity(n_threads.saturating_sub(1));
        for tid in 1..n_threads {
            let s = Arc::clone(&shared);
            let handle = thread::Builder::new()
                .name(format!("otoha-spin-{tid}"))
                .spawn(move || worker_loop(s, tid))
                .expect("创建原生推理工作线程失败");
            workers.push(handle);
        }

        Self { shared, workers }
    }

    /// 按环境与 CPU 核数策略创建默认多核池。
    pub(super) fn from_env_or_default() -> Self {
        Self::new(resolve_native_threads())
    }

    /// 当前池包含主线程在内的总执行线程数。
    #[inline]
    pub(super) fn num_threads(&self) -> usize {
        self.shared.n_threads
    }

    /// 进入单次整句推理突发窗：一次性唤醒全部休眠工作线程。
    pub(super) fn begin_burst(&self) {
        if self.shared.n_threads <= 1 {
            return;
        }
        let _guard = self.shared.park_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.shared.burst_active.store(true, Ordering::Release);
        self.shared.park_cv.notify_all();
    }

    /// 离开单次整句推理突发窗：工作线程将在 `300 µs` 尾窗后自动退回深度休眠。
    pub(super) fn end_burst(&self) {
        if self.shared.n_threads <= 1 {
            return;
        }
        self.shared.burst_active.store(false, Ordering::Release);
    }

    /// 同步在所有 `n_threads` 线程上执行闭包 `f(tid, n_threads)`（零堆分配）。
    pub(super) fn run_all<F>(&self, f: F)
    where
        F: Fn(usize, usize) + Sync,
    {
        let nt = self.shared.n_threads;
        if nt <= 1 {
            f(0, 1);
            return;
        }

        fn trampoline<F: Fn(usize, usize) + Sync>(ptr: *const (), tid: usize, nt: usize) {
            let func = unsafe { &*(ptr as *const F) };
            func(tid, nt);
        }

        let slot = JobSlot {
            func: trampoline::<F>,
            data: (&f as *const F).cast::<()>(),
        };

        // 防止误用共享引用并发重入 `run_all` 触发任务槽数据竞争。
        struct InFlightGuard<'a>(&'a AtomicBool);
        impl Drop for InFlightGuard<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        assert!(
            self.shared
                .in_flight
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok(),
            "HybridSpinPool::run_all 不允许并发重入"
        );
        let _in_flight_guard = InFlightGuard(&self.shared.in_flight);

        // 主线程此时独占写入 job 与 done，随后通过 epoch(Release) 对所有工作线程可见。
        unsafe {
            *self.shared.job.get() = Some(slot);
        }
        self.shared.done.0.store(0, Ordering::Relaxed);
        self.shared.panic_flag.store(false, Ordering::Relaxed);

        let was_burst = self.shared.burst_active.load(Ordering::Acquire);
        if !was_burst {
            // 兜底保护：若调用方未显式开启突发窗，在锁内递增 epoch 并唤醒，杜绝 lost-wakeup。
            let _guard = self.shared.park_lock.lock().unwrap_or_else(|e| e.into_inner());
            self.shared.epoch.0.fetch_add(1, Ordering::Release);
            self.shared.park_cv.notify_all();
        } else {
            self.shared.epoch.0.fetch_add(1, Ordering::Release);
        }

        // 主线程亲自执行 tid = 0 分片，同时捕获异常确保先完成汇合再传播。
        let main_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            f(0, nt);
        }));

        while self.shared.done.0.load(Ordering::Acquire) < nt - 1 {
            std::hint::spin_loop();
        }

        unsafe {
            *self.shared.job.get() = None;
        }

        if let Err(payload) = main_res {
            std::panic::resume_unwind(payload);
        }
        assert!(
            !self.shared.panic_flag.load(Ordering::Acquire),
            "原生推理工作线程发生异常中止"
        );
    }

    /// 根据乘加工作量与可用分片数决定走并发还是主线程直通。
    #[inline]
    pub(super) fn should_parallelize(&self, work_ops: usize, shards: usize) -> bool {
        self.shared.n_threads > 1 && shards >= 2 && work_ops >= PARALLEL_MIN_OPS
    }
}

impl Drop for HybridSpinPool {
    fn drop(&mut self) {
        if self.workers.is_empty() {
            return;
        }
        {
            let _guard = self.shared.park_lock.lock().unwrap_or_else(|e| e.into_inner());
            self.shared.stop.store(true, Ordering::Release);
            self.shared.burst_active.store(false, Ordering::Release);
            self.shared.park_cv.notify_all();
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

fn worker_loop(shared: Arc<PoolShared>, tid: usize) {
    let mut seen_epoch = 0usize;
    let tail_dur = Duration::from_micros(IDLE_SPIN_TAIL_US);

    loop {
        let mut idle_since: Option<Instant> = None;
        let mut got_work = false;

        loop {
            if shared.stop.load(Ordering::Acquire) {
                return;
            }
            let cur = shared.epoch.0.load(Ordering::Acquire);
            if cur != seen_epoch {
                seen_epoch = cur;
                got_work = true;
                break;
            }
            if shared.burst_active.load(Ordering::Acquire) {
                idle_since = None;
                std::hint::spin_loop();
            } else {
                let start = *idle_since.get_or_insert_with(Instant::now);
                if start.elapsed() >= tail_dur {
                    break;
                }
                std::hint::spin_loop();
            }
        }

        if !got_work {
            let mut guard = shared.park_lock.lock().unwrap_or_else(|e| e.into_inner());
            while !shared.stop.load(Ordering::Acquire)
                && !shared.burst_active.load(Ordering::Acquire)
                && shared.epoch.0.load(Ordering::Acquire) == seen_epoch
            {
                guard = shared.park_cv.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
            continue;
        }

        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let slot = unsafe { (*shared.job.get()).expect("工作线程读取空任务槽") };
            (slot.func)(slot.data, tid, shared.n_threads);
        }));
        if res.is_err() {
            shared.panic_flag.store(true, Ordering::Release);
        }
        shared.done.0.fetch_add(1, Ordering::Release);
    }
}

/// 跨线程互斥列区间写入封装（每线程仅写入互不重叠的 `[col_start, col_end)` 列段）。
#[derive(Clone, Copy)]
pub(super) struct DisjointOutCols {
    ptr: *mut f32,
    rows: usize,
    stride: usize,
}

unsafe impl Send for DisjointOutCols {}
unsafe impl Sync for DisjointOutCols {}

impl DisjointOutCols {
    /// 构造并校验输出切片长度覆盖 `rows * stride`。
    #[inline]
    pub(super) fn new(out: &mut [f32], rows: usize, stride: usize) -> Self {
        assert!(
            out.len() >= rows * stride,
            "并行输出缓冲长度不足：{} < {}",
            out.len(),
            rows * stride
        );
        Self {
            ptr: out.as_mut_ptr(),
            rows,
            stride,
        }
    }

    /// 借用第 `row` 行的 `[col_start..col_end)` 互斥列切片。
    ///
    /// # Safety
    /// 调用方必须保证同一时刻不同线程访问的 `[col_start, col_end)` 区间两两不相交。
    #[inline]
    #[allow(clippy::mut_from_ref)]
    pub(super) unsafe fn row_cols_mut(
        &self,
        row: usize,
        col_start: usize,
        col_end: usize,
    ) -> &mut [f32] {
        debug_assert!(row < self.rows && col_start <= col_end && col_end <= self.stride);
        unsafe {
            std::slice::from_raw_parts_mut(
                self.ptr.add(row * self.stride + col_start),
                col_end - col_start,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    #[test]
    fn spin_pool_single_and_multi_thread_burst_idle_cycles() {
        for nt in [1usize, 2, 4] {
            let pool = HybridSpinPool::new(nt);
            assert_eq!(pool.num_threads(), nt);
            let sum = AtomicU64::new(0);

            // 多轮突发窗 -> 空闲休眠 -> 再次唤醒，验证无 lost-wakeup 与零死锁。
            for round in 0..5usize {
                pool.begin_burst();
                for iter in 0..20usize {
                    let mut out = vec![0.0f32; 3 * 64];
                    let cols = DisjointOutCols::new(&mut out, 3, 64);
                    pool.run_all(|tid, n| {
                        let chunk = 64usize.div_ceil(n);
                        let s = (tid * chunk).min(64);
                        let e = ((tid + 1) * chunk).min(64);
                        if s < e {
                            for r in 0..3 {
                                let sl = unsafe { cols.row_cols_mut(r, s, e) };
                                for (i, v) in sl.iter_mut().enumerate() {
                                    *v = (r * 100 + s + i + iter + round) as f32;
                                }
                            }
                        }
                        sum.fetch_add(1, Ordering::Relaxed);
                    });
                    for r in 0..3 {
                        for c in 0..64 {
                            assert_eq!(out[r * 64 + c], (r * 100 + c + iter + round) as f32);
                        }
                    }
                }
                pool.end_burst();
                // 超过 300 µs 尾窗，强制工作线程落入 Condvar::wait 后再由下一轮唤醒。
                if round < 2 {
                    thread::sleep(Duration::from_millis(2));
                }
            }
            assert_eq!(sum.load(Ordering::Relaxed), (5 * 20 * nt) as u64);

            // 未显式 begin_burst 时直接 run_all 也应可靠唤醒并完成。
            thread::sleep(Duration::from_millis(2));
            let ping = AtomicUsize::new(0);
            pool.run_all(|_, _| {
                ping.fetch_add(1, Ordering::Relaxed);
            });
            assert_eq!(ping.load(Ordering::Relaxed), nt);
        }
    }
}
