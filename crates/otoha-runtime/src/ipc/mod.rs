//! 服务端本地 Unix Domain Socket 监听与并发连接上限控制。
//!
//! 许可证：GPL-3.0-or-later

#[cfg(unix)]
mod unix;

use crate::daemon::state::RuntimeState;
use anyhow::Result;
#[cfg(unix)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{sync::Arc, thread};

/// 守护进程允许同时保持的最大本地客户端连接数，防止异常客户端泄漏线程。
pub const MAX_CONCURRENT_CLIENTS: usize = 64;

/// 基于原子计数的连接配额 RAII 守卫，连接线程退出时自动归还配额。
#[cfg(unix)]
pub(crate) struct ConnectionPermit {
    counter: Arc<AtomicUsize>,
}

#[cfg(unix)]
impl ConnectionPermit {
    pub(crate) fn try_acquire(counter: &Arc<AtomicUsize>) -> Option<Self> {
        let mut cur = counter.load(Ordering::Relaxed);
        loop {
            if cur >= MAX_CONCURRENT_CLIENTS {
                return None;
            }
            match counter.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    return Some(Self {
                        counter: counter.clone(),
                    });
                }
                Err(actual) => cur = actual,
            }
        }
    }
}

#[cfg(unix)]
impl Drop for ConnectionPermit {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 启动服务端本地 Unix Domain Socket 监听循环。
pub fn run_server(endpoint: &str, shared: Arc<RuntimeState>) -> Result<()> {
    #[cfg(unix)]
    {
        unix::run_server(endpoint, shared)
    }
    #[cfg(not(unix))]
    {
        let _ = (endpoint, shared);
        anyhow::bail!("Otoha v0.5+ 仅官方支持 Linux Unix Domain Socket 守护进程")
    }
}

/// 触发本地端点唤醒连接，使阻塞接收循环立即感知停机标志。
pub fn wake_server_endpoint(endpoint: String) {
    thread::spawn(move || {
        #[cfg(unix)]
        {
            let _ = std::os::unix::net::UnixStream::connect(&endpoint);
        }
        #[cfg(not(unix))]
        let _ = endpoint;
    });
}
