//! 跨平台本地 IPC 客户端与 Windows 用户 SID 端点命名实现。
//!
//! 许可证：GPL-3.0-or-later
//! - Unix：Unix Domain Socket，带读写超时；
//! - Windows：基于当前用户 SID 派生的 Named Pipe 名称与 `FILE_FLAG_OVERLAPPED` 异步超时读写，
//!   在超时触发时强制 `CancelIoEx` 并等待内核排空重叠状态，避免栈内存越界与前端无限阻塞。

use anyhow::Result;
use serde_json::Value;
use std::time::Duration;

/// 返回当前平台的默认本地 IPC 端点。
///
/// - Linux：优先读取 `OTOHA_WORKER_SOCKET`，否则为 `$XDG_RUNTIME_DIR/otoha/worker.sock`；
/// - macOS：优先读取 `OTOHA_WORKER_SOCKET` 与 `XDG_RUNTIME_DIR`，否则为 `~/Library/Caches/otoha/worker.sock`；
/// - Windows：优先读取 `OTOHA_WORKER_PIPE`，否则为 `\\.\pipe\otoha-worker-<当前用户SID>`。
pub fn default_endpoint() -> String {
    #[cfg(unix)]
    {
        if let Ok(p) = std::env::var("OTOHA_WORKER_SOCKET")
            && !p.is_empty()
        {
            return p;
        }
        if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR")
            && !runtime.is_empty()
        {
            return format!("{runtime}/otoha/worker.sock");
        }
        #[cfg(target_os = "macos")]
        {
            if let Ok(home) = std::env::var("HOME")
                && !home.is_empty()
            {
                let candidate = format!("{home}/Library/Caches/otoha/worker.sock");
                if candidate.len() < 100 {
                    return candidate;
                }
            }
        }
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        let uid = unsafe { geteuid() };
        format!("/tmp/otoha-{uid}/worker.sock")
    }
    #[cfg(windows)]
    {
        if let Ok(p) = std::env::var("OTOHA_WORKER_PIPE")
            && !p.is_empty()
        {
            return p;
        }
        match windows_impl::current_user_sid_string() {
            Some(sid) => format!(r"\\.\pipe\otoha-worker-{sid}"),
            None => r"\\.\pipe\otoha-worker".to_owned(),
        }
    }
}

#[cfg(windows)]
pub use windows_impl::{current_user_pipe_sddl, current_user_sid_string};

/// 向本地 OtohaRuntime 发送单行 JSON 请求并等待单行 JSON 响应（带严格端到端超时）。
#[cfg(unix)]
pub fn client_roundtrip(endpoint: &str, req: &Value, timeout: Duration) -> Result<Value> {
    client_roundtrip_stream(endpoint, req, timeout, |_| {})
}

/// 向本地 OtohaRuntime 发送单行 JSON 请求并逐行消费可选 `progress` 事件，直至收到最终响应。
#[cfg(unix)]
pub fn client_roundtrip_stream<F>(
    endpoint: &str,
    req: &Value,
    timeout: Duration,
    mut on_progress: F,
) -> Result<Value>
where
    F: FnMut(Value),
{
    use anyhow::{Context, ensure};
    use std::{
        io::{BufRead, BufReader, Read, Write},
        os::unix::net::UnixStream,
    };
    const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
    let mut stream = UnixStream::connect(endpoint)
        .with_context(|| format!("无法连接到 OtohaRuntime（{endpoint}）"))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    writeln!(stream, "{req}")?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        let n = (&mut reader)
            .take((MAX_RESPONSE_BYTES + 1) as u64)
            .read_line(&mut line)?;
        ensure!(n > 0, "OtohaRuntime 关闭了连接");
        ensure!(
            n <= MAX_RESPONSE_BYTES && line.ends_with('\n'),
            "OtohaRuntime 响应体超过上限或未完整结束"
        );
        let val: Value = serde_json::from_str(&line)?;
        if val.get("type").and_then(Value::as_str) == Some("progress") {
            if let Some(data) = val.get("data").cloned() {
                on_progress(data);
            }
            continue;
        }
        return Ok(val);
    }
}

