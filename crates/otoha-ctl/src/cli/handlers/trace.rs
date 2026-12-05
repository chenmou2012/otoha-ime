//! `otohactl trace` 子命令处理实现。
//!
//! 许可证：GPL-3.0-or-later

use super::ExecIo;
use crate::{
    cli::{OutputMode, TraceCmd},
    config_bridge,
    error::{CtlError, CtlResult},
    paths, trace_bridge,
};
use serde_json::json;
use std::io;

const MAX_PUBKEY_FILE_BYTES: u64 = 256 * 1024;

fn read_bounded_pubkey_file(path: &str) -> CtlResult<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path)
        .map_err(|e| CtlError::invalid_argument(format!("打开公钥文件失败：{e}")))?;
    let meta = file
        .metadata()
        .map_err(|e| CtlError::invalid_argument(format!("读取公钥文件元信息失败：{e}")))?;
    if !meta.is_file() {
        return Err(CtlError::invalid_argument("公钥路径必须是普通文件"));
    }
    if meta.len() > MAX_PUBKEY_FILE_BYTES {
        return Err(CtlError::invalid_argument(
            "OpenPGP 公钥文件超过 256 KiB 上限",
        ));
    }
    let mut buf = Vec::with_capacity((meta.len() as usize).min(64 * 1024));
    file.take(MAX_PUBKEY_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| CtlError::invalid_argument(format!("读取公钥文件失败：{e}")))?;
    if buf.len() as u64 > MAX_PUBKEY_FILE_BYTES {
        return Err(CtlError::invalid_argument(
            "OpenPGP 公钥文件超过 256 KiB 上限",
        ));
    }
    Ok(buf)
}

