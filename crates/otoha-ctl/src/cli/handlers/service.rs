//! `otohactl service` 子命令处理实现。
//!
//! 许可证：GPL-3.0-or-later

use super::ExecIo;
use crate::{
    cli::{OutputMode, ServiceCmd},
    config_bridge,
    error::{CtlError, CtlResult},
    ipc, paths, service,
    updater::platform::launch_windows_uninstaller,
};
use serde_json::json;

pub(super) fn handle_service(
    mode: OutputMode,
    ep: &str,
    action: ServiceCmd,
    io: &mut ExecIo,
) -> CtlResult<()> {
    match action {
        ServiceCmd::Ensure { quiet } => {
            let state_path = paths::default_updater_state_path();
            let outcome = service::ensure_runtime(ep, &state_path, quiet);
            let ok = !matches!(outcome, service::BootstrapOutcome::FailedNotified { .. });
            let val = json!({
                "ok": ok,
                "result": outcome,
            });
            if !ok {
                let msg = val["result"]["last_error"]
                    .as_str()
                    .unwrap_or("拉起 otoha-runtime 失败")
                    .to_owned();
                return Err(CtlError::runtime_offline(msg));
            }
            io.emit_result(mode, &val, Some("otoha-runtime 已就绪"));
            Ok(())
        }
        ServiceCmd::Start => {
            if ipc::get_status(ep).is_ok() {
                let val = json!({"ok": true, "message": "otoha-runtime 已在运行"});
                io.emit_result(mode, &val, Some("otoha-runtime 已在运行"));
                return Ok(());
            }
            service::spawn_platform_worker(ep).map_err(CtlError::from_anyhow)?;
            let val = json!({"ok": true, "message": "已启动 otoha-runtime"});
            io.emit_result(mode, &val, Some("已启动 otoha-runtime"));
            Ok(())
        }
        ServiceCmd::Stop => {
            let msg = service::stop_runtime(ep).map_err(CtlError::from_anyhow)?;
            io.emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
            Ok(())
        }
        ServiceCmd::Restart => {
            let msg = service::restart_runtime(ep).map_err(CtlError::from_anyhow)?;
            io.emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
            Ok(())
        }
        ServiceCmd::Status => {
            let st = service::query_service_status(ep);
            let val = serde_json::to_value(&st).map_err(|e| CtlError::internal(e.to_string()))?;
            let human = format!(
                "平台: {} ({}) | runtime: {} | 服务: {}/{} | 定时更新: {}/{}",
                st.platform,
                st.manager,
                if st.runtime_online { "在线" } else { "离线" },
                if st.runtime_service_installed { "已装" } else { "未装" },
                if st.runtime_service_enabled { "已启" } else { "未启" },
                if st.update_timer_installed { "已装" } else { "未装" },
                if st.update_timer_enabled { "已启" } else { "未启" },
            );
            io.emit_result(mode, &val, Some(&human));
            Ok(())
        }
        ServiceCmd::Install { enable_timer } => {
            let cfg_path = paths::default_config_path();
            let (_, upd_cfg) = config_bridge::load_updater_config(ep, &cfg_path);
            let should_enable_timer =
                enable_timer || (upd_cfg.consent_decided && upd_cfg.update_check_enabled);
            let msg = service::install_services(should_enable_timer)
                .map_err(CtlError::from_anyhow)?;
            io.emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
            Ok(())
        }
        ServiceCmd::Uninstall => {
            let msg = service::uninstall_services().map_err(CtlError::from_anyhow)?;
            io.emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
            Ok(())
        }
        ServiceCmd::ReloadFrontend { restart } => {
            let msg = service::reload_frontend(restart).map_err(CtlError::from_anyhow)?;
            io.emit_result(mode, &json!({"ok": true, "message": msg}), Some(&msg));
            Ok(())
        }
        ServiceCmd::UninstallApp => {
            launch_windows_uninstaller().map_err(CtlError::from_anyhow)?;
            let msg = "已拉起 Otoha Windows 卸载程序";
            io.emit_result(mode, &json!({"ok": true, "message": msg}), Some(msg));
            Ok(())
        }
    }
}
