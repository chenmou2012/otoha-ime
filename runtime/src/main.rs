//! OtohaRuntime 进程入口：仅负责操作系统级安全硬化与调度优先级设置，随后转交 CLI 分发层。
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

    #[cfg(target_os = "macos")]
    unsafe {
        // 提升输入法后端线程服务质量，避免在电池或后台状态下被 macOS 调度至低能效核心。
        let _ = libc::pthread_set_qos_class_self_np(
            libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE,
            0,
        );
    }

    #[cfg(windows)]
    unsafe {
        // 提升输入法后端进程调度优先级，避免被系统后台节能策略降频或调度至低能效核心。
        use windows_sys::Win32::System::Threading::{
            ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass,
        };
        let _ = SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
    }

    otoha_runtime::cli::run()
}
