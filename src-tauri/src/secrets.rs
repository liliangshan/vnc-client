//! 只有用户选择记住的密码才写入本机的系统凭据存储。

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::{
    error::{AppError, Result, SecretField},
    hosts::{AuthMethod, SavedSecrets},
};

/// SSH 和 SFTP 只能持有选中认证方式的凭据，不能持有整条系统记录。
#[derive(Clone)]
pub enum SshCredentials {
    Password(Option<String>),
    Key(Option<String>),
    Agent,
}

impl SshCredentials {
    pub fn from_store(method: AuthMethod, stored: HostSecrets) -> Self {
        match method {
            AuthMethod::Password => Self::Password(stored.ssh_password),
            AuthMethod::Key => Self::Key(stored.passphrase),
            AuthMethod::Agent => Self::Agent,
        }
    }
}

impl AuthMethod {
    pub fn secret_field(self) -> Option<SecretField> {
        match self {
            Self::Password => Some(SecretField::SshPassword),
            Self::Key => Some(SecretField::Passphrase),
            Self::Agent => None,
        }
    }
}

impl SavedSecrets {
    pub fn contains(&self, field: SecretField) -> bool {
        match field {
            SecretField::SshPassword => self.ssh_password,
            SecretField::Passphrase => self.passphrase,
            SecretField::VncPassword => self.vnc_password,
        }
    }

    pub fn any(&self) -> bool {
        self.ssh_password || self.passphrase || self.vnc_password
    }
}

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
    pub fn saved(&self) -> SavedSecrets {
        SavedSecrets {
            ssh_password: self.ssh_password.is_some(),
            passphrase: self.passphrase.is_some(),
            vnc_password: self.vnc_password.is_some(),
        }
    }

    pub fn set(&mut self, field: SecretField, value: String) {
        let value = (!value.is_empty()).then_some(value);
        match field {
            SecretField::SshPassword => self.ssh_password = value,
            SecretField::Passphrase => self.passphrase = value,
            SecretField::VncPassword => self.vnc_password = value,
        }
    }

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
