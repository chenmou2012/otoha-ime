//! `otohactl privacy` 与 `learning` 子命令处理实现。
//!
//! 许可证：GPL-3.0-or-later

use super::ExecIo;
use crate::{
    cli::{AppModeCmd, LearningCmd, OutputMode, PrivacyCmd},
    config_bridge,
    error::{CtlError, CtlResult},
    learning_bridge, paths,
};
use serde_json::{Value, json};
use std::io;

pub(super) fn handle_privacy(
    mode: OutputMode,
    ep: &str,
    action: PrivacyCmd,
    io: &mut ExecIo,
) -> CtlResult<()> {
    let cfg_path = paths::default_config_path();
    let db_path = paths::default_learning_db_path();
    match action {
        PrivacyCmd::Status => {
            let st = learning_bridge::get_learning_status(ep, &cfg_path, &db_path);
            let val = json!({
                "ok": true,
                "privacy_mode": st.privacy_mode,
                "learning_enabled": st.learning_enabled,
                "status": st,
            });
            let human = format!(
                "隐私模式（严格无痕 ZDR）：{} | 习惯学习：{} | 本地学习库：{}（已生效 {} / 待确认 {}）",
                if st.privacy_mode { "已开启" } else { "关闭" },
                if st.learning_enabled { "已启用" } else { "已停用" },
                if st.db_exists { "存在" } else { "无文件" },
                st.active_count,
                st.observing_count,
            );
            io.emit_result(mode, &val, Some(&human));
            Ok(())
        }
        PrivacyCmd::On => {
            let (online, resp) =
                config_bridge::patch_runtime_config(ep, &cfg_path, json!({ "privacy_mode": true }))
                    .map_err(CtlError::from_anyhow)?;
            let val = json!({
                "ok": true,
                "runtime_online": online,
                "privacy_mode": true,
                "config": resp.get("config").cloned().unwrap_or(Value::Null),
            });
            io.emit_result(
                mode,
                &val,
                Some("已开启严格无痕隐私模式（ZDR）：不读不写学习库、暂停统计并清空跨会话缓存"),
            );
            Ok(())
        }
        PrivacyCmd::Off => {
            let (online, resp) = config_bridge::patch_runtime_config(
                ep,
                &cfg_path,
                json!({ "privacy_mode": false }),
            )
            .map_err(CtlError::from_anyhow)?;
            let val = json!({
                "ok": true,
                "runtime_online": online,
                "privacy_mode": false,
                "config": resp.get("config").cloned().unwrap_or(Value::Null),
            });
            io.emit_result(mode, &val, Some("已关闭隐私模式，恢复既有学习记录与配置"));
            Ok(())
        }
    }
}

