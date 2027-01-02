//! 终端 IPC 不接受目标窗口名，所有权取自发出请求的 WebView。
use std::sync::atomic::Ordering::Relaxed;

use serde::Serialize;
use tauri::{
    ipc::Channel, AppHandle, Emitter, Manager, State, WebviewWindow, WebviewWindowBuilder,
};

use super::{channel, Answer, Event, Size, Tab, TerminalWindow};
use crate::{
    commands::{
        auth::{HostChoice, Login},
        refresh_library, require_main, window_title, App,
    },
    error::{AppError, Result},
    lifecycle::{self, Scope},
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    tab_id: String,
    generation: String,
    state: &'static str,
    #[serde(flatten)]
    host: HostChoice,
    remember: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    revision: u64,
    active_tab: String,
    tabs: Vec<Info>,
}

impl TerminalWindow {
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            revision: self.revision,
            active_tab: self.active.clone(),
            tabs: self
                .tabs
                .iter()
                .map(|tab| Info {
                    tab_id: tab.id.clone(),
                    generation: tab.generation.to_string(),
                    state: tab.state,
                    host: (&tab.host).into(),
                    remember: tab.remember,
                })
                .collect(),
        }
    }
}

fn set_title(handle: &AppHandle, label: &str, snapshot: &Snapshot) {
    if let (Some(window), Some(tab)) = (
        handle.get_webview_window(label),
        snapshot
            .tabs
            .iter()
            .find(|tab| tab.tab_id == snapshot.active_tab),
    ) {
        let name = if tab.host.name.is_empty() {
            &tab.host.address
        } else {
            &tab.host.name
        };
        let _ = window.set_title(&format!(
            "终端 · {name} · #{}",
            label.trim_start_matches("terminal-")
        ));
    }
}

pub(crate) fn activate(handle: &AppHandle, app: &App, label: &str, id: &str) -> Result<Snapshot> {
    let snapshot = app.terminals.window(label, |win| {
        win.activate(id)?;
        Ok(win.snapshot())
    })?;
    set_title(handle, label, &snapshot);
    handle
        .emit_to(label, "terminal-activated", ())
        .map_err(|_| AppError::canceled())?;
    Ok(snapshot)
}

#[tauri::command]
pub async fn open_terminal(
    window: WebviewWindow,
    app: State<'_, App>,
    host_id: String,
    login: Option<Login>,
) -> Result<()> {
    require_main(&window)?;
    let handle = window.app_handle();
    let mut config = handle.config().app.windows[0].clone();
    let id = app.next_id.fetch_add(1, Relaxed);
    let label = format!("terminal-{id}");
    config.label = label.clone();
    // A hidden WKWebView must still parse SSH output and acknowledge consumed frames.
    #[cfg(target_os = "macos")]
    {
        config.background_throttling =
            Some(tauri::utils::config::BackgroundThrottlingPolicy::Disabled);
    }
    {
        let _edit = app.editing.lock().await;
        let host = app.host(&host_id)?;
        host.validate_ssh()?;
        let (secret, remember) = Login::split(login, &host)?;
        config.title = format!("终端 · {}", window_title(&label, &host));
        let tab = Tab::new(format!("tab-{id}"), host, secret, remember);
        app.lifecycle.admit(&Scope::Window(label.clone()), || {
            app.terminals
                .0
                .lock()
                .unwrap()
                .insert(label.clone(), TerminalWindow::new(tab));
            Ok(())
        })?;
    }
    let window = WebviewWindowBuilder::from_config(handle, &config).and_then(|builder| {
        #[cfg(all(feature = "e2e", target_os = "macos"))]
        let builder = builder
            .initialization_script(include_str!("../../../scripts/terminal-env/paint-clock.js"));
        builder.focused(true).build()
    });
    match window {
        Ok(terminal) => {
            let _ = terminal.set_focus();
            refresh_library(handle);
            #[cfg(all(feature = "e2e", target_os = "macos"))]
            crate::e2e::drive(terminal);
            Ok(())
        }
        Err(_) => {
            app.terminals.remove(&label);
            refresh_library(handle);
            Err(AppError::other("打开终端窗口失败"))
        }
    }
}

#[tauri::command]
pub fn terminal_info(window: WebviewWindow, app: State<'_, App>) -> Result<Snapshot> {
    app.terminals
        .window(window.label(), |win| Ok(win.snapshot()))
}

#[tauri::command]
pub async fn terminal_hosts(window: WebviewWindow, app: State<'_, App>) -> Result<Vec<HostChoice>> {
    app.terminals.window(window.label(), |_| Ok(()))?;
    Ok(app.hosts.get()?.iter().map(HostChoice::from).collect())
}

#[tauri::command]
pub async fn terminal_new_tab(
    window: WebviewWindow,
    app: State<'_, App>,
    host_id: String,
) -> Result<Snapshot> {
    let label = window.label();
    let snapshot = {
        let _edit = app.editing.lock().await;
        let host = app.host(&host_id)?;
        host.validate_ssh()?;
        app.lifecycle.admit(&Scope::Window(label.into()), || {
            app.terminals.window(label, |win| {
                let id = app.next_id.fetch_add(1, Relaxed);
                win.add(Tab::new(format!("tab-{id}"), host, None, true));
                Ok(win.snapshot())
            })
        })?
    };
    set_title(window.app_handle(), label, &snapshot);
    refresh_library(window.app_handle());
    Ok(snapshot)
}

