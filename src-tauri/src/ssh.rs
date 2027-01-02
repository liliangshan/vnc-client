//! SSH 登录：先核对主机指纹，再用密码、密钥或 ssh-agent 认证。

use std::{
    borrow::Cow,
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

use russh::{
    client::{self, AuthResult, KeyboardInteractiveAuthResponse},
    keys::{
        self,
        agent::{client::AgentClient, AgentIdentity},
        HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate,
    },
    ChannelOpenFailure, MethodKind, MethodSet, Preferred,
};
use tokio::{net::TcpStream, time::timeout};

use crate::{
    error::{AppError, ErrorKind, HostKeyInfo, Result, SecretField},
    hosts::{AuthMethod, Host, KnownHosts},
    secrets::SshCredentials,
};

pub type Handle = client::Handle<Verifier>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(20);

/// 只接受用户确认过的主机公钥，同时记下服务器出示的公钥。
pub struct Verifier {
    trusted: Option<PublicKey>,
    presented: Arc<Mutex<Option<PublicKey>>>,
}

impl client::Handler for Verifier {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_key: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = server_key else {
            return Ok(false);
        };
        *self.presented.lock().unwrap() = Some(key.clone());
        Ok(self
            .trusted
            .as_ref()
            .is_some_and(|trusted| trusted.key_data() == key.key_data()))
    }
}

/// 这条连接用来做什么。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// 画面和键鼠，断线要尽快发现。
    Screen,
    /// 交互式会话，空闲时依靠 SSH 保活检测断线。
    Terminal,
    /// 传文件。上行很慢时，一批数据可能要发很久，不能误判成断线。
    Files,
}

/// 建立一条已登录的 SSH 连接。
pub async fn connect(
    host: &Host,
    secrets: &SshCredentials,
    known: &KnownHosts,
    purpose: Purpose,
) -> Result<Handle> {
    host.validate_ssh()?;
    let trusted = known
        .get()?
        .get(&host.endpoint())
        .map(|key| PublicKey::from_openssh(key))
        .transpose()
        .map_err(|_| AppError::other("保存的主机指纹已损坏，请清除后重新确认"))?;

    let stream = timeout(
        CONNECT_TIMEOUT,
        TcpStream::connect((host.address.as_str(), host.port)),
    )
    .await
    .map_err(|_| AppError::network(format!("连接 {} 超时", host.endpoint())))?
    .map_err(|error| tcp_error(host, &error))?;
    let _ = stream.set_nodelay(true);

    let presented = Arc::new(Mutex::new(None));
    let verifier = Verifier {
        trusted: trusted.clone(),
        presented: presented.clone(),
    };
    let connected = timeout(
        LOGIN_TIMEOUT,
        client::connect_stream(
            Arc::new(config(trusted.as_ref(), purpose)),
            stream,
            verifier,
        ),
    )
    .await
    .map_err(|_| AppError::network("SSH 握手超时"))?;
    let mut handle = match connected {
        Ok(handle) => handle,
        Err(russh::Error::UnknownKey) => {
            let presented = presented.lock().unwrap().take();
            return Err(host_key_error(presented, trusted));
        }
        Err(error) => return Err(ssh_error(&error)),
    };

    timeout(LOGIN_TIMEOUT, authenticate(&mut handle, host, secrets))
        .await
        .map_err(|_| AppError::network("SSH 登录超时"))??;
    Ok(handle)
}

fn config(trusted: Option<&PublicKey>, purpose: Purpose) -> client::Config {
    let mut preferred = Preferred::default();
    if let Some(trusted) = trusted {
        // 服务器可能有多种主机密钥。优先协商上次确认过的那种，
        // 免得服务器新增一种密钥就被误报成指纹变化。
        let known = trusted.algorithm();
        let mut order = preferred.key.to_vec();
        order.sort_by_key(|algorithm| {
            !(*algorithm == known || (algorithm.clone().is_rsa() && known.clone().is_rsa()))
        });
        preferred.key = Cow::Owned(order);
    }
    let mut config = client::Config::default();
    config.preferred = preferred;
    config.nodelay = true;
    // 连续约 30 秒收不到任何回应就判定断线。
    config.keepalive_interval = Some(Duration::from_secs(10));
    config.keepalive_max = 2;
    // 断网时发送缓冲区写满后，保活检测也会跟着停住，需要这一项兜底。
    config.inactivity_timeout = match purpose {
        Purpose::Screen => Some(Duration::from_secs(35)),
        Purpose::Files => Some(Duration::from_secs(120)),
        Purpose::Terminal => None,
    };
    config
}