/// 向本地 OtohaRuntime 发送单行 JSON 请求并等待单行 JSON 响应（Windows Overlapped 异步超时实现）。
#[cfg(windows)]
pub fn client_roundtrip(endpoint: &str, req: &Value, timeout: Duration) -> Result<Value> {
    client_roundtrip_stream(endpoint, req, timeout, |_| {})
}

#[cfg(windows)]
pub fn client_roundtrip_stream<F>(
    endpoint: &str,
    req: &Value,
    timeout: Duration,
    on_progress: F,
) -> Result<Value>
where
    F: FnMut(Value),
{
    windows_impl::roundtrip_overlapped_stream(endpoint, req, timeout, on_progress)
}

#[cfg(windows)]
mod windows_impl {
    use anyhow::{Context, Result, bail, ensure};
    use serde_json::Value;
    use std::{
        io,
        ptr::{null, null_mut},
        sync::OnceLock,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING,
            ERROR_PIPE_BUSY, ERROR_PIPE_NOT_CONNECTED, GENERIC_READ, GENERIC_WRITE, GetLastError,
            HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Security::{
            Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_QUERY, TOKEN_USER,
            TokenUser,
        },
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, ReadFile, WriteFile,
        },
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Pipes::WaitNamedPipeW,
            Threading::{
                CreateEventW, GetCurrentProcess, OpenProcessToken, ResetEvent, WaitForSingleObject,
            },
        },
    };

    const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
    static CACHED_USER_SID: OnceLock<Option<String>> = OnceLock::new();

    struct OwnedHandle(HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    /// 查询当前登录用户的 Windows SID 字符串（例如 `S-1-5-21-...`），结果在进程内缓存。
    pub fn current_user_sid_string() -> Option<String> {
        CACHED_USER_SID.get_or_init(query_current_user_sid).clone()
    }

    /// 构造仅允许 SYSTEM 与当前登录用户访问命名管道的 SDDL 描述符字符串。
    pub fn current_user_pipe_sddl() -> Option<String> {
        current_user_sid_string().map(|sid| format!("D:(A;;GA;;;SY)(A;;GA;;;{sid})"))
    }

    fn query_current_user_sid() -> Option<String> {
        unsafe {
            let mut token: HANDLE = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return None;
            }
            let _token_guard = OwnedHandle(token);

            let mut needed: u32 = 0;
            GetTokenInformation(token, TokenUser, null_mut(), 0, &mut needed);
            if needed == 0 {
                return None;
            }
            let mut buf = vec![0u8; needed as usize];
            if GetTokenInformation(
                token,
                TokenUser,
                buf.as_mut_ptr() as *mut _,
                needed,
                &mut needed,
            ) == 0
            {
                return None;
            }
            let user = &*(buf.as_ptr() as *const TOKEN_USER);
            if user.User.Sid.is_null() {
                return None;
            }
            let mut sid_wide: *mut u16 = null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut sid_wide) == 0 || sid_wide.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *sid_wide.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(sid_wide, len);
            let sid = String::from_utf16_lossy(slice);
            LocalFree(sid_wide as *mut _);
            if sid.is_empty() { None } else { Some(sid) }
        }
    }

    fn remaining_ms(deadline: Instant) -> u32 {
        let rem = deadline.saturating_duration_since(Instant::now());
        rem.as_millis().min(u32::MAX as u128) as u32
    }

    fn cancel_and_drain(handle: HANDLE, ov: &mut OVERLAPPED) -> Option<u32> {
        unsafe {
            CancelIoEx(handle, ov);
            let mut transferred: u32 = 0;
            let done = GetOverlappedResult(handle, ov, &mut transferred, 1);
            if done != 0 { Some(transferred) } else { None }
        }
    }

    fn wait_overlapped(handle: HANDLE, event: HANDLE, ov: &mut OVERLAPPED, deadline: Instant) -> io::Result<u32> {
        let rem = remaining_ms(deadline);
        if rem == 0 {
            if let Some(transferred) = cancel_and_drain(handle, ov) {
                return Ok(transferred);
            }
            return Err(io::Error::new(io::ErrorKind::TimedOut, "命名管道读写超时"));
        }
        let wait = unsafe { WaitForSingleObject(event, rem) };
        if wait == WAIT_OBJECT_0 {
            let mut transferred: u32 = 0;
            let ok = unsafe { GetOverlappedResult(handle, ov, &mut transferred, 0) };
            if ok != 0 {
                Ok(transferred)
            } else {
                Err(io::Error::from_raw_os_error(unsafe { GetLastError() } as i32))
            }
        } else if wait == WAIT_TIMEOUT {
            if let Some(transferred) = cancel_and_drain(handle, ov) {
                return Ok(transferred);
            }
            Err(io::Error::new(io::ErrorKind::TimedOut, "命名管道读写超时"))
        } else {
            let wait_err = unsafe { GetLastError() };
            if let Some(transferred) = cancel_and_drain(handle, ov) {
                return Ok(transferred);
            }
            Err(io::Error::from_raw_os_error(wait_err as i32))
        }
    }

    fn overlapped_write_all(
        handle: HANDLE,
        event: HANDLE,
        mut data: &[u8],
        deadline: Instant,
    ) -> io::Result<()> {
        while !data.is_empty() {
            let chunk_len = data.len().min(u32::MAX as usize) as u32;
            unsafe { ResetEvent(event) };
            let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
            ov.hEvent = event;
            let ok = unsafe {
                WriteFile(
                    handle,
                    data.as_ptr(),
                    chunk_len,
                    null_mut(),
                    &mut ov,
                )
            };
            let n = if ok != 0 {
                let mut written: u32 = 0;
                let got = unsafe { GetOverlappedResult(handle, &ov, &mut written, 0) };
                if got != 0 {
                    written as usize
                } else {
                    return Err(io::Error::from_raw_os_error(unsafe { GetLastError() } as i32));
                }
            } else {
                let err = unsafe { GetLastError() };
                if err == ERROR_IO_PENDING {
                    wait_overlapped(handle, event, &mut ov, deadline)? as usize
                } else {
                    return Err(io::Error::from_raw_os_error(err as i32));
                }
            };
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "命名管道写入返回 0 字节"));
            }
            data = &data[n..];
        }
        Ok(())
    }

    fn overlapped_read_line(
        handle: HANDLE,
        event: HANDLE,
        pending: &mut Vec<u8>,
        deadline: Instant,
    ) -> Result<String> {
        let mut buf = [0u8; 4096];
        loop {
            if let Some(pos) = pending.iter().position(|&b| b == b'\n') {
                let line_bytes: Vec<u8> = pending.drain(..=pos).collect();
                if line_bytes.len() > MAX_RESPONSE_BYTES {
                    bail!("OtohaRuntime 响应体超过上限");
                }
                return String::from_utf8(line_bytes).context("OtohaRuntime 返回了非法 UTF-8 响应");
            }
            if pending.len() > MAX_RESPONSE_BYTES {
                bail!("OtohaRuntime 响应体超过上限");
            }
            unsafe { ResetEvent(event) };
            let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
            ov.hEvent = event;
            let ok = unsafe {
                ReadFile(
                    handle,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                    null_mut(),
                    &mut ov,
                )
            };
            let n = if ok != 0 {
                let mut read_n: u32 = 0;
                let got = unsafe { GetOverlappedResult(handle, &ov, &mut read_n, 0) };
                if got != 0 {
                    read_n as usize
                } else {
                    let e2 = unsafe { GetLastError() };
                    if e2 == ERROR_BROKEN_PIPE || e2 == ERROR_PIPE_NOT_CONNECTED {
                        0
                    } else {
                        return Err(io::Error::from_raw_os_error(e2 as i32).into());
                    }
                }
            } else {
                let err = unsafe { GetLastError() };
                if err == ERROR_IO_PENDING {
                    match wait_overlapped(handle, event, &mut ov, deadline) {
                        Ok(n) => n as usize,
                        Err(e)
                            if matches!(
                                e.raw_os_error(),
                                Some(code)
                                    if code == ERROR_BROKEN_PIPE as i32
                                        || code == ERROR_PIPE_NOT_CONNECTED as i32
                            ) =>
                        {
                            0
                        }
                        Err(e) => return Err(e.into()),
                    }
                } else if err == ERROR_BROKEN_PIPE || err == ERROR_PIPE_NOT_CONNECTED {
                    0
                } else {
                    return Err(io::Error::from_raw_os_error(err as i32).into());
                }
            };
            if n == 0 {
                ensure!(!pending.is_empty(), "OtohaRuntime 关闭了连接");
                bail!("OtohaRuntime 响应体未完整结束");
            }
            pending.extend_from_slice(&buf[..n]);
        }
    }

    pub fn roundtrip_overlapped_stream<F>(
        endpoint: &str,
        req: &Value,
        timeout: Duration,
        mut on_progress: F,
    ) -> Result<Value>
    where
        F: FnMut(Value),
    {
        let deadline = Instant::now() + timeout;
        let wide: Vec<u16> = endpoint.encode_utf16().chain(std::iter::once(0)).collect();
        let handle = loop {
            let h = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    null_mut(),
                )
            };
            if h != INVALID_HANDLE_VALUE {
                break OwnedHandle(h);
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_PIPE_BUSY {
                let rem = remaining_ms(deadline);
                if rem == 0 {
                    return Err(io::Error::from_raw_os_error(err as i32))
                        .with_context(|| format!("连接 OtohaRuntime 超时（{endpoint}）"));
                }
                let ok = unsafe { WaitNamedPipeW(wide.as_ptr(), rem.min(200)) };
                if ok == 0 {
                    let wait_err = unsafe { GetLastError() };
                    if wait_err == ERROR_FILE_NOT_FOUND {
                        return Err(io::Error::from_raw_os_error(wait_err as i32))
                            .with_context(|| format!("无法连接到 OtohaRuntime（{endpoint}）"));
                    }
                    if Instant::now() >= deadline {
                        return Err(io::Error::from_raw_os_error(err as i32))
                            .with_context(|| format!("连接 OtohaRuntime 超时（{endpoint}）"));
                    }
                }
                continue;
            }
            return Err(io::Error::from_raw_os_error(err as i32))
                .with_context(|| format!("无法连接到 OtohaRuntime（{endpoint}）"));
        };

        let event_raw = unsafe { CreateEventW(null(), 1, 0, null()) };
        ensure!(!event_raw.is_null(), "CreateEventW 创建异步事件失败");
        let event = OwnedHandle(event_raw);

        let mut payload = serde_json::to_vec(req)?;
        payload.push(b'\n');
        overlapped_write_all(handle.0, event.0, &payload, deadline)
            .with_context(|| format!("向 OtohaRuntime 写入请求失败（{endpoint}）"))?;

        let mut pending: Vec<u8> = Vec::with_capacity(1024);
        loop {
            let read_deadline = Instant::now() + timeout;
            let line = overlapped_read_line(handle.0, event.0, &mut pending, read_deadline)
                .with_context(|| format!("读取 OtohaRuntime 响应失败（{endpoint}）"))?;
            let val: Value = serde_json::from_str(&line)?;
            if val.get("type").and_then(Value::as_str) == Some("progress") {
                if let Some(data) = val.get("data").cloned() {
                    on_progress(data);
                }
                continue;
            }
            return Ok(val);
        }
    }
}
