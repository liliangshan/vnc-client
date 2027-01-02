//! 桌面和纯 SSH 会话共用的指纹确认、认证和系统凭据访问。这里不创建 VNC 隧道。

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tokio_util::sync::CancellationToken;

use super::{refresh_library, App};
use crate::{
    error::{AppError, ErrorKind, Result, SecretField},
    hosts::{AuthMethod, Host, KnownHosts},
    secrets::{HostSecrets, SecretStore, SshCredentials},
    ssh::{self, Purpose},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Login {
    value: Option<String>,
    remember: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostChoice {
    host_id: String,
    pub(crate) name: String,
    pub(crate) address: String,
    username: String,
    port: u16,
}

impl From<&Host> for HostChoice {
    fn from(host: &Host) -> Self {
        Self {
            host_id: host.id.clone(),
            name: host.name.clone(),
            address: host.address.clone(),
            username: host.username.clone(),
            port: host.port,
        }
    }
}

impl Login {
    pub fn split(input: Option<Self>, host: &Host) -> Result<(Option<SecretInput>, bool)> {
        let remember = input.as_ref().is_none_or(|login| login.remember);
        let secret = input
            .and_then(|login| login.value)
            .map(|value| SecretInput::ssh(host.auth, value, remember))
            .transpose()?;
        Ok((secret, remember))
    }
}

/// 只从本次握手的 UnknownKey 创建。页面不能指定要写入的公钥或地址。
pub struct HostKeyChallenge {
    endpoint: String,
    fingerprint: String,
    key: String,
}

impl HostKeyChallenge {
    pub fn from_failure(host: &Host, failure: &AppError) -> Option<Self> {
        if failure.kind != ErrorKind::HostKeyUnknown {
            return None;
        }
        let info = failure.host_key.as_ref()?;
        Some(Self {
            endpoint: host.endpoint(),
            fingerprint: info.fingerprint.clone(),
            key: info.key.clone(),
        })
    }

    pub fn confirm(self, known: &KnownHosts, fingerprint: &str) -> Result<()> {
        if self.fingerprint != fingerprint || self.key.is_empty() {
            return Err(AppError::other("请重新核对本次连接的指纹"));
        }
        // 检查和写入必须在同一次 update 内，另一个窗口可能已确认了不同公钥。
        known.update(|keys| {
            if keys.get(&self.endpoint).is_some_and(|key| key != &self.key) {
                return Err(AppError::new(
                    ErrorKind::HostKeyChanged,
                    "主机指纹与已保存记录不一致，已拒绝更改",
                ));
            }
            keys.insert(self.endpoint, self.key);
            Ok(())
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SecretInput {
    field: SecretField,
    value: String,
    remember: bool,
}

impl SecretInput {
    pub(crate) fn ssh(method: AuthMethod, value: String, remember: bool) -> Result<Self> {
        let field = method
            .secret_field()
            .ok_or_else(|| AppError::other("Agent 登录不接收密码"))?;
        if value.is_empty() {
            return Err(AppError::other("请输入 SSH 凭据"));
        }
        Ok(Self {
            field,
            value,
            remember,
        })
    }

    fn credentials(&self, method: AuthMethod) -> Result<SshCredentials> {
        if method.secret_field() != Some(self.field) || self.value.is_empty() {
            return Err(AppError::other("请提供与 SSH 认证方式匹配的凭据"));
        }
        let mut values = HostSecrets::default();
        values.set(self.field, self.value.clone());
        Ok(SshCredentials::from_store(method, values))
    }
}

pub struct Authenticated {
    pub handle: ssh::Handle,
    pub credentials: SshCredentials,
    pub warning: Option<String>,
}

impl App {
    /// 系统授权窗口可能阻塞，不持有窗口注册表锁。
    pub(super) async fn with_secrets<R: Send + 'static>(
        &self,
        work: impl FnOnce(&SecretStore) -> Result<R> + Send + 'static,
    ) -> Result<R> {
        let secrets = self.secrets.clone();
        tokio::task::spawn_blocking(move || work(&secrets))
            .await
            .map_err(|error| AppError::other(error.to_string()))?
    }

    async fn ssh_credentials(&self, host: &Host) -> Result<SshCredentials> {
        let method = host.auth;
        if let Some(field) = method.secret_field() {
            let id = host.id.clone();
            if self.host(&id)?.saved.contains(field) {
                return self
                    .with_secrets(move |store| {
                        Ok(SshCredentials::from_store(method, store.get(&id)?))
                    })
                    .await;
            }
        }
        Ok(SshCredentials::from_store(method, HostSecrets::default()))
    }

    pub(super) async fn save_secret(
        &self,
        app: &AppHandle,
        host: &Host,
        lifetime: &CancellationToken,
        field: SecretField,
        value: String,
    ) -> Result<()> {
        let _edit = self.editing.lock().await;
        if lifetime.is_cancelled() || host.connection_changed(&self.host(&host.id)?) {
            return Err(AppError::canceled());
        }
        let id = host.id.clone();
        let saved = self
            .with_secrets(move |store| {
                Ok(store
                    .update(&id, |secrets| secrets.set(field, value))?
                    .saved())
            })
            .await?;
        self.hosts.update(|hosts| {
            if let Some(entry) = hosts.iter_mut().find(|entry| entry.id == host.id) {
                entry.saved = saved;
            }
            Ok(())
        })?;
        refresh_library(app);
        Ok(())
    }

    /// 一次尝试。指纹或认证挑战以结构化错误返回，由所属会话决定如何继续。
    pub(crate) async fn login_ssh(
        &self,
        app: &AppHandle,
        host: &Host,
        lifetime: &CancellationToken,
        purpose: Purpose,
        resumed: Option<SshCredentials>,
        input: Option<&SecretInput>,
    ) -> Result<Authenticated> {
        let credentials = match (input, resumed) {
            (Some(input), _) => input.credentials(host.auth)?,
            (_, Some(previous)) => previous,
            _ => self.ssh_credentials(host).await?,
        };
        let handle = tokio::select! {
            biased;
            _ = lifetime.cancelled() => return Err(AppError::canceled()),
            result = ssh::connect(host, &credentials, &self.known, purpose) => result?,
        };
        // 只有经过 SSH 服务器验证的本次输入可以更新系统记录。失败不影响已登录会话。
        let warning = if let Some(input) = input.filter(|input| input.remember) {
            self.save_secret(app, host, lifetime, input.field, input.value.clone())
                .await
                .err()
                .map(|e| format!("未记住登录信息：{}", e.message))
        } else {
            None
        };
        Ok(Authenticated {
            handle,
            credentials,
            warning,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_input_must_match_the_selected_method() {
        for field in [
            SecretField::SshPassword,
            SecretField::Passphrase,
            SecretField::VncPassword,
        ] {
            let input = SecretInput {
                field,
                value: super::super::new_id().unwrap(),
                remember: true,
            };
            assert_eq!(
                input.credentials(AuthMethod::Password).is_ok(),
                field == SecretField::SshPassword
            );
            assert_eq!(
                input.credentials(AuthMethod::Key).is_ok(),
                field == SecretField::Passphrase
            );
            assert!(input.credentials(AuthMethod::Agent).is_err());
        }
    }

    #[test]
    fn ssh_reads_only_the_selected_field_and_preserves_desktop_on_write() {
        let mut stored = HostSecrets {
            vnc_password: Some(super::super::new_id().unwrap()),
            passphrase: Some(super::super::new_id().unwrap()),
            ssh_password: None,
        };
        assert!(matches!(
            SshCredentials::from_store(AuthMethod::Password, stored.clone()),
            SshCredentials::Password(None)
        ));
        assert!(matches!(
            SshCredentials::from_store(AuthMethod::Key, stored.clone()),
            SshCredentials::Key(Some(_))
        ));
        assert!(matches!(
            SshCredentials::from_store(AuthMethod::Agent, stored.clone()),
            SshCredentials::Agent
        ));
        let desktop = stored.vnc_password.clone();
        stored.set(SecretField::SshPassword, super::super::new_id().unwrap());
        assert!(stored.saved().ssh_password && stored.vnc_password == desktop);
        stored.set(SecretField::SshPassword, String::new());
        assert!(!stored.saved().ssh_password && stored.vnc_password == desktop);
    }
}
