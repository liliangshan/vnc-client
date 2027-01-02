//! Scope admission and confirmation are shared by native close/quit and the tab IPC.
use std::{collections::HashSet, sync::Mutex, time::Duration};
use tauri::{AppHandle, Manager, Window};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tokio::sync::oneshot;
use tokio_util::task::TaskTracker;

use crate::{
    commands::App,
    error::{AppError, Result},
};

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Activity {
    pub shells: usize,
    pub transfers: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    Tab(String, String),
    Window(String),
    Application,
}

impl Scope {
    pub fn session(label: &str, tab_id: Option<&str>) -> Self {
        match tab_id {
            Some(id) => Self::Tab(label.into(), id.into()),
            None => Self::Window(label.into()),
        }
    }

    fn overlaps(&self, other: &Self) -> bool {
        use Scope::*;
        match (self, other) {
            (Application, _) | (_, Application) => true,
            (Tab(a, x), Tab(b, y)) => a == b && x == y,
            (Window(a), Window(b) | Tab(b, _)) | (Tab(a, _), Window(b)) => a == b,
        }
    }

    pub fn activity(&self, app: &App) -> Activity {
        match self {
            Self::Tab(label, id) => app.terminals.activity(Some(label), Some(id)),
            Self::Window(label) => app.activity(Some(label)),
            Self::Application => app.activity(None),
        }
    }
}

#[derive(Default)]
pub struct Lifecycle {
    pending: Mutex<HashSet<Scope>>,
    pub tasks: TaskTracker,
}

impl Lifecycle {
    // Only hold the gate for registration, never across an await or a dialog.
    pub fn admit<T>(&self, scope: &Scope, work: impl FnOnce() -> Result<T>) -> Result<T> {
        let pending = self.pending.lock().unwrap();
        if pending.iter().any(|p| p.overlaps(scope)) {
            return Err(AppError::other("正在确认关闭，请稍后再试"));
        }
        work()
    }

    pub fn reserve(&self, scope: &Scope) -> bool {
        let mut pending = self.pending.lock().unwrap();
        !pending.iter().any(|p| p.overlaps(scope)) && pending.insert(scope.clone())
    }

    pub fn release(&self, scope: &Scope) {
        self.pending.lock().unwrap().remove(scope);
    }
}

pub async fn confirm(app: &AppHandle, scope: &Scope, activity: Activity) -> bool {
    if activity == Activity::default() {
        return true;
    }
    let (title, action, subject, label) = match scope {
        Scope::Tab(label, _) => ("关闭终端标签？", "关闭标签", "此标签", Some(label)),
        Scope::Window(label) => ("关闭会话窗口？", "关闭窗口", "此窗口", Some(label)),
        Scope::Application => ("退出 VNC 客户端？", "退出", "所有窗口", None),
    };
    #[cfg(all(feature = "e2e", target_os = "macos"))]
    if let Some(answer) = crate::e2e::close_answer(app, scope, activity) {
        return answer;
    }
    let mut dialog = app.dialog().message(format!(
        "{subject}有 {} 个活动或连接中的 Shell、{} 项未完成的传输。{action}将结束这些会话并取消传输。",
        activity.shells, activity.transfers
    )).title(title).kind(MessageDialogKind::Warning)
      .buttons(MessageDialogButtons::OkCancelCustom(action.into(), "取消".into()));
    if let Some(label) = label {
        let Some(window) = app.get_webview_window(label) else {
            return false;
        };
        dialog = dialog.parent(&window);
    }
    let (tx, rx) = oneshot::channel();
    dialog.show(move |yes| {
        let _ = tx.send(yes);
    });
    rx.await.unwrap_or(false)
}

pub fn close_window(window: &Window) {
    let app = window.app_handle();
    let state = app.state::<App>();
    let scope = Scope::Window(window.label().into());
    if !state.lifecycle.reserve(&scope) {
        return;
    }
    let activity = scope.activity(&state);
    let target = window.clone();
    tauri::async_runtime::spawn(async move {
        let app = target.app_handle();
        // On success the gate is released by Destroyed after removing the session.
        if !confirm(app, &scope, activity).await || target.destroy().is_err() {
            app.state::<App>().lifecycle.release(&scope);
        }
    });
}

pub fn request_quit(app: &AppHandle) {
    let state = app.state::<App>();
    let scope = Scope::Application;
    if !state.lifecycle.reserve(&scope) {
        return;
    }
    let activity = scope.activity(&state);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<App>();
        if !confirm(&app, &scope, activity).await {
            state.lifecycle.release(&scope);
            return;
        }
        state.shut_down();
        let tasks = &state.lifecycle.tasks;
        tasks.close();
        if tokio::time::timeout(Duration::from_secs(8), tasks.wait())
            .await
            .is_err()
        {
            let (tx, rx) = oneshot::channel();
            app.dialog()
                .message("部分连接未及时关闭，传输目录中可能留有临时文件。")
                .kind(MessageDialogKind::Warning)
                .show(move |_| {
                    let _ = tx.send(());
                });
            let _ = rx.await;
        }
        #[cfg(all(feature = "e2e", target_os = "macos"))]
        crate::e2e::check_quit(&app);
        app.exit(0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn confirmation_blocks_only_overlapping_new_work() {
        let gate = Lifecycle::default();
        let a = Scope::session("terminal-1", Some("a"));
        let b = Scope::session("terminal-1", Some("b"));
        let window = Scope::session("terminal-1", None);
        let other = Scope::session("desktop-2", None);
        assert!(gate.reserve(&a));
        assert!(!gate.reserve(&a));
        assert!(!gate.reserve(&window));
        assert!(gate.admit(&a, || Ok(())).is_err());
        assert!(gate.admit(&b, || Ok(())).is_ok());
        gate.release(&a);
        assert!(gate.reserve(&window));
        assert!(!gate.reserve(&b));
        assert!(gate.admit(&other, || Ok(())).is_ok());
        assert!(!gate.reserve(&Scope::Application));
        gate.release(&window);
        assert!(gate.reserve(&Scope::Application));
        assert!(gate.admit(&other, || Ok(())).is_err());
        assert!(gate.admit(&b, || Ok(())).is_err());
    }
}
