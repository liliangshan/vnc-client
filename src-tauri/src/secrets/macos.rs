//! macOS 上保持原来的合并记录，读取失败时不覆盖。

use super::*;
use security_framework::os::macos::keychain::SecKeychain;
use std::collections::BTreeMap;

const ACCOUNT: &str = "所有主机的密码";
type AllSecrets = BTreeMap<String, HostSecrets>;

impl SecretStore {
    #[cfg(not(feature = "e2e"))]
    fn keychain() -> Result<SecKeychain> {
        SecKeychain::default().map_err(keychain_error)
    }

    #[cfg(feature = "e2e")]
    fn keychain() -> Result<SecKeychain> {
        use security_framework::os::macos::keychain::CreateOptions;
        let path = std::path::PathBuf::from(std::env::var_os("VNC_E2E_CONFIG").unwrap())
            .join("test.keychain-db");
        if path.exists() {
            return SecKeychain::open(path).map_err(keychain_error);
        }
        CreateOptions::new()
            .password(&std::env::var("VNC_TEST_SSH").unwrap())
            .create(path)
            .map_err(keychain_error)
    }

    fn read(&self, keychain: &SecKeychain) -> Result<AllSecrets> {
        match keychain.find_generic_password(&self.service, ACCOUNT) {
            Ok((value, _)) => serde_json::from_slice(&value)
                .map_err(|_| AppError::other("钥匙串里的密码记录已损坏")),
            Err(error) if error.code() == -25300 => Ok(AllSecrets::new()), // errSecItemNotFound
            Err(error) => Err(keychain_error(error)),
        }
    }

    pub fn get(&self, host_id: &str) -> Result<HostSecrets> {
        let _lock = self.access.lock().unwrap();
        Ok(self
            .read(&Self::keychain()?)?
            .remove(host_id)
            .unwrap_or_default())
    }

    pub fn update(
        &self,
        host_id: &str,
        change: impl FnOnce(&mut HostSecrets),
    ) -> Result<HostSecrets> {
        let _lock = self.access.lock().unwrap();
        let keychain = Self::keychain()?;
        let mut all = self.read(&keychain)?;
        let mut secrets = all.remove(host_id).unwrap_or_default();
        change(&mut secrets);
        if !secrets.is_empty() {
            all.insert(host_id.to_owned(), secrets.clone());
        }
        if all.is_empty() {
            match keychain.find_generic_password(&self.service, ACCOUNT) {
                Ok((_, item)) => item.delete(),
                Err(error) if error.code() == -25300 => (),
                Err(error) => return Err(keychain_error(error)),
            }
            if !self.read(&keychain)?.is_empty() {
                return Err(AppError::other("钥匙串未删除该记录"));
            }
        } else {
            let json = serde_json::to_vec(&all).map_err(|_| AppError::other("无法保存密码记录"))?;
            keychain
                .set_generic_password(&self.service, ACCOUNT, &json)
                .map_err(keychain_error)?;
        }
        Ok(secrets)
    }
}

fn keychain_error(error: security_framework::base::Error) -> AppError {
    AppError::other(format!(
        "钥匙串访问失败（{}）。请检查登录钥匙串是否已解锁，并确认系统授权。",
        error.code()
    ))
}
