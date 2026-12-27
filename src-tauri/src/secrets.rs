//! 只有用户选择记住的密码才写入本机的系统凭据存储。

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HostSecrets {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh_password: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passphrase: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vnc_password: Option<String>,
}

impl HostSecrets {
    fn is_empty(&self) -> bool {
        self.ssh_password.is_none() && self.passphrase.is_none() && self.vnc_password.is_none()
    }
}

/// 读写钥匙串时系统可能弹窗等待用户，调用方要放在允许阻塞的线程里。
pub struct SecretStore {
    service: String,
    access: Mutex<()>,
}

impl SecretStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            access: Mutex::new(()),
        }
    }
}