pub(super) fn handle_trace(
    mode: OutputMode,
    ep: &str,
    action: TraceCmd,
    io: &mut ExecIo,
) -> CtlResult<()> {
    match action {
        TraceCmd::Status => {
            let st = trace_bridge::get_trace_status(ep).map_err(CtlError::from_anyhow)?;
            let human = if mode == OutputMode::Human {
                let state = if st.active {
                    "已启用（采集中）"
                } else if st.paused_by_privacy {
                    "已启用（由隐私模式暂停）"
                } else if st.enabled {
                    "已配置（守护进程离线）"
                } else {
                    "已关闭"
                };
                Some(format!(
                    "加密诊断语料采集：{state}\n  公钥指纹：{}\n  User ID：{}\n  内存待落盘：{} 条（{} B）| 敏感词已拦截：{} 条\n  密文文件：{} 个（{:.2} MiB）\n  目录：{}",
                    if st.recipient_fingerprint.is_empty() {
                        "未配置"
                    } else {
                        &st.recipient_fingerprint
                    },
                    if st.recipient_uid.is_empty() {
                        "-"
                    } else {
                        &st.recipient_uid
                    },
                    st.buffered_records,
                    st.buffered_bytes,
                    st.blocked_by_keyword_total,
                    st.disk_files,
                    st.disk_bytes as f64 / (1024.0 * 1024.0),
                    st.storage_dir
                ))
            } else {
                None
            };
            io.emit_result(mode, &json!({ "ok": true, "status": st }), human.as_deref());
            Ok(())
        }
        TraceCmd::ValidateKey { file, stdin } => {
            let raw = if stdin {
                io.read_stdin_bytes(256 * 1024)?
            } else if let Some(path) = file {
                read_bounded_pubkey_file(&path)?
            } else {
                return Err(CtlError::invalid_argument(
                    "请提供 --file <path> 或 --stdin 参数以读取 OpenPGP 公钥",
                ));
            };
            let info = trace_bridge::validate_public_key(ep, &raw)
                .map_err(|e| CtlError::invalid_argument(e.to_string()))?;
            let human = format!(
                "OpenPGP 公钥校验通过\n  指纹：{}\n  UID：{}\n  加密子钥算法：{}",
                info.fingerprint, info.primary_uid, info.encryption_subkey_alg
            );
            io.emit_result(
                mode,
                &json!({ "ok": true, "key_info": info }),
                Some(&human),
            );
            Ok(())
        }
        TraceCmd::Enable { pubkey_file } => {
            let raw = read_bounded_pubkey_file(&pubkey_file)?;
            let info = trace_bridge::validate_public_key(ep, &raw)
                .map_err(|e| CtlError::invalid_argument(e.to_string()))?;
            eprintln!("================ 高危隐私功能开启确认 ================");
            eprintln!("即将启用「本地 OpenPGP 加密输入诊断语料采集」，采集数据清单如下：");
            eprintln!("  1. 输入时间戳、会话与回合序号；");
            eprintln!("  2. 当前焦点应用程序标识；");
            eprintln!("  3. 原始拼音/双拼编码、已锁定前缀与预编辑展示；");
            eprintln!("  4. 宿主应用周边文本（SurroundingText 左右窗口）；");
            eprintln!("  5. 前端环形前文缓冲（RingText）仲裁前后内容与状态；");
            eprintln!("  6. 送入模型因果上下文编码器的文本与 Token 序列；");
            eprintln!("  7. 模型给出的候选词、神经打分、延迟与模型/后端版本；");
            eprintln!("  8. 用户最终上屏文字、选词下标、Tab 轮换与退格/中止轨迹。");
            eprintln!();
            eprintln!("硬隔离底线：密码框、排除应用、纯英文直通态绝不采集；开启隐私模式（ZDR）立即暂停并清零内存缓冲。");
            eprintln!("加密公钥指纹：{}", info.fingerprint);
            eprintln!("公钥 User ID：{}", info.primary_uid);
            eprintln!("私钥保管警告：数据落盘前均使用该公钥加密，Otoha 绝不保存私钥，仅您本人可解密；私钥丢失将永久无法恢复，私钥泄露将暴露历史打字内容！");
            eprintln!("======================================================");
            for remain in (1..=10).rev() {
                eprint!("\r请仔细阅读上述清单，等待 {remain:2} 秒后方可确认…");
                let _ = io::Write::flush(&mut io::stderr());
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            eprintln!("\r倒计时结束。请输入 YES 确认启用加密输入诊断语料采集：");
            let mut confirm = String::new();
            io::stdin()
                .read_line(&mut confirm)
                .map_err(|e| CtlError::invalid_argument(format!("读取确认输入失败：{e}")))?;
            if confirm.trim() != "YES" {
                return Err(CtlError::invalid_argument("未输入 YES，已取消启用"));
            }
            let patch = trace_bridge::build_enable_patch(&info);
            let (_, resp) =
                config_bridge::patch_runtime_config(ep, &paths::default_config_path(), patch)
                    .map_err(CtlError::from_anyhow)?;
            io.emit_result(
                mode,
                &resp,
                Some("已启用加密输入诊断语料采集（仅本地 OpenPGP 密文落盘）"),
            );
            Ok(())
        }
        TraceCmd::Disable { discard_buffer } => {
            let patch = trace_bridge::build_disable_patch(discard_buffer);
            let (_, resp) =
                config_bridge::patch_runtime_config(ep, &paths::default_config_path(), patch)
                    .map_err(CtlError::from_anyhow)?;
            let msg = if discard_buffer {
                "已关闭加密输入诊断语料采集并丢弃未落盘内存缓冲"
            } else {
                "已将未落盘非隐私缓冲加密落盘并关闭加密输入诊断语料采集"
            };
            io.emit_result(mode, &resp, Some(msg));
            Ok(())
        }
        TraceCmd::Flush => {
            let st = trace_bridge::flush_trace_now(ep).map_err(CtlError::from_anyhow)?;
            io.emit_result(
                mode,
                &json!({ "ok": true, "status": st }),
                Some("已将内存待落盘缓冲加密写入本机密文目录"),
            );
            Ok(())
        }
        TraceCmd::Clear { yes } => {
            if !yes {
                return Err(CtlError::invalid_argument(
                    "彻底删除加密诊断语料为不可逆操作，请显式传入 --yes 确认",
                ));
            }
            let st = trace_bridge::clear_trace_data(ep).map_err(CtlError::from_anyhow)?;
            io.emit_result(
                mode,
                &json!({ "ok": true, "status": st }),
                Some("已清空内存缓冲并彻底删除全部加密诊断密文文件"),
            );
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn read_bounded_pubkey_file_rejects_directory_and_oversized_file() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "otoha-trace-key-test-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // 目录路径必须被拒绝
        assert!(read_bounded_pubkey_file(dir.to_str().unwrap()).is_err());

        // 超出 256 KiB 上限的公钥文件必须在读入前被拒绝
        let huge = dir.join("huge.asc");
        std::fs::write(&huge, vec![b'A'; 256 * 1024 + 1]).unwrap();
        assert!(read_bounded_pubkey_file(huge.to_str().unwrap()).is_err());

        // 正常大小文件可读取
        let ok_file = dir.join("ok.asc");
        std::fs::write(&ok_file, b"ok-pubkey-bytes").unwrap();
        assert_eq!(
            read_bounded_pubkey_file(ok_file.to_str().unwrap()).unwrap(),
            b"ok-pubkey-bytes"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
