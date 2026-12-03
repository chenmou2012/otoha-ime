//! Windows 独立小狼毫（OtohaWeasel）样式配置同步。
//!
//! 将 Otoha Studio 中的「行内预编辑」与「候选栏方向」同步写入 `%APPDATA%\OtohaRime\weasel.custom.yaml`，
//! 并静默调用 `OtohaWeaselDeployer.exe /deploy` 热重载样式。
//!
//! 许可证：GPL-3.0-or-later

#[cfg(windows)]
use std::{fs, path::PathBuf, process::Command};

#[cfg(any(windows, test))]
pub(crate) fn upsert_weasel_custom_yaml(
    existing: &str,
    inline_preedit: bool,
    horizontal: bool,
) -> String {
    let inline_line = format!("  \"style/inline_preedit\": {inline_preedit}");
    let horiz_line = format!("  \"style/horizontal\": {horizontal}");

    let is_key = |line: &str, key: &str| -> bool {
        let t = line.trim_start();
        t.starts_with(&format!("\"{key}\":"))
            || t.starts_with(&format!("'{key}':"))
            || t.starts_with(&format!("{key}:"))
    };

    let mut out_lines: Vec<String> = Vec::new();
    let mut in_patch = false;
    let mut updated_inline = false;
    let mut updated_horiz = false;
    let mut patch_idx: Option<usize> = None;

    for raw_line in existing.trim_start_matches('\u{feff}').lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        let is_top_level = !line.is_empty() && !line.starts_with([' ', '\t', '#']);
        if patch_idx.is_none()
            && is_top_level
            && (trimmed == "patch:" || trimmed == "patch: {}")
        {
            in_patch = true;
            patch_idx = Some(out_lines.len());
            out_lines.push("patch:".to_owned());
            continue;
        }
        // 遇到下一个顶层键时退出 patch 块，避免误改文件其它顶层配置段。
        if in_patch && is_top_level {
            in_patch = false;
        }
        if in_patch && is_key(line, "style/inline_preedit") {
            if !updated_inline {
                out_lines.push(inline_line.clone());
                updated_inline = true;
            }
            continue;
        }
        if in_patch && is_key(line, "style/horizontal") {
            if !updated_horiz {
                out_lines.push(horiz_line.clone());
                updated_horiz = true;
            }
            continue;
        }
        out_lines.push(line.to_owned());
    }

    if let Some(idx) = patch_idx {
        let mut insert_pos = idx + 1;
        if !updated_inline {
            out_lines.insert(insert_pos, inline_line);
            insert_pos += 1;
        }
        if !updated_horiz {
            out_lines.insert(insert_pos, horiz_line);
        }
        let mut joined = out_lines.join("\n");
        joined.push('\n');
        joined
    } else if out_lines.iter().any(|l| !l.trim().is_empty()) {
        // 文件已有注释或其它顶层配置但尚无 patch 块时，保留原内容并在末尾追加 patch 块。
        if out_lines.last().is_some_and(|l| !l.trim().is_empty()) {
            out_lines.push(String::new());
        }
        out_lines.push("patch:".to_owned());
        out_lines.push(inline_line);
        out_lines.push(horiz_line);
        let mut joined = out_lines.join("\n");
        joined.push('\n');
        joined
    } else {
        format!(
            "# 由 Otoha Studio 自动同步（与偏好设置中的「行内预编辑」「候选栏方向」保持一致）\npatch:\n{inline_line}\n{horiz_line}\n"
        )
    }
}

#[cfg(windows)]
pub(crate) fn sync_windows_weasel_style(inline_preedit: bool, horizontal: bool) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let Ok(appdata) = std::env::var("APPDATA") else {
        return;
    };
    if appdata.is_empty() {
        return;
    }
    let rime_dir = PathBuf::from(appdata).join("OtohaRime");
    if fs::create_dir_all(&rime_dir).is_err() {
        return;
    }
    let custom_path = rime_dir.join("weasel.custom.yaml");
    let existing = fs::read_to_string(&custom_path).unwrap_or_default();
    let updated = upsert_weasel_custom_yaml(&existing, inline_preedit, horizontal);
    let tmp = rime_dir.join("weasel.custom.yaml.new");
    if fs::write(&tmp, updated.as_bytes()).is_ok() {
        let _ = fs::rename(&tmp, &custom_path);
    }

    // 静默触发独立版 OtohaWeaselDeployer.exe /deploy，使小狼毫立即热加载新样式
    if let Ok(exe) = std::env::current_exe()
        && let Some(app_root) = exe.parent().and_then(|p| p.parent())
    {
        let deployer = app_root.join("weasel").join("OtohaWeaselDeployer.exe");
        if deployer.is_file() {
            let _ = Command::new(&deployer)
                .arg("/deploy")
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::upsert_weasel_custom_yaml;

    #[test]
    fn upserts_weasel_custom_yaml_from_empty_and_preserves_other_keys() {
        let created = upsert_weasel_custom_yaml("", false, true);
        assert!(created.contains("patch:\n"));
        assert!(created.contains("  \"style/inline_preedit\": false\n"));
        assert!(created.contains("  \"style/horizontal\": true\n"));

        let custom = "patch:\n  style/font_point: 15\n  style/inline_preedit: false\n";
        let merged = upsert_weasel_custom_yaml(custom, true, false);
        assert!(merged.contains("  style/font_point: 15\n"));
        assert!(merged.contains("  \"style/inline_preedit\": true\n"));
        assert!(merged.contains("  \"style/horizontal\": false\n"));
        assert_eq!(merged.matches("style/inline_preedit").count(), 1);

        // 支持 patch: {} 写法并展开为块映射。
        let empty_patch = "patch: {}\n";
        let expanded = upsert_weasel_custom_yaml(empty_patch, false, true);
        assert!(expanded.starts_with("patch:\n"));
        assert!(expanded.contains("  \"style/inline_preedit\": false\n"));
        assert!(expanded.contains("  \"style/horizontal\": true\n"));

        // 保留既有注释或顶层配置并在末尾追加 patch 块。
        let commented =
            "# 用户自定义注释\ncustomization:\n  distribution_code_name: OtohaWeasel\n";
        let appended = upsert_weasel_custom_yaml(commented, true, true);
        assert!(appended.contains("# 用户自定义注释\n"));
        assert!(appended.contains("customization:\n"));
        assert!(appended.contains("patch:\n  \"style/inline_preedit\": true\n"));

        // patch 块之后的顶层配置段不受影响。
        let with_tail =
            "patch:\n  style/font_point: 14\nother_section:\n  style/inline_preedit: false\n";
        let kept_tail = upsert_weasel_custom_yaml(with_tail, true, false);
        assert!(kept_tail.contains("other_section:\n  style/inline_preedit: false\n"));
        assert!(kept_tail.contains(
            "patch:\n  \"style/inline_preedit\": true\n  \"style/horizontal\": false\n  style/font_point: 14\n"
        ));
    }
}
