import RFB from '@novnc/novnc';
import {
  call,
  message,
  changedHostKeyMessage,
  type Connection,
  type Failure,
  type Host,
  type LoginInput,
  type Secret,
} from '../lib/api';

import type { Answer, Challenge } from '../lib/Authenticate';

export type Screen = {
  state: 'busy' | 'online' | 'failed';
  text: string;
  challenge?: Challenge;
  rfb?: RFB;
};

// A desktop may reconnect several times without replacing its SFTP session.
export function openDesktop(
  host: Host,
  element: HTMLElement,
  show: (screen: Screen) => void,
  ready: () => void,
  warn: (text: string) => void,
  login?: LoginInput,
) {
  const remember = login?.remember ?? true;
  const choices: Record<Secret, boolean> = { sshPassword: remember, passphrase: remember, vncPassword: remember };
  const sshField =
    host.auth === 'password' ? 'sshPassword' : host.auth === 'key' ? 'passphrase' : null;
  let pendingVnc = login?.values.vncPassword;
  let established = false;
  let active: RFB | undefined;
  let generation = 0;
  let timer = 0;
  let retries = 0;
  let disposed = false;
  let badVnc = false;
  function reset() {
    generation++;
    window.clearTimeout(timer);
    const old = active;
    active = undefined;
    old?.disconnect();
    element.replaceChildren();
  }
  function stop(text: string) {
    reset();
    show({ state: 'failed', text });
  }
  function reconnect(text: string) {
    if (!established || retries >= 5) return stop(text);
    reset();
    const delay = Math.min(2 ** retries++, 15);
    show({ state: 'busy', text: `${text}，${delay} 秒后重连（${retries}/5）` });
    timer = window.setTimeout(() => void begin(), delay * 1000);
  }
  async function begin(secret?: Answer & { field: Secret }) {
    if (disposed) return;
    reset();
    const token = generation;
    const current = () => !disposed && token === generation;
    const status = (text: string) => show({ state: 'busy', text });
    const ask = (failure: Failure, submit: (a: Answer) => void) => {
      window.clearTimeout(timer);
      let answered = false;
      show({
        state: 'busy',
        text: '等待确认',
        challenge: {
          failure,
          remember: failure.secret ? choices[failure.secret] : remember,
          answer: (a) => {
            if (!current() || answered) return;
            answered = true;
            if (failure.secret) choices[failure.secret] = a.remember;
            status('正在验证…');
            submit(a);
          },
        },
      });
    };
    status('正在建立 SSH 连接…');
    let conn: Connection;
    try {
      conn = await call<Connection>('connect', { secret });
    } catch (err) {
      if (!current()) return;
      const f = err as Failure;
      if (f.kind === 'hostKeyUnknown' && f.hostKey) {
        return ask(f, async () => {
          try {
            await call('trust_host_key', { fingerprint: f.hostKey!.fingerprint });
            if (current()) void begin(secret);
          } catch (e) {
            if (current()) stop(message(e));
          }
        });
      }
      if (f.kind === 'hostKeyChanged') return stop(changedHostKeyMessage(f));
      if (f.secret) return ask(f, (a) => void begin({ ...a, field: f.secret! }));
      if (f.kind === 'network' && !secret) return reconnect(message(f));
      return stop(message(err));
    }
    if (!current()) return;
    if (conn.warning) warn(conn.warning);
    status('正在连接 VNC 桌面…');
    let rfb: RFB;
    let password: Answer | undefined;
    let connected = false;
    let networkLost = false;
    const deadline = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        if (current()) stop('VNC 握手超时，请核对端口与认证方式');
      }, 20000);
    };
    try {
      const socket = new WebSocket(conn.wsUrl);
      socket.addEventListener('close', (e) => {
        networkLost = e.code === 4001 || e.code === 1006;
      });
      rfb = new RFB(element, socket, { shared: true });
      active = rfb;
      rfb.background = '#141924';
      rfb.scaleViewport = true;
      deadline();
    } catch (e) {
      stop(message(e));
      return;
    }
    rfb.addEventListener('credentialsrequired', async (e) => {
      if (!current()) return;
      const { types } = (e as CustomEvent<{ types: string[] }>).detail;
      if (types.some((k) => k !== 'password'))
        return stop('此桌面需要额外认证，请使用兼容 VncAuth 的服务。');
      try {
        // Only offer the desktop password when noVNC actually asks for it, never to SSH.
        if (pendingVnc) {
          password = { value: pendingVnc, remember };
          pendingVnc = undefined;
          rfb.sendCredentials({ password: password.value });
          return;
        }
        const stored = badVnc ? null : await call<string | null>('connection_password');
        if (!current()) return;
        if (stored) return rfb.sendCredentials({ password: stored });
        ask(
          {
            kind: 'authFailed',
            secret: 'vncPassword',
            message: badVnc
              ? '上次 VNC 认证失败，请重新输入桌面密码。'
              : '请输入远程桌面的 VNC 密码。',
          },
          (a) => {
            password = a;
            deadline();
            rfb.sendCredentials({ password: a.value });
          },
        );
      } catch (err) {
        if (current()) stop(message(err));
      }
    });
    rfb.addEventListener('serververification', () => {
      if (current()) stop('此桌面需要额外的证书验证，未建立连接。');
    });
    rfb.addEventListener('securityfailure', () => {
      if (!current()) return;
      badVnc = true;
      stop('VNC 认证失败，请核对桌面密码和服务端认证方式。');
    });
    rfb.addEventListener('connect', () => {
      if (!current()) return;
      window.clearTimeout(timer);
      badVnc = false;
      pendingVnc = undefined;
      connected = true;
      retries = 0;
      if (password) {
        void call('save_connection_password', {
          password: password.value,
          remember: password.remember,
        }).catch((e) => {
          if (current()) warn(message(e));
        });
        password = undefined;
      }
      established = true;
      ready();
      show({ state: 'online', text: '已连接', rfb });
      rfb.focus();
    });
    rfb.addEventListener('disconnect', () => {
      if (!current()) return;
      if (connected || networkLost) reconnect('远程连接中断');
      else stop('未能建立 VNC 会话，请核对 VNC 端口和认证方式。');
    });
  }
  const sshValue = sshField && login?.values[sshField];
  void begin(sshField && sshValue ? { field: sshField, value: sshValue, remember } : undefined);
  return {
    retry: () => {
      retries = 0;
      void begin();
    },
    close: () => {
      disposed = true;
      reset();
    },
  };
}
