//! `otohactl` 可执行文件入口：同步解析参数、经 Unix Socket 派发控制命令并映射标准退出码。
//!
//! 许可证：GPL-3.0-or-later

use clap::Parser;
use otoha_ctl::cli::{Cli, emit_error, run_cli};
use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(unix)]
    unsafe {
        libc::umask(0o077);
        let lim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        libc::setrlimit(libc::RLIMIT_CORE, &lim);
    }

    let cli = Cli::parse();
    let mode = cli.output_mode();
    match run_cli(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            emit_error(mode, &err);
            ExitCode::from(err.code.exit_code() as u8)
        }
    }
}
