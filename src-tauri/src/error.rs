//! 返回给界面的错误。`kind` 供程序判断，`message` 直接显示给用户。

use serde::{Deserialize, Serialize};

pub type Result<T, E = AppError> = std::result::Result<T, E>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorKind {
    /// 第一次连接，指纹还没确认过。
    HostKeyUnknown,
    /// 指纹和上次确认的不一样。
    HostKeyChanged,
    /// 用户名、密码或密钥不对。重试没有意义。
    AuthFailed,
    /// 网络问题，稍后重试可能恢复。
    Network,
    /// SSH 已登录，但连不上远端的 VNC 端口。
    VncUnreachable,
    Canceled,
    Other,
}

/// 需要用户补填的是哪一项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SecretField {
    SshPassword,
    Passphrase,
    VncPassword,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostKeyInfo {
    pub algorithm: String,
    pub fingerprint: String,
    /// 仅后端保留握手公钥，页面只显示并确认指纹。
    #[serde(skip)]
    pub key: String,
    /// 上次确认过的指纹，只有指纹变化时才有。
    pub previous: Option<String>,
}

#[derive(Debug, Clone, Serialize, thiserror::Error)]
#[error("{message}")]
#[serde(rename_all = "camelCase")]
pub struct AppError {
    pub kind: ErrorKind,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_key: Option<Box<HostKeyInfo>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<SecretField>,
}

impl AppError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            host_key: None,
            secret: None,
        }
    }

    /// 登录失败，补填 `field` 后可以重试。
    pub fn needs_secret(field: SecretField, message: impl Into<String>) -> Self {
        Self {
            secret: Some(field),
            ..Self::new(ErrorKind::AuthFailed, message)
        }
    }

    pub fn other(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Other, message)
    }

    pub fn network(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Network, message)
    }

    pub fn canceled() -> Self {
        Self::new(ErrorKind::Canceled, "已取消")
    }

    /// 本机文件操作失败。
    pub fn local(what: &str, error: &std::io::Error) -> Self {
        use std::io::ErrorKind as Io;
        let reason = match error.kind() {
            Io::NotFound => "文件不存在".to_owned(),
            Io::PermissionDenied if cfg!(windows) => {
                "没有权限，请检查文件权限或是否被占用".to_owned()
            }
            Io::PermissionDenied => {
                "没有权限。请在“系统设置 → 隐私与安全性 → 文件和文件夹”里允许本应用访问".to_owned()
            }
            Io::StorageFull => "本机磁盘空间不足".to_owned(),
            _ => error.to_string(),
        };
        Self::other(format!("{what}：{reason}"))
    }
}
