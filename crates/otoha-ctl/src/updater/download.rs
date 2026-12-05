//! 多镜像流式下载器：按优先级自动回退、硬上限防超额写入与边下边算 SHA-256 校验。
//!
//! 许可证：GPL-3.0-or-later

use crate::updater::{
    types::{MirrorUrl, UpdateProgressEvent},
    verify::is_allowed_url,
};
use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// 连接超时与单次分块空闲读超时（不使用短整包总超时，避免慢速网络下载 59 MiB 模型时误中断）。
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const CHUNK_READ_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_TOTAL_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(20 * 60);

/// 将目标资产从多镜像源流式下载到 `dest_path`，逐字节校验体积与 SHA-256。
///
/// 任一镜像网络失败、返回非 2xx、超额响应或 SHA-256 不匹配时，均立即清理 `.part`
/// 临时文件并自动回退至下一个优先级镜像。
#[allow(clippy::too_many_arguments)]
pub async fn download_verified_asset<F>(
    client: &reqwest::Client,
    kind: &str,
    target_id: &str,
    mirrors: &[MirrorUrl],
    dest_path: &Path,
    expected_size: u64,
    expected_sha256: &str,
    allow_loopback_http: bool,
    mut on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(UpdateProgressEvent),
{
    if mirrors.is_empty() {
        bail!("未配置任何可用下载镜像");
    }
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("创建下载暂存目录失败：{}", parent.display()))?;
    }

    let mut ordered: Vec<&MirrorUrl> = mirrors.iter().collect();
    ordered.sort_by_key(|m| m.priority.unwrap_or(50));

    let base_name = dest_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("asset");
    let part_path = dest_path.with_file_name(format!(
        ".{base_name}.part.{}.{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let mut last_err = anyhow!("全部下载镜像均不可用");

    for mirror in ordered {
        if !is_allowed_url(&mirror.url, allow_loopback_http) {
            last_err = anyhow!("拒绝不安全的非 HTTPS 镜像地址：{}", mirror.url);
            continue;
        }

        let _ = fs::remove_file(&part_path);
        on_progress(UpdateProgressEvent {
            kind: kind.to_owned(),
            target_id: target_id.to_owned(),
            stage: "downloading".to_owned(),
            mirror_name: mirror.name.clone(),
            downloaded_bytes: 0,
            total_bytes: expected_size,
            percent: 0.0,
            message: format!("正在连接镜像：{}", mirror.name),
        });

        match download_single_mirror(
            client,
            kind,
            target_id,
            mirror,
            &part_path,
            expected_size,
            expected_sha256,
            &mut on_progress,
        )
        .await
        {
            Ok(()) => {
                // 直接原子覆盖重命名，避免先删目标文件破坏 POSIX 原子性；Windows 上遇到短暂文件占用时退避重试。
                let mut rename_err = None;
                for attempt in 0..5 {
                    match fs::rename(&part_path, dest_path) {
                        Ok(()) => {
                            rename_err = None;
                            break;
                        }
                        Err(e) => {
                            let transient = cfg!(windows)
                                && (e.kind() == std::io::ErrorKind::PermissionDenied
                                    || matches!(e.raw_os_error(), Some(5) | Some(32)))
                                && attempt < 4;
                            if transient {
                                tokio::time::sleep(std::time::Duration::from_millis(80)).await;
                                continue;
                            }
                            rename_err = Some(e);
                            break;
                        }
                    }
                }
                if let Some(e) = rename_err {
                    let _ = fs::remove_file(&part_path);
                    return Err(e).with_context(|| {
                        format!(
                            "重命名已校验下载文件失败：{} -> {}",
                            part_path.display(),
                            dest_path.display()
                        )
                    });
                }
                return Ok(dest_path.to_path_buf());
            }
            Err(e) => {
                let _ = fs::remove_file(&part_path);
                last_err = anyhow!("镜像 {} 下载失败：{e}", mirror.name);
            }
        }
    }

    Err(last_err)
}

#[allow(clippy::too_many_arguments)]
async fn download_single_mirror<F>(
    client: &reqwest::Client,
    kind: &str,
    target_id: &str,
    mirror: &MirrorUrl,
    part_path: &Path,
    expected_size: u64,
    expected_sha256: &str,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(UpdateProgressEvent),
{
    let resp = client
        .get(&mirror.url)
        .timeout(MAX_TOTAL_DOWNLOAD_TIMEOUT)
        .send()
        .await
        .with_context(|| format!("请求 {} 失败", mirror.url))?;

    if !resp.status().is_success() {
        bail!("HTTP 状态码异常：{}", resp.status());
    }
    if let Some(cl) = resp.content_length()
        && cl != expected_size
    {
        bail!("响应 Content-Length ({cl}) 与签名目录声明 ({expected_size}) 不符");
    }

    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(part_path)
        .with_context(|| format!("创建临时下载文件失败：{}", part_path.display()))?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now();
    let mut stream = resp.bytes_stream();

    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.context("读取下载数据流中断")?;
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if downloaded > expected_size {
            bail!("下载字节数超出签名目录声明上限（{expected_size} 字节）");
        }
        file.write_all(&chunk)?;
        hasher.update(&chunk);

        if last_emit.elapsed() >= Duration::from_millis(120) || downloaded == expected_size {
            last_emit = Instant::now();
            let pct = if expected_size > 0 {
                (downloaded as f64 / expected_size as f64) * 100.0
            } else {
                0.0
            };
            on_progress(UpdateProgressEvent {
                kind: kind.to_owned(),
                target_id: target_id.to_owned(),
                stage: "downloading".to_owned(),
                mirror_name: mirror.name.clone(),
                downloaded_bytes: downloaded,
                total_bytes: expected_size,
                percent: (pct * 10.0).round() / 10.0,
                message: format!("正在从 {} 下载...", mirror.name),
            });
        }
    }

    file.flush()?;
    file.sync_all()?;
    drop(file);

    on_progress(UpdateProgressEvent {
        kind: kind.to_owned(),
        target_id: target_id.to_owned(),
        stage: "verifying".to_owned(),
        mirror_name: mirror.name.clone(),
        downloaded_bytes: downloaded,
        total_bytes: expected_size,
        percent: 100.0,
        message: "正在校验文件 SHA-256...".to_owned(),
    });

    if downloaded != expected_size {
        bail!("下载体积不完整：预期 {expected_size} 字节，实际 {downloaded} 字节");
    }
    let digest = hasher.finalize();
    let actual_hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    if actual_hex != expected_sha256 {
        bail!("SHA-256 校验失败：预期 {expected_sha256}，实际 {actual_hex}");
    }
    Ok(())
}

/// 构造统一的更新服务 HTTP 客户端（配置连接超时、单次分块空闲读超时与安全重定向策略，防止降级至明文 HTTP）。
pub fn build_http_client(allow_loopback_http: bool) -> Result<reqwest::Client> {
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("HTTP 重定向次数超过上限");
        }
        if !is_allowed_url(attempt.url().as_str(), allow_loopback_http) {
            let msg = format!("拒绝重定向至不安全的非 HTTPS 地址：{}", attempt.url());
            return attempt.error(msg);
        }
        attempt.follow()
    });
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(CHUNK_READ_TIMEOUT)
        .redirect(policy)
        .user_agent(format!("OtohaCtl/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .context("初始化 HTTP 客户端失败")
}
