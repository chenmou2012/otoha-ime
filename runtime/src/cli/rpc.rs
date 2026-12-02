//! 轻量 CLI 客户端 RPC 子命令（与运行中的本地守护进程通信）。
//!
//! 许可证：GPL-3.0-or-later

use crate::{protocol::VERSION, transport};
use anyhow::{Result, ensure};
use serde_json::json;
use std::time::Duration;

/// 若 `args[1]` 为守护进程客户端 RPC 子命令则执行并返回 `Ok(true)`，否则返回 `Ok(false)`。
pub(super) fn try_dispatch(args: &[String]) -> Result<bool> {
    match args[1].as_str() {
        "status" => {
            let ep = args
                .get(2)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let res =
                transport::client_roundtrip(&ep, &json!({"type":"status"}), Duration::from_secs(2))?;
            println!("{res}");
            Ok(true)
        }
        "config" => {
            let ep = args
                .get(2)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let res = transport::client_roundtrip(
                &ep,
                &json!({"type":"get_config"}),
                Duration::from_secs(2),
            )?;
            println!("{res}");
            Ok(true)
        }
        "models" => {
            let ep = args
                .get(2)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let res = transport::client_roundtrip(
                &ep,
                &json!({"type":"list_models"}),
                Duration::from_secs(2),
            )?;
            println!("{res}");
            Ok(true)
        }
        "schemes" => {
            let ep = args
                .get(2)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let res = transport::client_roundtrip(
                &ep,
                &json!({"type":"list_schemes"}),
                Duration::from_secs(2),
            )?;
            println!("{res}");
            Ok(true)
        }
        "diagnostics" => {
            let ep = args
                .get(2)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let res = transport::client_roundtrip(
                &ep,
                &json!({"type":"diagnostics"}),
                Duration::from_secs(2),
            )?;
            println!("{res}");
            Ok(true)
        }
        "shutdown" => {
            let ep = args
                .get(2)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let res = transport::client_roundtrip(
                &ep,
                &json!({"type":"shutdown"}),
                Duration::from_secs(3),
            )?;
            println!("{res}");
            Ok(true)
        }
        "compose" => {
            ensure!(args.len() >= 3, "用法: otoha-runtime compose RAW [ENDPOINT]");
            let raw = &args[2];
            let ep = args
                .get(3)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let res = transport::client_roundtrip(
                &ep,
                &json!({
                    "type": "compose",
                    "version": VERSION,
                    "session": 1,
                    "request": 1,
                    "raw": raw,
                    "full_raw": raw,
                }),
                Duration::from_secs(5),
            )?;
            println!("{res}");
            Ok(true)
        }
        "switch-model" => {
            ensure!(
                args.len() == 3 || args.len() == 4,
                "用法: otoha-runtime switch-model [ENDPOINT] MODEL_ID"
            );
            let (ep, model_id) = if args.len() == 3 {
                (transport::default_endpoint(), args[2].as_str())
            } else {
                (args[2].clone(), args[3].as_str())
            };
            let res = transport::client_roundtrip(
                &ep,
                &json!({"type":"switch_model","model_id":model_id}),
                Duration::from_secs(10),
            )?;
            println!("{res}");
            Ok(true)
        }
        "stats" => {
            let ep = args
                .get(2)
                .cloned()
                .unwrap_or_else(transport::default_endpoint);
            let range = args.get(3).cloned().unwrap_or_else(|| "today".into());
            let res = transport::client_roundtrip(
                &ep,
                &json!({"type":"get_stats","range":range}),
                Duration::from_secs(2),
            )?;
            println!("{res}");
            Ok(true)
        }
        _ => Ok(false),
    }
}
