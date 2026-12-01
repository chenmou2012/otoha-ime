//! 命令行子命令入口与参数分发层。
//!
//! 许可证：GPL-3.0-or-later

mod check;
mod import;
mod infer;
mod rpc;

use crate::{daemon, transport};
use anyhow::{Result, ensure};
use std::path::PathBuf;

/// 解析进程命令行参数并分发至对应子命令。
pub fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    ensure!(
        args.len() >= 2,
        "用法: otoha-runtime status|config|models|schemes|stats|diagnostics|compose|shutdown|switch-model|import|check|infer|serve ..."
    );

    if rpc::try_dispatch(&args)? {
        return Ok(());
    }

    ensure!(args.len() >= 3, "缺少 MODEL_DIR / MODEL.omp 或 --auto 参数");
    match args[1].as_str() {
        "check" => check::run(&PathBuf::from(&args[2])),
        "import" => import::run(&PathBuf::from(&args[2]), args.get(3).map(String::as_str)),
        "infer" => infer::run(&PathBuf::from(&args[2])),
        "serve" => {
            ensure!(
                args.len() == 3 || args.len() == 4,
                "用法: otoha-runtime serve (--auto | MODEL_DIR | MODEL.omp) [ENDPOINT]"
            );
            let endpoint = args
                .get(3)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            daemon::serve(&args[2], endpoint)
        }
        _ => anyhow::bail!(
            "未知子命令 `{}`；用法: otoha-runtime status|config|models|schemes|stats|diagnostics|compose|shutdown|switch-model|import|check|infer|serve ...",
            args[1]
        ),
    }
}
