//! Linux / macOS 自托管便携安装目录的原子程序升级与健康检查回滚实现。
//!
//! 布局约定（Linux，根目录默认 `~/.otoha`，支持 `OTOHA_HOME` 覆盖）：
//! - `<home>/current -> releases/<version>`（原子切换软链）
//! - `<home>/releases/<version>/bin/{otoha-runtime, otohactl, otoha-studio, libonnxruntime.so.*}`
//! - `<home>/releases/<version>/lib/fcitx5/libotoha.so`
//! - `<home>/models/<base_model_id>/`（跨版本复用的只读基础模型）
//! - `<home>/install-manifest.json`（记录安装模式与 Fcitx5 插件目录）
//!
//! 许可证：GPL-3.0-or-later

#[cfg(unix)]
use anyhow::{Context, Result, bail, ensure};
#[cfg(unix)]
use chrono::Utc;
#[cfg(unix)]
use flate2::read::GzDecoder;
#[cfg(unix)]
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use sha2::{Digest, Sha256};
#[cfg(unix)]
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read},
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};
#[cfg(unix)]
use tar::{Archive, EntryType};

#[cfg(unix)]
const MAX_ARCHIVE_ENTRIES: usize = 2048;
#[cfg(unix)]
const MAX_SINGLE_FILE_BYTES: u64 = 128 * 1024 * 1024;
#[cfg(unix)]
const MAX_TOTAL_UNCOMPRESSED_BYTES: u64 = 384 * 1024 * 1024;

/// 自托管安装清单（由 `tools/install.sh` 写入并在每次自动升级后刷新）。
#[cfg(unix)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallManifest {
    pub schema_version: u32,
    /// `"system_addon"`（`libotoha.so` 位于系统 Fcitx5 插件目录）或 `"user_only"`（纯用户态 `FCITX_ADDON_DIRS`）。
    pub install_mode: String,
    pub current_version: String,
    #[serde(default)]
    pub fcitx5_addon_dir: Option<String>,
    #[serde(default)]
    pub updated_at: String,
}

/// 返回自托管安装根目录（优先 `OTOHA_HOME`，否则 `~/.otoha`）。
#[cfg(unix)]
pub fn otoha_home_dir() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("OTOHA_HOME")
        && !custom.trim().is_empty()
    {
        return Some(PathBuf::from(custom.trim()));
    }
    let home = std::env::var("HOME").ok()?;
    if home.is_empty() {
        return None;
    }
    Some(PathBuf::from(home).join(".otoha"))
}

/// 检测当前 Linux 环境是否为 `install.sh` 管理的自托管安装（存在 `install-manifest.json`）。
#[cfg(target_os = "linux")]
pub fn is_self_managed_linux_install() -> bool {
    otoha_home_dir().is_some_and(|dir| dir.join("install-manifest.json").is_file())
}

/// 检测当前 macOS 环境是否存在用户可写的 `~/Library/Input Methods/Otoha.app`。
#[cfg(target_os = "macos")]
pub fn macos_user_app_path() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("OTOHA_MACOS_APP_PATH")
        && !custom.trim().is_empty()
    {
        return Some(PathBuf::from(custom.trim()));
    }
    let home = std::env::var("HOME").ok()?;
    if home.is_empty() {
        return None;
    }
    Some(PathBuf::from(home).join("Library/Input Methods/Otoha.app"))
}

#[cfg(target_os = "macos")]
pub fn is_self_managed_macos_install() -> bool {
    macos_user_app_path().is_some_and(|p| p.is_dir())
}

#[cfg(unix)]
fn validate_release_version(version: &str) -> Result<()> {
    ensure!(
        !version.is_empty()
            && version.len() <= 64
            && !version.starts_with('.')
            && version
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')),
        "版本号包含非法字符：{version}"
    );
    Ok(())
}

#[cfg(unix)]
fn sanitize_rel_path(path: &Path) -> Result<PathBuf> {
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                ensure!(
                    !s.is_empty() && !s.contains('\\'),
                    "归档内包含非法文件名：{s}"
                );
                clean.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("归档内检测到非法路径穿越：{}", path.display());
            }
        }
    }
    Ok(clean)
}

