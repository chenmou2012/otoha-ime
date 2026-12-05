//! Unix Domain Socket 本地监听（`0600` 权限 + `SO_PEERCRED` / `getpeereid` 同 UID 校验）。
//!
//! 许可证：GPL-3.0-or-later

use crate::{
    daemon::{router::handle_client, state::RuntimeState},
    ipc::ConnectionPermit,
};
use anyhow::{Result, ensure};
use otoha_protocol::lock::lock_exclusive;
use std::{
    fs,
    io::ErrorKind,
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileTypeExt, MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

static UNIX_STOP_SIGNALED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_unix_stop_signal(_sig: libc::c_int) {
    UNIX_STOP_SIGNALED.store(true, Ordering::SeqCst);
}

fn install_stop_signal_handlers() {
    UNIX_STOP_SIGNALED.store(false, Ordering::SeqCst);
    unsafe {
        libc::signal(
            libc::SIGTERM,
            handle_unix_stop_signal as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGINT,
            handle_unix_stop_signal as *const () as libc::sighandler_t,
        );
    }
}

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
    install_stop_signal_handlers();
    let path = PathBuf::from(endpoint);
    let my_uid = unsafe { libc::geteuid() };
    let mut bind_lock_guard = None;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
        let dir_name = parent.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if dir_name == "otoha" || dir_name.starts_with("otoha-") {
            let parent_meta = fs::symlink_metadata(parent)?;
            ensure!(
                !parent_meta.file_type().is_symlink() && parent_meta.is_dir(),
                "Unix 套接字父目录不能是符号链接或非目录：{}",
                parent.display()
            );
            ensure!(
                parent_meta.uid() == my_uid,
                "Unix 套接字父目录属主与当前用户不一致：{}",
                parent.display()
            );
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
            bind_lock_guard = lock_exclusive(&parent.join("worker.bind.lock")).ok();
        }
    }
    if let Ok(meta) = fs::symlink_metadata(&path) {
        ensure!(
            !meta.file_type().is_symlink(),
            "拒绝在符号链接路径上绑定 Unix 套接字：{}",
            path.display()
        );
        ensure!(
            meta.file_type().is_socket(),
            "拒绝覆盖非套接字路径：{}",
            path.display()
        );
        ensure!(
            UnixStream::connect(&path).is_err(),
            "OtohaRuntime 守护进程已在运行"
        );
        fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    drop(bind_lock_guard);
    listener.set_nonblocking(true)?;

    loop {
        if shared.shutdown_flag.load(Ordering::SeqCst) || UNIX_STOP_SIGNALED.load(Ordering::SeqCst)
        {
            shared.shutdown_flag.store(true, Ordering::SeqCst);
            break;
        }
        let mut pfd = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let prc = unsafe { libc::poll(&mut pfd, 1, 100) };
        if prc <= 0 {
            continue;
        }
        let stream = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::Interrupted => {
                continue;
            }
            Err(e) => {
                if shared.shutdown_flag.load(Ordering::SeqCst)
                    || UNIX_STOP_SIGNALED.load(Ordering::SeqCst)
                {
                    shared.shutdown_flag.store(true, Ordering::SeqCst);
                    break;
                }
                eprintln!("警告：Unix 监听接收连接失败（已忽略并继续监听）：{e}");
                thread::sleep(Duration::from_millis(10));
                continue;
            }
        };
        if shared.shutdown_flag.load(Ordering::SeqCst) || UNIX_STOP_SIGNALED.load(Ordering::SeqCst)
        {
            shared.shutdown_flag.store(true, Ordering::SeqCst);
            break;
        }
        let _ = stream.set_nonblocking(false);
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