fn host_key_error(presented: Option<PublicKey>, trusted: Option<PublicKey>) -> AppError {
    let Some(presented) = presented else {
        return AppError::other("服务器使用了不支持的主机证书");
    };
    let fingerprint = |key: &PublicKey| key.fingerprint(HashAlg::Sha256).to_string();
    let (kind, message) = match trusted {
        None => (
            ErrorKind::HostKeyUnknown,
            "第一次连接这台主机，需要确认指纹",
        ),
        Some(_) => (
            ErrorKind::HostKeyChanged,
            "主机指纹和上次确认的不一样，已拒绝连接",
        ),
    };
    AppError {
        host_key: Some(Box::new(HostKeyInfo {
            algorithm: presented.algorithm().to_string(),
            fingerprint: fingerprint(&presented),
            key: presented.to_openssh().unwrap_or_default(),
            previous: trusted.as_ref().map(fingerprint),
        })),
        ..AppError::new(kind, message)
    }
}

async fn authenticate(handle: &mut Handle, host: &Host, secrets: &SshCredentials) -> Result<()> {
    match (host.auth, secrets) {
        (AuthMethod::Password, SshCredentials::Password(password)) => {
            let Some(password) = password else {
                return Err(AppError::needs_secret(
                    SecretField::SshPassword,
                    "请输入 SSH 密码",
                ));
            };
            with_password(handle, &host.username, password).await
        }
        (AuthMethod::Key, SshCredentials::Key(passphrase)) => {
            with_key(handle, host, passphrase.clone()).await
        }
        (AuthMethod::Agent, SshCredentials::Agent) => with_agent(handle, &host.username).await,
        _ => Err(AppError::other("凭据与 SSH 认证方式不匹配")),
    }
}

async fn with_password(handle: &mut Handle, user: &str, password: &str) -> Result<()> {
    let result = handle
        .authenticate_password(user, password)
        .await
        .map_err(|error| ssh_error(&error))?;
    let AuthResult::Failure {
        remaining_methods,
        partial_success,
    } = result
    else {
        return Ok(());
    };
    // 有些服务器只开放“键盘交互”方式，问的其实还是密码。
    let interactive_only = !remaining_methods.contains(&MethodKind::Password)
        && remaining_methods.contains(&MethodKind::KeyboardInteractive);
    if interactive_only && !partial_success && with_prompts(handle, user, password).await? {
        return Ok(());
    }
    Err(rejected(
        partial_success,
        &remaining_methods,
        AppError::needs_secret(SecretField::SshPassword, "SSH 用户名或密码不正确"),
    ))
}

async fn with_prompts(handle: &mut Handle, user: &str, password: &str) -> Result<bool> {
    let mut response = handle
        .authenticate_keyboard_interactive_start(user, None)
        .await
        .map_err(|error| ssh_error(&error))?;
    for _ in 0..4 {
        let KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } = response else {
            break;
        };
        let answers = prompts
            .iter()
            .map(|prompt| if prompt.echo { "" } else { password }.to_owned())
            .collect();
        response = handle
            .authenticate_keyboard_interactive_respond(answers)
            .await
            .map_err(|error| ssh_error(&error))?;
    }
    Ok(matches!(response, KeyboardInteractiveAuthResponse::Success))
}

async fn with_key(handle: &mut Handle, host: &Host, passphrase: Option<String>) -> Result<()> {
    let path = expand_home(&host.key_path);
    let has_passphrase = passphrase.is_some();
    // 带口令的密钥解密较慢，不能占用异步线程。
    let key =
        tokio::task::spawn_blocking(move || keys::load_secret_key(path, passphrase.as_deref()))
            .await
            .map_err(|error| AppError::other(error.to_string()))?
            .map_err(|error| match error {
                keys::Error::IO(error) => AppError::local("读取密钥文件失败", &error),
                keys::Error::KeyIsEncrypted => {
                    AppError::needs_secret(SecretField::Passphrase, "这个密钥有口令，请输入")
                }
                _ if has_passphrase => {
                    AppError::needs_secret(SecretField::Passphrase, "密钥口令不正确")
                }
                error => AppError::other(format!("无法识别密钥文件：{error}")),
            })?;
    let hash = rsa_hash(handle).await?;
    let result = handle
        .authenticate_publickey(
            &host.username,
            PrivateKeyWithHashAlg::new(Arc::new(key), hash),
        )
        .await
        .map_err(|error| ssh_error(&error))?;
    match result {
        AuthResult::Success => Ok(()),
        AuthResult::Failure {
            remaining_methods,
            partial_success,
        } => Err(rejected(
            partial_success,
            &remaining_methods,
            AppError::new(
                ErrorKind::AuthFailed,
                "服务器不接受这个密钥，请确认用户名，以及公钥已加入远端的 ~/.ssh/authorized_keys",
            ),
        )),
    }
}

