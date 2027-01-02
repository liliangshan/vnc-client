//! 原生窗口 → 独立标签 → 当前 Shell。表锁只用于访问快照或更新状态。
mod channel;
pub mod commands;
mod flow;
pub mod preferences;

use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::sync::{mpsc, oneshot, watch, OwnedSemaphorePermit, Semaphore};
use tokio_util::{bytes::Bytes, sync::CancellationToken};

use crate::{
    commands::{auth::SecretInput, window_title, WindowInfo},
    error::{AppError, Result},
    files::FileContext,
    hosts::Host,
    lifecycle::Activity,
    secrets::SshCredentials,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Size {
    cols: u32,
    rows: u32,
}

impl Size {
    fn checked(cols: u32, rows: u32) -> Result<Self> {
        if !(2..=1000).contains(&cols) || !(1..=500).contains(&rows) {
            return Err(AppError::other("终端尺寸超出允许范围"));
        }
        Ok(Self { cols, rows })
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Answer {
    Trust { fingerprint: String },
    Secret { value: String, remember: bool },
    Cancel,
}

struct Pending {
    id: String,
    trust: bool,
    reply: oneshot::Sender<Answer>,
}

const INPUT_FRAME: usize = 4096;
// At most one paste per Shell, including xterm's two six-byte bracket markers.
const MAX_PASTE: usize = 1024 * 1024 + 12;

enum Write {
    Keys(Vec<u8>),
    Paste(String),
}

struct Input {
    bytes: Bytes,
    sent: oneshot::Sender<Result<()>>,
    paste_permit: Option<OwnedSemaphorePermit>,
}

struct Shell {
    cancel: CancellationToken,
    input: mpsc::Sender<Input>,
    paste: Arc<Semaphore>,
    output: Arc<flow::Output>,
    size: watch::Sender<Size>,
    pending: Option<Pending>,
    online: bool,
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Shell {
    fn answer(&mut self, challenge_id: &str, answer: Answer) -> Result<()> {
        let pending = self.pending.as_ref().ok_or_else(AppError::canceled)?;
        if pending.id != challenge_id
            || self.cancel.is_cancelled()
            || !matches!(answer, Answer::Cancel)
                && pending.trust != matches!(answer, Answer::Trust { .. })
        {
            return Err(AppError::other("验证请求不匹配或已过期"));
        }
        self.pending
            .take()
            .unwrap()
            .reply
            .send(answer)
            .map_err(|_| AppError::canceled())
    }

    fn write(&self, data: Write) -> Result<oneshot::Receiver<Result<()>>> {
        if !self.online || self.cancel.is_cancelled() {
            return Err(AppError::other("终端尚未连接或已断开"));
        }
        let (bytes, permit) = match data {
            Write::Keys(bytes) => {
                if bytes.is_empty() || bytes.len() > INPUT_FRAME {
                    return Err(AppError::other("每次输入须为 1–4096 字节"));
                }
                (Bytes::from(bytes), None)
            }
            Write::Paste(text) => {
                if text.is_empty() || text.len() > MAX_PASTE {
                    return Err(AppError::other("单次粘贴请勿超过 1 MiB"));
                }
                let permit = self
                    .paste
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| AppError::other("请等待上一次粘贴发送完成"))?;
                (Bytes::from(text), Some(permit))
            }
        };
        let (sent, received) = oneshot::channel();
        self.input
            .try_send(Input {
                bytes,
                sent,
                paste_permit: permit,
            })
            .map_err(|e| match e {
                mpsc::error::TrySendError::Closed(_) => AppError::canceled(),
                mpsc::error::TrySendError::Full(_) => {
                    AppError::other("终端输入队列已满，请稍后重试")
                }
            })?;
        Ok(received)
    }
}

struct Tab {
    id: String,
    host: Host,
    login: Option<SecretInput>,
    remember: bool,
    credentials: Option<SshCredentials>,
    files: Option<FileContext>,
    generation: u64,
    state: &'static str,
    lifetime: CancellationToken,
    shell: Option<Shell>,
}

impl Drop for Tab {
    fn drop(&mut self) {
        self.lifetime.cancel();
    }
}

impl Tab {
    fn new(id: String, host: Host, login: Option<SecretInput>, remember: bool) -> Self {
        Self {
            id,
            host,
            login,
            remember,
            credentials: None,
            files: None,
            generation: 0,
            state: "opening",
            lifetime: CancellationToken::new(),
            shell: None,
        }
    }

    fn check(&self, id: &str, generation: &str) -> Result<()> {
        if self.id != id
            || self.generation.to_string() != generation
            || self.lifetime.is_cancelled()
        {
            return Err(AppError::canceled());
        }
        Ok(())
    }

    fn shell(&mut self) -> Result<&mut Shell> {
        self.shell
            .as_mut()
            .filter(|s| !s.cancel.is_cancelled())
            .ok_or_else(AppError::canceled)
    }

    fn activity(&self) -> Activity {
        Activity {
            shells: usize::from(
                self.shell
                    .as_ref()
                    .is_some_and(|s| !s.cancel.is_cancelled()),
            ),
            transfers: self
                .files
                .as_ref()
                .map_or(0, |f| f.transfers.active_count()),
        }
    }

    fn begin(&mut self, size: Size) -> Result<channel::Start> {
        if self.shell.is_some() {
            return Err(AppError::other("终端正在连接或已打开"));
        }
        self.generation += 1;
        self.state = "connecting";
        let cancel = self.lifetime.child_token();
        let (input, rx) = mpsc::channel(16);
        let output = Arc::new(flow::Output::default());
        let (size, sizes) = watch::channel(size);
        self.shell = Some(Shell {
            cancel: cancel.clone(),
            input,
            paste: Arc::new(Semaphore::new(1)),
            output: output.clone(),
            size,
            pending: None,
            online: false,
        });
        Ok(channel::Start {
            host: self.host.clone(),
            login: self.login.take(),
            resumed: self.credentials.clone(),
            cancel,
            input: rx,
            output,
            sizes,
        })
    }
}

struct TerminalWindow {
    lifetime: CancellationToken,
    tabs: Vec<Tab>,
    active: String,
    revision: u64,
}

impl Drop for TerminalWindow {
    fn drop(&mut self) {
        self.lifetime.cancel();
    }
}

impl TerminalWindow {
    fn new(first: Tab) -> Self {
        let mut win = Self {
            lifetime: CancellationToken::new(),
            tabs: Vec::new(),
            active: String::new(),
            revision: 0,
        };
        win.add(first);
        win
    }

    fn add(&mut self, mut tab: Tab) {
        tab.lifetime = self.lifetime.child_token();
        self.active = tab.id.clone();
        self.tabs.push(tab);
        self.revision += 1;
    }

    fn tab(&mut self, id: &str) -> Result<&mut Tab> {
        self.tabs
            .iter_mut()
            .find(|tab| tab.id == id)
            .ok_or_else(AppError::canceled)
    }

    fn activate(&mut self, id: &str) -> Result<()> {
        self.tab(id)?;
        self.active = id.to_owned();
        self.revision += 1;
        Ok(())
    }

    fn close(&mut self, id: &str, generation: &str) -> Result<()> {
        let index = self
            .tabs
            .iter()
            .position(|tab| tab.id == id)
            .ok_or_else(AppError::canceled)?;
        self.tabs[index].check(id, generation)?;
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.lifetime.cancel();
            self.active.clear();
        } else if self.active == id {
            self.active = self.tabs[index.min(self.tabs.len() - 1)].id.clone();
        }
        self.revision += 1;
        Ok(())
    }
}

#[derive(Default)]
pub struct Registry(Mutex<HashMap<String, TerminalWindow>>);

impl Registry {
    fn window<R>(
        &self,
        label: &str,
        work: impl FnOnce(&mut TerminalWindow) -> Result<R>,
    ) -> Result<R> {
        let mut windows = self.0.lock().unwrap();
        let win = windows
            .get_mut(label)
            .filter(|w| !w.lifetime.is_cancelled())
            .ok_or_else(AppError::canceled)?;
        work(win)
    }

    fn owned<R>(
        &self,
        label: &str,
        tab_id: &str,
        generation: &str,
        work: impl FnOnce(&mut Tab) -> Result<R>,
    ) -> Result<R> {
        self.window(label, |win| {
            let tab = win.tab(tab_id)?;
            tab.check(tab_id, generation)?;
            work(tab)
        })
    }

    fn write(
        &self,
        label: &str,
        tab_id: &str,
        generation: &str,
        data: Write,
    ) -> Result<oneshot::Receiver<Result<()>>> {
        self.window(label, |win| {
            if win.active != tab_id {
                return Err(AppError::other("后台终端不接受输入"));
            }
            let tab = win.tab(tab_id)?;
            tab.check(tab_id, generation)?;
            tab.shell()?.write(data)
        })
    }

    // File operations belong to the tab lifetime, not an individual Shell attempt.
    pub fn with_files<R>(
        &self,
        label: &str,
        tab_id: &str,
        work: impl FnOnce(&FileContext) -> R,
    ) -> Result<R> {
        self.window(label, |win| {
            win.tab(tab_id)?
                .files
                .as_ref()
                .map(work)
                .ok_or_else(|| AppError::other("请先完成 SSH 认证"))
        })
    }

    pub fn activity(&self, label: Option<&str>, tab_id: Option<&str>) -> Activity {
        let windows = self.0.lock().unwrap();
        let mut total = Activity::default();
        for (_, win) in windows
            .iter()
            .filter(|(key, _)| label.is_none_or(|l| l == *key))
        {
            for tab in &win.tabs {
                if tab_id.is_none_or(|id| id == tab.id) {
                    let current = tab.activity();
                    total.shells += current.shells;
                    total.transfers += current.transfers;
                }
            }
        }
        total
    }

    pub fn remove(&self, label: &str) {
        self.0.lock().unwrap().remove(label);
    }

    pub fn clear(&self) {
        self.0.lock().unwrap().clear();
    }

    pub fn is_empty(&self) -> bool {
        self.0.lock().unwrap().is_empty()
    }

    pub fn contains_host(&self, id: &str) -> bool {
        self.0
            .lock()
            .unwrap()
            .values()
            .any(|win| win.tabs.iter().any(|tab| tab.host.id == id))
    }

    pub fn sessions(&self) -> Vec<WindowInfo> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .flat_map(|(label, win)| {
                win.tabs
                    .iter()
                    .enumerate()
                    .map(move |(index, tab)| WindowInfo {
                        label: label.clone(),
                        title: format!("{} / {}", window_title(label, &tab.host), index + 1),
                        kind: "terminal",
                        tab_id: Some(tab.id.clone()),
                        state: tab.state,
                        transfers: tab.activity().transfers,
                    })
            })
            .collect()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    tab_id: String,
    generation: String,
    #[serde(flatten)]
    body: Body,
}

#[derive(Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum Body {
    State {
        state: &'static str,
    },
    Challenge {
        challenge_id: String,
        failure: AppError,
        remember: bool,
    },
    Warning {
        message: String,
    },
    Data {
        seq: u64,
        bytes: Vec<u8>,
    },
    End {
        reason: &'static str,
        exit_code: Option<u32>,
        message: String,
    },
}

#[cfg(test)]
mod tests;
