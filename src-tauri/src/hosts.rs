//! 主机列表和已确认的主机指纹。这两个文件都不含密码。

use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::error::{AppError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthMethod {
    Password,
    Key,
    Agent,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ViewMode {
    /// 缩放远端画面以适应窗口。
    #[default]
    Fit,
    /// 让远端分辨率跟随窗口。
    Resize,
    /// 按原始大小显示，超出部分滚动。
    Actual,
}

/// 钥匙串里存了哪些密码。单独记下来，显示主机列表时就不用读钥匙串。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedSecrets {
    pub ssh_password: bool,
    pub passphrase: bool,
    pub vnc_password: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Host {
    pub id: String,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth: AuthMethod,
    #[serde(default)]
    pub key_path: String,
    /// 旧配置没有开关，继续使用原来的桌面入口。开关不是连接身份的一部分。
    #[serde(default = "vnc_default")]
    pub vnc_enabled: bool,
    /// 从远端看到的 VNC 地址，通常是 127.0.0.1。
    pub vnc_address: String,
    pub vnc_port: u16,
    /// 拖到画面上的文件传到哪里。留空表示远端桌面。
    #[serde(default)]
    pub upload_dir: String,
    #[serde(default)]
    pub view_mode: ViewMode,
    #[serde(default)]
    pub saved: SavedSecrets,
}

fn vnc_default() -> bool {
    true
}

/// 纯 SSH 保存只接受 SSH 字段和桌面开关。桌面参数、凭据及保存标记均由后端保留。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SshHostInput {
    #[serde(default)]
    pub id: String,
    name: Option<String>,
    address: Option<String>,
    port: Option<u16>,
    username: Option<String>,
    auth: Option<AuthMethod>,
    key_path: Option<String>,
    vnc_enabled: Option<bool>,
}

impl SshHostInput {
    pub fn merge(self, old: Option<&Host>) -> Result<Host> {
        let mut host = old.cloned().unwrap_or_else(|| Host {
            id: String::new(),
            name: String::new(),
            address: String::new(),
            port: 22,
            username: String::new(),
            auth: AuthMethod::Password,
            key_path: String::new(),
            vnc_enabled: vnc_default(),
            vnc_address: "127.0.0.1".into(),
            vnc_port: 5901,
            upload_dir: String::new(),
            view_mode: ViewMode::Fit,
            saved: SavedSecrets::default(),
        });
        if let Some(name) = self.name {
            host.name = name;
        }
        if let Some(address) = self.address {
            host.address = address;
        }
        if let Some(port) = self.port {
            host.port = port;
        }
        if let Some(username) = self.username {
            host.username = username;
        }
        if let Some(auth) = self.auth {
            host.auth = auth;
        }
        if let Some(path) = self.key_path {
            host.key_path = path;
        }
        if let Some(enabled) = self.vnc_enabled {
            host.vnc_enabled = enabled;
        }
        host.normalize_ssh();
        host.validate_ssh()?;
        Ok(host)
    }
}

impl Host {
    pub fn endpoint(&self) -> String {
        endpoint(&self.address, self.port)
    }

    pub fn normalize_ssh(&mut self) {
        for text in [
            &mut self.name,
            &mut self.address,
            &mut self.username,
            &mut self.key_path,
        ] {
            *text = text.trim().to_owned();
        }
    }

    pub fn connection_changed(&self, old: &Host) -> bool {
        self.endpoint() != old.endpoint()
            || self.username != old.username
            || self.auth != old.auth
            || self.key_path != old.key_path
            || self.vnc_port != old.vnc_port
            || self.vnc_address != old.vnc_address
    }

    pub fn validate_ssh(&self) -> Result<()> {
        let missing = |what: &str| Err(AppError::other(format!("请填写{what}")));
        if self.address.trim().is_empty() {
            return missing("主机地址");
        }
        if self.username.trim().is_empty() {
            return missing("用户名");
        }
        if self.port == 0 {
            return Err(AppError::other("端口必须是 1–65535 之间的数字"));
        }
        if self.auth == AuthMethod::Key && self.key_path.trim().is_empty() {
            return missing("密钥文件");
        }
        Ok(())
    }

    pub fn prepare_save(&mut self, old: Option<&Host>) -> Result<()> {
        self.normalize_ssh();
        if !self.vnc_enabled {
            // Hidden fields cannot change the saved desktop endpoint or invalidate its password.
            self.vnc_address = old.map_or_else(|| "127.0.0.1".into(), |h| h.vnc_address.clone());
            self.vnc_port = old.map_or(5901, |h| h.vnc_port);
            self.view_mode = old.map(|h| h.view_mode).unwrap_or_default();
            self.upload_dir = old.map(|h| h.upload_dir.clone()).unwrap_or_default();
            return self.validate_ssh();
        }
        self.vnc_address = self.vnc_address.trim().to_owned();
        self.upload_dir = self.upload_dir.trim().to_owned();
        if self.vnc_address.is_empty() {
            self.vnc_address = "127.0.0.1".into();
        }
        self.validate_desktop()
    }

    pub fn validate_desktop(&self) -> Result<()> {
        if !self.vnc_enabled {
            return Err(AppError::other("此主机未开启 VNC 远程桌面，请先开启并保存"));
        }
        self.validate_ssh()?;
        if self.vnc_port == 0 {
            return Err(AppError::other("端口必须是 1–65535 之间的数字"));
        }
        if self.vnc_address != "127.0.0.1" {
            return Err(AppError::other("VNC 连接仅支持远端回环地址"));
        }
        if !self.upload_dir.is_empty()
            && self.upload_dir != "~"
            && !self.upload_dir.starts_with("~/")
            && !self.upload_dir.starts_with('/')
        {
            return Err(AppError::other("上传目录要以 / 或 ~ 开头"));
        }
        Ok(())
    }
}

pub fn endpoint(address: &str, port: u16) -> String {
    format!("{}:{port}", address.to_lowercase())
}

/// 整体读写的 JSON 文件。
pub struct JsonFile<T> {
    path: PathBuf,
    value: Mutex<Option<T>>,
}

impl<T: Default + Clone + Serialize + DeserializeOwned> JsonFile<T> {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            value: Mutex::new(None),
        }
    }

    pub fn get(&self) -> Result<T> {
        let mut value = self.value.lock().unwrap();
        if value.is_none() {
            *value = Some(self.read()?);
        }
        Ok(value.clone().unwrap_or_default())
    }

    /// 修改并写回文件。写入失败时内存里的值保持不变。
    pub fn update<R>(&self, change: impl FnOnce(&mut T) -> Result<R>) -> Result<R> {
        let mut value = self.value.lock().unwrap();
        let mut next = match value.take() {
            Some(current) => {
                *value = Some(current.clone());
                current
            }
            None => self.read()?,
        };
        let result = change(&mut next)?;
        let data = serde_json::to_vec_pretty(&next).map_err(|e| AppError::other(e.to_string()))?;
        write_private(&self.path, &data)
            .map_err(|error| AppError::local("保存配置失败", &error))?;
        *value = Some(next);
        Ok(result)
    }

    fn read(&self) -> Result<T> {
        match fs::read(&self.path) {
            // 文件损坏时报错，不能当成空列表，否则下次保存会把原内容冲掉。
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                AppError::other(format!("配置文件 {} 已损坏：{error}", self.path.display()))
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
            Err(error) => Err(AppError::local("读取配置失败", &error)),
        }
    }
}

