//! Unix Domain Socket 本地监听（`0600` 权限 + `SO_PEERCRED` 同 UID 校验）。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    daemon::{router::handle_client, state::RuntimeState},
    ipc::ConnectionPermit,
};
use anyhow::{Result, ensure};
use std::{
    fs,
    os::{
        fd::AsRawFd,
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    path::PathBuf,
    sync::{Arc, Mutex, atomic::Ordering},
    thread,
    time::Duration,
};

pub(super) fn run_server(endpoint: &str, shared: Arc<RuntimeState>) -> Result<()> {
    let path = PathBuf::from(endpoint);
    if path.exists() {
        ensure!(
            UnixStream::connect(&path).is_err(),
            "OtohaRuntime 守护进程已在运行"
        );
        fs::remove_file(&path)?;
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        if parent.file_name().is_some_and(|n| n == "otoha") {
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    for stream in listener.incoming() {
        if shared.shutdown_flag.load(Ordering::SeqCst) {
            break;
        }
        let stream = stream?;
        if shared.shutdown_flag.load(Ordering::SeqCst) {
            break;
        }
        let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        let rc = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut len,
            )
        };
        if rc != 0 || cred.uid != unsafe { libc::geteuid() } {
            continue;
        }
        let Some(permit) = ConnectionPermit::try_acquire(&shared.active_clients) else {
            eprintln!("警告：本地客户端连接数已达上限，拒绝新连接");
            continue;
        };
        let writer = Arc::new(Mutex::new(stream.try_clone()?));
        writer
            .lock()
            .unwrap()
            .set_write_timeout(Some(Duration::from_millis(100)))?;
        let s = shared.clone();
        thread::spawn(move || {
            let _permit = permit;
            handle_client(stream, writer, s, false);
        });
    }
    thread::sleep(Duration::from_millis(25));
    let _ = fs::remove_file(&path);
    Ok(())
}