#[tauri::command]
pub async fn terminal_activate(
    window: WebviewWindow,
    app: State<'_, App>,
    tab_id: String,
) -> Result<Snapshot> {
    activate(window.app_handle(), &app, window.label(), &tab_id)
}

#[tauri::command]
pub async fn terminal_connect(
    window: WebviewWindow,
    app: State<'_, App>,
    tab_id: String,
    generation: String,
    cols: u32,
    rows: u32,
    on_event: Channel<Event>,
) -> Result<String> {
    let size = Size::checked(cols, rows)?;
    let label = window.label().to_owned();
    let (generation, start, token) =
        app.lifecycle
            .admit(&Scope::Tab(label.clone(), tab_id.clone()), || {
                app.terminals.owned(&label, &tab_id, &generation, |tab| {
                    let start = tab.begin(size)?;
                    Ok((
                        tab.generation.to_string(),
                        start,
                        app.lifecycle.tasks.token(),
                    ))
                })
            })?;
    let task = channel::Session {
        app: window.app_handle().clone(),
        label,
        tab_id,
        generation: generation.clone(),
        events: on_event,
    };
    #[cfg(all(feature = "e2e", target_os = "macos"))]
    let guard = crate::e2e::ShellTask::start();
    tauri::async_runtime::spawn(async move {
        #[cfg(all(feature = "e2e", target_os = "macos"))]
        let _guard = guard;
        task.run(start).await;
        #[cfg(all(feature = "e2e", target_os = "macos"))]
        drop(_guard);
        drop(token);
    });
    Ok(generation)
}

#[tauri::command]
pub fn terminal_answer(
    window: WebviewWindow,
    app: State<'_, App>,
    tab_id: String,
    generation: String,
    challenge_id: String,
    answer: Answer,
) -> Result<()> {
    app.terminals
        .owned(window.label(), &tab_id, &generation, |tab| {
            let choice = match &answer {
                Answer::Secret { remember, .. } => Some(*remember),
                _ => None,
            };
            tab.shell()?.answer(&challenge_id, answer)?;
            if let Some(remember) = choice {
                tab.remember = remember;
            }
            Ok(())
        })
}

#[tauri::command]
pub async fn terminal_write(
    window: WebviewWindow,
    app: State<'_, App>,
    tab_id: String,
    generation: String,
    bytes: Option<Vec<u8>>,
    paste: Option<String>,
) -> Result<()> {
    // Admit a paste once while its tab is active. Its bytes (not permission to
    // send further input) then belong to this generation's single SSH writer.
    let data = match (bytes, paste) {
        (Some(bytes), None) => super::Write::Keys(bytes),
        (None, Some(text)) => super::Write::Paste(text),
        _ => return Err(AppError::other("请只提交一种终端输入")),
    };
    let sent = app
        .terminals
        .write(window.label(), &tab_id, &generation, data)?;
    sent.await.map_err(|_| AppError::canceled())?
}

#[tauri::command]
pub fn terminal_ack(
    window: WebviewWindow,
    app: State<'_, App>,
    tab_id: String,
    generation: String,
    through_seq: u64,
) -> Result<()> {
    app.terminals
        .owned(window.label(), &tab_id, &generation, |tab| {
            tab.shell()?.output.ack(through_seq)
        })
}

#[tauri::command]
pub fn terminal_resize(
    window: WebviewWindow,
    app: State<'_, App>,
    tab_id: String,
    generation: String,
    cols: u32,
    rows: u32,
) -> Result<()> {
    let size = Size::checked(cols, rows)?;
    app.terminals
        .owned(window.label(), &tab_id, &generation, |tab| {
            tab.shell()?.size.send_if_modified(|prev| {
                let changed = *prev != size;
                *prev = size;
                changed
            });
            Ok(())
        })
}

#[tauri::command]
pub fn terminal_disconnect(
    window: WebviewWindow,
    app: State<'_, App>,
    tab_id: String,
    generation: String,
) -> Result<()> {
    app.terminals
        .owned(window.label(), &tab_id, &generation, |tab| {
            if let Some(shell) = &tab.shell {
                shell.cancel.cancel();
            }
            Ok(())
        })
}

#[tauri::command]
pub async fn terminal_close_tab(
    window: WebviewWindow,
    app: State<'_, App>,
    tab_id: String,
    generation: String,
) -> Result<Snapshot> {
    let label = window.label();
    let scope = Scope::Tab(label.into(), tab_id.clone());
    if !app.lifecycle.reserve(&scope) {
        return Err(AppError::canceled());
    }
    let result = async {
        let activity =
            app.terminals
                .owned(label, &tab_id, &generation, |tab| Ok(tab.activity()))?;
        let yes = lifecycle::confirm(window.app_handle(), &scope, activity).await;
        app.terminals.window(label, |win| {
            if yes {
                win.close(&tab_id, &generation)?;
            }
            Ok(win.snapshot())
        })
    }
    .await;
    app.lifecycle.release(&scope);
    let snapshot = result?;
    refresh_library(window.app_handle());
    if snapshot.tabs.is_empty() {
        window
            .close()
            .map_err(|_| AppError::other("无法关闭终端窗口"))?;
    } else {
        set_title(window.app_handle(), label, &snapshot);
    }
    Ok(snapshot)
}
