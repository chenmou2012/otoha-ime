//! 主配置 `config.json` 读写桥接层。
//!
//! 写入策略：
//! - 常态（`otoha-runtime` 在线）：一律经本地 IPC `update_config` 提交，`otoha-runtime` 作为唯一写入者原子落盘并刷新内存态；
//! - 离线只读（如定时器 `otohactl update tick` 检查授权）：直接只读解析磁盘 `config.json`，不唤醒 `otoha-runtime`；
//! - 离线修改（如安装期或停机状态执行 `otohactl update consent` / `config set`）：持共用 `config.lock` 原子修改 `config.json`，
//!   保证与 `otoha-runtime` 启动加载严格互斥。
//!
//! 许可证：GPL-3.0-or-later

use crate::{error::CtlError, ipc, lock, weasel};
use anyhow::{Context, Result, bail};
use otoha_protocol::{ConfigPatch, RuntimeConfig, UpdaterConfig, UpdaterConfigPatch};
use serde_json::Value;
use std::{
    fs,
    io::{ErrorKind, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

/// 原子写入私有 JSON 文件（Unix 上以 `0600` 创建唯一临时文件、落盘 `sync_all` 后再 rename）。
pub fn write_atomic_json_private<T: serde::Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("创建配置目录失败：{}", parent.display()))?;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.json");
    let tmp = path.with_file_name(format!(
        ".{file_name}.{}.{nanos}.{seq}.tmp",
        std::process::id()
    ));
    let mut data = serde_json::to_vec_pretty(value)?;
    data.push(b'\n');

    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_res = (|| -> Result<()> {
        let mut file = opts
            .open(&tmp)
            .with_context(|| format!("创建临时 JSON 文件失败：{}", tmp.display()))?;
        file.write_all(&data)?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    for attempt in 0..5 {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(err)
                if cfg!(windows)
                    && (err.kind() == ErrorKind::PermissionDenied
                        || matches!(err.raw_os_error(), Some(5) | Some(32)))
                    && attempt < 4 =>
            {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                return Err(err).with_context(|| format!("原子替换文件失败：{}", path.display()));
            }
        }
    }
    Ok(())
}

/// 严格从磁盘加载主配置 `config.json`（仅在文件不存在时返回默认值；文件损坏时拒绝覆写）。
pub fn load_config_from_disk_strict(config_path: &Path) -> Result<RuntimeConfig> {
    match fs::read(config_path) {
        Ok(bytes) => {
            let mut cfg: RuntimeConfig = serde_json::from_slice(&bytes).with_context(|| {
                format!(
                    "主配置文件 {} 已损坏，拒绝在离线模式下用默认配置覆盖，请先检查或备份该文件",
                    config_path.display()
                )
            })?;
            cfg.sanitize();
            Ok(cfg)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let mut cfg = RuntimeConfig::default();
            cfg.sanitize();
            Ok(cfg)
        }
        Err(e) => Err(e).with_context(|| format!("读取主配置文件失败：{}", config_path.display())),
    }
}

/// 仅从磁盘只读加载主配置 `config.json`（不唤醒 `otoha-runtime`，文件不存在时返回默认值）。
pub fn load_config_from_disk_readonly(config_path: &Path) -> RuntimeConfig {
    let mut cfg = fs::read(config_path)
        .ok()
        .and_then(|b| serde_json::from_slice::<RuntimeConfig>(&b).ok())
        .unwrap_or_default();
    cfg.sanitize();
    cfg
}

/// 读取当前主配置（优先通过 `otoha-runtime` IPC 获取实时内存态，离线时回退只读磁盘）。
pub fn load_runtime_config(endpoint: &str, config_path: &Path) -> (bool, RuntimeConfig) {
    if let Ok(resp) = ipc::get_config(endpoint)
        && let Some(cfg_val) = resp.get("config")
        && let Ok(mut cfg) = serde_json::from_value::<RuntimeConfig>(cfg_val.clone())
    {
        cfg.sanitize();
        return (true, cfg);
    }
    (false, load_config_from_disk_readonly(config_path))
}

/// 读取当前主配置中的 `updater` 节（优先在线 IPC，离线只读磁盘）。
pub fn load_updater_config(endpoint: &str, config_path: &Path) -> (bool, UpdaterConfig) {
    let (online, cfg) = load_runtime_config(endpoint, config_path);
    (online, cfg.updater)
}

/// 增量修改主配置 `config.json`（在线走 `otoha-runtime` IPC，离线持 `config.lock` 原子写盘）。
///
/// 在 Windows 平台上，若补丁触及 `inline_preedit` 或 `candidate_nav_mode`，同步更新独立版小狼毫样式。
pub fn patch_runtime_config(
    endpoint: &str,
    config_path: &Path,
    patch_val: Value,
) -> Result<(bool, Value)> {
    let parsed_patch: ConfigPatch = serde_json::from_value(patch_val.clone()).map_err(|e| {
        anyhow::Error::new(CtlError::invalid_argument(format!(
            "解析配置补丁 JSON 失败：{e}"
        )))
    })?;
    let should_sync_weasel =
        parsed_patch.inline_preedit.is_some() || parsed_patch.candidate_nav_mode.is_some();

    if let Ok(resp) = ipc::update_config(endpoint, patch_val.clone()) {
        if !resp["ok"].as_bool().unwrap_or(false) {
            let msg = resp["error"]
                .as_str()
                .unwrap_or("运行时拒绝应用配置补丁");
            bail!("{msg}");
        }
        if should_sync_weasel && let Some(cfg) = resp.get("config") {
            let inline_preedit = cfg["inline_preedit"].as_bool().unwrap_or(false);
            let horizontal =
                cfg["candidate_nav_mode"].as_str().unwrap_or("horizontal") != "vertical";
            weasel::sync_windows_weasel_style(inline_preedit, horizontal);
        }
        return Ok((true, resp));
    }

    // 离线回退：持共用 config.lock 后使用不竞争 config.lock 的只读 status 二次确认在线态，
    // 防止在持锁期间回调 update_config 与 otoha-runtime 产生跨进程死锁。
    let guard = lock::lock_config(config_path)?;
    if ipc::get_status(endpoint).is_ok() {
        drop(guard);
        let resp = ipc::update_config(endpoint, patch_val)
            .context("检测到 otoha-runtime 已上线，但通过 IPC 更新配置失败")?;
        if !resp["ok"].as_bool().unwrap_or(false) {
            let msg = resp["error"]
                .as_str()
                .unwrap_or("运行时拒绝应用配置补丁");
            bail!("{msg}");
        }
        if should_sync_weasel && let Some(cfg) = resp.get("config") {
            let inline_preedit = cfg["inline_preedit"].as_bool().unwrap_or(false);
            let horizontal =
                cfg["candidate_nav_mode"].as_str().unwrap_or("horizontal") != "vertical";
            weasel::sync_windows_weasel_style(inline_preedit, horizontal);
        }
        return Ok((true, resp));
    }

    let trace_pubkey_updated = parsed_patch
        .trace_capture
        .as_ref()
        .and_then(|p| p.recipient_public_key.as_ref())
        .is_some();
    let mut cfg = load_config_from_disk_strict(config_path)?;
    cfg.apply_patch(parsed_patch);
    if trace_pubkey_updated || cfg.trace_capture.enabled {
        if cfg.trace_capture.recipient_public_key.trim().is_empty() {
            if cfg.trace_capture.enabled {
                bail!("启用加密输入诊断语料采集前，必须导入合法的 OpenPGP 公钥");
            }
            cfg.trace_capture.recipient_fingerprint.clear();
            cfg.trace_capture.recipient_uid.clear();
            cfg.trace_capture.recipient_key_alg.clear();
        } else {
            let info = crate::trace_bridge::validate_public_key_offline(
                cfg.trace_capture.recipient_public_key.as_bytes(),
            )?;
            cfg.trace_capture.recipient_public_key = info.armored_public_key;
            cfg.trace_capture.recipient_fingerprint = info.fingerprint;
            cfg.trace_capture.recipient_uid = info.primary_uid;
            cfg.trace_capture.recipient_key_alg = info.encryption_subkey_alg;
        }
    }
    if cfg.trace_capture.enabled {
        anyhow::ensure!(
            cfg.trace_capture.consent_manifest_version
                == otoha_protocol::types::TRACE_CONSENT_MANIFEST_VERSION
                && cfg.trace_capture.consented_at.is_some(),
            "启用加密输入诊断语料采集前，必须阅读完整采集清单并完成 10 秒知情确认"
        );
    }
    cfg.sanitize();
    write_atomic_json_private(config_path, &cfg)?;
    drop(guard);
    if should_sync_weasel {
        weasel::sync_windows_weasel_style(cfg.inline_preedit, cfg.candidate_nav_mode != "vertical");
    }

    Ok((
        false,
        serde_json::json!({
            "type": "config",
            "ok": true,
            "runtime_online": false,
            "config_version": 0,
            "config": cfg,
        }),
    ))
}

/// 仅修改主配置 `config.json` 中的 `updater` 节，返回归一化后的最新 `UpdaterConfig`。
pub fn patch_updater_config(
    endpoint: &str,
    config_path: &Path,
    patch: UpdaterConfigPatch,
) -> Result<UpdaterConfig> {
    let payload = serde_json::json!({ "updater": patch });
    let (_, resp) = patch_runtime_config(endpoint, config_path, payload)?;
    let cfg: RuntimeConfig = serde_json::from_value(resp["config"].clone())
        .context("解析更新后的主配置结构失败")?;
    Ok(cfg.updater)
}