pub(super) fn handle_learning(
    mode: OutputMode,
    ep: &str,
    action: LearningCmd,
    io: &mut ExecIo,
) -> CtlResult<()> {
    let cfg_path = paths::default_config_path();
    let db_path = paths::default_learning_db_path();
    let stats_path = paths::default_stats_db_path();
    match action {
        LearningCmd::Status => {
            let st = learning_bridge::get_learning_status(ep, &cfg_path, &db_path);
            let val = json!({ "ok": true, "status": st });
            let human = format!(
                "习惯学习：{}（隐私模式：{}）| 已生效 {} 条 · 待确认 {} 条 | 墓碑 {} 条 | 体积 {} B",
                if st.learning_enabled { "启用" } else { "停用" },
                if st.privacy_mode { "开启" } else { "关闭" },
                st.active_count,
                st.observing_count,
                st.tombstone_count,
                st.db_bytes,
            );
            io.emit_result(mode, &val, Some(&human));
            Ok(())
        }
        LearningCmd::Enable => {
            let (online, resp) = config_bridge::patch_runtime_config(
                ep,
                &cfg_path,
                json!({ "learning_enabled": true }),
            )
            .map_err(CtlError::from_anyhow)?;
            let val = json!({
                "ok": true,
                "runtime_online": online,
                "learning_enabled": true,
                "config": resp.get("config").cloned().unwrap_or(Value::Null),
            });
            io.emit_result(mode, &val, Some("已启用用户输入习惯学习"));
            Ok(())
        }
        LearningCmd::Disable => {
            let (online, resp) = config_bridge::patch_runtime_config(
                ep,
                &cfg_path,
                json!({ "learning_enabled": false }),
            )
            .map_err(CtlError::from_anyhow)?;
            let val = json!({
                "ok": true,
                "runtime_online": online,
                "learning_enabled": false,
                "config": resp.get("config").cloned().unwrap_or(Value::Null),
            });
            io.emit_result(mode, &val, Some("已停用用户输入习惯学习"));
            Ok(())
        }
        LearningCmd::List {
            query,
            limit,
            offset,
        } => {
            let resp = learning_bridge::list_learned_entries(
                ep,
                &cfg_path,
                &db_path,
                query.as_deref(),
                limit,
                offset,
            )
            .map_err(CtlError::from_anyhow)?;
            let human = if mode == OutputMode::Human {
                if resp["privacy_mode"].as_bool().unwrap_or(false) {
                    Some("当前处于隐私无痕模式，不读取自动学习词条。".to_owned())
                } else if let Some(arr) = resp["entries"].as_array() {
                    if arr.is_empty() {
                        Some("暂无匹配的自动学习词条。".to_owned())
                    } else {
                        let mut lines = vec![format!(
                            "共 {} 条（当前展示 {} 条）：",
                            resp["total"].as_u64().unwrap_or(0),
                            arr.len()
                        )];
                        for item in arr {
                            let stage = if item["stage"].as_str() == Some("active") {
                                "已生效"
                            } else {
                                "待确认"
                            };
                            let exp = item["explicit_count"].as_u64().unwrap_or(0);
                            let req = item["required_count"].as_u64().unwrap_or(2);
                            let rej = item["reject_count"].as_u64().unwrap_or(0);
                            lines.push(format!(
                                "  {:<12} {:<16} [{}] 确认={}/{} 回退={} 来源={}",
                                item["word"].as_str().unwrap_or(""),
                                item["pinyin_key"].as_str().unwrap_or(""),
                                stage,
                                exp,
                                req,
                                rej,
                                item["origin"].as_str().unwrap_or(""),
                            ));
                        }
                        Some(lines.join("\n"))
                    }
                } else {
                    None
                }
            } else {
                None
            };
            io.emit_result(mode, &resp, human.as_deref());
            Ok(())
        }
        LearningCmd::Forget { pinyin_key, word } => {
            let resp = learning_bridge::forget_learned_entry(
                ep,
                &cfg_path,
                &db_path,
                &pinyin_key,
                &word,
            )
            .map_err(CtlError::from_anyhow)?;
            let msg = if resp["removed"].as_bool().unwrap_or(false) {
                format!("已遗忘词条「{word}」（{pinyin_key}）并阻止自动再次学回")
            } else {
                format!("未找到已学词条「{word}」，已写入防复活墓碑")
            };
            io.emit_result(mode, &resp, Some(&msg));
            Ok(())
        }
        LearningCmd::Clear { include_stats, yes } => {
            if !mode.is_machine() && !yes {
                use std::io::Write;
                let extra = if include_stats {
                    "及本地零明文打字统计（stats.sqlite3）"
                } else {
                    "（将保留手动自定义短语）"
                };
                eprint!("确认物理清除全部个人习惯学习记录{extra}？[y/N] ");
                let _ = io::stderr().flush();
                let mut line = String::new();
                let _ = io::stdin().read_line(&mut line);
                let ans = line.trim().to_ascii_lowercase();
                if ans != "y" && ans != "yes" {
                    return Err(CtlError::invalid_argument("已取消清除操作"));
                }
            }
            let resp = learning_bridge::clear_learning(
                ep,
                &cfg_path,
                &db_path,
                &stats_path,
                include_stats,
            )
            .map_err(CtlError::from_anyhow)?;
            let msg = if include_stats {
                "已物理清除全部个人学习记录与本地打字统计（已保留手动自定义短语）"
            } else {
                "已物理清除全部个人学习记录（已保留手动自定义短语）"
            };
            io.emit_result(mode, &resp, Some(msg));
            Ok(())
        }
        LearningCmd::AppModes { action } => match action {
            AppModeCmd::List => {
                let resp = learning_bridge::list_app_modes(ep, &cfg_path, &db_path)
                    .map_err(CtlError::from_anyhow)?;
                let human = if mode == OutputMode::Human {
                    let entries = resp["entries"].as_array().cloned().unwrap_or_default();
                    if entries.is_empty() {
                        Some("暂无已记录或手动固定的应用初始中英文规则。".to_owned())
                    } else {
                        let mut lines = vec![format!(
                            "按应用初始中英文（自动学习：{}，共 {} 个应用）：",
                            if resp["auto_app_mode_enabled"].as_bool().unwrap_or(true) {
                                "开启"
                            } else {
                                "关闭"
                            },
                            entries.len(),
                        )];
                        for item in &entries {
                            let app = item["app"].as_str().unwrap_or("");
                            let eff = if item["effective_mode"].as_str() == Some("en") {
                                "英文"
                            } else {
                                "中文"
                            };
                            let src = match item["override_mode"].as_str() {
                                Some("en") => "手动固定英文",
                                Some("zh") => "手动固定中文",
                                _ => match item["learned_mode"].as_str() {
                                    Some("en") => "自动学习→英文",
                                    Some("zh") => "自动学习→中文",
                                    _ => "样本积累中",
                                },
                            };
                            let en_pct = (item["en_ratio"].as_f64().unwrap_or(0.0) * 100.0).round();
                            lines.push(format!(
                                "  {app:<24} 生效={eff}  [{src}]  英文占比={en_pct:.0}%"
                            ));
                        }
                        Some(lines.join("\n"))
                    }
                } else {
                    None
                };
                io.emit_result(mode, &resp, human.as_deref());
                Ok(())
            }
            AppModeCmd::Set { app, mode: target } => {
                let resp =
                    learning_bridge::set_app_mode_override(ep, &cfg_path, &app, &target)
                        .map_err(CtlError::from_anyhow)?;
                let label = match target.trim().to_ascii_lowercase().as_str() {
                    "en" => "固定初始英文",
                    "zh" => "固定初始中文",
                    _ => "恢复自动学习",
                };
                let msg = format!("已将应用「{}」设为{label}", app.trim());
                io.emit_result(mode, &resp, Some(&msg));
                Ok(())
            }
            AppModeCmd::Reset { app } => {
                let resp = learning_bridge::reset_app_mode(ep, &cfg_path, &db_path, app.as_deref())
                    .map_err(CtlError::from_anyhow)?;
                let msg = match app.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(name) => format!("已重置应用「{name}」的自动学习中英文统计"),
                    None => "已重置全部应用的自动学习中英文统计（手动固定偏好已保留）".to_owned(),
                };
                io.emit_result(mode, &resp, Some(&msg));
                Ok(())
            }
        },
    }
}
