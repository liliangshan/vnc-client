import { Channel } from '@tauri-apps/api/core';
import { call, message, type Failure } from '../lib/api';
import { inputQueue } from './queue';
import type { Answer, Challenge } from '../lib/Authenticate';

export interface HostChoice {
  hostId: string;
  name: string;
  username: string;
  address: string;
  port: number;
}
export interface Info extends HostChoice {
  tabId: string;
  generation: string;
  remember: boolean;
}
export interface Snapshot {
  revision: number;
  activeTab: string;
  tabs: Info[];
}
export interface Size { cols: number; rows: number }
type Phase = 'connecting' | 'startingShell' | 'online';
type Event = { tabId: string; generation: string } & (
  | { kind: 'state'; state: Phase }
  | { kind: 'challenge'; challengeId: string; failure: Failure; remember: boolean }
  | { kind: 'warning'; message: string }
  | { kind: 'data'; seq: number; bytes: number[] }
  | { kind: 'end'; reason: 'failed' | 'disconnected' | 'stopped' | 'exited'; message: string; exitCode?: number }
);
export interface Screen {
  state: Phase | 'failed' | 'exited' | 'stopped' | 'disconnected' | 'challenge';
  text: string;
  challenge?: Challenge & { cancel: () => void };
}
const phase = { connecting: '正在连接 SSH…', startingShell: '正在启动 Shell…', online: '已连接' };

export function openSession(
  info: Info,
  size: Size,
  show: (screen: Screen) => void,
  output: (bytes: Uint8Array, consumed: () => void) => void,
  warn: (text: string) => void,
  sendingPaste: (sending: boolean) => void,
) {
  const tabId = info.tabId;
  let generation: string | undefined;
  let disposed = false;
  let online = false;
  let ended = false;
  let received = 0;
  let consumed = 0;
  let acked = 0;
  let acknowledging = false;
  let stopping = false;
  let lastSize = size;
  const pending: Event[] = [];
  const issue = (e: unknown) => { if (!disposed && !ended && !stopping) warn(message(e)); };
  const input = inputQueue(async (data) => {
    if (!online || disposed || ended) return;
    const payload = typeof data === 'string' ? { paste: data } : { bytes: Array.from(data) };
    await call('terminal_write', { tabId, generation, ...payload });
  }, (text) => { if (!disposed && !ended) warn(text); }, sendingPaste);
  // Terminal.write callbacks run in parse order. Coalesce callbacks into one cumulative
  // ACK, and keep at most one request in flight even while the PTY is flooding output.
  async function ack() {
    if (acknowledging || disposed || ended || stopping) return;
    acknowledging = true;
    try {
      while (!disposed && !ended && !stopping && consumed > acked) {
        const throughSeq = consumed;
        await call('terminal_ack', { tabId, generation, throughSeq });
        acked = throughSeq;
      }
    } catch (e) {
      issue(e);
      disconnect();
    } finally { acknowledging = false; }
  }
  function receive(event: Event) {
    if (disposed || ended || event.tabId !== tabId) return;
    if (!generation) {
      pending.push(event);
      return;
    }
    if (event.generation !== generation || (stopping && event.kind !== 'end')) return;
    switch (event.kind) {
      case 'state':
        online = event.state === 'online';
        show({ state: event.state, text: phase[event.state] });
        break;
      case 'data':
        if (event.seq !== ++received) {
          warn('终端输出序号异常，已停止会话');
          disconnect();
          return;
        }
        output(Uint8Array.from(event.bytes), () => {
          if (disposed || ended || stopping) return;
          if (event.seq !== consumed + 1) {
            warn('终端渲染顺序异常，已停止会话');
            disconnect();
            return;
          }
          consumed = event.seq;
          if (!acknowledging) queueMicrotask(ack);
        });
        break;
      case 'warning':
        warn(event.message);
        break;
      case 'challenge': {
        let answered = false;
        const { failure, challengeId } = event;
        function submit(input?: Answer) {
          if (answered || disposed || ended || stopping) return;
          answered = true;
          const answer = !input ? { kind: 'cancel' } : failure.hostKey
            ? { kind: 'trust', fingerprint: failure.hostKey.fingerprint }
            : { kind: 'secret', ...input };
          show({ state: 'connecting', text: '正在验证…' });
          void call('terminal_answer', { tabId, generation, challengeId, answer }).catch(issue);
        }
        show({ state: 'challenge', text: '等待验证', challenge: {
          failure, remember: event.remember, answer: submit, cancel: () => submit(),
        } });
        break;
      }
      case 'end':
        input.close();
        online = false;
        ended = true;
        show({ state: event.reason, text: event.message });
        break;
    }
  }
  function resize(next: Size) {
    lastSize = next;
    if (!generation || disposed || ended || stopping) return;
    void call('terminal_resize', { tabId, generation, ...next }).catch(issue);
  }
  function disconnect() {
    input.close();
    stopping = true;
    online = false;
    if (generation && !ended) void call('terminal_disconnect', { tabId, generation }).catch(issue);
  }
  const onEvent = new Channel<Event>(receive);
  const started = call<string>('terminal_connect', { tabId, generation: info.generation, ...size, onEvent })
    .then((id) => {
      generation = id;
      if (disposed) return disconnect();
      if (stopping) disconnect();
      pending.splice(0).forEach(receive);
      if (size !== lastSize) resize(lastSize);
    }).catch((e) => {
      ended = true;
      if (!disposed) show({ state: 'failed', text: message(e) });
    });
  return {
    resize,
    disconnect,
    write: input.write,
    paste: input.paste,
    generation: () => generation ?? info.generation,
    async close() {
      await started;
      return call<Snapshot>('terminal_close_tab', { tabId, generation: generation ?? info.generation });
    },
    dispose() {
      disposed = true;
      disconnect();
    },
  };
}
