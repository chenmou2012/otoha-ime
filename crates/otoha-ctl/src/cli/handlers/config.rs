//! `otohactl config`、`scheme`、`phrases` 与 `stats` 子命令处理实现。
//!
//! 许可证：GPL-3.0-or-later

use super::{ExecIo, ensure_ipc_ok, map_ipc_err, parse_cli_scalar_value};
use crate::{
    cli::{ConfigCmd, KeymapCmd, OutputMode, PhrasesCmd, SchemeCmd, StatsCmd},
    config_bridge,
    error::{CtlError, CtlResult},
    ipc, paths,
};
use serde_json::{Value, json};

pub(super) fn handle_config(
    mode: OutputMode,
    ep: &str,
    action: ConfigCmd,
    io: &mut ExecIo,
) -> CtlResult<()> {
    let cfg_path = paths::default_config_path();
    match action {
        ConfigCmd::Get { key } => {
            let (online, cfg) = config_bridge::load_runtime_config(ep, &cfg_path);
            let cfg_val =
                serde_json::to_value(&cfg).map_err(|e| CtlError::internal(e.to_string()))?;
            if let Some(k) = key {
                let item = cfg_val.get(&k).cloned().ok_or_else(|| {
                    CtlError::invalid_argument(format!("配置中不存在字段：{k}"))
                })?;
                let out = json!({"ok": true, "key": k, "value": item, "runtime_online": online});
                io.emit_result(mode, &out, Some(&item.to_string()));
                return Ok(());
            }
            if online && let Ok(raw) = ipc::get_config(ep) {
                io.emit_result(mode, &raw, None);
                return Ok(());
            }
            let out = json!({
                "type": "config",
                "ok": true,
                "runtime_online": online,
                "config_version": 0,
                "config": cfg_val,
            });
            io.emit_result(mode, &out, None);
            Ok(())
        }
        ConfigCmd::Set { key, value } => {
            const VALID_CONFIG_PATCH_KEYS: &[&str] = &[
                "enabled",
                "input_scheme",
                "fuzzy_pinyin",
                "beam_width",
                "beam_prune_gap",
                "beam_prune_gap_auto",
                "max_segmentation_paths",
                "second_sentence_margin",
                "second_sentence_margin_auto",
                "max_word_candidates",
                "partial_completion_enabled",
                "abbr_pinyin_enabled",
                "sentence_cycle_key",
                "sentence_cycle_diff_badge",
                "sentence_cycle_hint_margin",
                "sentence_cycle_hint_delay_ms",
                "traditional_chinese",
                "punct_auto_commit",
                "punct_auto_commit_keys",
                "smart_number_punct",
                "comma_period_paging",
                "select_char_brackets",
                "candidate_nav_mode",
                "candidate_page_size",
                "inline_preedit",
                "candidate_underline",
                "tools_enabled",
                "stats_enabled",
                "learning_enabled",
                "context_disambiguation_enabled",
                "inference_backend",
                "privacy_mode",
                "auto_app_mode_enabled",
                "app_mode_overrides",
                "excluded_apps",
                "stats_excluded_apps",
                "updater",
            ];
            let trimmed_key = key.trim();
            if !VALID_CONFIG_PATCH_KEYS.contains(&trimmed_key) {
                return Err(CtlError::invalid_argument(format!(
                    "未知或不可写配置项：{trimmed_key}"
                )));
            }
            let parsed = parse_cli_scalar_value(&value);
            let mut map = serde_json::Map::new();
            map.insert(trimmed_key.to_owned(), parsed);
            let (_, resp) = config_bridge::patch_runtime_config(ep, &cfg_path, Value::Object(map))
                .map_err(CtlError::from_anyhow)?;
            let msg = format!("已更新配置项 {trimmed_key}");
            io.emit_result(mode, &resp, Some(&msg));
            Ok(())
        }
        ConfigCmd::Patch { stdin } => {
            if !stdin {
                return Err(CtlError::invalid_argument(
                    "config patch 需要通过 --stdin 传入 JSON 补丁",
                ));
            }
            let patch: Value = io.read_stdin_json()?;
            let (_, resp) = config_bridge::patch_runtime_config(ep, &cfg_path, patch)
                .map_err(CtlError::from_anyhow)?;
            io.emit_result(mode, &resp, Some("已应用配置补丁"));
            Ok(())
        }
    }
}

