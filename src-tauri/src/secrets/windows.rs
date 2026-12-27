//! Windows 通用凭据有单条大小限制，每台主机一条，仅保存在当前电脑。

use std::collections::HashMap;

use keyring_core::{api::CredentialStoreApi, Entry, Error};
use windows_native_keyring_store::Store;

use super::{AppError, HostSecrets, Result, SecretStore};

impl SecretStore {
    fn entry(&self, host_id: &str) -> Result<Entry> {
        let options = HashMap::from([("persistence", "local")]);
        Store::new()
            .and_then(|store| store.build(&self.service, host_id, Some(&options)))
            .map_err(credential_error)
    }

    pub fn get(&self, host_id: &str) -> Result<HostSecrets> {
        let _lock = self.access.lock().unwrap();
        read(&self.entry(host_id)?)
    }

    pub fn update(
        &self,
        host_id: &str,
        change: impl FnOnce(&mut HostSecrets),
    ) -> Result<HostSecrets> {
        let _lock = self.access.lock().unwrap();
        let entry = self.entry(host_id)?;
        let mut secrets = read(&entry)?;
        change(&mut secrets);
        if secrets.is_empty() {
            match entry.delete_credential() {
                Ok(()) | Err(Error::NoEntry) => (),
                Err(error) => return Err(credential_error(error)),
            }
        } else {
            let json =
                serde_json::to_vec(&secrets).map_err(|_| AppError::other("无法保存密码记录"))?;
            entry.set_secret(&json).map_err(credential_error)?;
        }
        Ok(secrets)
    }
}

fn read(entry: &Entry) -> Result<HostSecrets> {
    match entry.get_secret() {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|_| AppError::other("Windows 凭据管理器中的密码记录已损坏")),
        Err(Error::NoEntry) => Ok(HostSecrets::default()),
        Err(error) => Err(credential_error(error)),
    }
}

fn credential_error(error: Error) -> AppError {
    match error {
        Error::TooLong(..) => AppError::other("密码记录超出 Windows 凭据管理器的长度限制"),
        _ => AppError::other("无法访问 Windows 凭据管理器，请检查当前账户权限"),
    }
}
