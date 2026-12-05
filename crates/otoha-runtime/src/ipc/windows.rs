//! Windows Named Pipe 全双工异步监听与 DACL 安全隔离实现。
//!
//! 许可证：GPL-3.0-or-later
//! - 权限隔离：通过 SDDL DACL 仅允许 SYSTEM 与当前登录用户 SID 访问管道；
//! - 全双工异步：以 `FILE_FLAG_OVERLAPPED` 创建管道并为读写端分别维护独立异步事件，
//!   使读线程可持续接收新按键并抢占取消在途推理，不再受同步管道半双工阻塞。

use crate::{
    daemon::{router::handle_client, state::RuntimeState},
    ipc::ConnectionPermit,
};
use anyhow::{Result, ensure};
use otoha_protocol::client::current_user_pipe_sddl;
use std::{
    ffi::c_void,
    io::{self, Read, Write},
    ptr::{null, null_mut},
    sync::{Arc, Mutex, atomic::Ordering},
    thread,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED,
        ERROR_PIPE_NOT_CONNECTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile,
        WriteFile,
    },
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
        },
        Threading::{CreateEventW, ResetEvent, WaitForSingleObject},
    },
};

struct OwnedEvent(HANDLE);

// Win32 匿名事件句柄可在线程间安全传递并在独占所有权下使用。
unsafe impl Send for OwnedEvent {}

impl OwnedEvent {
    fn new_manual_reset() -> io::Result<Self> {
        let h = unsafe { CreateEventW(null(), 1, 0, null()) };
        if h.is_null() {
            return Err(io::Error::from_raw_os_error(unsafe { GetLastError() } as i32));
        }
        Ok(Self(h))
    }
}

impl Drop for OwnedEvent {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

/// 跨读写两端共享的异步命名管道句柄，全部引用释放时自动断开并关闭。
struct AsyncPipeHandle {
    handle: HANDLE,
}

// `FILE_FLAG_OVERLAPPED` 命名管道允许不同线程持各自独立 OVERLAPPED + Event 并发读写。
unsafe impl Send for AsyncPipeHandle {}
unsafe impl Sync for AsyncPipeHandle {}

impl Drop for AsyncPipeHandle {
    fn drop(&mut self) {
        if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
            unsafe {
                DisconnectNamedPipe(self.handle);
                CloseHandle(self.handle);
            }
        }
    }
}

struct OverlappedPipeReader {
    pipe: Arc<AsyncPipeHandle>,
    event: OwnedEvent,
}

impl Read for OverlappedPipeReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        unsafe { ResetEvent(self.event.0) };
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = self.event.0;
        let len = buf.len().min(u32::MAX as usize) as u32;
        let ok = unsafe {
            ReadFile(
                self.pipe.handle,
                buf.as_mut_ptr(),
                len,
                null_mut(),
                &mut ov,
            )
        };
        if ok != 0 {
            let mut transferred: u32 = 0;
            let done = unsafe { GetOverlappedResult(self.pipe.handle, &ov, &mut transferred, 0) };
            if done != 0 {
                return Ok(transferred as usize);
            }
            let e2 = unsafe { GetLastError() };
            if e2 == ERROR_BROKEN_PIPE || e2 == ERROR_PIPE_NOT_CONNECTED {
                return Ok(0);
            }
            return Err(io::Error::from_raw_os_error(e2 as i32));
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_IO_PENDING {
            let mut transferred: u32 = 0;
            let done = unsafe { GetOverlappedResult(self.pipe.handle, &ov, &mut transferred, 1) };
            if done != 0 {
                return Ok(transferred as usize);
            }
            let e2 = unsafe { GetLastError() };
            if e2 == ERROR_BROKEN_PIPE || e2 == ERROR_PIPE_NOT_CONNECTED {
                return Ok(0);
            }
            return Err(io::Error::from_raw_os_error(e2 as i32));
        }
        if err == ERROR_BROKEN_PIPE || err == ERROR_PIPE_NOT_CONNECTED {
            return Ok(0);
        }
        Err(io::Error::from_raw_os_error(err as i32))
    }
}

struct OverlappedPipeWriter {
    pipe: Arc<AsyncPipeHandle>,
    event: OwnedEvent,
}

impl Write for OverlappedPipeWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        unsafe { ResetEvent(self.event.0) };
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = self.event.0;
        let len = buf.len().min(u32::MAX as usize) as u32;
        let ok = unsafe {
            WriteFile(
                self.pipe.handle,
                buf.as_ptr(),
                len,
                null_mut(),
                &mut ov,
            )
        };
        if ok != 0 {
            let mut transferred: u32 = 0;
            let done = unsafe { GetOverlappedResult(self.pipe.handle, &ov, &mut transferred, 0) };
            if done != 0 {
                return Ok(transferred as usize);
            }
            return Err(io::Error::from_raw_os_error(unsafe { GetLastError() } as i32));
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_IO_PENDING {
            // 写入端限定超时，防止失响应客户端拖住推理工作线程持有的 writer 锁。
            let wait = unsafe { WaitForSingleObject(self.event.0, 200) };
            if wait == WAIT_OBJECT_0 {
                let mut transferred: u32 = 0;
                let done =
                    unsafe { GetOverlappedResult(self.pipe.handle, &ov, &mut transferred, 1) };
                if done != 0 {
                    return Ok(transferred as usize);
                }
                return Err(io::Error::from_raw_os_error(unsafe { GetLastError() } as i32));
            }
            // 须在 CancelIoEx 之前保存等待错误码，避免后续排空调用覆盖 GetLastError()。
            let wait_err = unsafe { GetLastError() };
            // 超时或等待失败时必须先取消并等待内核排空，确保栈上的 OVERLAPPED 不会悬垂。
            let mut transferred: u32 = 0;
            let completed = unsafe {
                CancelIoEx(self.pipe.handle, &ov);
                GetOverlappedResult(self.pipe.handle, &ov, &mut transferred, 1)
            };
            if completed != 0 {
                return Ok(transferred as usize);
            }
            if wait == WAIT_TIMEOUT {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "命名管道响应写入超时",
                ));
            }
            return Err(io::Error::from_raw_os_error(wait_err as i32));
        }
        Err(io::Error::from_raw_os_error(err as i32))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct OwnedSecurityDescriptor(*mut c_void);

