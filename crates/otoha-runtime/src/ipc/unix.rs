//! Unix Domain Socket 本地监听（`0600` 权限 + `SO_PEERCRED` / `getpeereid` 同 UID 校验）。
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

fn peer_uid_matches(stream: &UnixStream) -> bool {
    #[cfg(target_os = "macos")]
    {
        let mut euid: libc::uid_t = 0;
        let mut egid: libc::gid_t = 0;
        let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut euid, &mut egid) };
        rc == 0 && euid == unsafe { libc::geteuid() }
    }
    #[cfg(not(target_os = "macos"))]
    {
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
        rc == 0 && cred.uid == unsafe { libc::geteuid() }
    }
}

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
        // 单次 accept 失败（如对端中途断开或瞬时文件描述符不足）不应导致整个守护进程退出。
        let stream = match stream {
            Ok(s) => s,
            Err(e) => {
                if shared.shutdown_flag.load(Ordering::SeqCst) {
                    break;
                }
                eprintln!("警告：Unix 监听接收连接失败（已忽略并继续监听）：{e}");
                thread::sleep(Duration::from_millis(10));
                continue;
            }
        };
        if shared.shutdown_flag.load(Ordering::SeqCst) {
            break;
        }
        if !peer_uid_matches(&stream) {
            continue;
        }
        let Some(permit) = ConnectionPermit::try_acquire(&shared.active_clients) else {
            eprintln!("警告：本地客户端连接数已达上限，拒绝新连接");
            continue;
        };
        let Ok(cloned) = stream.try_clone() else {
            continue;
        };
        if cloned
            .set_write_timeout(Some(Duration::from_millis(100)))
            .is_err()
        {
            continue;
        }
        let writer = Arc::new(Mutex::new(cloned));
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
