//! 跨平台本地 IPC 传输层（Linux/macOS Unix Domain Socket + Windows Named Pipe）。
//!
//! 许可证：GPL-3.0-or-later
use anyhow::Result;
use serde_json::Value;
use std::time::Duration;

pub fn default_endpoint() -> String {
    #[cfg(unix)]
    {
        if let Ok(p) = std::env::var("OTOHA_WORKER_SOCKET")
            && !p.is_empty()
        {
            return p;
        }
        let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
        format!("{runtime}/otoha/worker.sock")
    }
    #[cfg(windows)]
    {
        if let Ok(p) = std::env::var("OTOHA_WORKER_PIPE")
            && !p.is_empty()
        {
            return p;
        }
        r"\\.\pipe\otoha-worker".to_owned()
    }
}

#[cfg(unix)]
pub fn client_roundtrip(endpoint: &str, req: &Value, timeout: Duration) -> Result<Value> {
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixStream,
    };
    let mut stream = UnixStream::connect(endpoint)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    writeln!(stream, "{req}")?;
    stream.flush()?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    Ok(serde_json::from_str(&line)?)
}

#[cfg(windows)]
pub fn client_roundtrip(endpoint: &str, req: &Value, timeout: Duration) -> Result<Value> {
    use std::{
        fs::OpenOptions,
        io::{BufRead, BufReader, Write},
        time::Instant,
    };
    use windows_sys::Win32::{Foundation::ERROR_PIPE_BUSY, System::Pipes::WaitNamedPipeW};

    let deadline = Instant::now() + timeout;
    let wide: Vec<u16> = endpoint.encode_utf16().chain(std::iter::once(0)).collect();
    let mut file = loop {
        match OpenOptions::new().read(true).write(true).open(endpoint) {
            Ok(f) => break f,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                let rem_ms = deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .min(u32::MAX as u128) as u32;
                if rem_ms == 0 {
                    return Err(e.into());
                }
                let ok = unsafe { WaitNamedPipeW(wide.as_ptr(), rem_ms.min(200)) };
                if ok == 0 && Instant::now() >= deadline {
                    return Err(e.into());
                }
            }
            Err(e) => return Err(e.into()),
        }
    };
    writeln!(file, "{req}")?;
    file.flush()?;
    let mut line = String::new();
    BufReader::new(file).read_line(&mut line)?;
    Ok(serde_json::from_str(&line)?)
}