pub(super) fn handle_scheme(
    mode: OutputMode,
    ep: &str,
    action: SchemeCmd,
    io: &mut ExecIo,
) -> CtlResult<()> {
    match action {
        SchemeCmd::List => {
            let res = ipc::list_schemes(ep).map_err(map_ipc_err)?;
            io.emit_result(mode, &res, None);
            Ok(())
        }
        SchemeCmd::Use { scheme_id } => {
            const VALID_SCHEMES: &[&str] = &[
                "full_pinyin",
                "flypy",
                "zrm",
                "mspy",
                "sogou",
                "abc",
                "ziguang",
                "jiajia",
                "custom",
            ];
            let normalized = scheme_id.trim().to_ascii_lowercase();
            if !VALID_SCHEMES.contains(&normalized.as_str()) {
                return Err(CtlError::invalid_argument(format!(
                    "未知输入方案：{scheme_id}（可选值：{}）",
                    VALID_SCHEMES.join(", ")
                )));
            }
            let cfg_path = paths::default_config_path();
            let (_, resp) = config_bridge::patch_runtime_config(
                ep,
                &cfg_path,
                json!({ "input_scheme": normalized }),
            )
            .map_err(CtlError::from_anyhow)?;
            let msg = format!("已切换输入方案为 {normalized}");
            io.emit_result(mode, &resp, Some(&msg));
            Ok(())
        }
        SchemeCmd::Keymap { action } => match action {
            KeymapCmd::Get => {
                let res = ipc::get_custom_keymap(ep).map_err(map_ipc_err)?;
                ensure_ipc_ok(&res, "读取自定义双拼键位失败")?;
                io.emit_result(mode, &res, None);
                Ok(())
            }
            KeymapCmd::Set { stdin } => {
                if !stdin {
                    return Err(CtlError::invalid_argument(
                        "scheme keymap set 需要通过 --stdin 传入键位 JSON",
                    ));
                }
                let km: otoha_protocol::DoublePinyinDef = io.read_stdin_json()?;
                let km_val = serde_json::to_value(&km).map_err(|e| {
                    CtlError::invalid_argument(format!("序列化键位 JSON 失败：{e}"))
                })?;
                let res = ipc::save_custom_keymap(ep, km_val).map_err(map_ipc_err)?;
                ensure_ipc_ok(&res, "保存自定义双拼键位失败")?;
                io.emit_result(mode, &res, Some("已保存自定义双拼键位"));
                Ok(())
            }
        },
    }
}

pub(super) fn handle_phrases(
    mode: OutputMode,
    ep: &str,
    action: PhrasesCmd,
    io: &mut ExecIo,
) -> CtlResult<()> {
    match action {
        PhrasesCmd::List => {
            let res = ipc::get_user_phrases(ep).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "读取用户短语失败")?;
            io.emit_result(mode, &res, None);
            Ok(())
        }
        PhrasesCmd::Save { stdin } => {
            if !stdin {
                return Err(CtlError::invalid_argument(
                    "phrases save 需要通过 --stdin 传入短语 JSON 数组",
                ));
            }
            let raw_val: Value = io.read_stdin_json()?;
            let arr_val = if raw_val.is_array() {
                raw_val
            } else if let Some(inner) = raw_val.get("phrases").filter(|v| v.is_array()) {
                inner.clone()
            } else {
                return Err(CtlError::invalid_argument(
                    "phrases save 仅接受短语 JSON 数组或 {\"phrases\": [...]}",
                ));
            };
            let parsed: Vec<otoha_protocol::UserPhrase> = serde_json::from_value(arr_val)
                .map_err(|e| CtlError::invalid_argument(format!("解析用户短语 JSON 失败：{e}")))?;
            let validated = serde_json::to_value(&parsed)
                .map_err(|e| CtlError::internal(e.to_string()))?;
            let res = ipc::save_user_phrases(ep, validated).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "保存用户短语失败")?;
            io.emit_result(mode, &res, Some("已保存用户短语"));
            Ok(())
        }
        PhrasesCmd::Import { stdin, merge } => {
            if !stdin {
                return Err(CtlError::invalid_argument(
                    "phrases import 需要通过 --stdin 传入短语文本",
                ));
            }
            let raw_text = io.read_stdin_string()?;
            let res = ipc::import_user_phrases(ep, &raw_text, merge).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "导入用户短语失败")?;
            io.emit_result(mode, &res, Some("已导入用户短语"));
            Ok(())
        }
    }
}

pub(super) fn handle_stats(
    mode: OutputMode,
    ep: &str,
    action: StatsCmd,
    io: &mut ExecIo,
) -> CtlResult<()> {
    match action {
        StatsCmd::Show { range } => {
            let res = ipc::get_stats(ep, &range).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "查询打字统计失败")?;
            io.emit_result(mode, &res, None);
            Ok(())
        }
        StatsCmd::Export { range, format } => {
            let res = ipc::export_stats(ep, &range, &format).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "导出打字统计失败")?;
            io.emit_result(mode, &res, None);
            Ok(())
        }
        StatsCmd::Reset => {
            let res = ipc::reset_stats(ep).map_err(map_ipc_err)?;
            ensure_ipc_ok(&res, "清空打字统计失败")?;
            io.emit_result(mode, &res, Some("已清空本地脱敏打字统计"));
            Ok(())
        }
    }
}
