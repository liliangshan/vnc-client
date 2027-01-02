//! 每个桌面或标签独占一个文件上下文，SSH 画面重连不重置任务队列。

use std::sync::Arc;
use tokio_util::sync::CancellationToken;

use crate::{
    hosts::{Host, KnownHosts},
    secrets::SshCredentials,
    sftp::RemoteFiles,
    transfer::Transfers,
};

pub struct FileContext {
    pub remote: Arc<RemoteFiles>,
    pub transfers: Arc<Transfers>,
    pub lifetime: CancellationToken,
}

impl FileContext {
    pub fn new(host: Host, credentials: SshCredentials, known: Arc<KnownHosts>) -> Self {
        Self {
            remote: Arc::new(RemoteFiles::new(host, credentials, known)),
            transfers: Arc::default(),
            lifetime: CancellationToken::new(),
        }
    }

    /// 在途传输仍然拥有原连接，后续操作才使用新凭据。
    pub fn reauthenticate(
        &mut self,
        host: Host,
        credentials: SshCredentials,
        known: Arc<KnownHosts>,
    ) {
        self.remote = Arc::new(RemoteFiles::new(host, credentials, known));
    }
}

impl Drop for FileContext {
    fn drop(&mut self) {
        self.lifetime.cancel();
        self.transfers.cancel_all();
    }
}
