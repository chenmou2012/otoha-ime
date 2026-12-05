//! `otohactl` 子进程定位与统一机器接口调用层（`--json` / `--json-stream` / `--stdin`）。
//!
//! Otoha Studio 不再内嵌网络库、验签逻辑或本地 IPC 实现，所有控制面操作统一由此模块经
//! 必装的 `otohactl` 二进制透传执行，确保 CLI 与 GUI 行为零偏移。
//!
//! 许可证：GPL-3.0-or-later

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::{
    io::{ErrorKind, Read, Write},
    path::PathBuf,
    process::{Command as StdCommand, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command as TokioCommand},
    sync::Mutex as AsyncMutex,
};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 长驻 `otohactl serve-stdio` 子进程会话（由异步互斥锁串行复用，避免常规 UI 操作频繁 fork/CreateProcess）。
struct PersistentCtl {
    bin: PathBuf,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    _stderr_task: Option<tokio::task::JoinHandle<()>>,
}

static PERSISTENT_CTL: OnceLock<AsyncMutex<Option<PersistentCtl>>> = OnceLock::new();

fn persistent_ctl_slot() -> &'static AsyncMutex<Option<PersistentCtl>> {
    PERSISTENT_CTL.get_or_init(|| AsyncMutex::new(None))
}

/// 判断命令是否属于无副作用只读查询（子进程管道断开重建后允许自动重试一次）。
fn is_readonly_retryable(args: &[&str]) -> bool {
    matches!(
        args,
        ["snapshot", ..]
            | ["status", ..]
            | ["doctor", ..]
            | ["config", "get", ..]
            | ["model", "list", ..]
            | ["model", "remote", ..]
            | ["scheme", "list", ..]
            | ["scheme", "keymap", "get", ..]
            | ["phrases", "list", ..]
            | ["stats", "show", ..]
            | ["stats", "export", ..]
            | ["privacy", "status", ..]
            | ["learning", "status", ..]
            | ["learning", "list", ..]
            | ["learning", "app-modes", "list", ..]
            | ["trace", "status", ..]
            | ["trace", "validate-key", ..]
            | ["update", "status", ..]
            | ["update", "announcements", ..]
            | ["update", "timer", "status", ..]
            | ["update", "telemetry", "status", ..]
            | ["update", "telemetry", "preview", ..]
            | ["service", "status", ..]
    )
}

fn spawn_persistent_ctl(bin: &PathBuf) -> Result<PersistentCtl> {
    let mut cmd = TokioCommand::new(bin);
    cmd.arg("serve-stdio")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .with_context(|| format!("无法启动长驻控制面 {} serve-stdio", bin.display()))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("无法接管 otohactl serve-stdio 标准输入"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("无法接管 otohactl serve-stdio 标准输出"))?;
    // 持续排空 stderr，防止日志写满管道缓冲区导致长驻子进程阻塞
    let stderr_task = child.stderr.take().map(|mut stderr| {
        tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut buf).await {
                if n == 0 {
                    break;
                }
            }
        })
    });
    Ok(PersistentCtl {
        bin: bin.clone(),
        child,
        stdin,
        stdout: BufReader::new(stdout),
        next_id: 1,
        _stderr_task: stderr_task,
    })
}

enum PipeCallOutcome {
    Ok(Value),
    RemoteError(String),
    TransportBroken { msg: String, fallback_oneshot: bool },
}

