//! 供页面调用的命令。

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        Arc, Mutex,
    },
};

use russh::keys::PublicKey;
use serde::{Deserialize, Serialize};
use tauri::{
    ipc::Channel, AppHandle, Emitter, Manager, State, WebviewWindow, WebviewWindowBuilder,
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::{
    clipboard::{self, Clipboard},
    error::{AppError, Result, SecretField},
    hosts::{Host, HostList, KnownHosts, SavedSecrets},
    secrets::{HostSecrets, SecretStore},
    sftp::{is_safe_name, join, Listing, Places, RemoteFiles},
    ssh::{self, Purpose},
    transfer::{self, Conflict, Direction, Job, Progress, Transfers},
    tunnel,
};

const SERVICE: &str = match cfg!(all(feature = "e2e", target_os = "macos")) {
    true => "com.liliangshan.vnc.e2e",
    false => "com.liliangshan.vnc",
};

/// 一次打开的主机。画面断线重连时会话不变，文件传输不受影响。
struct Session {
    secrets: HostSecrets,
    files: Arc<RemoteFiles>,
    transfers: Arc<Transfers>,
    tunnel: CancellationToken,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginInput {
    values: HostSecrets,
    remember: bool,
}

/// 每个原生窗口一个条目。窗口创建之前就注册，销毁时无条件移除。
struct Desktop {
    host: Host,
    login: Option<LoginInput>,
    session: Option<Session>,
    lifetime: CancellationToken,
}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.lifetime.cancel();
        if let Some(session) = &self.session {
            session.transfers.cancel_all();
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopInfo {
    host: Host,
    login: Option<LoginInput>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInfo {
    label: String,
    title: String,
}

pub struct App {
    hosts: HostList,
    known: Arc<KnownHosts>,
    secrets: Arc<SecretStore>,
    desktops: Mutex<HashMap<String, Desktop>>,
    // 钥匙串与主机列表的跨文件变更需要串行，但不在网络连接期间持锁。
    editing: tokio::sync::Mutex<()>,
    next_id: AtomicU64,
}

impl App {
    pub fn new(app: &AppHandle) -> tauri::Result<Self> {
        let dir = config_dir(app)?;
        #[cfg(all(feature = "e2e", target_os = "macos"))]
        let service = format!("{SERVICE}.{}", dir.file_name().unwrap().to_string_lossy());
        #[cfg(not(all(feature = "e2e", target_os = "macos")))]
        let service = SERVICE;
        Ok(Self {
            hosts: HostList::new(dir.join("hosts.json")),
            known: Arc::new(KnownHosts::new(dir.join("known_hosts.json"))),
            secrets: Arc::new(SecretStore::new(service)),
            desktops: Mutex::default(),
            editing: tokio::sync::Mutex::new(()),
            next_id: AtomicU64::new(1),
        })
    }

    #[cfg(all(feature = "e2e", target_os = "macos"))]
    pub fn interrupt_desktop(&self, label: &str) {
        let _ = self.session(label, |s| s.tunnel.cancel());
    }

    pub fn drop_desktop(&self, label: &str) {
        self.desktops.lock().unwrap().remove(label);
    }

    pub fn has_desktops(&self) -> bool {
        !self.desktops.lock().unwrap().is_empty()
    }

    pub fn shut_down(&self) {
        self.desktops.lock().unwrap().clear();
    }

    pub fn active_transfers(&self, label: Option<&str>) -> usize {
        self.desktops
            .lock()
            .unwrap()
            .iter()
            .filter(|(key, _)| label.is_none_or(|id| id == *key))
            .filter_map(|(_, d)| d.session.as_ref())
            .map(|s| s.transfers.active_count())
            .sum()
    }

    fn ensure_closed(&self, id: &str) -> Result<()> {
        if self
            .desktops
            .lock()
            .unwrap()
            .values()
            .any(|d| d.host.id == id)
        {
            return Err(AppError::other(
                "请先关闭这台主机的桌面窗口，再修改连接信息、密码或删除主机。",
            ));
        }
        Ok(())
    }

    fn host(&self, id: &str) -> Result<Host> {
        self.hosts
            .get()?
            .into_iter()
            .find(|host| host.id == id)
            .ok_or_else(|| AppError::other("这台主机已被删除"))
    }

    fn desktop<R>(&self, label: &str, use_it: impl FnOnce(&mut Desktop) -> R) -> Result<R> {
        self.desktops
            .lock()
            .unwrap()
            .get_mut(label)
            .map(use_it)
            .ok_or_else(AppError::canceled)
    }

    fn session<R>(&self, label: &str, use_it: impl FnOnce(&mut Session) -> R) -> Result<R> {
        self.desktop(label, |d| d.session.as_mut().map(use_it))?
            .ok_or_else(|| AppError::other("连接已关闭"))
    }

    fn files(&self, label: &str) -> Result<Arc<RemoteFiles>> {
        self.session(label, |session| session.files.clone())
    }

    /// 读写钥匙串时系统可能弹窗，要放在允许阻塞的线程里。
    async fn with_secrets<R: Send + 'static>(
        &self,
        work: impl FnOnce(&SecretStore) -> Result<R> + Send + 'static,
    ) -> Result<R> {
        let secrets = self.secrets.clone();
        tokio::task::spawn_blocking(move || work(&secrets))
            .await
            .map_err(|error| AppError::other(error.to_string()))?
    }

    async fn save_secret(
        &self,
        window: &WebviewWindow,
        field: SecretField,
        value: String,
    ) -> Result<()> {
        let _edit = self.editing.lock().await;
        let host_id = self.desktop(window.label(), |d| d.host.id.clone())?;
        let id = host_id.clone();
        let secrets = self
            .with_secrets(move |store| {
                store.update(&id, |secrets| set_secret(secrets, field, Some(value)))
            })
            .await?;
        self.hosts.update(|hosts| {
            if let Some(host) = hosts.iter_mut().find(|host| host.id == host_id) {
                host.saved = saved(&secrets);
            }
            Ok(())
        })?;
        refresh_library(window.app_handle());
        Ok(())
    }
}

fn config_dir(_app: &AppHandle) -> tauri::Result<PathBuf> {
    #[cfg(all(feature = "e2e", target_os = "macos"))]
    {
        return Ok(std::env::var_os("VNC_E2E_CONFIG")
            .expect("测试需要独立目录")
            .into());
    }
    #[cfg(not(all(feature = "e2e", target_os = "macos")))]
    _app.path().app_config_dir()
}

fn saved(secrets: &HostSecrets) -> SavedSecrets {
    SavedSecrets {
        ssh_password: secrets.ssh_password.is_some(),
        passphrase: secrets.passphrase.is_some(),
        vnc_password: secrets.vnc_password.is_some(),
    }
}

fn set_secret(secrets: &mut HostSecrets, field: SecretField, value: Option<String>) {
    // 空字符串等于没有保存。
    let value = value.filter(|value| !value.is_empty());
    match field {
        SecretField::SshPassword => secrets.ssh_password = value,
        SecretField::Passphrase => secrets.passphrase = value,
        SecretField::VncPassword => secrets.vnc_password = value,
    }
}

fn require_main(window: &WebviewWindow) -> Result<()> {
    if window.label() != "main" {
        return Err(AppError::other("请在主窗口管理主机"));
    }
    Ok(())
}

pub fn refresh_library(handle: &AppHandle) {
    let _ = handle.emit_to("main", "library-changed", ());
}

fn window_title(label: &str, host: &Host) -> String {
    let name = if host.name.is_empty() {
        &host.address
    } else {
        &host.name
    };
    format!("{} · #{}", name, label.trim_start_matches("desktop-"))
}

#[tauri::command]
pub async fn open_repository(window: WebviewWindow) -> Result<()> {
    require_main(&window)?;
    open_in_browser(env!("CARGO_PKG_REPOSITORY")).await
}

#[tauri::command]
pub async fn open_zonecode() -> Result<()> {
    open_in_browser("https://code.hlwidc.com/").await
}

/// 外链仅限编译时确定的地址，不接受页面传入 URL。
async fn open_in_browser(url: &'static str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let opener = "/usr/bin/open";
    #[cfg(windows)]
    let opener = "explorer.exe";
    let status =
        tokio::task::spawn_blocking(move || std::process::Command::new(opener).arg(url).status())
            .await
            .map_err(|e| AppError::other(e.to_string()))?;
    // Windows 的 explorer 可能将请求交给已有进程后返回非零状态。
    match status {
        Ok(code) if cfg!(windows) || code.success() => Ok(()),
        _ => Err(AppError::other(format!("无法启动浏览器，请手动访问 {url}"))),
    }
}

#[tauri::command]
pub async fn library(
    window: WebviewWindow,
    app: State<'_, App>,
) -> Result<(Vec<Host>, Vec<WindowInfo>)> {
    require_main(&window)?;
    let mut windows: Vec<_> = app
        .desktops
        .lock()
        .unwrap()
        .iter()
        .map(|(label, d)| WindowInfo {
            label: label.clone(),
            title: window_title(label, &d.host),
        })
        .collect();
    windows.sort_by_key(|w| {
        w.label
            .trim_start_matches("desktop-")
            .parse::<u64>()
            .unwrap_or_default()
    });
    Ok((app.hosts.get()?, windows))
}

#[tauri::command]
pub async fn open_desktop(
    window: WebviewWindow,
    app: State<'_, App>,
    host_id: String,
    login: Option<LoginInput>,
) -> Result<()> {
    require_main(&window)?;
    let handle = window.app_handle();
    let mut config = handle.config().app.windows[0].clone();
    let label = format!("desktop-{}", app.next_id.fetch_add(1, Relaxed));
    config.label = label.clone();
    {
        let _edit = app.editing.lock().await;
        let host = app.host(&host_id)?;
        host.validate()?;
        config.title = window_title(&label, &host);
        app.desktops.lock().unwrap().insert(
            label.clone(),
            Desktop {
                host,
                login,
                session: None,
                lifetime: CancellationToken::new(),
            },
        );
    }
    let result = WebviewWindowBuilder::from_config(handle, &config)
        .and_then(|builder| builder.focused(true).build());
    match result {
        Ok(viewer) => {
            let _ = viewer.set_focus();
            refresh_library(handle);
            #[cfg(all(feature = "e2e", target_os = "macos"))]
            crate::e2e::drive(viewer);
            Ok(())
        }
        Err(e) => {
            app.drop_desktop(&label);
            refresh_library(handle);
            Err(AppError::other(format!("打开桌面窗口失败：{e}")))
        }
    }
}

/// 只有新窗口自身可以领取一次性输入。密码不经过地址栏、事件广播或本机文件。
#[tauri::command]
pub async fn desktop_info(window: WebviewWindow, app: State<'_, App>) -> Result<DesktopInfo> {
    app.desktop(window.label(), |d| DesktopInfo {
        host: d.host.clone(),
        login: d.login.take(),
    })
}

#[tauri::command]
pub async fn focus_window(window: WebviewWindow, label: String) -> Result<()> {
    if label != "main" {
        require_main(&window)?;
    }
    crate::focus(window.app_handle(), &label).map_err(|e| AppError::other(e.to_string()))
}

#[tauri::command]
pub async fn close_desktop(window: WebviewWindow) -> Result<()> {
    if window.label() == "main" {
        return Err(AppError::other("该窗口不是桌面"));
    }
    window.close().map_err(|e| AppError::other(e.to_string()))
}

/// 某项密码：不带表示不改，空字符串表示删除。
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SecretChanges {
    ssh_password: Option<String>,
    passphrase: Option<String>,
    vnc_password: Option<String>,
}

#[tauri::command]
pub async fn save_host(
    window: WebviewWindow,
    app: State<'_, App>,
    mut host: Host,
    secrets: SecretChanges,
) -> Result<Host> {
    require_main(&window)?;
    let _edit = app.editing.lock().await;
    for text in [
        &mut host.name,
        &mut host.address,
        &mut host.username,
        &mut host.key_path,
        &mut host.vnc_address,
        &mut host.upload_dir,
    ] {
        *text = text.trim().to_owned();
    }
    if host.vnc_address.is_empty() {
        host.vnc_address = "127.0.0.1".into();
    }
    host.validate()?;
    if host.id.is_empty() {
        host.id = new_id()?;
    }

    let existing = app.hosts.get()?.into_iter().find(|old| old.id == host.id);
    let changed = existing.as_ref().is_some_and(|old| {
        old.endpoint() != host.endpoint()
            || old.username != host.username
            || old.auth != host.auth
            || old.key_path != host.key_path
            || old.vnc_port != host.vnc_port
            || old.vnc_address != host.vnc_address
    });
    host.saved = existing.map(|old| old.saved).unwrap_or_default();
    let changes = [
        (SecretField::SshPassword, secrets.ssh_password),
        (SecretField::Passphrase, secrets.passphrase),
        (SecretField::VncPassword, secrets.vnc_password),
    ];
    if changed || changes.iter().any(|(_, value)| value.is_some()) {
        app.ensure_closed(&host.id)?;
    }
    // 没改密码就不碰钥匙串，免得只改个名字也弹授权窗口。
    if changes.iter().any(|(_, value)| value.is_some())
        || (changed
            && (host.saved.ssh_password || host.saved.passphrase || host.saved.vnc_password))
    {
        let id = host.id.clone();
        let stored = app
            .with_secrets(move |store| {
                store.update(&id, |secrets| {
                    if changed {
                        *secrets = HostSecrets::default();
                    }
                    for (field, value) in changes {
                        if value.is_some() {
                            set_secret(secrets, field, value);
                        }
                    }
                })
            })
            .await?;
        host.saved = saved(&stored);
    }

    let result = host.clone();
    app.hosts.update(|hosts| {
        match hosts.iter_mut().find(|old| old.id == host.id) {
            Some(old) => *old = host,
            None => hosts.push(host),
        }
        Ok(())
    })?;
    Ok(result)
}

#[tauri::command]
pub async fn delete_host(window: WebviewWindow, app: State<'_, App>, id: String) -> Result<()> {
    require_main(&window)?;
    let _edit = app.editing.lock().await;
    app.ensure_closed(&id)?;
    let host = app.host(&id)?;
    if host.saved.ssh_password || host.saved.passphrase || host.saved.vnc_password {
        let id = id.clone();
        app.with_secrets(move |store| {
            store.update(&id, |secrets| *secrets = HostSecrets::default())
        })
        .await?;
    }
    let shared = app.hosts.update(|hosts| {
        hosts.retain(|host| host.id != id);
        Ok(hosts
            .iter()
            .any(|other| other.endpoint() == host.endpoint()))
    })?;
    if !shared {
        app.known.update(|known| {
            known.remove(&host.endpoint());
            Ok(())
        })?;
    }
    Ok(())
}

/// 用户确认了指纹。
#[tauri::command]
pub async fn trust_host_key(window: WebviewWindow, app: State<'_, App>, key: String) -> Result<()> {
    PublicKey::from_openssh(&key).map_err(|_| AppError::other("主机公钥格式不对"))?;
    let _edit = app.editing.lock().await;
    let endpoint = app.desktop(window.label(), |d| d.host.endpoint())?;
    app.known.update(|known| {
        if known
            .get(&endpoint)
            .is_some_and(|previous| previous != &key)
        {
            return Err(AppError::other("主机指纹与已保存记录不一致，已拒绝更改"));
        }
        known.insert(endpoint, key);
        Ok(())
    })
}

/// 用户在连接时补填的密码。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretInput {
    field: SecretField,
    value: String,
    remember: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connected {
    ws_url: String,
    warning: Option<String>,
}

/// 以发起调用的原生窗口为准，页面不指定要操作的会话。
#[tauri::command]
pub async fn connect(
    window: WebviewWindow,
    app: State<'_, App>,
    secret: Option<SecretInput>,
) -> Result<Connected> {
    let label = window.label();
    let (host, lifetime, resumed) = app.desktop(label, |d| {
        let resumed = d.session.as_ref().map(|session| {
            session.tunnel.cancel();
            session.secrets.clone()
        });
        (d.host.clone(), d.lifetime.clone(), resumed)
    })?;
    let mut secrets = match resumed {
        Some(secrets) => secrets,
        None => {
            let saved = app.host(&host.id)?.saved;
            if saved.ssh_password || saved.passphrase || saved.vnc_password {
                let id = host.id.clone();
                app.with_secrets(move |store| store.get(&id)).await?
            } else {
                HostSecrets::default()
            }
        }
    };
    if let Some(input) = &secret {
        set_secret(&mut secrets, input.field, Some(input.value.clone()));
    }
    let ssh = tokio::select! {
        _ = lifetime.cancelled() => return Err(AppError::canceled()),
        result = ssh::connect(&host, &secrets, &app.known, Purpose::Screen) => result?,
    };
    let warning = if let Some(input) = secret.as_ref().filter(|i| i.remember) {
        app.save_secret(&window, input.field, input.value.clone())
            .await
            .err()
            .map(|e| format!("未记住登录信息：{}", e.message))
    } else {
        None
    };
    let tunnel = lifetime.child_token();
    let ws_url = tokio::select! {
        _ = lifetime.cancelled() => return Err(AppError::canceled()),
        result = tunnel::open(ssh,&host,tunnel.clone()) => result?,
    };
    app.desktop(label, |d| {
        let new_files = || Arc::new(RemoteFiles::new(host, secrets.clone(), app.known.clone()));
        if let Some(session) = &mut d.session {
            session.tunnel = tunnel;
            if secret.is_some() {
                session.files = new_files();
                session.secrets = secrets;
            }
        } else {
            d.session = Some(Session {
                files: new_files(),
                secrets,
                transfers: Arc::default(),
                tunnel,
            });
        }
    })?;
    Ok(Connected { ws_url, warning })
}

/// noVNC 要求认证时才取 VNC 密码。
#[tauri::command]
pub async fn connection_password(
    app: State<'_, App>,
    window: WebviewWindow,
) -> Result<Option<String>> {
    app.session(window.label(), |session| {
        session.secrets.vnc_password.clone()
    })
}

/// VNC 登录成功后调用，重连时继续使用；勾选了记住才写入钥匙串。
#[tauri::command]
pub async fn save_connection_password(
    app: State<'_, App>,
    window: WebviewWindow,
    password: String,
    remember: bool,
) -> Result<()> {
    app.session(window.label(), |session| {
        session.secrets.vnc_password = Some(password.clone());
    })?;
    if remember {
        app.save_secret(&window, SecretField::VncPassword, password)
            .await?;
    }
    Ok(())
}

#[tauri::command]
pub async fn remote_places(app: State<'_, App>, window: WebviewWindow) -> Result<Places> {
    app.files(window.label())?.places().await
}

#[tauri::command]
pub async fn list_remote_dir(
    app: State<'_, App>,
    window: WebviewWindow,
    path: String,
) -> Result<Listing> {
    app.files(window.label())?.list(&path).await
}

#[tauri::command]
pub async fn create_remote_dir(
    app: State<'_, App>,
    window: WebviewWindow,
    parent: String,
    name: String,
) -> Result<()> {
    let name = name.trim();
    if !is_safe_name(name) {
        return Err(AppError::other("文件夹名称不能为空，也不能包含 /"));
    }
    let connection = app.files(window.label())?.connection().await?;
    let path = join(&parent, name);
    if connection.exists(&path).await? {
        return Err(AppError::other(format!("“{name}”已经存在")));
    }
    connection.ensure_dir(&path).await
}

#[tauri::command]
pub async fn downloads_dir(handle: AppHandle) -> Result<String> {
    #[cfg(all(feature = "e2e", target_os = "macos"))]
    if let Ok(dir) = std::env::var("VNC_E2E_DOWNLOADS") {
        return Ok(dir);
    }
    handle
        .path()
        .download_dir()
        .map(|dir| dir.to_string_lossy().into_owned())
        .map_err(|error| AppError::other(format!("找不到下载文件夹：{error}")))
}

#[tauri::command]
pub async fn find_conflicts(
    app: State<'_, App>,
    window: WebviewWindow,
    direction: Direction,
    sources: Vec<String>,
    target_dir: String,
) -> Result<Vec<Conflict>> {
    let files = app.files(window.label())?;
    transfer::conflicts(&files, direction, &sources, &target_dir).await
}

#[tauri::command]
pub async fn start_transfer(
    app: State<'_, App>,
    window: WebviewWindow,
    job: Job,
    on_progress: Channel<Progress>,
) -> Result<u64> {
    app.session(window.label(), |session| {
        session
            .transfers
            .start(session.files.clone(), job, move |progress| {
                let _ = on_progress.send(progress);
            })
    })?
}

#[tauri::command]
pub async fn cancel_transfer(app: State<'_, App>, window: WebviewWindow, id: u64) -> Result<()> {
    app.session(window.label(), |session| session.transfers.cancel(id))
}

/// 在本机文件管理器中选中已下载的文件。
#[tauri::command]
pub async fn reveal_file(path: String) -> Result<()> {
    #[cfg(windows)]
    {
        let path = PathBuf::from(path);
        if !path.is_absolute() || !path.exists() {
            return Err(AppError::other("文件不存在，可能已被移动或删除"));
        }
        std::process::Command::new("explorer.exe")
            .arg("/select,")
            .arg(path)
            .spawn()
            .map_err(|error| AppError::local("打开资源管理器失败", &error))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let status = tokio::task::spawn_blocking(move || {
            std::process::Command::new("/usr/bin/open")
                .arg("-R")
                .arg("--")
                .arg(path)
                .status()
        })
        .await
        .map_err(|error| AppError::other(error.to_string()))?;
        match status {
            Ok(status) if status.success() => Ok(()),
            _ => Err(AppError::other("文件不存在，可能已被移动或删除")),
        }
    }
}

#[tauri::command]
pub async fn read_clipboard(
    handle: AppHandle,
    since: Option<isize>,
    automatic: bool,
) -> Result<Clipboard> {
    on_main_thread(&handle, move || clipboard::read(since, automatic)).await?
}

#[tauri::command]
pub async fn write_clipboard(
    handle: AppHandle,
    window: WebviewWindow,
    text: String,
) -> Result<isize> {
    on_main_thread(&handle, move || clipboard::write(&window, &text)).await?
}

#[tauri::command]
pub async fn clipboard_count(handle: AppHandle) -> Result<isize> {
    on_main_thread(&handle, clipboard::count).await
}

async fn on_main_thread<R: Send + 'static>(
    app: &AppHandle,
    work: impl FnOnce() -> R + Send + 'static,
) -> Result<R> {
    let (sender, receiver) = oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = sender.send(work());
    })
    .map_err(|error| AppError::other(error.to_string()))?;
    receiver.await.map_err(|_| AppError::other("应用正在退出"))
}

fn new_id() -> Result<String> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes)
        .map_err(|error| AppError::other(format!("无法生成随机数：{error}")))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
