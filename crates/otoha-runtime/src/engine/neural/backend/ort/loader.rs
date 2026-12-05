//! ONNX Runtime 动态库探测、版本门禁（C API >= 24）与进程级懒初始化。
//!
//! 许可证：GPL-3.0-or-later

pub use crate::storage::ort_dylib_candidates;

use anyhow::{Context, Result, ensure};
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// 已加载或探测到的 ONNX Runtime 动态库元信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrtLoadedInfo {
    pub path: String,
    pub version: String,
}

static ORT_INITIALIZED: OnceLock<OrtLoadedInfo> = OnceLock::new();

/// 返回当前进程已初始化的 ONNX Runtime 动态库路径与版本（尚未加载模型时返回 `None`）。
pub fn loaded_ort_info() -> Option<OrtLoadedInfo> {
    ORT_INITIALIZED.get().cloned()
}


/// 预检单个动态库候选，要求支持 ONNX Runtime C API 版本 >= 24。
fn preflight_ort_candidate(candidate: &Path, require_file: bool) -> Result<OrtLoadedInfo> {
    let has_dir = candidate.components().count() > 1;
    if (require_file || has_dir) && !candidate.is_file() {
        anyhow::bail!("动态库文件不存在：{}", candidate.display());
    }
    let lib = unsafe { libloading::Library::new(candidate) }
        .with_context(|| format!("无法加载 ONNX Runtime 动态库：{}", candidate.display()))?;
    let version_str = unsafe {
        let get_base: libloading::Symbol<
            unsafe extern "system" fn() -> *const ort::sys::OrtApiBase,
        > = lib
            .get(b"OrtGetApiBase")
            .context("动态库缺少 OrtGetApiBase 导出符号")?;
        let base = get_base();
        ensure!(!base.is_null(), "OrtGetApiBase 返回空指针");
        let version = ((*base).GetVersionString)();
        ensure!(!version.is_null(), "缺少 ONNX Runtime 版本字符串");
        let ver = std::ffi::CStr::from_ptr(version)
            .to_string_lossy()
            .into_owned();
        ensure!(!ver.is_empty(), "ONNX Runtime 版本字符串为空");
        ensure!(
            !((*base).GetApi)(24).is_null(),
            "ONNX Runtime {} 不支持 API 24（需要 1.24+）",
            ver
        );
        ver
    };
    Ok(OrtLoadedInfo {
        path: candidate.display().to_string(),
        version: version_str,
    })
}

/// 探测当前环境中可用的 ONNX Runtime 动态库信息（已初始化时直接复用缓存）。
pub fn probe_ort_info() -> Result<OrtLoadedInfo> {
    if let Some(info) = loaded_ort_info() {
        return Ok(info);
    }
    let env_override = std::env::var_os("ORT_DYLIB_PATH")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from);
    let explicit = env_override.is_some();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let candidates = ort_dylib_candidates(env_override, exe_dir.as_deref());
    let mut last_err = anyhow::anyhow!("未配置任何 ONNX Runtime 候选路径");
    for cand in candidates {
        match preflight_ort_candidate(&cand, explicit) {
            Ok(info) => return Ok(info),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

pub(super) fn ensure_ort_initialized() -> Result<()> {
    static ORT_INIT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    if ORT_INITIALIZED.get().is_some() {
        return Ok(());
    }
    let _guard = ORT_INIT_LOCK.lock().unwrap();
    if ORT_INITIALIZED.get().is_some() {
        return Ok(());
    }
    let info = probe_ort_info().map_err(|err| {
        anyhow::anyhow!(
            "未找到兼容的 ONNX Runtime 动态库（需要 API >= 24）；请安装系统 onnxruntime 包或设置 ORT_DYLIB_PATH（最近探测错误：{err:#}）"
        )
    })?;
    ort::init_from(&info.path)?.commit();
    let _ = ORT_INITIALIZED.set(info);
    Ok(())
}