/// 先写临时文件再改名，避免中途退出留下半个文件。
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension("tmp");
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .write(true)
        .create(true)
        .truncate(true)
        .open(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temp, path)
}

pub type HostList = JsonFile<Vec<Host>>;

/// `地址:端口` → OpenSSH 格式的公钥。
pub type KnownHosts = JsonFile<BTreeMap<String, String>>;

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vnc-client-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn keeps_values_across_restarts() {
        let path = temp_file("known.json");
        let _ = fs::remove_file(&path);
        let file = KnownHosts::new(path.clone());
        assert!(file.get().unwrap().is_empty());
        file.update(|known| {
            known.insert(endpoint("Example.COM", 22), "key".into());
            Ok(())
        })
        .unwrap();
        let reopened = KnownHosts::new(path.clone());
        assert_eq!(reopened.get().unwrap()["example.com:22"], "key");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn refuses_to_overwrite_a_damaged_file() {
        let path = temp_file("damaged.json");
        fs::write(&path, b"{ not json").unwrap();
        let file = KnownHosts::new(path.clone());
        assert!(file.get().is_err());
        assert!(file.update(|_| Ok(())).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{ not json");
    }

    #[test]
    fn a_rejected_change_is_not_kept() {
        let path = temp_file("rejected.json");
        let _ = fs::remove_file(&path);
        let file = KnownHosts::new(path);
        let result: Result<()> = file.update(|known| {
            known.insert("a:1".into(), "x".into());
            Err(AppError::other("no"))
        });
        assert!(result.is_err());
        assert!(file.get().unwrap().is_empty());
    }
}