async fn send_over_pipe(
    sess: &mut PersistentCtl,
    args: &[&str],
    stdin_text: Option<&str>,
    timeout: Duration,
) -> PipeCallOutcome {
    let req_id = sess.next_id;
    sess.next_id = sess.next_id.wrapping_add(1).max(1);
    let req = json!({
        "id": req_id,
        "argv": args,
        "stdin_text": stdin_text,
        "stream": false,
    });
    let mut line = req.to_string();
    line.push('\n');

    let io_fut = async {
        sess.stdin.write_all(line.as_bytes()).await?;
        sess.stdin.flush().await?;
        let mut resp_line = String::new();
        loop {
            resp_line.clear();
            let n = sess.stdout.read_line(&mut resp_line).await?;
            if n == 0 {
                return Err(std::io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "otohactl serve-stdio 提前关闭输出流",
                ));
            }
            let trimmed = resp_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let val: Value = serde_json::from_str(trimmed).map_err(|e| {
                std::io::Error::new(ErrorKind::InvalidData, format!("非法 NDJSON 响应：{e}"))
            })?;
            let resp_id = val.get("id").and_then(Value::as_u64);
            // 服务端在协议级错误（如单行超长或解析失败）时会回传 id=0，必须立即返回，避免死等超时。
            if resp_id == Some(0) && val.get("ok").and_then(Value::as_bool) == Some(false) {
                return Ok(val);
            }
            if resp_id != Some(req_id) {
                continue;
            }
            if val.get("event").and_then(Value::as_str) == Some("progress") {
                continue;
            }
            return Ok(val);
        }
    };

    match tokio::time::timeout(timeout, io_fut).await {
        Err(_) => PipeCallOutcome::TransportBroken {
            msg: format!("调用 otohactl {} 超时", args.join(" ")),
            fallback_oneshot: false,
        },
        Ok(Err(e)) => {
            let fallback_oneshot =
                matches!(e.kind(), ErrorKind::UnexpectedEof | ErrorKind::BrokenPipe);
            PipeCallOutcome::TransportBroken {
                msg: e.to_string(),
                fallback_oneshot,
            }
        }
        Ok(Ok(val)) => {
            if val.get("ok").and_then(Value::as_bool) == Some(true) {
                PipeCallOutcome::Ok(val.get("data").cloned().unwrap_or_else(|| json!({"ok": true})))
            } else {
                let msg = val["error"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("otohactl 执行失败")
                    .to_owned();
                PipeCallOutcome::RemoteError(msg)
            }
        }
    }
}

async fn run_via_persistent_pipe(
    args: &[&str],
    stdin_text: Option<&str>,
    timeout: Duration,
) -> Option<Result<Value>> {
    let bin = locate_otohactl_bin();
    let retryable = is_readonly_retryable(args);
    let max_attempts = if retryable { 2 } else { 1 };
    let mut guard = persistent_ctl_slot().lock().await;

    for attempt in 0..max_attempts {
        let need_spawn = match guard.as_mut() {
            None => true,
            Some(sess) => sess.bin != bin || sess.child.try_wait().ok().flatten().is_some(),
        };
        if need_spawn {
            *guard = None;
            match spawn_persistent_ctl(&bin) {
                Ok(sess) => *guard = Some(sess),
                Err(_) => return None,
            }
        }

        let sess = guard.as_mut()?;
        match send_over_pipe(sess, args, stdin_text, timeout).await {
            PipeCallOutcome::Ok(v) => return Some(Ok(v)),
            PipeCallOutcome::RemoteError(msg) => return Some(Err(anyhow!(msg))),
            PipeCallOutcome::TransportBroken {
                msg,
                fallback_oneshot,
            } => {
                // 管道异常或超时：立即销毁旧子进程；若为只读命令允许重建重试，若疑似旧版二进制则回退单次 CLI
                *guard = None;
                if attempt + 1 < max_attempts {
                    continue;
                }
                if fallback_oneshot {
                    return None;
                }
                return Some(Err(anyhow!(msg)));
            }
        }
    }
    None
}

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
        if let Ok(otoha_home) = std::env::var("OTOHA_HOME")
            && !otoha_home.trim().is_empty()
        {
            let portable = PathBuf::from(otoha_home.trim())
                .join("current/bin")
                .join(bin_name);
            if portable.is_file() {
                return portable;
            }
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.is_empty()
        {
            #[cfg(target_os = "macos")]
            {
                let user_app = PathBuf::from(&home)
                    .join("Library/Input Methods/Otoha.app/Contents/MacOS")
                    .join(bin_name);
                if user_app.is_file() {
                    return user_app;
                }
            }
            let default_portable = PathBuf::from(&home)
                .join(".otoha/current/bin")
                .join(bin_name);
            if default_portable.is_file() {
                return default_portable;
            }
            let local = PathBuf::from(home).join(".local/bin").join(bin_name);
            if local.is_file() {
                return local;
            }
        }
        #[cfg(target_os = "macos")]
        {
            let sys_app = PathBuf::from("/Library/Input Methods/Otoha.app/Contents/MacOS")
                .join(bin_name);
            if sys_app.is_file() {
                return sys_app;
            }
        }
        for cand in ["/usr/bin/otohactl", "/usr/local/bin/otohactl", "/opt/homebrew/bin/otohactl"] {
            let p = PathBuf::from(cand);
            if p.is_file() {
                return p;
            }
        }
    }

    #[cfg(windows)]
    {
        for env_var in ["LOCALAPPDATA", "ProgramFiles"] {
            if let Ok(base) = std::env::var(env_var)
                && !base.trim().is_empty()
            {
                let cand = PathBuf::from(base.trim())
                    .join("Otoha")
                    .join("bin")
                    .join(bin_name);
                if cand.is_file() {
                    return cand;
                }
            }
        }
    }

    PathBuf::from(bin_name)
}