/// 校验目标路径在 `dest_dir` 下的所有祖先组件均不是符号链接，防止链接串联穿越解压根目录。
#[cfg(unix)]
fn ensure_no_symlink_ancestors(dest_dir: &Path, rel: &Path, check_leaf: bool) -> Result<()> {
    let comps: Vec<_> = rel.components().collect();
    let limit = if check_leaf {
        comps.len()
    } else {
        comps.len().saturating_sub(1)
    };
    let mut cur = dest_dir.to_path_buf();
    for comp in comps.into_iter().take(limit) {
        cur.push(comp);
        if let Ok(meta) = fs::symlink_metadata(&cur) {
            ensure!(
                !meta.file_type().is_symlink(),
                "升级归档路径穿越已有符号链接：{}",
                rel.display()
            );
        }
    }
    Ok(())
}

/// 流式安全解压 `.tar.gz` 到空目录 `dest_dir`，拒绝路径穿越、解压炸弹与越界链接。
#[cfg(unix)]
pub fn safe_extract_tar_gz(archive_path: &Path, dest_dir: &Path, allow_rel_symlinks: bool) -> Result<()> {
    ensure!(
        archive_path.is_file(),
        "升级归档文件不存在：{}",
        archive_path.display()
    );
    fs::create_dir_all(dest_dir)?;

    let file = File::open(archive_path)
        .with_context(|| format!("无法打开升级归档：{}", archive_path.display()))?;
    let gz = GzDecoder::new(BufReader::new(file));
    let mut archive = Archive::new(gz);

    let mut entry_count: usize = 0;
    let mut total_bytes: u64 = 0;

    for entry_res in archive.entries().context("读取升级归档条目失败")? {
        let mut entry = entry_res.context("解析升级归档条目失败")?;
        entry_count += 1;
        ensure!(
            entry_count <= MAX_ARCHIVE_ENTRIES,
            "升级归档条目数超过安全上限（最多 {MAX_ARCHIVE_ENTRIES} 项）"
        );

        let etype = entry.header().entry_type();
        let raw_path = entry.path().context("读取归档条目路径失败")?.into_owned();
        let rel = sanitize_rel_path(&raw_path)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let target = dest_dir.join(&rel);

        match etype {
            EntryType::Directory => {
                ensure_no_symlink_ancestors(dest_dir, &rel, true)?;
                fs::create_dir_all(&target)?;
            }
            EntryType::Regular => {
                ensure_no_symlink_ancestors(dest_dir, &rel, true)?;
                let declared_size = entry.size();
                ensure!(
                    declared_size <= MAX_SINGLE_FILE_BYTES,
                    "升级归档单文件体积超限：{} ({declared_size} 字节)",
                    rel.display()
                );
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut out_file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)
                    .with_context(|| format!("创建解压文件失败：{}", target.display()))?;
                let remaining = MAX_TOTAL_UNCOMPRESSED_BYTES.saturating_sub(total_bytes);
                let cap = remaining.min(MAX_SINGLE_FILE_BYTES);
                let mut limited = (&mut entry).take(cap.saturating_add(1));
                let written = io::copy(&mut limited, &mut out_file)?;
                ensure!(
                    written <= cap,
                    "升级归档解压总体积超过安全上限（最多 {} MiB）",
                    MAX_TOTAL_UNCOMPRESSED_BYTES / (1024 * 1024)
                );
                total_bytes = total_bytes.saturating_add(written);
                // 仅保留普通 rwx 位，剥离 setuid / setgid / sticky 位
                if let Ok(mode) = entry.header().mode() {
                    let safe_mode = mode & 0o777;
                    let _ = fs::set_permissions(&target, fs::Permissions::from_mode(safe_mode));
                }
            }
            EntryType::Symlink if allow_rel_symlinks => {
                ensure_no_symlink_ancestors(dest_dir, &rel, false)?;
                ensure!(
                    fs::symlink_metadata(&target).is_err(),
                    "升级归档重复写入符号链接路径：{}",
                    rel.display()
                );
                let link_target = entry
                    .link_name()
                    .context("读取符号链接目标失败")?
                    .context("符号链接目标为空")?
                    .into_owned();
                ensure!(
                    !link_target.is_absolute(),
                    "升级归档拒绝绝对路径符号链接：{}",
                    link_target.display()
                );
                let parent_rel = rel.parent().unwrap_or_else(|| Path::new(""));
                let mut depth: i32 = parent_rel
                    .components()
                    .filter(|c| matches!(c, Component::Normal(_)))
                    .count() as i32;
                for c in link_target.components() {
                    match c {
                        Component::Normal(_) => depth += 1,
                        Component::CurDir => {}
                        Component::ParentDir => {
                            depth -= 1;
                            ensure!(
                                depth >= 0,
                                "升级归档符号链接越界：{} -> {}",
                                rel.display(),
                                link_target.display()
                            );
                        }
                        Component::RootDir | Component::Prefix(_) => {
                            bail!("升级归档符号链接非法：{}", link_target.display());
                        }
                    }
                }
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                std::os::unix::fs::symlink(&link_target, &target)?;
            }
            other => {
                bail!("升级归档包含不支持的条目类型：{other:?}（{}）", rel.display());
            }
        }
    }

    Ok(())
}

