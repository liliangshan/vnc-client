//! 每个连接代次一个任务。握手、收发与关闭均由同一个取消令牌控制。
use std::{sync::Arc, time::Duration};

use russh::{client::Msg, Channel, ChannelMsg, ChannelReadHalf, ChannelWriteHalf, Disconnect};
use tauri::{ipc, AppHandle, Manager};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{timeout, timeout_at, Instant},
};
use tokio_util::sync::CancellationToken;

use super::{
    flow::{Output, FRAME},
    Answer, Body, Event, Input, Pending, Size, Tab,
};
use crate::{
    commands::{
        auth::{HostKeyChallenge, SecretInput},
        refresh_library, App,
    },
    error::{AppError, ErrorKind, Result},
    files::FileContext,
    hosts::Host,
    secrets::SshCredentials,
    ssh::{self, Purpose},
};

const HANDSHAKE: Duration = Duration::from_secs(15);
const BATCH: Duration = Duration::from_millis(16);
const DRAIN: Duration = Duration::from_secs(2);

pub(super) struct Start {
    pub host: Host,
    pub login: Option<SecretInput>,
    pub resumed: Option<SshCredentials>,
    pub cancel: CancellationToken,
    pub input: mpsc::Receiver<Input>,
    pub output: Arc<Output>,
    pub sizes: watch::Receiver<Size>,
}

pub(super) struct Session {
    pub app: AppHandle,
    pub label: String,
    pub tab_id: String,
    pub generation: String,
    pub events: ipc::Channel<Event>,
}

impl Session {
    fn owned<T>(&self, work: impl FnOnce(&mut Tab) -> Result<T>) -> Result<T> {
        self.app
            .state::<App>()
            .terminals
            .owned(&self.label, &self.tab_id, &self.generation, work)
    }

    fn send(&self, body: Body) -> Result<()> {
        self.events
            .send(Event {
                tab_id: self.tab_id.clone(),
                generation: self.generation.clone(),
                body,
            })
            .map_err(|_| AppError::canceled())
    }

    fn state(&self, state: &'static str) -> Result<()> {
        self.owned(|tab| {
            tab.shell()?;
            tab.state = state;
            Ok(())
        })?;
        refresh_library(&self.app);
        self.send(Body::State { state })
    }

