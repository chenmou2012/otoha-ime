//! 本地 `otoha-runtime` 守护进程连接、平滑重启与远程特性开关同步工具。
//!
//! 许可证：GPL-3.0-or-later

use crate::{ipc, runtime_guard, updater::UpdaterService};
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::process::Command;

pub(crate) fn endpoint() -> String {
    ipc::default_endpoint()
}

pub(crate) fn studio_ui_prefs_path() -> PathBuf {
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("otoha/studio_ui.json");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        PathBuf::from(home).join(".config/otoha/studio_ui.json")
    }
    #[cfg(windows)]
    {
        let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
        PathBuf::from(appdata).join("Otoha").join("studio_ui.json")
    }
}

/// 跨平台平滑重启本地 `otoha-runtime` 守护进程（供命令与托盘菜单复用）。
pub(crate) fn restart_worker_blocking() -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        let ep = endpoint();
        let status = Command::new("systemctl")
            .args(["--user", "restart", "otoha-worker.service"])
            .status();
        if let Ok(st) = status
            && st.success()
        {
            return Ok("已通过 systemd 重启 otoha-worker.service".to_owned());
        }
        if ipc::get_status(&ep).is_ok() {
            let _ = ipc::shutdown_worker(&ep);
            for _ in 0..25 {
                std::thread::sleep(std::time::Duration::from_millis(80));
                if ipc::get_status(&ep).is_err() {
                    break;
                }
            }
        }
        runtime_guard::spawn_linux_worker(&ep)?;
        Ok("已重新拉起本地 otoha-runtime 后台服务".to_owned())
    }
    #[cfg(windows)]
    {
        let ep = endpoint();
        if ipc::get_status(&ep).is_ok() {
            let _ = ipc::shutdown_worker(&ep);
            for _ in 0..25 {
                std::thread::sleep(std::time::Duration::from_millis(80));
                if ipc::get_status(&ep).is_err() {
                    break;
                }
            }
        }
        runtime_guard::spawn_windows_worker(&ep)?;
        Ok("已重新拉起本地 otoha-runtime.exe 后台服务".to_owned())
    }
    #[cfg(target_os = "macos")]
    {
        let ep = endpoint();
        if ipc::get_status(&ep).is_ok() {
            let _ = ipc::shutdown_worker(&ep);
            for _ in 0..25 {
                std::thread::sleep(std::time::Duration::from_millis(80));
                if ipc::get_status(&ep).is_err() {
                    break;
                }
            }
        }
        runtime_guard::spawn_macos_worker(&ep)?;
        Ok("已重新拉起本地 otoha-runtime 后台服务".to_owned())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        Err("当前平台暂不支持自动重启守护进程".to_owned())
    }
}

/// 通过本地 IPC 探测当前活跃模型 ID 与运行时版本（离线时回退为内置版本）。
pub(crate) fn query_runtime_identity() -> (bool, String, String) {
    let ep = endpoint();
    match ipc::get_status(&ep) {
        Ok(st) => {
            let mid = st["model_id"].as_str().unwrap_or("").to_owned();
            let rt_ver = st["runtime_version"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(env!("CARGO_PKG_VERSION"))
                .to_owned();
            (true, mid, rt_ver)
        }
        Err(_) => (false, String::new(), env!("CARGO_PKG_VERSION").to_owned()),
    }
}

/// 将已验签更新目录中的远程特性开关（如 `short_lexicon_only`）通过本地 IPC 同步至 `otoha-runtime`。
pub(crate) fn sync_remote_feature_flags_blocking(ep: &str, updater: &UpdaterService) -> bool {
    let Ok(cfg_resp) = ipc::get_config(ep) else {
        return false;
    };
    let current_enabled = cfg_resp["config"]["classic_short_lexicon_enabled"]
        .as_bool()
        .unwrap_or(false);
    let Some((patch, target_enabled, target_max_chars)) =
        updater.compute_runtime_feature_flag_patch(current_enabled)
    else {
        return false;
    };
    if let Ok(resp) = ipc::update_config(ep, patch)
        && resp["ok"].as_bool().unwrap_or(false)
    {
        updater.mark_runtime_feature_flags_synced(target_enabled, target_max_chars);
        return true;
    }
    false
}