/// 若解压目录内仅有单一顶层子目录且其下存在目标锚点（如 `bin/otoha-runtime`），将其内容提平。
#[cfg(unix)]
fn unwrap_single_root_if_needed(dir: &Path, anchor_rel: &str) -> Result<()> {
    if dir.join(anchor_rel).exists() {
        return Ok(());
    }
    let mut entries = Vec::new();
    for item in fs::read_dir(dir)? {
        entries.push(item?.path());
    }
    if entries.len() == 1 && entries[0].is_dir() && entries[0].join(anchor_rel).exists() {
        let inner = entries.pop().unwrap();
        let tmp_inner = dir.join(format!(".otoha-unwrap-stage-{}", uuid::Uuid::new_v4()));
        fs::rename(&inner, &tmp_inner)?;
        for child in fs::read_dir(&tmp_inner)? {
            let src = child?.path();
            let name = src.file_name().context("无效子条目名")?;
            fs::rename(&src, dir.join(name))?;
        }
        fs::remove_dir_all(&tmp_inner)?;
    }
    Ok(())
}

#[cfg(unix)]
fn sha256_file_hex(path: &Path) -> Result<String> {
    let f = File::open(path)?;
    let mut reader = BufReader::with_capacity(64 * 1024, f);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(unix)]
fn atomic_swap_symlink(link_path: &Path, target: &Path) -> Result<()> {
    let tmp_link = link_path.with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
    let _ = fs::remove_file(&tmp_link);
    std::os::unix::fs::symlink(target, &tmp_link)
        .with_context(|| format!("创建临时软链失败：{}", tmp_link.display()))?;
    if let Err(e) = fs::rename(&tmp_link, link_path) {
        let _ = fs::remove_file(&tmp_link);
        return Err(e).with_context(|| format!("原子切换软链失败：{}", link_path.display()));
    }
    Ok(())
}

#[cfg(unix)]
fn atomic_copy_file(src: &Path, dst: &Path, mode: u32) -> Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = dst.with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
    fs::copy(src, &tmp).with_context(|| format!("复制文件失败：{}", src.display()))?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
    if let Err(e) = fs::rename(&tmp, dst) {
        let _ = fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("原子替换文件失败：{}", dst.display()));
    }
    Ok(())
}

#[cfg(unix)]
fn command_in_path(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join(name);
        if let Ok(meta) = fs::metadata(&cand)
            && meta.is_file()
            && (meta.permissions().mode() & 0o111) != 0
        {
            return true;
        }
    }
    false
}

#[cfg(unix)]
fn install_system_fcitx5_addon(src_so: &Path, dst_so: &Path) -> Result<()> {
    let has_gui = std::env::var("DISPLAY").is_ok_and(|v| !v.is_empty())
        || std::env::var("WAYLAND_DISPLAY").is_ok_and(|v| !v.is_empty());
    let is_tty = unsafe { libc::isatty(libc::STDIN_FILENO) == 1 };
    let use_pkexec = has_gui && !is_tty && command_in_path("pkexec");

    let status = if use_pkexec {
        Command::new("pkexec")
            .args(["install", "-Dm755"])
            .arg(src_so)
            .arg(dst_so)
            .status()
            .context("调用 pkexec 更新 Fcitx5 插件失败")?
    } else {
        Command::new("sudo")
            .args(["install", "-Dm755"])
            .arg(src_so)
            .arg(dst_so)
            .status()
            .context("调用 sudo 更新 Fcitx5 插件失败")?
    };
    ensure!(
        status.success(),
        "更新系统 Fcitx5 插件失败（{}），可能取消了管理员授权",
        dst_so.display()
    );
    Ok(())
}