    async fn ask(&self, failure: AppError, id: u64, cancel: &CancellationToken) -> Result<Answer> {
        let (reply, receive) = oneshot::channel();
        let challenge_id = id.to_string();
        let remember = self.owned(|tab| {
            tab.state = "challenge";
            tab.shell()?.pending = Some(Pending {
                id: challenge_id.clone(),
                trust: failure.kind == ErrorKind::HostKeyUnknown,
                reply,
            });
            Ok(tab.remember)
        })?;
        refresh_library(&self.app);
        self.send(Body::Challenge {
            challenge_id,
            failure,
            remember,
        })?;
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(AppError::canceled()),
            result = receive => result.map_err(|_| AppError::canceled()),
        }
    }

    async fn authenticate(&self, start: &mut Start) -> Result<ssh::Handle> {
        let app = self.app.state::<App>();
        let mut id = 0;
        loop {
            self.owned(|tab| tab.shell().map(|_| ()))?;
            self.state("connecting")?;
            let failure = match app
                .login_ssh(
                    &self.app,
                    &start.host,
                    &start.cancel,
                    Purpose::Terminal,
                    start.resumed.take(),
                    start.login.as_ref(),
                )
                .await
            {
                Ok(login) => {
                    self.owned(|tab| {
                        tab.shell()?;
                        // PTY and Shell may still be refused. The authenticated tab
                        // can independently request SFTP; no connection is opened here.
                        let credentials = login.credentials.clone();
                        match &mut tab.files {
                            None => {
                                tab.files = Some(FileContext::new(
                                    tab.host.clone(),
                                    credentials,
                                    app.known.clone(),
                                ))
                            }
                            Some(files) if start.login.is_some() => files.reauthenticate(
                                tab.host.clone(),
                                credentials,
                                app.known.clone(),
                            ),
                            Some(_) => {}
                        }
                        tab.credentials = Some(login.credentials);
                        Ok(())
                    })?;
                    if let Some(message) = login.warning {
                        self.send(Body::Warning { message })?;
                    }
                    return Ok(login.handle);
                }
                Err(failure) => failure,
            };
            id += 1;
            if let Some(key) = HostKeyChallenge::from_failure(&start.host, &failure) {
                let Answer::Trust { fingerprint } = self.ask(failure, id, &start.cancel).await?
                else {
                    return Err(AppError::canceled());
                };
                let _edit = app.editing.lock().await;
                self.owned(|tab| tab.shell().map(|_| ()))?;
                key.confirm(&app.known, &fingerprint)?;
            } else if failure.secret.is_some() && failure.secret == start.host.auth.secret_field() {
                let Answer::Secret { value, remember } =
                    self.ask(failure, id, &start.cancel).await?
                else {
                    return Err(AppError::canceled());
                };
                start.login = Some(SecretInput::ssh(start.host.auth, value, remember)?);
            } else {
                // 已知主机换钥或 Agent 失败不能转成可确认的首次信任请求。
                return Err(failure);
            }
        }
    }

    pub async fn run(self, mut start: Start) {
        let result = self.connect(&mut start).await;
        let body = if start.cancel.is_cancelled() {
            Body::End {
                reason: "stopped",
                exit_code: None,
                message: "已主动断开，重新连接将开启新的 Shell".into(),
            }
        } else {
            match result {
                Ok(end) => end,
                Err(error) => {
                    let message = match error.host_key.as_ref() {
                        Some(key) if error.kind == ErrorKind::HostKeyChanged => format!(
                            "{}。请联系管理员核实。\n当前：{}\n原来：{}",
                            error.message,
                            key.fingerprint,
                            key.previous.as_deref().unwrap_or("未知")
                        ),
                        _ => error.message,
                    };
                    let reason = match error.kind {
                        ErrorKind::Canceled => "stopped",
                        ErrorKind::Network => "disconnected",
                        _ => "failed",
                    };
                    Body::End {
                        reason,
                        exit_code: None,
                        message,
                    }
                }
            }
        };
        // 退出只结算本次连接；关窗或代次变更后不回写旧状态。
        if self
            .owned(|tab| {
                if let Body::End { reason, .. } = &body {
                    tab.state = reason;
                }
                tab.shell = None;
                Ok(())
            })
            .is_ok()
        {
            refresh_library(&self.app);
            let _ = self.send(body);
        }
    }

    async fn connect(&self, start: &mut Start) -> Result<Body> {
        let handle = self.authenticate(start).await?;
        start.login = None;
        self.state("startingShell")?;
        let output = &start.output;
        let cancel = start.cancel.clone();
        let opening = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(AppError::canceled()),
            result = timeout(HANDSHAKE, handle.channel_open_session()) => result
                .map_err(|_| AppError::network("打开 SSH 会话超时"))?
                .map_err(|_| AppError::other("服务器未能打开 SSH 会话")),
        };
        let result = match opening {
            Ok(mut channel) => {
                let size = *start.sizes.borrow_and_update();
                let handshake = async {
                    for stage in [Stage::Pty, Stage::Shell] {
                        timeout(HANDSHAKE, self.request(&mut channel, stage, size, output))
                            .await
                            .map_err(|_| AppError::network(stage.timeout()))??;
                    }
                    self.owned(|tab| {
                        tab.shell()?.online = true;
                        Ok(())
                    })?;
                    self.state("online")
                };
                let ready = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Err(AppError::canceled()),
                    result = handshake => result,
                };
                let (mut read, write) = channel.split();
                let end = match ready {
                    Err(error) => Err(error),
                    Ok(()) => tokio::select! {
                        _ = cancel.cancelled() => Err(AppError::canceled()),
                        result = self.read(&mut read, output) => result,
                        result = write_input(&write, &mut start.input, &mut start.sizes) => result,
                        _ = ssh::closed(&handle) => Err(disconnected()),
                    },
                };
                // 不再接受新输入；取消也必须经过有限时的 EOF/Close，不能被外层 select 跳过。
                start.input.close();
                let _ = timeout(Duration::from_secs(1), async {
                    let _ = write.eof().await;
                    let _ = write.close().await;
                })
                .await;
                end
            }
            Err(error) => Err(error),
        };
        let _ = timeout(
            Duration::from_secs(1),
            handle.disconnect(Disconnect::ByApplication, "", ""),
        )
        .await;
        result
    }

    async fn request(
        &self,
        ch: &mut Channel<Msg>,
        stage: Stage,
        size: Size,
        output: &Output,
    ) -> Result<()> {
        match stage {
            Stage::Pty => {
                ch.request_pty(true, "xterm-256color", size.cols, size.rows, 0, 0, &[])
                    .await
            }
            Stage::Shell => ch.request_shell(true).await,
        }
        .map_err(|_| disconnected())?;
        loop {
            match ch.wait().await {
                Some(ChannelMsg::Success) => return Ok(()),
                Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                    for part in data.chunks(FRAME) {
                        self.frame(output, part.to_vec()).await?;
                    }
                }
                Some(
                    ChannelMsg::Failure
                    | ChannelMsg::OpenFailure(_)
                    | ChannelMsg::Eof
                    | ChannelMsg::Close
                    | ChannelMsg::ExitStatus { .. }
                    | ChannelMsg::ExitSignal { .. },
                )
                | None => return Err(stage.rejected()),
                _ => (),
            }
        }
    }

    async fn frame(&self, output: &Output, bytes: Vec<u8>) -> Result<()> {
        let seq = output.issue(bytes.len()).await?;
        self.send(Body::Data { seq, bytes })
    }

    async fn read(&self, read: &mut ChannelReadHalf, output: &Output) -> Result<Body> {
        let mut exit_code = None;
        let mut signaled = false;
        let mut eof = false;
        let mut deadline = None;
        let mut frame = Vec::new();
        let mut flush_at = None;
        loop {
            // Pause the SSH reader before pulling another packet when the window is full.
            output.wait_for(1).await?;
            let next = match (deadline, flush_at) {
                (None, None) => read.wait().await,
                (end, flush) => {
                    let at = end.into_iter().chain(flush).min().unwrap();
                    match timeout_at(at, read.wait()).await {
                        Ok(msg) => msg,
                        Err(_) if flush == Some(at) => {
                            self.frame(output, std::mem::take(&mut frame)).await?;
                            flush_at = None;
                            continue;
                        }
                        Err(_) => break,
                    }
                }
            };
            match next {
                Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                    let mut bytes = &data[..];
                    while !bytes.is_empty() {
                        let n = bytes.len().min(FRAME - frame.len());
                        frame.extend_from_slice(&bytes[..n]);
                        bytes = &bytes[n..];
                        let now = Instant::now();
                        let due = *flush_at.get_or_insert(now + BATCH);
                        if frame.len() == FRAME || now >= due {
                            self.frame(output, std::mem::take(&mut frame)).await?;
                            flush_at = None;
                        }
                    }
                }
                Some(ChannelMsg::ExitStatus { exit_status }) => exit_code = Some(exit_status),
                Some(ChannelMsg::ExitSignal { .. }) => signaled = true,
                Some(ChannelMsg::Eof) => eof = true,
                Some(ChannelMsg::Close) | None => break,
                _ => (),
            }
            if eof || exit_code.is_some() || signaled {
                deadline.get_or_insert_with(|| Instant::now() + DRAIN);
            }
        }
        if !frame.is_empty() {
            self.frame(output, frame).await?;
        }
        // Keep this generation registered until the final xterm callback is acknowledged.
        output.drained().await?;
        let message = match exit_code {
            Some(code) => format!("Shell 已退出（状态码 {code}）"),
            None if signaled => "远端进程被信号终止".into(),
            None if eof => "远端已结束会话".into(),
            None => return Err(disconnected()),
        };
        Ok(Body::End {
            reason: "exited",
            exit_code,
            message,
        })
    }
}

