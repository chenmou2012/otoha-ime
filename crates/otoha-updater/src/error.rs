//! `otoha-updater` 结构化错误类型与稳定机器错误码。
//!
//! 许可证：GPL-3.0-or-later

use serde::{Deserialize, Serialize};
use std::fmt;

/// 更新子系统稳定错误码集合。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UpdaterErrorCode {
    InternalError,
    InvalidArgument,
    TaskBusy,
    ConsentRequired,
    SignatureInvalid,
    NetworkError,
    UnsupportedPlatform,
}

impl UpdaterErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InternalError => "INTERNAL_ERROR",
            Self::InvalidArgument => "INVALID_ARGUMENT",
            Self::TaskBusy => "TASK_BUSY",
            Self::ConsentRequired => "CONSENT_REQUIRED",
            Self::SignatureInvalid => "SIGNATURE_INVALID",
            Self::NetworkError => "NETWORK_ERROR",
            Self::UnsupportedPlatform => "UNSUPPORTED_PLATFORM",
        }
    }
}

/// 携带机器可读错误码的更新服务错误。
#[derive(Debug, Clone)]
pub struct UpdaterError {
    pub code: UpdaterErrorCode,
    pub message: String,
}

impl UpdaterError {
    pub fn new(code: UpdaterErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid_argument(msg: impl Into<String>) -> Self {
        Self::new(UpdaterErrorCode::InvalidArgument, msg)
    }

    pub fn task_busy(msg: impl Into<String>) -> Self {
        Self::new(UpdaterErrorCode::TaskBusy, msg)
    }

    pub fn consent_required(msg: impl Into<String>) -> Self {
        Self::new(UpdaterErrorCode::ConsentRequired, msg)
    }

    pub fn signature_invalid(msg: impl Into<String>) -> Self {
        Self::new(UpdaterErrorCode::SignatureInvalid, msg)
    }

    pub fn network(msg: impl Into<String>) -> Self {
        Self::new(UpdaterErrorCode::NetworkError, msg)
    }

    pub fn unsupported(msg: impl Into<String>) -> Self {
        Self::new(UpdaterErrorCode::UnsupportedPlatform, msg)
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::new(UpdaterErrorCode::InternalError, msg)
    }

    pub fn from_anyhow(err: &anyhow::Error) -> Self {
        if let Some(ue) = err.downcast_ref::<UpdaterError>() {
            return ue.clone();
        }
        if let Some(ue) = err.chain().find_map(|c| c.downcast_ref::<UpdaterError>()) {
            return Self::new(ue.code, err.to_string());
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
        if msg.contains("不支持") || msg.contains("暂不支持") {
            return Self::unsupported(msg);
        }
        if msg.contains("连接更新服务失败") || msg.contains("HTTP") || msg.contains("镜像") {
            return Self::network(msg);
        }
        Self::internal(msg)
    }
}

impl fmt::Display for UpdaterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for UpdaterError {}
