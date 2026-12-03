//! `otohactl` 可执行文件入口：统一解析参数、分发异步控制面任务并映射标准退出码。
//!
//! 许可证：GPL-3.0-or-later

use clap::Parser;
use otoha_ctl::cli::{Cli, emit_error, run_cli};
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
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