#[derive(Clone, Copy)]
enum Stage {
    Pty,
    Shell,
}
impl Stage {
    fn timeout(self) -> &'static str {
        match self {
            Self::Pty => "等待服务器分配 PTY 超时",
            Self::Shell => "等待服务器启动 Shell 超时",
        }
    }
    fn rejected(self) -> AppError {
        AppError::other(match self {
            Self::Pty => "服务器不允许交互式终端（PTY）",
            Self::Shell => "服务器拒绝启动 Shell",
        })
    }
}

fn disconnected() -> AppError {
    AppError::network("SSH 连接已断开，重新连接将开启新的 Shell")
}

async fn write_input(
    write: &ChannelWriteHalf<Msg>,
    input: &mut mpsc::Receiver<Input>,
    sizes: &mut watch::Receiver<Size>,
) -> Result<Body> {
    loop {
        tokio::select! {
            data = input.recv() => {
                let mut data = data.ok_or_else(AppError::canceled)?;
                // Drain the entire accepted paste without interleaving keys. The outer
                // session select still cancels the writer on close or disconnect.
                let result = async {
                    while !data.bytes.is_empty() {
                        let frame = data.bytes.split_to(data.bytes.len().min(super::INPUT_FRAME));
                        timeout(Duration::from_secs(30), write.data_bytes(frame))
                            .await.map_err(|_| disconnected())?.map_err(|_| disconnected())?;
                    }
                    Ok::<_, AppError>(())
                }.await;
                drop(data.paste_permit);
                let _ = data.sent.send(result.clone());
                result?;
            }
            changed = sizes.changed() => {
                changed.map_err(|_| AppError::canceled())?;
                let size = *sizes.borrow_and_update();
                write.window_change(size.cols, size.rows, 0, 0).await.map_err(|_| disconnected())?;
            }
        }
    }
}