fn parse_json_output(stdout: &str, stderr: &str, success: bool) -> Result<Value> {
    let trimmed = stdout.trim();
    if !trimmed.is_empty() {
        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
            if !success {
                let msg = val["error"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("otohactl 执行失败");
                bail!("{msg}");
            }
            return Ok(val);
        }
        if success {
            let preview: String = trimmed.chars().take(200).collect();
            bail!("otohactl 返回了非预期 JSON 输出：{preview}");
        }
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

/// 异步调用 `otohactl --json <args...>`（可选通过标准输入传入 JSON/文本），返回解析后的 JSON。
pub async fn run_json(args: &[&str], stdin_payload: Option<&str>) -> Result<Value> {
    run_json_bytes_with_timeout(args, stdin_payload.map(str::as_bytes), Duration::from_secs(45))
        .await
}

/// 异步调用 `otohactl --json <args...>`，允许按操作性质自定义超时（例如提权升级需较长用户确认窗口）。
pub async fn run_json_with_timeout(
    args: &[&str],
    stdin_payload: Option<&str>,
    timeout: Duration,
) -> Result<Value> {
    run_json_bytes_with_timeout(args, stdin_payload.map(str::as_bytes), timeout).await
}

/// 异步调用 `otohactl --json <args...>`（可选通过标准输入传入原始字节流），返回解析后的 JSON。
pub async fn run_json_bytes(args: &[&str], stdin_payload: Option<&[u8]>) -> Result<Value> {
    run_json_bytes_with_timeout(args, stdin_payload, Duration::from_secs(45)).await
}

/// 异步调用 `otohactl --json <args...>`（常规 UTF-8 载荷优先走长驻 `serve-stdio` 管道，超大/二进制载荷或旧版二进制平滑回退单次进程）。
pub async fn run_json_bytes_with_timeout(
    args: &[&str],
    stdin_payload: Option<&[u8]>,
    timeout: Duration,
) -> Result<Value> {
    // 单行 NDJSON 上限为 4 MiB；超过 1 MiB 的原始载荷直接走单次子进程流式传入，避免转义膨胀超限。
    const MAX_PIPE_STDIN_BYTES: usize = 1024 * 1024;
    let utf8_stdin = match stdin_payload {
        None => Some(None),
        Some(b) if b.len() <= MAX_PIPE_STDIN_BYTES => std::str::from_utf8(b).ok().map(Some),
        Some(_) => None,
    };
    if let Some(text_opt) = utf8_stdin
        && let Some(res) = run_via_persistent_pipe(args, text_opt, timeout).await
    {
        return res;
    }
    run_json_bytes_oneshot(args, stdin_payload, timeout).await
}

/// 单次子进程回退路径（并发写入 stdin 与排空输出，受统一总超时约束）。
async fn run_json_bytes_oneshot(
    args: &[&str],
    stdin_payload: Option<&[u8]>,
    timeout: Duration,
) -> Result<Value> {
    let bin = locate_otohactl_bin();
    let mut cmd = TokioCommand::new(&bin);
    cmd.arg("--json")
        .args(args)
        .kill_on_drop(true)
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

    let stdin_task = match (stdin_payload, child.stdin.take()) {
        (Some(body), Some(mut stdin)) => {
            let owned = body.to_vec();
            Some(tokio::spawn(async move {
                // 子进程若提前报错退出可能引发 BrokenPipe，此时交由 wait_with_output 提取真实报错。
                let res = stdin.write_all(&owned).await;
                let _ = stdin.shutdown().await;
                match res {
                    Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e),
                    _ => Ok(()),
                }
            }))
        }
        _ => None,
    };

    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| {
            if let Some(ref h) = stdin_task {
                h.abort();
            }
            anyhow!("调用 otohactl {} 超时", args.join(" "))
        })??;
    if let Some(h) = stdin_task
        && let Ok(Err(e)) = h.await
    {
        return Err(e.into());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    parse_json_output(&stdout, &stderr, output.status.success())
}

/// 异步调用 `otohactl --json-stream <args...>`，逐行将进度事件转发至回调并返回最终结果。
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
    cmd.arg("--json-stream")
        .args(args)
        .kill_on_drop(true)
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

    // 并发排空全部 stderr 至 EOF（仅保留前 32 KiB 诊断文本，超额部分丢弃），
    // 既避免子进程写满管道缓冲阻塞，也不会过早关闭读端触发子进程 BrokenPipe。
    let stderr_task = child.stderr.take().map(|mut stderr| {
        tokio::spawn(async move {
            const MAX_CAPTURE: usize = 32 * 1024;
            let mut captured = Vec::new();
            let mut chunk = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                if captured.len() < MAX_CAPTURE {
                    let take = (MAX_CAPTURE - captured.len()).min(n);
                    captured.extend_from_slice(&chunk[..take]);
                }
            }
            String::from_utf8_lossy(&captured).trim().to_owned()
        })
    });

    // 后台并发写入 stdin，避免大载荷同步写满管道缓冲并与 stdout 读取形成死锁。
    let stdin_task = stdin_payload
        .map(str::to_owned)
        .zip(child.stdin.take())
        .map(|(body, mut stdin)| {
            tokio::spawn(async move {
                if let Err(e) = stdin.write_all(body.as_bytes()).await
                    && e.kind() != ErrorKind::BrokenPipe
                {
                    return Err(e);
                }
                let _ = stdin.shutdown().await;
                Ok(())
            })
        });

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("无法接管 otohactl 标准输出流"))?;
    let mut lines = BufReader::new(stdout).lines();

    let mut final_result: Option<Value> = None;
    let mut stream_error: Option<String> = None;

    while let Some(line) = match lines.next_line().await {
        Ok(l) => l,
        Err(e) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            if let Some(task) = stdin_task {
                let _ = task.await;
            }
            return Err(e.into());
        }
    } {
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
    if let Some(task) = stdin_task
        && let Ok(Err(e)) = task.await
    {
        return Err(e.into());
    }
    let stderr_text = match stderr_task {
        Some(h) => h.await.unwrap_or_default(),
        None => String::new(),
    };
    if let Some(err_msg) = stream_error {
        bail!("{err_msg}");
    }
    if !status.success() {
        if !stderr_text.is_empty() {
            bail!("{stderr_text}");
        }
        bail!("otohactl 执行失败（退出码 {:?}）", status.code());
    }
    Ok(final_result.unwrap_or_else(|| serde_json::json!({ "ok": true })))
}

