//! 命令行子命令入口与参数分发层。
//!
//! 对外聚焦核心引擎原语（`serve` / `infer` / `check` / `import` / `shutdown`）；
//! 日常管理、模型下载切换、诊断与更新请使用 `otohactl`。原 `rpc.rs` 中的调试子命令作为隐藏兼容入口保留。
//!
//! 许可证：GPL-3.0-or-later

mod check;
mod import;
mod infer;
mod rpc;

use crate::{daemon, transport};
use anyhow::{Result, ensure};
use std::path::PathBuf;

const USAGE: &str =
    "用法: otoha-runtime serve|infer|check|import|shutdown ...（日常管理与更新请使用 otohactl）";

/// 解析进程命令行参数并分发至对应子命令。
pub fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    ensure!(args.len() >= 2, "{USAGE}");

    if rpc::try_dispatch(&args)? {
        return Ok(());
    }

    ensure!(args.len() >= 3, "缺少 MODEL_DIR / MODEL.omp 或 --auto 参数");
    match args[1].as_str() {
        "check" => check::run(&PathBuf::from(&args[2])),
        "import" => import::run(&PathBuf::from(&args[2]), args.get(3).map(String::as_str)),
        "unpack-omp" => {
            ensure!(
                args.len() == 4,
                "用法: otoha-runtime unpack-omp <MODEL.omp> <DEST_DIR>"
            );
            import::run_unpack_omp(&PathBuf::from(&args[2]), &PathBuf::from(&args[3]))
        }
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
        _ => anyhow::bail!("未知子命令 `{}`；{USAGE}", args[1]),
    }
}
