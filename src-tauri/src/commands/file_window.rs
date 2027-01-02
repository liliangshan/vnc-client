//! A standalone file session owns one SSH transport. It never creates a terminal tab or desktop.
use super::{
    auth::{HostChoice, Login},
    refresh_library, require_main, window_title, App, FileContext, Host, HostKeyChallenge,
    SecretInput,
};
use crate::{
    error::{AppError, Result},
    lifecycle::Scope,
    ssh::Purpose,
};
use serde::Serialize;
use std::sync::atomic::Ordering::Relaxed;
use tauri::{Manager, State, WebviewWindow, WebviewWindowBuilder};
use tokio_util::sync::CancellationToken;

pub(super) struct FileWindow {
    pub host: Host,
    pub state: &'static str,
    pub context: Option<FileContext>,
    login: Option<SecretInput>,
    remember: bool,
    pending: Option<HostKeyChallenge>,
    lifetime: CancellationToken,
}

impl Drop for FileWindow {
    fn drop(&mut self) {
        self.lifetime.cancel();
    }
}

impl FileWindow {
    pub(super) fn new(host: Host, login: Option<Login>) -> Result<Self> {
        host.validate_ssh()?;
        let (login, remember) = Login::split(login, &host)?;
        Ok(Self {
            host,
            login,
            remember,
            state: "opening",
            context: None,
            pending: None,
            lifetime: CancellationToken::new(),
        })
    }

    pub fn transfers(&self) -> usize {
        self.context
            .as_ref()
            .map_or(0, |ctx| ctx.transfers.active_count())
    }

    fn begin(&mut self, fingerprint: Option<&str>, login: Option<Login>) -> Result<Attempt> {
        if self.state == "connecting" || self.context.is_some() {
            return Err(AppError::other("文件会话已打开或正在连接"));
        }
        if self.pending.is_some() != fingerprint.is_some()
            || fingerprint.is_some() && login.is_some()
        {
            return Err(AppError::other("指纹挑战不匹配或已过期"));
        }
        if login.is_some() {
            (self.login, self.remember) = Login::split(login, &self.host)?;
        }
        self.state = "connecting";
        Ok(Attempt {
            host: self.host.clone(),
            login: self.login.take(),
            key: self.pending.take(),
            cancel: self.lifetime.clone(),
        })
    }
}

struct Attempt {
    host: Host,
    login: Option<SecretInput>,
    key: Option<HostKeyChallenge>,
    cancel: CancellationToken,
}

impl App {
    pub(super) fn file_window<T>(
        &self,
        label: &str,
        work: impl FnOnce(&mut FileWindow) -> Result<T>,
    ) -> Result<T> {
        let mut windows = self.file_windows.lock().unwrap();
        let entry = windows.get_mut(label).ok_or_else(AppError::canceled)?;
        work(entry)
    }
}

#[tauri::command]
pub async fn open_files(
    window: WebviewWindow,
    app: State<'_, App>,
    host_id: String,
    login: Option<Login>,
) -> Result<()> {
    require_main(&window)?;
    let handle = window.app_handle();
    let mut config = handle.config().app.windows[0].clone();
    let label = format!("files-{}", app.next_id.fetch_add(1, Relaxed));
    config.label = label.clone();
    config.width = 870.;
    config.height = 640.;
    {
        let _edit = app.editing.lock().await;
        let entry = FileWindow::new(app.host(&host_id)?, login)?;
        config.title = format!("文件 · {}", window_title(&label, &entry.host));
        app.lifecycle.admit(&Scope::Window(label.clone()), || {
            app.file_windows
                .lock()
                .unwrap()
                .insert(label.clone(), entry);
            Ok(())
        })?;
    }
    let built =
        WebviewWindowBuilder::from_config(handle, &config).and_then(|b| b.focused(true).build());
    let Ok(view) = built else {
        app.drop_file_window(&label);
        refresh_library(handle);
        return Err(AppError::other("打开文件窗口失败"));
    };
    let _ = view.set_focus();
    refresh_library(handle);
    #[cfg(all(feature = "e2e", target_os = "macos"))]
    crate::e2e::drive(view);
    Ok(())
}

#[derive(Serialize)]
pub struct Info {
    #[serde(flatten)]
    host: HostChoice,
    remember: bool,
    ready: bool,
}

#[tauri::command]
pub fn files_info(window: WebviewWindow, app: State<'_, App>) -> Result<Info> {
    app.file_window(window.label(), |entry| {
        Ok(Info {
            host: (&entry.host).into(),
            remember: entry.remember,
            ready: entry.context.is_some(),
        })
    })
}

#[tauri::command]
pub async fn files_connect(
    window: WebviewWindow,
    app: State<'_, App>,
    fingerprint: Option<String>,
    login: Option<Login>,
) -> Result<Option<String>> {
    let label = window.label();
    let (mut attempt, _task) = app.lifecycle.admit(&Scope::Window(label.into()), || {
        app.file_window(label, |entry| {
            Ok((
                entry.begin(fingerprint.as_deref(), login)?,
                app.lifecycle.tasks.token(),
            ))
        })
    })?;
    refresh_library(window.app_handle());
    let connect = async {
        if let Some(key) = attempt.key.take() {
            let _edit = app.editing.lock().await;
            app.file_window(label, |_| Ok(()))?;
            key.confirm(
                &app.known,
                fingerprint.as_deref().ok_or_else(AppError::canceled)?,
            )?;
        }
        let auth = app
            .login_ssh(
                window.app_handle(),
                &attempt.host,
                &attempt.cancel,
                Purpose::Files,
                None,
                attempt.login.as_ref(),
            )
            .await?;
        let files = FileContext::new(attempt.host.clone(), auth.credentials, app.known.clone());
        files.remote.attach(auth.handle).await?;
        Ok::<_, AppError>((files, auth.warning))
    };
    let result = tokio::select! {
        biased;
        _ = attempt.cancel.cancelled() => return Err(AppError::canceled()),
        value = connect => value,
    };
    let reply = app.file_window(label, |entry| match result {
        Ok((files, warning)) => {
            entry.context = Some(files);
            entry.state = "online";
            Ok(warning)
        }
        Err(error) => {
            entry.pending = HostKeyChallenge::from_failure(&entry.host, &error);
            // Preserve the one-time input only across first-use fingerprint confirmation.
            if entry.pending.is_some() {
                entry.login = attempt.login;
            }
            entry.state = if entry.pending.is_some() || error.secret.is_some() {
                "challenge"
            } else {
                "failed"
            };
            Err(error)
        }
    });
    refresh_library(window.app_handle());
    reply
}

#[tauri::command]
pub async fn close_files(window: WebviewWindow, app: State<'_, App>) -> Result<()> {
    app.file_window(window.label(), |_| Ok(()))?;
    window
        .close()
        .map_err(|_| AppError::other("关闭文件窗口失败"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::SshHostInput;
    use serde_json::json;
    #[test]
    fn file_auth_rejects_stale_and_concurrent_attempts_and_cancels_on_drop() {
        let patch: SshHostInput =
            serde_json::from_value(json!({"address":"127.0.0.1","username":"tester"})).unwrap();
        let mut entry = FileWindow::new(patch.merge(None).unwrap(), None).unwrap();
        assert!(entry.begin(Some("stale"), None).is_err());
        let start = entry.begin(None, None).unwrap();
        assert!(entry.begin(None, None).is_err());
        drop(entry);
        assert!(start.cancel.is_cancelled());
    }
}