async fn with_agent(handle: &mut Handle, user: &str) -> Result<()> {
    let failed = |message: &str| AppError::new(ErrorKind::AuthFailed, message);
    #[cfg(unix)]
    let connecting = AgentClient::connect_env();
    #[cfg(windows)]
    let connecting = AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent");
    let mut agent = connecting
        .await
        .map_err(|_| failed("没有找到正在运行的 ssh-agent"))?;
    let identities = agent
        .request_identities()
        .await
        .map_err(|_| failed("无法读取 ssh-agent 里的密钥"))?;
    if identities.is_empty() {
        return Err(failed("ssh-agent 里没有密钥，请先用 ssh-add 添加"));
    }
    let rsa = rsa_hash(handle).await?;
    // sshd 默认最多允许 6 次尝试，超过会直接断开。
    for identity in identities.into_iter().take(5) {
        let hash = match identity.public_key().algorithm().is_rsa() {
            true => rsa,
            false => None,
        };
        let result = match identity {
            AgentIdentity::PublicKey { key, .. } => {
                handle
                    .authenticate_publickey_with(user, key, hash, &mut agent)
                    .await
            }
            AgentIdentity::Certificate { certificate, .. } => {
                handle
                    .authenticate_certificate_with(user, certificate, hash, &mut agent)
                    .await
            }
        };
        // 单个密钥签名失败时继续试下一个。
        if matches!(result, Ok(AuthResult::Success)) {
            return Ok(());
        }
        if handle.is_closed() {
            break;
        }
    }
    Err(failed("服务器不接受 ssh-agent 里的密钥"))
}

async fn rsa_hash(handle: &Handle) -> Result<Option<HashAlg>> {
    Ok(handle
        .best_supported_rsa_hash()
        .await
        .map_err(|error| ssh_error(&error))?
        .flatten())
}

fn rejected(partial_success: bool, remaining: &MethodSet, wrong: AppError) -> AppError {
    if partial_success {
        let methods: Vec<String> = remaining.iter().map(String::from).collect();
        return AppError::new(
            ErrorKind::AuthFailed,
            format!("服务器还要求第二步验证（{}），暂不支持", methods.join("、")),
        );
    }
    wrong
}

/// 等到连接断开才返回。
///
/// 平时靠保活检测。Mac 从睡眠中醒来时，原来的连接往往已经失效，
/// 这里主动探测一次，不用再等半分钟。
pub async fn closed(handle: &Handle) {
    const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
    loop {
        let (awake, wall) = (Instant::now(), SystemTime::now());
        tokio::time::sleep(Duration::from_secs(2)).await;
        if handle.is_closed() {
            return;
        }
        // Instant 在睡眠期间不走，SystemTime 照走，差值就是睡眠时间。
        let asleep = wall
            .elapsed()
            .unwrap_or_default()
            .saturating_sub(awake.elapsed());
        if asleep > Duration::from_secs(10) && !responds(handle, PROBE_TIMEOUT).await {
            return;
        }
    }
}

/// 服务器是否还有回应。
pub async fn responds(handle: &Handle, limit: Duration) -> bool {
    timeout(limit, handle.send_ping()).await.is_ok() && !handle.is_closed()
}

pub fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => std::env::home_dir().unwrap_or_default().join(rest),
        None => PathBuf::from(path),
    }
}

fn tcp_error(host: &Host, error: &io::Error) -> AppError {
    use io::ErrorKind as Io;
    let endpoint = host.endpoint();
    AppError::network(match error.kind() {
        Io::ConnectionRefused => format!("{endpoint} 拒绝连接，请确认 SSH 已启动、端口正确"),
        Io::TimedOut => format!("连接 {endpoint} 超时"),
        Io::HostUnreachable | Io::NetworkUnreachable if cfg!(windows) => {
            format!("无法访问 {endpoint}，请检查网络和防火墙设置")
        }
        Io::HostUnreachable | Io::NetworkUnreachable => format!(
            "无法访问 {endpoint}，请检查网络。如果是局域网主机，还要在“系统设置 → 隐私与安全性 → 本地网络”里允许本应用"
        ),
        _ if error.to_string().contains("lookup") => format!("找不到主机 {}", host.address),
        _ => format!("无法连接 {endpoint}：{error}"),
    })
}

pub fn ssh_error(error: &russh::Error) -> AppError {
    use russh::Error as Ssh;
    match error {
        Ssh::ChannelOpenFailure(ChannelOpenFailure::AdministrativelyProhibited) => AppError::new(
            ErrorKind::VncUnreachable,
            "远端 SSH 禁止端口转发，请检查 sshd_config 里的 AllowTcpForwarding",
        ),
        Ssh::NoCommonAlgo { .. } => {
            AppError::other(format!("和服务器没有共同支持的加密算法：{error}"))
        }
        Ssh::IO(_)
        | Ssh::HUP
        | Ssh::Disconnect
        | Ssh::SendError
        | Ssh::RecvError
        | Ssh::ConnectionTimeout
        | Ssh::KeepaliveTimeout
        | Ssh::InactivityTimeout
        | Ssh::Elapsed(_) => AppError::network("SSH 连接中断"),
        _ => AppError::other(format!("SSH 出错：{error}")),
    }
}
