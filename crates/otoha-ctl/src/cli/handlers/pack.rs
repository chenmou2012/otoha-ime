//! `otohactl lexicon` 与 `otohactl rule` 子命令处理实现（官方 OLP / ORP 扩展包管理）。
//!
//! 许可证：GPL-3.0-or-later

use super::{ExecIo, build_updater, ensure_ipc_ok, map_ipc_err};
use crate::{
    cli::{LexiconCmd, OutputMode, RuleCmd},
    error::CtlResult,
    ipc, workflow,
};
use serde_json::{Value, json};

pub(super) async fn handle_lexicon(
    mode: OutputMode,
    ep: &str,
    action: LexiconCmd,
    io: &mut ExecIo,
) -> CtlResult<()> {
    match action {
        LexiconCmd::List => {
            let res = ipc::list_lexicon_packs(ep).map_err(map_ipc_err)?;
            let human = if mode == OutputMode::Human {
                let mut lines = Vec::new();
                if let Some(arr) = res["packs"].as_array() {
                    if arr.is_empty() {
                        lines.push("当前未安装任何扩展词库包（OLP）。".to_owned());
                    } else {
                        for p in arr {
                            let mark = if p["enabled"].as_bool().unwrap_or(false) {
                                "*"
                            } else {
                                " "
                            };
                            let id = p["lexicon_id"].as_str().unwrap_or("");
                            let ver = p["version"].as_str().unwrap_or("");
                            let name = p["display_name"].as_str().unwrap_or(id);
                            lines.push(format!("{mark} {id} v{ver}  ({name})"));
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
        LexiconCmd::Remote => {
            let updater = build_updater(ep)?;
            let snap = updater.snapshot();
            let lexicons = snap
                .catalog
                .as_ref()
                .map(|c| serde_json::to_value(&c.lexicons).unwrap_or(Value::Null))
                .unwrap_or(Value::Null);
            let val = json!({
                "ok": true,
                "catalog_loaded": snap.catalog.is_some(),
                "lexicons": lexicons,
            });
            let human = if mode == OutputMode::Human {
                if let Some(cat) = &snap.catalog {
                    if cat.lexicons.releases.is_empty() {
                        Some("当前官方目录未收录扩展词库包。".to_owned())
                    } else {
                        let lines: Vec<String> = cat
                            .lexicons
                            .releases
                            .iter()
                            .map(|l| {
                                format!(
                                    "  {} v{} [{}] - {}",
                                    l.lexicon_id, l.version, l.role, l.display_name
                                )
                            })
                            .collect();
                        Some(lines.join("\n"))
                    }
                } else {
                    Some("本地尚无已验签目录，请先运行 otohactl update check".to_owned())
                }
            } else {
                None
            };
            io.emit_result(mode, &val, human.as_deref());
            Ok(())
        }
        LexiconCmd::Import { path, no_enable } => {
            let res = ipc::import_lexicon_pack(ep, &path, !no_enable).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "导入扩展词库包失败")?;
            io.emit_result(mode, &res, Some("扩展词库包已导入"));
            Ok(())
        }
        LexiconCmd::Install {
            lexicon_id,
            no_enable,
        } => {
            let updater = build_updater(ep)?;
            let res = workflow::download_and_install_lexicon_pack(
                ep,
                &updater,
                &lexicon_id,
                !no_enable,
                |ev| io.emit_progress(mode, &ev),
            )
            .await?;
            io.emit_result(mode, &res, Some("官方扩展词库包已下载并安装"));
            Ok(())
        }
        LexiconCmd::Remove { lexicon_id } => {
            let res = ipc::remove_lexicon_pack(ep, &lexicon_id).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "卸载扩展词库包失败")?;
            let msg = format!("已卸载扩展词库包 {lexicon_id}");
            io.emit_result(mode, &res, Some(&msg));
            Ok(())
        }
    }
}

pub(super) async fn handle_rule(
    mode: OutputMode,
    ep: &str,
    action: RuleCmd,
    io: &mut ExecIo,
) -> CtlResult<()> {
    match action {
        RuleCmd::List => {
            let res = ipc::list_rule_packs(ep).map_err(map_ipc_err)?;
            let human = if mode == OutputMode::Human {
                let mut lines = Vec::new();
                if let Some(arr) = res["packs"].as_array() {
                    if arr.is_empty() {
                        lines.push("当前未安装任何规则包（ORP）。".to_owned());
                    } else {
                        for p in arr {
                            let mark = if p["enabled"].as_bool().unwrap_or(false) {
                                "*"
                            } else {
                                " "
                            };
                            let id = p["rule_id"].as_str().unwrap_or("");
                            let ver = p["version"].as_str().unwrap_or("");
                            let name = p["display_name"].as_str().unwrap_or(id);
                            lines.push(format!("{mark} {id} v{ver}  ({name})"));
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
        RuleCmd::Remote => {
            let updater = build_updater(ep)?;
            let snap = updater.snapshot();
            let rules = snap
                .catalog
                .as_ref()
                .map(|c| serde_json::to_value(&c.rules).unwrap_or(Value::Null))
                .unwrap_or(Value::Null);
            let val = json!({
                "ok": true,
                "catalog_loaded": snap.catalog.is_some(),
                "rules": rules,
            });
            let human = if mode == OutputMode::Human {
                if let Some(cat) = &snap.catalog {
                    if cat.rules.releases.is_empty() {
                        Some("当前官方目录未收录规则包。".to_owned())
                    } else {
                        let lines: Vec<String> = cat
                            .rules
                            .releases
                            .iter()
                            .map(|r| format!("  {} v{} - {}", r.rule_id, r.version, r.display_name))
                            .collect();
                        Some(lines.join("\n"))
                    }
                } else {
                    Some("本地尚无已验签目录，请先运行 otohactl update check".to_owned())
                }
            } else {
                None
            };
            io.emit_result(mode, &val, human.as_deref());
            Ok(())
        }
        RuleCmd::Import { path, no_enable } => {
            let res = ipc::import_rule_pack(ep, &path, !no_enable).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "导入规则包失败")?;
            io.emit_result(mode, &res, Some("规则包已导入"));
            Ok(())
        }
        RuleCmd::Install { rule_id, no_enable } => {
            let updater = build_updater(ep)?;
            let res = workflow::download_and_install_rule_pack(
                ep,
                &updater,
                &rule_id,
                !no_enable,
                |ev| io.emit_progress(mode, &ev),
            )
            .await?;
            io.emit_result(mode, &res, Some("官方规则包已下载并安装"));
            Ok(())
        }
        RuleCmd::Remove { rule_id } => {
            let res = ipc::remove_rule_pack(ep, &rule_id).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "卸载规则包失败")?;
            let msg = format!("已卸载规则包 {rule_id}");
            io.emit_result(mode, &res, Some(&msg));
            Ok(())
        }
    }
}