#[cfg(unix)]
fn sync_theme_dir_files(src_dir: &Path, dst_dir: &Path) -> Result<bool> {
    if !src_dir.is_dir() {
        return Ok(false);
    }
    fs::create_dir_all(dst_dir)?;
    let mut updated = false;
    for entry in fs::read_dir(src_dir)? {
        let entry = entry?;
        let src_path = entry.path();
        if !src_path.is_file() {
            continue;
        }
        let dst_path = dst_dir.join(entry.file_name());
        let changed = !dst_path.is_file()
            || sha256_file_hex(&dst_path).ok() != sha256_file_hex(&src_path).ok();
        if changed {
            atomic_copy_file(&src_path, &dst_path, 0o644)?;
            updated = true;
        }
    }
    Ok(updated)
}

#[cfg(unix)]
fn reload_fcitx5_best_effort(restart_for_so: bool) {
    #[cfg(test)]
    {
        let _ = restart_for_so;
    }
    #[cfg(all(target_os = "linux", not(test)))]
    {
        if crate::service::linux::reload_fcitx5_frontend(restart_for_so).is_ok() {
            return;
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = restart_for_so;
    #[cfg(not(test))]
    let _ = Command::new("fcitx5-remote")
        .arg("-r")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(unix)]
fn write_manifest_atomic(path: &Path, manifest: &InstallManifest) -> Result<()> {
    use std::io::Write;
    let tmp = path.with_extension(format!("json.tmp-{}", uuid::Uuid::new_v4()));
    let mut bytes = serde_json::to_vec_pretty(manifest)?;
    bytes.push(b'\n');
    let write_res = (|| -> Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

/// 在指定 `otoha_home` 目录内执行 Linux 便携版原子升级（支持测试注入重启与健康检查回调）。
#[cfg(unix)]
pub fn apply_linux_portable_update_with<F, R>(
    otoha_home: &Path,
    archive_path: &Path,
    version: &str,
    relaunch_studio: bool,
    restart_and_verify: F,
    rollback_restart: R,
) -> Result<String>
where
    F: FnOnce(&Path) -> Result<()>,
    R: FnOnce(),
{
    validate_release_version(version)?;
    let manifest_path = otoha_home.join("install-manifest.json");
    let manifest_raw = fs::read_to_string(&manifest_path).with_context(|| {
        format!(
            "未找到自托管安装清单 {}；请通过 install.sh 安装后再使用自动更新",
            manifest_path.display()
        )
    })?;
    let mut manifest: InstallManifest =
        serde_json::from_str(&manifest_raw).context("解析 install-manifest.json 失败")?;

    let releases_dir = otoha_home.join("releases");
    fs::create_dir_all(&releases_dir)?;
    let tmp_dir = releases_dir.join(format!(".staging-{version}-{}", uuid::Uuid::new_v4()));
    if let Err(e) = safe_extract_tar_gz(archive_path, &tmp_dir, false)
        .and_then(|()| unwrap_single_root_if_needed(&tmp_dir, "bin/otoha-runtime"))
    {
        let _ = fs::remove_dir_all(&tmp_dir);
        return Err(e);
    }

    let req_bins = ["bin/otoha-runtime", "bin/otohactl"];
    for rel in req_bins {
        if !tmp_dir.join(rel).is_file() {
            let _ = fs::remove_dir_all(&tmp_dir);
            bail!("升级归档缺少必需二进制：{rel}");
        }
    }
    let staged_so = if tmp_dir.join("lib/fcitx5/libotoha.so").is_file() {
        Some(tmp_dir.join("lib/fcitx5/libotoha.so"))
    } else if tmp_dir.join("fcitx5/libotoha.so").is_file() {
        Some(tmp_dir.join("fcitx5/libotoha.so"))
    } else {
        None
    };

    let release_dir = releases_dir.join(version);
    if release_dir.exists() {
        let backup = releases_dir.join(format!(".replaced-{version}-{}", uuid::Uuid::new_v4()));
        fs::rename(&release_dir, &backup)?;
        if let Err(e) = fs::rename(&tmp_dir, &release_dir) {
            let _ = fs::rename(&backup, &release_dir);
            let _ = fs::remove_dir_all(&tmp_dir);
            return Err(e).context("放置新版本目录失败");
        }
        let _ = fs::remove_dir_all(&backup);
    } else if let Err(e) = fs::rename(&tmp_dir, &release_dir) {
        let _ = fs::remove_dir_all(&tmp_dir);
        return Err(e).context("放置新版本目录失败");
    }

    // 1. 按安装模式与 SHA-256 差分更新 Fcitx5 插件（仅在插件确有变化且为系统目录时请求提权）
    let mut addon_updated = false;
    let mut user_only_so_dst: Option<PathBuf> = None;
    let final_so = if release_dir.join("lib/fcitx5/libotoha.so").is_file() {
        Some(release_dir.join("lib/fcitx5/libotoha.so"))
    } else if release_dir.join("fcitx5/libotoha.so").is_file() {
        Some(release_dir.join("fcitx5/libotoha.so"))
    } else {
        let _ = staged_so;
        None
    };
    if let Some(new_so) = final_so {
        if manifest.install_mode == "user_only" {
            let dst_so = manifest
                .fcitx5_addon_dir
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| otoha_home.join("fcitx5"))
                .join("libotoha.so");
            let changed = !dst_so.is_file()
                || sha256_file_hex(&dst_so).ok() != sha256_file_hex(&new_so).ok();
            if changed {
                atomic_copy_file(&new_so, &dst_so, 0o755)?;
                addon_updated = true;
                user_only_so_dst = Some(dst_so);
            }
        } else if let Some(sys_dir) = manifest.fcitx5_addon_dir.as_deref().filter(|s| !s.is_empty()) {
            let dst_so = Path::new(sys_dir).join("libotoha.so");
            let changed = !dst_so.is_file()
                || sha256_file_hex(&dst_so).ok() != sha256_file_hex(&new_so).ok();
            if changed {
                install_system_fcitx5_addon(&new_so, &dst_so)?;
                addon_updated = true;
            }
        }
    }

    // 2. 同步用户级 Fcitx5 配置与官方候选主题（免提权）
    let mut themes_updated = false;
    if let Ok(home_dir) = std::env::var("HOME")
        && !home_dir.is_empty()
    {
        let xdg_data = std::env::var("XDG_DATA_HOME")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(&home_dir).join(".local/share"));
        for (src_rel, dst_rel) in [
            ("share/fcitx5/addon/otoha.conf", "fcitx5/addon/otoha.conf"),
            (
                "share/fcitx5/inputmethod/otoha.conf",
                "fcitx5/inputmethod/otoha.conf",
            ),
        ] {
            let src = release_dir.join(src_rel);
            if src.is_file() {
                let _ = atomic_copy_file(&src, &xdg_data.join(dst_rel), 0o644);
            }
        }
        for theme_name in ["otoha-light", "otoha-dark"] {
            let src_theme = release_dir.join("share/fcitx5/themes").join(theme_name);
            let dst_theme = xdg_data.join("fcitx5/themes").join(theme_name);
            if sync_theme_dir_files(&src_theme, &dst_theme).unwrap_or(false) {
                themes_updated = true;
            }
        }
    }

    // 3. 记录旧软链并原子翻转 current -> releases/<version>
    let current_link = otoha_home.join("current");
    let previous_target = fs::read_link(&current_link).ok();
    let new_rel_target = PathBuf::from("releases").join(version);
    atomic_swap_symlink(&current_link, &new_rel_target)?;

    // 4. 重启并验证新版本健康状态，失败则立即原子回滚至上一版本（含 user_only 插件副本）
    if let Err(err) = restart_and_verify(&release_dir) {
        if let Some(prev) = &previous_target {
            let _ = atomic_swap_symlink(&current_link, prev);
            if let Some(dst_so) = &user_only_so_dst {
                let prev_dir = if prev.is_absolute() {
                    prev.clone()
                } else {
                    otoha_home.join(prev)
                };
                let prev_so = if prev_dir.join("lib/fcitx5/libotoha.so").is_file() {
                    Some(prev_dir.join("lib/fcitx5/libotoha.so"))
                } else if prev_dir.join("fcitx5/libotoha.so").is_file() {
                    Some(prev_dir.join("fcitx5/libotoha.so"))
                } else {
                    None
                };
                if let Some(old_so) = prev_so {
                    let _ = atomic_copy_file(&old_so, dst_so, 0o755);
                }
            }
            rollback_restart();
            bail!("升级至 v{version} 后健康检查失败（{err}），已自动回滚至上一版本");
        }
        bail!("升级至 v{version} 后健康检查失败：{err}");
    }

    if addon_updated || themes_updated {
        reload_fcitx5_best_effort(addon_updated);
    }

    // 5. 更新安装清单并裁剪多余历史槽位（保留当前 + 上一版本）
    let prev_name = previous_target
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map(ToOwned::to_owned);
    manifest.current_version = version.to_owned();
    manifest.updated_at = Utc::now().to_rfc3339();
    write_manifest_atomic(&manifest_path, &manifest)?;

    if let Ok(entries) = fs::read_dir(&releases_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str == version || prev_name.as_deref() == Some(name_str) {
                continue;
            }
            let _ = fs::remove_dir_all(entry.path());
        }
    }

    if relaunch_studio {
        let studio_bin = current_link.join("bin/otoha-studio");
        if studio_bin.is_file() {
            let _ = Command::new(&studio_bin)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    }

    Ok(if addon_updated {
        format!("已原子升级至 Linux v{version}（含 Fcitx5 插件同步）并重启后台推理服务")
    } else {
        format!("已原子升级至 Linux v{version}（Fcitx5 插件无变化，免提权）并重启后台推理服务")
    })
}

/// Linux 生产入口：使用 `otoha_home_dir()` 并通过 `service::restart_runtime` 验证守护进程就绪。
#[cfg(target_os = "linux")]
pub fn apply_linux_portable_update(
    archive_path: &Path,
    version: &str,
    endpoint: &str,
    relaunch_studio: bool,
) -> Result<String> {
    let home = otoha_home_dir().context("无法确定 ~/.otoha 安装目录")?;
    let ep = endpoint.to_owned();
    let ep_rb = endpoint.to_owned();
    apply_linux_portable_update_with(
        &home,
        archive_path,
        version,
        relaunch_studio,
        move |_| {
            crate::service::restart_runtime(&ep)?;
            crate::ipc::get_status(&ep).context("重启后无法连接新版 otoha-runtime")?;
            Ok(())
        },
        move || {
            let _ = crate::service::restart_runtime(&ep_rb);
        },
    )
}

/// macOS 生产入口：验签后原子替换 `~/Library/Input Methods/Otoha.app` 并保留失败自动回滚备份。
#[cfg(target_os = "macos")]
pub fn apply_macos_portable_update(
    archive_path: &Path,
    version: &str,
    endpoint: &str,
    relaunch_studio: bool,
) -> Result<String> {
    validate_release_version(version)?;
    let target_app = macos_user_app_path().context("无法确定 ~/Library/Input Methods/Otoha.app 路径")?;
    let parent = target_app.parent().context("无效 Otoha.app 父目录")?;
    fs::create_dir_all(parent)?;

    let stage = parent.join(format!(".otoha-upgrade-{version}-{}", uuid::Uuid::new_v4()));
    if let Err(e) = safe_extract_tar_gz(archive_path, &stage, true) {
        let _ = fs::remove_dir_all(&stage);
        return Err(e);
    }
    let new_app = if stage.join("Otoha.app").is_dir() {
        stage.join("Otoha.app")
    } else if stage.join("Contents/MacOS/Otoha").is_file() {
        stage.clone()
    } else {
        let _ = fs::remove_dir_all(&stage);
        bail!("macOS 升级归档缺少 Otoha.app");
    };

    let _ = crate::service::stop_runtime(endpoint);
    let _ = Command::new("pkill").args(["-x", "Otoha"]).status();

    let backup_app = parent.join(format!(".Otoha.app.prev-{}", uuid::Uuid::new_v4()));
    let had_old = target_app.exists();
    if had_old {
        fs::rename(&target_app, &backup_app).context("备份旧版 Otoha.app 失败")?;
    }
    if let Err(e) = fs::rename(&new_app, &target_app) {
        if had_old {
            let _ = fs::rename(&backup_app, &target_app);
        }
        let _ = fs::remove_dir_all(&stage);
        return Err(e).context("替换 Otoha.app 失败");
    }
    let _ = fs::remove_dir_all(&stage);

    if let Err(err) = crate::service::restart_runtime(endpoint)
        .and_then(|_| crate::ipc::get_status(endpoint).context("重启后无法连接新版 otoha-runtime"))
    {
        let _ = fs::remove_dir_all(&target_app);
        if had_old {
            let _ = fs::rename(&backup_app, &target_app);
            let _ = crate::service::restart_runtime(endpoint);
        }
        bail!("升级至 macOS v{version} 后健康检查失败（{err}），已自动回滚至旧版 Otoha.app");
    }

    if had_old {
        let _ = fs::remove_dir_all(&backup_app);
    }
    let lsreg = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
    if Path::new(lsreg).is_file() {
        let _ = Command::new(lsreg).args(["-f"]).arg(&target_app).status();
    }
    if relaunch_studio {
        let mut launched = false;
        let home_dir = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from);
        let mut app_candidates: Vec<PathBuf> = vec![PathBuf::from("/Applications/Otoha Studio.app")];
        if let Some(ref home) = home_dir {
            app_candidates.push(home.join("Applications/Otoha Studio.app"));
        }
        for app_path in app_candidates {
            if app_path.exists()
                && Command::new("/usr/bin/open")
                    .arg(&app_path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .is_ok()
            {
                launched = true;
                break;
            }
        }
        if !launched
            && let Some(home) = home_dir
        {
            let studio_bin = home.join(".local/bin/otoha-studio");
            if studio_bin.is_file() {
                let _ = Command::new(&studio_bin)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
            }
        }
    }
    Ok(format!("已原子升级至 macOS v{version} 并重启后台推理服务"))
}

#[cfg(all(test, unix))]
mod portable_theme_tests {
    use super::sync_theme_dir_files;
    use std::fs;

    #[test]
    fn sync_theme_dir_files_copies_and_is_idempotent() {
        let root = std::env::temp_dir().join(format!("otoha-theme-sync-{}", uuid::Uuid::new_v4()));
        let src = root.join("src/otoha-light");
        let dst = root.join("dst/otoha-light");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("theme.conf"), "CommentTextSizeFactor=70\n").unwrap();
        fs::write(src.join("panel.svg"), "<svg/>").unwrap();

        assert!(sync_theme_dir_files(&src, &dst).unwrap());
        assert_eq!(
            fs::read_to_string(dst.join("theme.conf")).unwrap(),
            "CommentTextSizeFactor=70\n"
        );
        // 二次同步内容一致应返回 false（幂等不触发多余重载）
        assert!(!sync_theme_dir_files(&src, &dst).unwrap());

        // 源文件变更后应原子覆盖并返回 true
        fs::write(src.join("theme.conf"), "CommentTextSizeFactor=65\n").unwrap();
        assert!(sync_theme_dir_files(&src, &dst).unwrap());
        assert_eq!(
            fs::read_to_string(dst.join("theme.conf")).unwrap(),
            "CommentTextSizeFactor=65\n"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn safe_extract_tar_gz_rejects_symlink_chain_traversal() {
        use super::safe_extract_tar_gz;
        use flate2::{Compression, write::GzEncoder};
        use tar::{Builder, EntryType, Header};

        let root = std::env::temp_dir().join(format!("otoha-tar-sec-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let archive_path = root.join("evil.tar.gz");
        let dest = root.join("extract");

        {
            let f = fs::File::create(&archive_path).unwrap();
            let enc = GzEncoder::new(f, Compression::default());
            let mut builder = Builder::new(enc);

            // 先在深层建一个合法相对符号链接，指回解压根目录
            let mut link_hdr = Header::new_gnu();
            link_hdr.set_entry_type(EntryType::Symlink);
            link_hdr.set_size(0);
            link_hdr.set_mode(0o777);
            link_hdr.set_cksum();
            builder
                .append_link(&mut link_hdr, "a/b/c/rootlink", "../../..")
                .unwrap();

            // 再借该符号链接路径写入子条目，应被祖先符号链接检查拒绝
            let data = b"escape";
            let mut file_hdr = Header::new_gnu();
            file_hdr.set_entry_type(EntryType::Regular);
            file_hdr.set_size(data.len() as u64);
            file_hdr.set_mode(0o644);
            file_hdr.set_cksum();
            builder
                .append_data(&mut file_hdr, "a/b/c/rootlink/pwn.txt", &data[..])
                .unwrap();

            let enc = builder.into_inner().unwrap();
            enc.finish().unwrap();
        }

        let err = safe_extract_tar_gz(&archive_path, &dest, true)
            .expect_err("应拒绝借已有符号链接写入路径的归档");
        assert!(
            err.to_string().contains("符号链接"),
            "实际错误消息：{err}"
        );
        assert!(!dest.join("pwn.txt").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn linux_portable_update_rollback_restores_user_only_fcitx5_addon() {
        use super::{InstallManifest, apply_linux_portable_update_with};
        use flate2::{Compression, write::GzEncoder};
        use tar::{Builder, EntryType, Header};

        let root = std::env::temp_dir().join(format!("otoha-rb-so-{}", uuid::Uuid::new_v4()));
        let old_rel = root.join("releases/0.4.1");
        let addon_dir = root.join("fcitx5");
        fs::create_dir_all(old_rel.join("bin")).unwrap();
        fs::create_dir_all(old_rel.join("lib/fcitx5")).unwrap();
        fs::create_dir_all(&addon_dir).unwrap();
        fs::write(old_rel.join("bin/otoha-runtime"), b"old-rt").unwrap();
        fs::write(old_rel.join("bin/otohactl"), b"old-ctl").unwrap();
        fs::write(old_rel.join("lib/fcitx5/libotoha.so"), b"OLD_SO_BYTES").unwrap();
        fs::write(addon_dir.join("libotoha.so"), b"OLD_SO_BYTES").unwrap();
        std::os::unix::fs::symlink("releases/0.4.1", root.join("current")).unwrap();

        let manifest = InstallManifest {
            schema_version: 1,
            install_mode: "user_only".to_owned(),
            current_version: "0.4.1".to_owned(),
            fcitx5_addon_dir: Some(addon_dir.display().to_string()),
            updated_at: String::new(),
        };
        fs::write(
            root.join("install-manifest.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();

        let archive = root.join("new.tar.gz");
        {
            let f = fs::File::create(&archive).unwrap();
            let enc = GzEncoder::new(f, Compression::default());
            let mut builder = Builder::new(enc);
            for (path, data, mode) in [
                ("bin/otoha-runtime", &b"new-rt"[..], 0o755),
                ("bin/otohactl", &b"new-ctl"[..], 0o755),
                ("lib/fcitx5/libotoha.so", &b"NEW_SO_BYTES"[..], 0o755),
            ] {
                let mut hdr = Header::new_gnu();
                hdr.set_entry_type(EntryType::Regular);
                hdr.set_size(data.len() as u64);
                hdr.set_mode(mode);
                hdr.set_cksum();
                builder.append_data(&mut hdr, path, data).unwrap();
            }
            builder.into_inner().unwrap().finish().unwrap();
        }

        let err = apply_linux_portable_update_with(
            &root,
            &archive,
            "0.4.2",
            false,
            |_| anyhow::bail!("模拟重启健康检查失败"),
            || {},
        )
        .expect_err("健康检查失败应触发回滚");
        assert!(err.to_string().contains("已自动回滚"));
        assert_eq!(
            fs::read_link(root.join("current")).unwrap(),
            std::path::PathBuf::from("releases/0.4.1")
        );
        assert_eq!(
            fs::read(addon_dir.join("libotoha.so")).unwrap(),
            b"OLD_SO_BYTES"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