/// 同步调用 `otohactl --json <args...>`（供系统托盘菜单构建与集成测试复用）。
pub fn run_json_blocking(args: &[&str], stdin_payload: Option<&str>) -> Result<Value> {
    let bin = locate_otohactl_bin();
    let mut cmd = StdCommand::new(&bin);
    cmd.arg("--json")
        .args(args)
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

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = stdout_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = stderr_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });

    if let Some(body) = stdin_payload
        && let Some(mut stdin) = child.stdin.take()
    {
        if let Err(e) = stdin.write_all(body.as_bytes())
            && e.kind() != ErrorKind::BrokenPipe
        {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_thread.join();
            let _ = stderr_thread.join();
            return Err(e.into());
        }
        drop(stdin);
    }

    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        match child.try_wait()? {
            Some(st) => break st,
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_thread.join();
                    let _ = stderr_thread.join();
                    bail!("同步调用 otohactl {} 超时", args.join(" "));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };

    let stdout_bytes = stdout_thread.join().unwrap_or_default();
    let stderr_bytes = stderr_thread.join().unwrap_or_default();
    let stdout = String::from_utf8_lossy(&stdout_bytes);
    let stderr = String::from_utf8_lossy(&stderr_bytes);
    parse_json_output(&stdout, &stderr, status.success())
}
