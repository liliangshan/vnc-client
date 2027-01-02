//! 供页面调用的命令。

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        Arc, Mutex,
    },
};

pub(crate) mod auth;
pub(crate) mod file_window;
#[cfg(test)]
mod tests;
use auth::{Authenticated, HostKeyChallenge, SecretInput};
use serde::{Deserialize, Serialize};
use tauri::{
    ipc::Channel, AppHandle, Emitter, Manager, State, WebviewWindow, WebviewWindowBuilder,
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::{
    clipboard::{self, Clipboard},
    error::{AppError, Result, SecretField},
    files::FileContext,
    hosts::{Host, HostList, JsonFile, KnownHosts, SshHostInput},
    lifecycle::{Activity, Lifecycle, Scope},
    secrets::{HostSecrets, SecretStore, SshCredentials},
    sftp::{is_safe_name, join, Listing, Places, RemoteFiles},
    ssh::Purpose,
    terminal::{preferences::Preferences, Registry},
    transfer::{self, Conflict, Direction, Job, Progress},
    tunnel,
};

const SERVICE: &str = match cfg!(all(feature = "e2e", target_os = "macos")) {
    true => "com.liliangshan.vnc.e2e",
    false => "com.liliangshan.vnc",
};

/// 一次打开的主机。画面断线重连时会话不变，文件传输不受影响。
struct Session {
    credentials: SshCredentials,
    vnc_password: Option<String>,
    files: FileContext,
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
    pending_key: Option<HostKeyChallenge>,
    session: Option<Session>,
    lifetime: CancellationToken,
}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.lifetime.cancel();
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
    pub(crate) label: String,
    pub(crate) title: String,
    pub(crate) kind: &'static str,
    pub(crate) tab_id: Option<String>,
    pub(crate) state: &'static str,
    pub(crate) transfers: usize,
}

pub struct App {
    pub(crate) hosts: HostList,
    pub(crate) known: Arc<KnownHosts>,
    pub(crate) terminals: Registry,
    pub(crate) preferences: JsonFile<Preferences>,
    pub(crate) lifecycle: Lifecycle,
    secrets: Arc<SecretStore>,
    desktops: Mutex<HashMap<String, Desktop>>,
    file_windows: Mutex<HashMap<String, file_window::FileWindow>>,
    // 钥匙串与主机列表的跨文件变更需要串行，但不在网络连接期间持锁。
    pub(crate) editing: tokio::sync::Mutex<()>,
    pub(crate) next_id: AtomicU64,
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
            file_windows: Mutex::default(),
            terminals: Registry::default(),
            preferences: JsonFile::new(dir.join("terminal-preferences.json")),
            lifecycle: Lifecycle::default(),
            editing: tokio::sync::Mutex::new(()),
            next_id: AtomicU64::new(1),
        })
    }

    #[cfg(all(feature = "e2e", target_os = "macos"))]
    pub fn interrupt_desktop(&self, label: &str) {
        let _ = self.session(label, |s| s.tunnel.cancel());
    }

    pub fn drop_file_window(&self, label: &str) {
        self.file_windows.lock().unwrap().remove(label);
    }

    pub fn drop_desktop(&self, label: &str) {
        self.desktops.lock().unwrap().remove(label);
    }

    pub fn has_sessions(&self) -> bool {
        !self.desktops.lock().unwrap().is_empty()
            || !self.terminals.is_empty()
            || !self.file_windows.lock().unwrap().is_empty()
    }

    pub fn shut_down(&self) {
        self.desktops.lock().unwrap().clear();
        self.terminals.clear();
        self.file_windows.lock().unwrap().clear();
    }

    pub fn activity(&self, label: Option<&str>) -> Activity {
        let mut total = self.terminals.activity(label, None);
        total.transfers += self
            .file_windows
            .lock()
            .unwrap()
            .iter()
            .filter(|(key, _)| label.is_none_or(|l| *key == l))
            .map(|(_, w)| w.transfers())
            .sum::<usize>();
        total.transfers += self
            .desktops
            .lock()
            .unwrap()
            .iter()
            .filter(|(key, _)| label.is_none_or(|id| id == *key))
            .filter_map(|(_, d)| d.session.as_ref())
            .map(|s| s.files.transfers.active_count())
            .sum::<usize>();
        total
    }

    fn ensure_closed(&self, id: &str) -> Result<()> {
        if self
            .desktops
            .lock()
            .unwrap()
            .values()
            .any(|d| d.host.id == id)
            || self.terminals.contains_host(id)
            || self
                .file_windows
                .lock()
                .unwrap()
                .values()
                .any(|w| w.host.id == id)
        {
            return Err(AppError::other(
                "请先关闭这台主机的会话窗口，再修改连接信息、密码或删除主机。",
            ));
        }
        Ok(())
    }

    pub(crate) fn host(&self, id: &str) -> Result<Host> {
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

    fn with_files<R>(
        &self,
        label: &str,
        tab_id: Option<&str>,
        work: impl FnOnce(&FileContext) -> R,
    ) -> Result<R> {
        match tab_id {
            Some(id) if label.starts_with("terminal-") => {
                self.terminals.with_files(label, id, work)
            }
            None if label.starts_with("files-") => self.file_window(label, |w| {
                w.context
                    .as_ref()
                    .map(work)
                    .ok_or_else(|| AppError::other("文件会话尚未连接"))
            }),
            None if label.starts_with("desktop-") => self.session(label, |s| work(&s.files)),
            _ => Err(AppError::other("文件会话与窗口或标签不匹配")),
        }
    }

    async fn remote<R, F: std::future::Future<Output = Result<R>>>(
        &self,
        label: &str,
        tab_id: Option<&str>,
        work: impl FnOnce(Arc<RemoteFiles>) -> F,
    ) -> Result<R> {
        let (files, cancel, _task) =
            self.lifecycle.admit(&Scope::session(label, tab_id), || {
                self.with_files(label, tab_id, |f| {
                    (
                        f.remote.clone(),
                        f.lifetime.clone(),
                        self.lifecycle.tasks.token(),
                    )
                })
            })?;
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(AppError::canceled()),
            result = work(files) => result,
        }
    }
}

