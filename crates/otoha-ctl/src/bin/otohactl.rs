//! `otohactl` 可执行文件入口：统一解析参数、分发异步控制面任务并映射标准退出码。
//!
//! 许可证：GPL-3.0-or-later

use clap::Parser;
use otoha_ctl::cli::{Cli, emit_error, run_cli};
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    #[cfg(unix)]
    unsafe {
        // 收紧新文件默认权限并关闭 core dump，防止离线写库或异常退出暴露私有输入数据
        libc::umask(0o077);
        let lim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        libc::setrlimit(libc::RLIMIT_CORE, &lim);
    }

    let cli = Cli::parse();
    let mode = cli.output_mode();
    match run_cli(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            emit_error(mode, &err);
            ExitCode::from(err.code.exit_code() as u8)
        }
    }
}
