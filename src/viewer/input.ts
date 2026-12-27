import type RFB from '@novnc/novnc';
import { call, message } from '../lib/api';
import { isWindows } from '../lib/platform';

interface Clipboard {
  text: string | null;
  count: number;
}
export function bindInput(
  element: HTMLElement,
  rfb: RFB,
  sync: boolean,
  notify: (s: string) => void,
) {
  let disposed = false,
    count: number | undefined,
    busy = false;
  const screenFocused = () => document.hasFocus() && element.contains(document.activeElement);
  const fail = (e: unknown) => {
    if (!disposed) notify(message(e));
  };
  async function read(automatic: boolean) {
    const clip = await call<Clipboard>('read_clipboard', {
      automatic,
      since: automatic ? count : null,
    });
    if (disposed || (automatic && !screenFocused())) return false;
    count = clip.count;
    if (!clip.text) return false;
    if (clip.text.length > 262144) {
      notify('剪贴板内容过长，请使用文件传输');
      return false;
    }
    rfb.clipboardPasteFrom(clip.text);
    return true;
  }
  async function poll() {
    if (busy || !screenFocused() || count === undefined) return;
    busy = true;
    try {
      await read(true);
    } catch (e) {
      fail(e);
    } finally {
      busy = false;
    }
  }
  const received = (e: Event) => {
    const text = (e as CustomEvent<Clipboard>).detail.text;
    if (!disposed && screenFocused() && text && text.length <= 262144) {
      void call<number>('write_clipboard', { text })
        .then((n) => (count = n))
        .catch(fail);
    }
  };
  const timer = sync ? window.setInterval(poll, 700) : undefined;
  // 切回该桌面时不自动转发其他窗口在后台复制的文字。主动粘贴仍可跨窗口使用。
  const resetCount = () => {
    count = undefined;
    void call<number>('clipboard_count')
      .then((n) => (count = n))
      .catch(fail);
  };
  if (sync) {
    resetCount();
    window.addEventListener('focus', resetCount);
    rfb.addEventListener('clipboard', received);
  }
  function chord(code: string, shift: boolean) {
    const sym = code.slice(-1).toLowerCase().charCodeAt(0);
    rfb.sendKey(0xffe3, 'ControlLeft', true);
    if (shift) rfb.sendKey(0xffe1, 'ShiftLeft', true);
    rfb.sendKey(sym, code);
    if (shift) rfb.sendKey(0xffe1, 'ShiftLeft', false);
    rfb.sendKey(0xffe3, 'ControlLeft', false);
  }
  async function paste(terminal: boolean) {
    try {
      if (!(await read(false))) {
        if (!disposed) notify('未读到文字，请检查剪贴板权限。');
        return;
      }
      // TigerVNC requests the clipboard data after the notify message.
      window.setTimeout(() => {
        if (!disposed && screenFocused()) chord('KeyV', terminal);
      }, 150);
    } catch (e) {
      fail(e);
    }
  }
  // Suppress the Meta modifier itself: noVNC would otherwise send an extra Alt.
  function key(e: KeyboardEvent) {
    // Windows 的 Ctrl、Win 和 AltGr 由 noVNC 原样处理。Ctrl+V 不隐式读取本机剪贴板。
    if (isWindows) return;
    if (e.key === 'Meta') {
      e.stopPropagation();
      return;
    }
    // Leave window-management shortcuts to the native Mac menu, not the remote desktop.
    if (e.metaKey && ['KeyL', 'KeyW', 'KeyQ', 'KeyM', 'KeyH'].includes(e.code)) {
      e.stopPropagation();
      return;
    }
    if (!e.metaKey || !/^Key[CVXAZSF]$/.test(e.code)) return;
    e.stopPropagation();
    e.preventDefault();
    if (e.type !== 'keydown' || e.repeat) return;
    if (e.code === 'KeyV') void paste(e.shiftKey);
    else chord(e.code, e.shiftKey);
  }
  element.addEventListener('keydown', key, true);
  element.addEventListener('keyup', key, true);
  return {
    paste: () => {
      rfb.focus();
      void paste(false);
    },
    cleanup: () => {
      disposed = true;
      window.clearInterval(timer);
      element.removeEventListener('keydown', key, true);
      element.removeEventListener('keyup', key, true);
      window.removeEventListener('focus', resetCount);
      rfb.removeEventListener('clipboard', received);
    },
  };
}
