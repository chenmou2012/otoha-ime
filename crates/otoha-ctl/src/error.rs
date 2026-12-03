//! `otohactl` 统一结构化错误码与进程退出码模型。
//!
//! 供命令行脚本与 Otoha Studio 按稳定错误码分流处理，避免依赖中文报错文本做字符串匹配。
//!
//! 许可证：GPL-3.0-or-later

use serde::{Deserialize, Serialize};
use std::fmt;

/// 稳定的机器可读错误码集合。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    /// 通用内部错误或未分类错误。
    InternalError,
    /// 命令参数、输入 JSON 或配置值不合法。
    InvalidArgument,
    /// 本地 `otoha-runtime` 守护进程离线或无法连接。
    RuntimeOffline,
    /// 另一项更新或下载任务正在执行，文件锁冲突。
    TaskBusy,
    /// 当前尚未完成首次联网授权或处于离线模式。
    ConsentRequired,
    /// 更新目录数字签名、防回放序号或文件哈希校验失败。
    SignatureInvalid,
    /// 网络连接、HTTP 响应或镜像下载失败。
    NetworkError,
    /// 当前平台不支持请求的动作（如 Linux 自动覆盖安装程序本体）。
    UnsupportedPlatform,
}

impl ErrorCode {
    /// 映射至稳定的进程退出码（非 0）。
    pub fn exit_code(self) -> i32 {
        match self {
            Self::InternalError => 1,
            Self::InvalidArgument => 2,
            Self::RuntimeOffline => 3,
            Self::TaskBusy => 4,
            Self::ConsentRequired => 5,
            Self::SignatureInvalid => 6,
            Self::NetworkError => 7,
            Self::UnsupportedPlatform => 8,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::InternalError => "INTERNAL_ERROR",
            Self::InvalidArgument => "INVALID_ARGUMENT",
            Self::RuntimeOffline => "RUNTIME_OFFLINE",
            Self::TaskBusy => "TASK_BUSY",
            Self::ConsentRequired => "CONSENT_REQUIRED",
            Self::SignatureInvalid => "SIGNATURE_INVALID",
            Self::NetworkError => "NETWORK_ERROR",
            Self::UnsupportedPlatform => "UNSUPPORTED_PLATFORM",
        }
    }
}

/// 携带错误码与人类可读说明的控制面错误类型。
#[derive(Debug, Clone)]
pub struct CtlError {
    pub code: ErrorCode,
    pub message: String,
}

impl CtlError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid_argument(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidArgument, msg)
    }

    pub fn runtime_offline(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::RuntimeOffline, msg)
    }

    pub fn task_busy(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::TaskBusy, msg)
    }

    pub fn consent_required(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::ConsentRequired, msg)
    }

    pub fn signature_invalid(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::SignatureInvalid, msg)
    }

    pub fn network(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::NetworkError, msg)
    }

    pub fn unsupported(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::UnsupportedPlatform, msg)
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::InternalError, msg)
    }

    /// 序列化为 `--json` 失败信封。
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::json!({
            "ok": false,
            "code": self.code.as_str(),
            "error": self.message,
        })
    }

    /// 从 `anyhow::Error` 归类转换：优先保留错误链中内嵌的 `CtlError`，否则按常见错误语义归类。
    pub fn from_anyhow(err: anyhow::Error) -> Self {
        if let Some(ctl) = err.downcast_ref::<CtlError>() {
            return ctl.clone();
        }
        if let Some(ctl) = err.chain().find_map(|c| c.downcast_ref::<CtlError>()) {
            return Self::new(ctl.code, err.to_string());
        }
        let msg = err.to_string();
        if msg.contains("正在进行中") || msg.contains("正在执行") {
            return Self::task_busy(msg);
        }
        if msg.contains("尚未授权") || msg.contains("离线模式") {
            return Self::consent_required(msg);
        }
        if msg.contains("尚未获取签名更新目录")
            || msg.contains("尚未加载经数字签名核验的目录")
            || msg.contains("必须为合法 https://")
        {
            return Self::invalid_argument(msg);
        }
        if msg.contains("签名")
            || msg.contains("验签")
            || msg.contains("SHA-256")
            || msg.contains("回放")
            || msg.contains("未信任的")
            || msg.contains("指纹不匹配")
        {
            return Self::signature_invalid(msg);
        }
        if msg.contains("不支持程序本体") || msg.contains("暂不支持") {
            return Self::unsupported(msg);
        }
        if msg.contains("连接更新服务失败") || msg.contains("HTTP") || msg.contains("镜像") {
            return Self::network(msg);
        }
        Self::internal(msg)
    }
}

impl fmt::Display for CtlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CtlError {}

pub type CtlResult<T> = std::result::Result<T, CtlError>;