fn config_dir(_app: &AppHandle) -> tauri::Result<PathBuf> {
    #[cfg(all(feature = "e2e", target_os = "macos"))]
    {
        Ok(std::env::var_os("VNC_E2E_CONFIG")
            .expect("测试需要独立目录")
            .into())
    }
    #[cfg(not(all(feature = "e2e", target_os = "macos")))]
    _app.path().app_config_dir()
}

pub(crate) fn require_main(window: &WebviewWindow) -> Result<()> {
    if window.label() != "main" {
        return Err(AppError::other("请在主窗口管理主机"));
    }
    Ok(())
}

pub fn refresh_library(handle: &AppHandle) {
    let _ = handle.emit_to("main", "library-changed", ());
}

pub(crate) fn window_title(label: &str, host: &Host) -> String {
    let name = if host.name.is_empty() {
        &host.address
    } else {
        &host.name
    };
    format!(
        "{} · #{}",
        name,
        label
            .trim_start_matches("desktop-")
            .trim_start_matches("terminal-")
            .trim_start_matches("files-")
    )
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
            kind: "desktop",
            tab_id: None,
            state: "open",
            transfers: d
                .session
                .as_ref()
                .map_or(0, |s| s.files.transfers.active_count()),
        })
        .collect();
    windows.extend(app.terminals.sessions());
    windows.extend(
        app.file_windows
            .lock()
            .unwrap()
            .iter()
            .map(|(label, w)| WindowInfo {
                label: label.clone(),
                title: window_title(label, &w.host),
                kind: "files",
                tab_id: None,
                state: w.state,
                transfers: w.transfers(),
            }),
    );
    windows.sort_by_key(|w| {
        w.label
            .trim_start_matches("desktop-")
            .trim_start_matches("terminal-")
            .trim_start_matches("files-")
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
    let label;
    {
        let _edit = app.editing.lock().await;
        let host = app.host(&host_id)?;
        host.validate_desktop()?;
        label = format!("desktop-{}", app.next_id.fetch_add(1, Relaxed));
        config.label = label.clone();
        config.title = window_title(&label, &host);
        app.lifecycle.admit(&Scope::Window(label.clone()), || {
            app.desktops.lock().unwrap().insert(
                label.clone(),
                Desktop {
                    host,
                    login,
                    pending_key: None,
                    session: None,
                    lifetime: CancellationToken::new(),
                },
            );
            Ok(())
        })?;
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
pub async fn focus_window(
    window: WebviewWindow,
    app: State<'_, App>,
    label: String,
    tab_id: Option<String>,
) -> Result<()> {
    let handle = window.app_handle();
    if label != "main" {
        require_main(&window)?;
        if label.starts_with("terminal-") {
            let id = tab_id.as_deref().ok_or_else(AppError::canceled)?;
            crate::terminal::commands::activate(handle, &app, &label, id)?;
        } else if tab_id.is_some()
            || !(app.desktops.lock().unwrap().contains_key(&label)
                || app.file_windows.lock().unwrap().contains_key(&label))
        {
            return Err(AppError::canceled());
        }
    } else if tab_id.is_some() {
        return Err(AppError::canceled());
    }
    crate::focus(handle, &label).map_err(|e| AppError::other(e.to_string()))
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
    let old = app.previous_host(&host.id)?;
    host.prepare_save(old.as_ref())?;
    app.persist_host(host, old.as_ref(), secrets).await
}

/// 纯 SSH 入口可以保存桌面开关，但不能修改桌面参数、清除密码或预存登录密码。
#[tauri::command]
pub async fn save_ssh_host(
    window: WebviewWindow,
    app: State<'_, App>,
    host: SshHostInput,
) -> Result<Host> {
    require_main(&window)?;
    app.save_ssh(host).await
}

impl App {
    fn previous_host(&self, id: &str) -> Result<Option<Host>> {
        if id.is_empty() {
            return Ok(None);
        }
        self.host(id).map(Some)
    }

    async fn save_ssh(&self, input: SshHostInput) -> Result<Host> {
        let _edit = self.editing.lock().await;
        let old = self.previous_host(&input.id)?;
        let host = input.merge(old.as_ref())?;
        // 连接身份变化时，既不能沿用旧桌面密码，也不能由纯 SSH 入口静默清除它。
        if old
            .as_ref()
            .is_some_and(|h| h.saved.vnc_password && host.connection_changed(h))
        {
            return Err(AppError::other(
                "连接信息已变更。请另建主机，或先点击“保存”确认清除原有密码。",
            ));
        }
        self.persist_host(host, old.as_ref(), SecretChanges::default())
            .await
    }

    /// 两个保存入口均持有 editing；标记只取自后端，不能由前端伪造。
    async fn persist_host(
        &self,
        mut host: Host,
        old: Option<&Host>,
        changes: SecretChanges,
    ) -> Result<Host> {
        if old.is_none() {
            host.id = new_id()?;
        }
        let changed = old.is_some_and(|h| host.connection_changed(h));
        host.saved = old.map(|h| h.saved).unwrap_or_default();
        if changed || changes.any() {
            self.ensure_closed(&host.id)?;
        }
        if changes.any() || (changed && host.saved.any()) {
            let id = host.id.clone();
            host.saved = self
                .with_secrets(move |store| {
                    Ok(store
                        .update(&id, |secrets| changes.apply(secrets, changed))?
                        .saved())
                })
                .await?;
        }
        self.hosts.update(|hosts| {
            match hosts.iter_mut().find(|old| old.id == host.id) {
                Some(old) => *old = host.clone(),
                None => hosts.push(host.clone()),
            }
            Ok(host)
        })
    }
}

impl SecretChanges {
    fn any(&self) -> bool {
        self.ssh_password.is_some() || self.passphrase.is_some() || self.vnc_password.is_some()
    }

    fn apply(self, secrets: &mut HostSecrets, changed: bool) {
        if changed {
            *secrets = HostSecrets::default();
        }
        for (field, value) in [
            (SecretField::SshPassword, self.ssh_password),
            (SecretField::Passphrase, self.passphrase),
            (SecretField::VncPassword, self.vnc_password),
        ] {
            if let Some(value) = value {
                secrets.set(field, value);
            }
        }
    }
}

#[tauri::command]
pub async fn delete_host(window: WebviewWindow, app: State<'_, App>, id: String) -> Result<()> {
    require_main(&window)?;
    let _edit = app.editing.lock().await;
    app.ensure_closed(&id)?;
    let host = app.host(&id)?;
    if host.saved.any() {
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
pub async fn trust_host_key(
    window: WebviewWindow,
    app: State<'_, App>,
    fingerprint: String,
) -> Result<()> {
    let _edit = app.editing.lock().await;
    let challenge = app
        .desktop(window.label(), |d| d.pending_key.take())?
        .ok_or_else(|| AppError::other("指纹确认已过期，请重新连接"))?;
    challenge.confirm(&app.known, &fingerprint)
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
    let (host, lifetime, resumed) = app.lifecycle.admit(&Scope::Window(label.into()), || {
        app.desktop(label, |d| {
            d.pending_key = None;
            let resumed = d.session.as_ref().map(|session| {
                session.tunnel.cancel();
                session.credentials.clone()
            });
            (d.host.clone(), d.lifetime.clone(), resumed)
        })
    })?;
    let new_input = secret.is_some();
    let Authenticated {
        handle,
        credentials,
        warning,
    } = match app
        .login_ssh(
            window.app_handle(),
            &host,
            &lifetime,
            Purpose::Screen,
            resumed,
            secret.as_ref(),
        )
        .await
    {
        Ok(login) => login,
        Err(error) => {
            app.desktop(label, |d| {
                d.pending_key = HostKeyChallenge::from_failure(&host, &error)
            })?;
            return Err(error);
        }
    };
    let tunnel = lifetime.child_token();
    let ws_url = tokio::select! {
        _ = lifetime.cancelled() => return Err(AppError::canceled()),
        result = tunnel::open(handle, &host, tunnel.clone()) => result?,
    };
    app.desktop(label, |d| {
        if let Some(session) = &mut d.session {
            session.tunnel = tunnel;
            if new_input {
                session
                    .files
                    .reauthenticate(host, credentials.clone(), app.known.clone());
                session.credentials = credentials;
            }
        } else {
            d.session = Some(Session {
                files: FileContext::new(host, credentials.clone(), app.known.clone()),
                credentials,
                vnc_password: None,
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
    let password = app.session(window.label(), |session| session.vnc_password.clone())?;
    if password.is_some() {
        return Ok(password);
    }
    let (id, lifetime) =
        app.desktop(window.label(), |d| (d.host.id.clone(), d.lifetime.clone()))?;
    let _edit = app.editing.lock().await;
    if lifetime.is_cancelled() || !app.host(&id)?.saved.vnc_password {
        return Ok(None);
    }
    app.with_secrets(move |store| Ok(store.get(&id)?.vnc_password))
        .await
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
        session.vnc_password = Some(password.clone());
    })?;
    if remember {
        let (host, lifetime) =
            app.desktop(window.label(), |d| (d.host.clone(), d.lifetime.clone()))?;
        app.save_secret(
            window.app_handle(),
            &host,
            &lifetime,
            SecretField::VncPassword,
            password,
        )
        .await?;
    }
    Ok(())
}

#[tauri::command]
pub async fn remote_places(
    app: State<'_, App>,
    window: WebviewWindow,
    tab_id: Option<String>,
) -> Result<Places> {
    let terminal = tab_id.is_some() || window.label().starts_with("files-");
    app.remote(window.label(), tab_id.as_deref(), |files| async move {
        files.places(terminal).await
    })
    .await
}

#[tauri::command]
pub async fn list_remote_dir(
    app: State<'_, App>,
    window: WebviewWindow,
    tab_id: Option<String>,
    path: String,
) -> Result<Listing> {
    app.remote(window.label(), tab_id.as_deref(), |files| async move {
        files.list(&path).await
    })
    .await
}

#[tauri::command]
pub async fn create_remote_dir(
    app: State<'_, App>,
    window: WebviewWindow,
    tab_id: Option<String>,
    parent: String,
    name: String,
) -> Result<()> {
    let name = name.trim();
    if !is_safe_name(name) {
        return Err(AppError::other("文件夹名称不能为空，也不能包含 /"));
    }
    app.remote(window.label(), tab_id.as_deref(), |files| async move {
        let connection = files.connection().await?;
        let path = join(&parent, name);
        if connection.exists(&path).await? {
            return Err(AppError::other(format!("“{name}”已经存在")));
        }
        connection.ensure_dir(&path).await
    })
    .await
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
    tab_id: Option<String>,
    direction: Direction,
    sources: Vec<String>,
    target_dir: String,
) -> Result<Vec<Conflict>> {
    app.remote(window.label(), tab_id.as_deref(), |files| async move {
        transfer::conflicts(&files, direction, &sources, &target_dir).await
    })
    .await
}

#[tauri::command]
pub async fn start_transfer(
    app: State<'_, App>,
    window: WebviewWindow,
    tab_id: Option<String>,
    job: Job,
    on_progress: Channel<Progress>,
) -> Result<u64> {
    let handle = window.app_handle().clone();
    let owner = tab_id.as_deref();
    let progress_tab = tab_id.clone();
    app.lifecycle
        .admit(&Scope::session(window.label(), owner), || {
            app.with_files(window.label(), owner, |files| {
                let task = app.lifecycle.tasks.token();
                let lifetime = files.lifetime.clone();
                files
                    .transfers
                    .start(files.remote.clone(), job, move |mut progress| {
                        let _keep_alive = &task;
                        if !matches!(progress.state, transfer::State::Running) {
                            refresh_library(&handle);
                        }
                        if !lifetime.is_cancelled() {
                            progress.tab_id.clone_from(&progress_tab);
                            let _ = on_progress.send(progress);
                        }
                    })
            })?
        })
}

#[tauri::command]
pub async fn cancel_transfer(
    app: State<'_, App>,
    window: WebviewWindow,
    tab_id: Option<String>,
    id: u64,
) -> Result<()> {
    app.with_files(window.label(), tab_id.as_deref(), |files| {
        files.transfers.cancel(id)
    })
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
