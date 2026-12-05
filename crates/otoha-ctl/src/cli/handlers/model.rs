//! `otohactl model` 子命令处理实现。
//!
//! 许可证：GPL-3.0-or-later

use super::{ExecIo, build_updater, map_ipc_err};
use crate::{
    cli::{ModelCmd, OutputMode},
    error::{CtlError, CtlResult},
    ipc, workflow,
};
use serde_json::{Value, json};

pub(super) async fn handle_model(
    mode: OutputMode,
    ep: &str,
    action: ModelCmd,
    io: &mut ExecIo,
) -> CtlResult<()> {
    match action {
        ModelCmd::List => {
            let res = ipc::list_models(ep).map_err(map_ipc_err)?;
            let human = if mode == OutputMode::Human {
                let mut lines = Vec::new();
                if let Some(arr) = res["models"].as_array() {
                    if arr.is_empty() {
                        lines.push("当前未安装任何本地模型包。".to_owned());
                    } else {
                        for m in arr {
                            let mark = if m["active"].as_bool().unwrap_or(false) {
                                "*"
                            } else {
                                " "
                            };
                            let id = m["id"].as_str().unwrap_or("");
                            let name = m["display_name"].as_str().unwrap_or(id);
                            lines.push(format!("{mark} {id}  ({name})"));
                        }
                    }
                }
                Some(lines.join("\n"))
            } else {
                None
            };
            io.emit_result(mode, &res, human.as_deref());
            Ok(())
        }
        ModelCmd::Remote => {
            let updater = build_updater(ep)?;
            let snap = updater.snapshot();
            let models = snap
                .catalog
                .as_ref()
                .map(|c| serde_json::to_value(&c.models).unwrap_or(Value::Null))
                .unwrap_or(Value::Null);
            let val = json!({
                "ok": true,
                "catalog_loaded": snap.catalog.is_some(),
                "models": models,
            });
            let human = if mode == OutputMode::Human {
                if let Some(cat) = &snap.catalog {
                    let mut lines = Vec::new();
                    for m in &cat.models.releases {
                        let pref = if m.preferred { " [官方首选]" } else { "" };
                        lines.push(format!(
                            "  {} ({} · {}){} - {}",
                            m.model_id, m.track, m.version, pref, m.display_name
                        ));
                    }
                    Some(lines.join("\n"))
                } else {
                    Some("本地尚无已验签目录，请先运行 otohactl update check".to_owned())
                }
            } else {
                None
            };
            io.emit_result(mode, &val, human.as_deref());
            Ok(())
        }
        ModelCmd::Import { path, switch } => {
            let mut res = ipc::import_model(ep, &path).map_err(map_ipc_err)?;
            if !res["ok"].as_bool().unwrap_or(false) {
                return Err(CtlError::internal(
                    res["error"].as_str().unwrap_or("导入模型失败"),
                ));
            }
            let auto_activated = res["auto_activated"].as_bool().unwrap_or(false);
            let mut switched = auto_activated;
            if let Some(mid) = res["model_id"].as_str().filter(|s| !s.is_empty()) {
                if switch && !auto_activated {
                    let sw = ipc::switch_model(ep, mid).map_err(map_ipc_err)?;
                    if !sw["ok"].as_bool().unwrap_or(false) {
                        return Err(CtlError::internal(
                            sw["error"].as_str().unwrap_or("热激活导入模型失败"),
                        ));
                    }
                    switched = true;
                }
                if switched
                    && let Ok(updater) = build_updater(ep)
                {
                    updater.note_manual_model_switch(mid);
                }
            }
            if let Some(obj) = res.as_object_mut() {
                obj.insert("switched".to_owned(), json!(switched));
            }
            io.emit_result(mode, &res, Some("模型包已导入"));
            Ok(())
        }
        ModelCmd::Install {
            model_id,
            no_switch,
        } => {
            let updater = build_updater(ep)?;
            let snap = workflow::download_and_install_model(
                ep,
                &updater,
                model_id.as_deref(),
                !no_switch,
                |ev| io.emit_progress(mode, &ev),
            )
            .await?;
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            io.emit_result(mode, &val, Some("在线模型下载与安装完成"));
            Ok(())
        }
        ModelCmd::Switch { model_id } => {
            let res = ipc::switch_model(ep, &model_id).map_err(map_ipc_err)?;
            if !res["ok"].as_bool().unwrap_or(false) {
                return Err(CtlError::internal(
                    res["error"].as_str().unwrap_or("切换模型失败"),
                ));
            }
            if let Ok(updater) = build_updater(ep) {
                updater.note_manual_model_switch(&model_id);
            }
            let msg = format!("已热切换至模型 {model_id}");
            io.emit_result(mode, &res, Some(&msg));
            Ok(())
        }
        ModelCmd::Rollback => {
            let updater = build_updater(ep)?;
            let snap = workflow::rollback_previous_model(ep, &updater)?;
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            io.emit_result(mode, &val, Some("已回滚至上一版本模型"));
            Ok(())
        }
        ModelCmd::Unpin => {
            let updater = build_updater(ep)?;
            let snap = updater.unpin_model().map_err(CtlError::from_anyhow)?;
            let val = serde_json::to_value(&snap).map_err(|e| CtlError::internal(e.to_string()))?;
            io.emit_result(mode, &val, Some("已解除模型钉选，恢复自动跟随官方首选"));
            Ok(())
        }
    }
}
