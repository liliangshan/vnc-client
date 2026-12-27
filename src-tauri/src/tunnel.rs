//! 把远端 VNC 端口接到本机的一次性 WebSocket，供页面里的 noVNC 使用。

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use russh::{client::Msg, Channel, ChannelMsg, ChannelOpenFailure};
use tokio::{
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};
use tokio_tungstenite::{
    accept_hdr_async,
    tungstenite::{
        handshake::server::{ErrorResponse, Request, Response},
        http::StatusCode,
        protocol::CloseFrame,
        Message,
    },
    WebSocketStream,
};
use tokio_util::sync::CancellationToken;

use crate::{
    error::{AppError, ErrorKind, Result},
    hosts::Host,
    ssh,
};

/// 正式版页面的来源。开发模式下页面由 Vite 提供。
#[cfg(target_os = "macos")]
const PAGE_ORIGIN: &str = "tauri://localhost";
// WebView2 默认以 HTTP 虚拟主机承载 Tauri 自定义协议。
#[cfg(windows)]
const PAGE_ORIGIN: &str = "http://tauri.localhost";
const DEV_ORIGIN: &str = "http://127.0.0.1:1420";

/// 断开原因，作为 WebSocket 关闭码告诉页面。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    /// 页面主动断开。
    Page = 1000,
    /// SSH 连接断了。
    Network = 4001,
    /// SSH 还在，是远端 VNC 关闭了连接。
    Remote = 4002,
}

/// 打开隧道，返回只能使用一次的 WebSocket 地址。
///
/// `handle` 归隧道所有，隧道结束时这条 SSH 连接随之关闭。
pub async fn open(handle: ssh::Handle, host: &Host, cancel: CancellationToken) -> Result<String> {
    let target = ssh_target(host);
    let channel = timeout(
        Duration::from_secs(15),
        handle.channel_open_direct_tcpip(&host.vnc_address, host.vnc_port.into(), "127.0.0.1", 0),
    )
    .await
    .map_err(|_| unreachable(format!("连接远端的 {target} 超时")))?
    .map_err(|error| match error {
        russh::Error::ChannelOpenFailure(ChannelOpenFailure::ConnectFailed) => {
            unreachable(format!("远端的 {target} 没有 VNC 服务在运行"))
        }
        error => ssh::ssh_error(&error),
    })?;

    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|error| AppError::local("无法打开本机端口", &error))?;
    let port = listener
        .local_addr()
        .map_err(|error| AppError::local("无法打开本机端口", &error))?
        .port();
    let path = format!("/{}", random_token()?);
    let url = format!("ws://127.0.0.1:{port}{path}");

    tokio::spawn(async move {
        tokio::select! {
            () = cancel.cancelled() => {}
            () = serve(handle, channel, listener, path) => {}
        }
    });
    Ok(url)
}

async fn serve(handle: ssh::Handle, channel: Channel<Msg>, listener: TcpListener, path: String) {
    let accepted = timeout(Duration::from_secs(20), accept(&listener, &path)).await;
    // 只服务这一个连接，接入后立即停止监听。
    drop(listener);
    if let Ok(Some(socket)) = accepted {
        relay(&handle, channel, socket).await;
    }
}

/// 等待带正确令牌、来自本应用页面的连接，其他连接一律拒绝。
async fn accept(listener: &TcpListener, path: &str) -> Option<WebSocketStream<TcpStream>> {
    loop {
        let (stream, _) = listener.accept().await.ok()?;
        let _ = stream.set_nodelay(true);
        #[allow(clippy::result_large_err)] // 签名由 tungstenite 规定
        let check = |request: &Request, response: Response| {
            let origin = request
                .headers()
                .get("origin")
                .and_then(|origin| origin.to_str().ok());
            let from_page = origin == Some(PAGE_ORIGIN)
                || (cfg!(debug_assertions) && origin == Some(DEV_ORIGIN));
            if from_page && request.uri().path() == path {
                return Ok(response);
            }
            let mut rejection = ErrorResponse::new(None);
            *rejection.status_mut() = StatusCode::FORBIDDEN;
            Err(rejection)
        };
        if let Ok(Ok(socket)) =
            timeout(Duration::from_secs(3), accept_hdr_async(stream, check)).await
        {
            return Some(socket);
        }
    }
}

async fn relay(handle: &ssh::Handle, channel: Channel<Msg>, socket: WebSocketStream<TcpStream>) {
    let (mut to_page, mut from_page) = socket.split();
    let (mut from_remote, to_remote) = channel.split();

    let down = async {
        loop {
            match from_remote.wait().await {
                Some(ChannelMsg::Data { data }) => {
                    if to_page.send(Message::Binary(data)).await.is_err() {
                        return Closed::Page;
                    }
                }
                Some(ChannelMsg::Eof | ChannelMsg::Close) => return Closed::Remote,
                Some(_) => {}
                None => return Closed::Network,
            }
        }
    };
    let up = async {
        while let Some(Ok(message)) = from_page.next().await {
            if let Message::Binary(data) = message {
                if to_remote.data_bytes(data).await.is_err() {
                    return Closed::Network;
                }
            }
        }
        Closed::Page
    };
    let reason = tokio::select! {
        reason = down => reason,
        reason = up => reason,
        () = ssh::closed(handle) => Closed::Network,
    };

    let frame = CloseFrame {
        code: (reason as u16).into(),
        reason: "".into(),
    };
    // 页面已经离开时发不出去，不必等。
    tokio::select! {
        _ = to_page.send(Message::Close(Some(frame))) => {}
        () = sleep(Duration::from_secs(1)) => {}
    }
}

fn ssh_target(host: &Host) -> String {
    format!("{}:{}", host.vnc_address, host.vnc_port)
}

fn unreachable(message: String) -> AppError {
    AppError::new(ErrorKind::VncUnreachable, message)
}

fn random_token() -> Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes)
        .map_err(|error| AppError::other(format!("无法生成随机数：{error}")))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
