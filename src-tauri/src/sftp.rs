//! 浏览远端文件。和画面分开，单独用一条 SSH 连接，
//! 这样传大文件时，鼠标键盘的数据不用排在文件数据后面。

use std::{
    io,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use futures_util::{stream, StreamExt};
use russh_sftp::{
    client::{error::Error as SftpError, SftpSession},
    protocol::{FileAttributes, StatusCode},
};
use serde::Serialize;
use tokio::{io::AsyncReadExt, time::timeout};

use crate::{
    error::{AppError, Result},
    hosts::{Host, KnownHosts},
    secrets::SshCredentials,
    ssh::{self, Purpose},
};

/// 一台主机的文件连接。断开后，下次使用时自动重连。
pub struct RemoteFiles {
    host: Host,
    secrets: SshCredentials,
    known: Arc<KnownHosts>,
    current: tokio::sync::Mutex<Option<Arc<Connection>>>,
}

pub struct Connection {
    ssh: ssh::Handle,
    pub sftp: SftpSession,
    home: String,
    last_used: Mutex<SystemTime>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub size: u64,
    /// 修改时间，Unix 秒。
    pub modified: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub path: String,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Places {
    pub home: String,
    /// 拖到画面上的文件传到这里。
    pub upload_dir: String,
}

impl RemoteFiles {
    pub fn new(host: Host, secrets: SshCredentials, known: Arc<KnownHosts>) -> Self {
        Self {
            host,
            secrets,
            known,
            current: tokio::sync::Mutex::new(None),
        }
    }

    // Standalone file windows pass the already authenticated SSH connection.
    // This RemoteFiles is not published to the registry until SFTP is ready.
    pub async fn attach(&self, handle: ssh::Handle) -> Result<()> {
        let connection = Connection::from_handle(handle).await?;
        *self.current.lock().await = Some(Arc::new(connection));
        Ok(())
    }

    pub async fn connection(&self) -> Result<Arc<Connection>> {
        let mut current = self.current.lock().await;
        if let Some(connection) = current.as_ref() {
            if connection.is_alive().await {
                return Ok(connection.clone());
            }
        }
        *current = None;
        let connection = Arc::new(Connection::open(&self.host, &self.secrets, &self.known).await?);
        *current = Some(connection.clone());
        Ok(connection)
    }

    pub async fn places(&self, terminal: bool) -> Result<Places> {
        let connection = self.connection().await?;
        let upload_dir = match self.host.upload_dir.as_str() {
            "" if terminal => connection.home.clone(),
            "" => connection.desktop_dir().await,
            custom => connection.expand(custom),
        };
        Ok(Places {
            home: connection.home.clone(),
            upload_dir,
        })
    }

    pub async fn list(&self, path: &str) -> Result<Listing> {
        self.connection().await?.list(path).await
    }
}

impl Connection {
    async fn open(host: &Host, secrets: &SshCredentials, known: &KnownHosts) -> Result<Self> {
        let ssh = ssh::connect(host, secrets, known, Purpose::Files).await?;
        Self::from_handle(ssh).await
    }

    async fn from_handle(ssh: ssh::Handle) -> Result<Self> {
        let start = async {
            let mut channel = ssh
                .channel_open_session()
                .await
                .map_err(|error| ssh::ssh_error(&error))?;
            channel
                .request_subsystem(true, "sftp")
                .await
                .map_err(|error| ssh::ssh_error(&error))?;
            // request_subsystem only queues the request. A refused subsystem may
            // leave the channel open without ever sending a protocol greeting.
            loop {
                match channel.wait().await {
                    Some(russh::ChannelMsg::Success) => break,
                    Some(russh::ChannelMsg::WindowAdjusted { .. }) => continue,
                    _ => return Err(AppError::other("远端没有开启文件传输（SFTP）")),
                }
            }
            let config = russh_sftp::client::Config {
                // 上行带宽小的时候，一个请求可能要排队很久。真正断线由 SSH 保活发现。
                request_timeout_secs: 60,
                ..Default::default()
            };
            let sftp = SftpSession::new_with_config(channel.into_stream(), config)
                .await
                .map_err(|_| AppError::other("远端没有开启文件传输（SFTP）"))?;
            let home = sftp
                .canonicalize(".")
                .await
                .map_err(|error| remote_error("读取主目录失败", &error))?;
            Ok((sftp, home))
        };
        let (sftp, home) = timeout(Duration::from_secs(20), start)
            .await
            .map_err(|_| AppError::network("打开文件传输超时"))??;
        Ok(Self {
            ssh,
            sftp,
            home,
            last_used: Mutex::new(SystemTime::now()),
        })
    }

    /// 闲置一段时间后先探测一次，避免睡眠唤醒后卡在失效的连接上。
    async fn is_alive(&self) -> bool {
        if self.ssh.is_closed() {
            return false;
        }
        let idle = self
            .last_used
            .lock()
            .unwrap()
            .elapsed()
            .unwrap_or(Duration::MAX);
        let alive = idle < Duration::from_secs(30)
            || ssh::responds(&self.ssh, Duration::from_secs(5)).await;
        if alive {
            *self.last_used.lock().unwrap() = SystemTime::now();
        }
        alive
    }

    pub fn is_closed(&self) -> bool {
        self.ssh.is_closed()
    }

    /// 把 `~` 换成远端主目录。
    pub fn expand(&self, path: &str) -> String {
        match path.strip_prefix('~') {
            Some("") => self.home.clone(),
            Some(rest) if rest.starts_with('/') => join(&self.home, rest.trim_start_matches('/')),
            _ => path.to_owned(),
        }
    }

    pub async fn exists(&self, path: &str) -> Result<bool> {
        match self.sftp.symlink_metadata(path).await {
            Ok(_) => Ok(true),
            Err(SftpError::Status(status)) if status.status_code == StatusCode::NoSuchFile => {
                Ok(false)
            }
            Err(error) => Err(remote_error("检查远端文件失败", &error)),
        }
    }

    /// 路径不存在时返回 `None`，否则返回它是不是文件夹。
    pub async fn is_dir(&self, path: &str) -> Result<Option<bool>> {
        match self.sftp.symlink_metadata(path).await {
            Ok(meta) if meta.is_symlink() => {
                Err(AppError::other("目标是符号链接，请另选文件名或目录"))
            }
            Ok(meta) => Ok(Some(meta.is_dir())),
            Err(SftpError::Status(status)) if status.status_code == StatusCode::NoSuchFile => {
                Ok(None)
            }
            Err(error) => Err(remote_error("检查远端文件失败", &error)),
        }
    }

    pub async fn ensure_dir(&self, path: &str) -> Result<()> {
        if self.is_dir(path).await? == Some(true) {
            return Ok(());
        }
        self.sftp
            .create_dir(path)
            .await
            .map_err(|error| remote_error(&format!("创建远端文件夹 {path} 失败"), &error))
    }

    /// 新文件使用 SFTP 的不覆盖改名；只有用户确认时才允许原子替换。
    pub async fn publish(
        &self,
        part: &str,
        target: &str,
        what: &str,
        overwrite: bool,
    ) -> Result<()> {
        let failed = |error: SftpError| remote_error(what, &error);
        if !overwrite || !self.exists(target).await? {
            return self.sftp.rename(part, target).await.map_err(failed);
        }
        let old = self.sftp.symlink_metadata(target).await.map_err(failed)?;
        if !old.is_regular() {
            return Err(AppError::other(format!("{what}：只能覆盖普通文件")));
        }
        if let Some(mode) = old.permissions {
            let mut attrs = FileAttributes::empty();
            attrs.permissions = Some(mode & 0o777);
            self.sftp.set_metadata(part, attrs).await.map_err(failed)?;
        }
        if !self.sftp.posix_rename(part, target).await.map_err(failed)? {
            return Err(AppError::other(
                "远端不支持原子替换，原文件已保留，请选择保留两份",
            ));
        }
        Ok(())
    }

    /// 远端桌面目录。中文系统通常叫“桌面”，以系统自己的配置为准。
    async fn desktop_dir(&self) -> String {
        let mut config = String::new();
        if let Ok(file) = self
            .sftp
            .open(join(&self.home, ".config/user-dirs.dirs"))
            .await
        {
            let _ = file.take(64 * 1024).read_to_string(&mut config).await;
        }
        let configured = desktop_from_config(&config, &self.home);
        for candidate in configured
            .into_iter()
            .chain([join(&self.home, "桌面"), join(&self.home, "Desktop")])
        {
            if matches!(self.sftp.metadata(&candidate).await, Ok(meta) if meta.is_dir()) {
                return candidate;
            }
        }
        self.home.clone()
    }

    async fn list(&self, path: &str) -> Result<Listing> {
        let what = "打开文件夹失败";
        let path = self
            .sftp
            .canonicalize(self.expand(path))
            .await
            .map_err(|error| remote_error(what, &error))?;
        let entries: Vec<_> = self
            .sftp
            .read_dir(&path)
            .await
            .map_err(|error| remote_error(what, &error))?
            .filter(|entry| is_safe_name(&entry.file_name()))
            .collect();
        let entries = stream::iter(entries)
            .map(|entry| async move {
                let meta = entry.metadata();
                let is_link = meta.is_symlink();
                // 链接要看它指向什么，才知道能不能点进去。
                let target = match is_link {
                    true => self.sftp.metadata(entry.path()).await.ok(),
                    false => None,
                };
                let shown = target.as_ref().unwrap_or(&meta);
                Entry {
                    name: entry.file_name(),
                    is_dir: shown.is_dir(),
                    is_link,
                    size: shown.size.unwrap_or(0),
                    modified: shown.mtime,
                }
            })
            .buffered(16)
            .collect()
            .await;
        Ok(Listing { path, entries })
    }
}

/// 解析 `XDG_DESKTOP_DIR="$HOME/桌面"`。
fn desktop_from_config(config: &str, home: &str) -> Option<String> {
    let value = config
        .lines()
        .find_map(|line| line.trim().strip_prefix("XDG_DESKTOP_DIR="))?
        .trim_matches('"');
    match value.strip_prefix("$HOME") {
        Some(rest) => Some(join(home, rest.trim_matches('/'))),
        None if value.starts_with('/') => Some(value.to_owned()),
        None => None,
    }
}

/// 远端返回的名字会用来拼本机路径，带路径成分的一律不要。
pub fn is_safe_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

pub fn join(dir: &str, name: &str) -> String {
    match (dir.trim_end_matches('/'), name) {
        ("", "") => "/".to_owned(),
        (dir, "") => dir.to_owned(),
        (dir, name) => format!("{dir}/{name}"),
    }
}

pub fn remote_error(what: &str, error: &SftpError) -> AppError {
    let reason = match error {
        SftpError::Status(status) => match status.status_code {
            StatusCode::NoSuchFile => "远端文件或文件夹不存在",
            StatusCode::PermissionDenied => "没有权限",
            StatusCode::Failure => "远端拒绝了这个操作，可能是磁盘已满或文件被占用",
            StatusCode::NoConnection | StatusCode::ConnectionLost => {
                return AppError::network(format!("{what}：连接中断"))
            }
            _ => return AppError::other(format!("{what}：{}", status.error_message)),
        },
        _ => return AppError::network(format!("{what}：连接中断")),
    };
    AppError::other(format!("{what}：{reason}"))
}

/// 读写远端文件内容时，SFTP 错误会包在 `io::Error` 里。
pub fn remote_io_error(what: &str, error: &io::Error) -> AppError {
    match error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<SftpError>())
    {
        Some(inner) => remote_error(what, inner),
        None => AppError::other(format!("{what}：{error}。可能是远端磁盘已满")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_paths() {
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join("/home/u/", "a b"), "/home/u/a b");
        assert_eq!(join("/home/u", ""), "/home/u");
        assert_eq!(join("/", ""), "/");
    }

    #[test]
    fn finds_the_desktop_folder() {
        let config = "# comment\nXDG_DOWNLOAD_DIR=\"$HOME/下载\"\nXDG_DESKTOP_DIR=\"$HOME/桌面\"\n";
        assert_eq!(
            desktop_from_config(config, "/home/u").as_deref(),
            Some("/home/u/桌面")
        );
        assert_eq!(
            desktop_from_config("XDG_DESKTOP_DIR=\"/data/desk\"", "/home/u").as_deref(),
            Some("/data/desk")
        );
        // 没有单独桌面目录时，系统会把它写成主目录。
        assert_eq!(
            desktop_from_config("XDG_DESKTOP_DIR=\"$HOME/\"", "/home/u").as_deref(),
            Some("/home/u")
        );
        assert_eq!(desktop_from_config("", "/home/u"), None);
    }

    #[test]
    fn rejects_names_that_could_escape_the_download_folder() {
        for name in ["", ".", "..", "../x", "a/b", "/etc/passwd", "a\0b"] {
            assert!(!is_safe_name(name), "{name:?}");
        }
        for name in ["..a", "报告.pdf", "a b", ".bashrc"] {
            assert!(is_safe_name(name), "{name:?}");
        }
    }
}
