//! `otohactl` 子进程定位与统一机器接口调用层（`--json` / `--json-stream` / `--stdin`）。
//!
//! Otoha Studio 不再内嵌网络库、验签逻辑或本地 IPC 实现，所有控制面操作统一由此模块经
//! 必装的 `otohactl` 二进制透传执行，确保 CLI 与 GUI 行为零偏移。
//!
//! 许可证：GPL-3.0-or-later

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use std::{
    io::Write,
    path::PathBuf,
    process::{Command as StdCommand, Stdio},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command as TokioCommand,
};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 按确定优先级查找必装的 `otohactl` 可执行文件路径。
pub fn locate_otohactl_bin() -> PathBuf {
    if let Ok(env_bin) = std::env::var("OTOHA_CTL_BIN")
        && !env_bin.trim().is_empty()
    {
        return PathBuf::from(env_bin.trim());
    }

    let bin_name = if cfg!(windows) {
        "otohactl.exe"
    } else {
        "otohactl"
    };

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let adjacent = dir.join(bin_name);
        if adjacent.is_file() {
            return adjacent;
        }
        // 兼容 `cargo test` 下测试二进制位于 `target/debug/deps/` 的目录布局
        if let Some(parent) = dir.parent() {
            let parent_bin = parent.join(bin_name);
            if parent_bin.is_file() {
                return parent_bin;
            }
        }
    }

    #[cfg(unix)]
    {
        if let Ok(home) = std::env::var("HOME")
            && !home.is_empty()
        {
            let local = PathBuf::from(home).join(".local/bin").join(bin_name);
            if local.is_file() {
                return local;
            }
        }
        for cand in ["/usr/bin/otohactl", "/usr/local/bin/otohactl", "/opt/homebrew/bin/otohactl"] {
            let p = PathBuf::from(cand);
            if p.is_file() {
                return p;
            }
        }
    }

    PathBuf::from(bin_name)
}

fn parse_json_output(stdout: &str, stderr: &str, success: bool) -> Result<Value> {
    let trimmed = stdout.trim();
    if !trimmed.is_empty()
        && let Ok(val) = serde_json::from_str::<Value>(trimmed)
    {
        if !success {
            let msg = val["error"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("otohactl 执行失败");
            bail!("{msg}");
        }
        return Ok(val);
    }
    if !success {
        let err_msg = stderr.trim();
        if !err_msg.is_empty() {
            bail!("{err_msg}");
        }
        bail!("调用 otohactl 失败，请确认 otoha-ctl 套件已正确安装");
    }
    Ok(serde_json::json!({ "ok": true }))
}

/// 异步调用 `otohactl <args...> --json`（可选通过标准输入传入 JSON/文本），返回解析后的 JSON。
pub async fn run_json(args: &[&str], stdin_payload: Option<&str>) -> Result<Value> {
    let bin = locate_otohactl_bin();
    let mut cmd = TokioCommand::new(&bin);
    cmd.args(args)
        .arg("--json")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin_payload.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("无法启动控制面命令 {}（请确认 otohactl 已安装）", bin.display()))?;

    if let Some(body) = stdin_payload
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin.write_all(body.as_bytes()).await?;
        stdin.shutdown().await?;
    }

    let output = child.wait_with_output().await?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    parse_json_output(&stdout, &stderr, output.status.success())
}

/// 异步调用 `otohactl <args...> --json-stream`，逐行将进度事件转发至回调并返回最终结果。
pub async fn run_json_stream<F>(
    args: &[&str],
    stdin_payload: Option<&str>,
    mut on_progress: F,
) -> Result<Value>
where
    F: FnMut(Value),
{
    let bin = locate_otohactl_bin();
    let mut cmd = TokioCommand::new(&bin);
    cmd.args(args)
        .arg("--json-stream")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin_payload.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("无法启动控制面命令 {}（请确认 otohactl 已安装）", bin.display()))?;

    if let Some(body) = stdin_payload
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin.write_all(body.as_bytes()).await?;
        stdin.shutdown().await?;
    }

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("无法接管 otohactl 标准输出流"))?;
    let mut lines = BufReader::new(stdout).lines();

    let mut final_result: Option<Value> = None;
    let mut stream_error: Option<String> = None;

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(ev) = serde_json::from_str::<Value>(trimmed) {
            match ev["event"].as_str() {
                Some("progress") => {
                    if let Some(data) = ev.get("data").cloned() {
                        on_progress(data);
                    }
                }
                Some("result") => {
                    final_result = ev.get("data").cloned();
                }
                Some("error") => {
                    stream_error = ev["error"].as_str().map(str::to_owned);
                }
                _ => {}
            }
        }
    }

    let status = child.wait().await?;
    if let Some(err_msg) = stream_error {
        bail!("{err_msg}");
    }
    if !status.success() {
        bail!("otohactl 执行失败（退出码 {:?}）", status.code());
    }
    Ok(final_result.unwrap_or_else(|| serde_json::json!({ "ok": true })))
}

/// 同步调用 `otohactl <args...> --json`（供系统托盘菜单构建与集成测试复用）。
pub fn run_json_blocking(args: &[&str], stdin_payload: Option<&str>) -> Result<Value> {
    let bin = locate_otohactl_bin();
    let mut cmd = StdCommand::new(&bin);
    cmd.args(args)
        .arg("--json")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin_payload.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("无法启动控制面命令 {}（请确认 otohactl 已安装）", bin.display()))?;

    if let Some(body) = stdin_payload
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin.write_all(body.as_bytes())?;
        drop(stdin);
    }

    let output = child.wait_with_output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    parse_json_output(&stdout, &stderr, output.status.success())
}