impl Drop for OwnedSecurityDescriptor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}

fn build_user_only_sd() -> Option<OwnedSecurityDescriptor> {
    let sddl = current_user_pipe_sddl()?;
    let wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
    let mut sd: *mut c_void = null_mut();
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        )
    };
    if ok != 0 && !sd.is_null() {
        Some(OwnedSecurityDescriptor(sd))
    } else {
        eprintln!(
            "警告：构建命名管道用户 DACL 安全描述符失败（错误码 {}），回退默认安全属性",
            unsafe { GetLastError() }
        );
        None
    }
}

/// 异步等待单个客户端接入命名管道，并在停机标志置位时取消等待并安全排空 OVERLAPPED。
fn accept_overlapped(handle: HANDLE, accept_event: HANDLE, shared: &RuntimeState) -> bool {
    unsafe { ResetEvent(accept_event) };
    let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
    ov.hEvent = accept_event;
    let connected = unsafe { ConnectNamedPipe(handle, &mut ov) };
    if connected != 0 {
        return !shared.shutdown_flag.load(Ordering::SeqCst);
    }
    let err = unsafe { GetLastError() };
    if err == ERROR_PIPE_CONNECTED {
        return !shared.shutdown_flag.load(Ordering::SeqCst);
    }
    if err != ERROR_IO_PENDING {
        return false;
    }
    loop {
        if shared.shutdown_flag.load(Ordering::SeqCst) {
            unsafe {
                CancelIoEx(handle, &ov);
                let mut dummy: u32 = 0;
                let _ = GetOverlappedResult(handle, &ov, &mut dummy, 1);
            }
            return false;
        }
        let wait = unsafe { WaitForSingleObject(accept_event, 100) };
        if wait == WAIT_OBJECT_0 {
            let mut dummy: u32 = 0;
            let ok = unsafe { GetOverlappedResult(handle, &ov, &mut dummy, 0) };
            return ok != 0 && !shared.shutdown_flag.load(Ordering::SeqCst);
        }
        if wait != WAIT_TIMEOUT {
            unsafe {
                CancelIoEx(handle, &ov);
                let mut dummy: u32 = 0;
                let _ = GetOverlappedResult(handle, &ov, &mut dummy, 1);
            }
            return false;
        }
    }
}

pub(super) fn run_server(endpoint: &str, shared: Arc<RuntimeState>) -> Result<()> {
    let wide: Vec<u16> = endpoint.encode_utf16().chain(std::iter::once(0)).collect();
    let accept_event = OwnedEvent::new_manual_reset()?;
    let sd = build_user_only_sd();
    let mut first = true;

    loop {
        if shared.shutdown_flag.load(Ordering::SeqCst) {
            break;
        }
        let is_first = first;
        let open_mode = PIPE_ACCESS_DUPLEX
            | FILE_FLAG_OVERLAPPED
            | if is_first {
                FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                0
            };

        let mut sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.as_ref().map_or(null_mut(), |s| s.0),
            bInheritHandle: 0,
        };
        let sa_ptr = if sd.is_some() { &mut sa as *mut _ } else { null() };

        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                open_mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                65536,
                65536,
                100,
                sa_ptr,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            let err = unsafe { GetLastError() };
            if is_first {
                ensure!(false, "CreateNamedPipeW 失败（错误码 {err}）");
            }
            eprintln!("警告：后续命名管道实例创建失败（错误码 {err}），退避重试");
            thread::sleep(Duration::from_millis(25));
            continue;
        }
        first = false;

        if !accept_overlapped(handle, accept_event.0, &shared) {
            unsafe { CloseHandle(handle) };
            if shared.shutdown_flag.load(Ordering::SeqCst) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
            continue;
        }

        let pipe = Arc::new(AsyncPipeHandle { handle });
        let Some(permit) = ConnectionPermit::try_acquire(&shared.active_clients) else {
            eprintln!("警告：本地客户端连接数已达上限，拒绝新命名管道连接");
            continue;
        };

        let (Ok(read_ev), Ok(write_ev)) =
            (OwnedEvent::new_manual_reset(), OwnedEvent::new_manual_reset())
        else {
            eprintln!("警告：创建异步读写事件句柄失败，跳过当前连接");
            continue;
        };
        let reader = OverlappedPipeReader {
            pipe: pipe.clone(),
            event: read_ev,
        };
        let writer = Arc::new(Mutex::new(OverlappedPipeWriter {
            pipe,
            event: write_ev,
        }));
        let s = shared.clone();
        // 全双工 Overlapped 管道支持后台推理与前景读循环并发运行，启用最新请求抢占。
        thread::spawn(move || {
            let _permit = permit;
            handle_client(reader, writer, s, false);
        });
    }
    thread::sleep(Duration::from_millis(25));
    Ok(())
}
