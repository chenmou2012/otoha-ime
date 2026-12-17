//! OtohaRuntime 进程入口：仅负责操作系统级安全硬化，随后转交 CLI 分发层。
//!
//! 许可证：GPL-3.0-or-later

use anyhow::Result;

fn main() -> Result<()> {
    #[cfg(unix)]
    unsafe {
        libc::umask(0o077);
        let lim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        libc::setrlimit(libc::RLIMIT_CORE, &lim);
    }

    otoha_runtime::cli::run()
}
