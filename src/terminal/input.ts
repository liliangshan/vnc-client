import type { Terminal } from '@xterm/xterm';
import { call, message } from '../lib/api';
import { isWindows } from '../lib/platform';
import type { openSession } from './session';

export interface PastePrompt {
  preview: string;
  bytes: number;
  truncated: boolean;
  finish: (accept: boolean) => void;
}

const encoder = new TextEncoder();
const controls = /[\u0000-\u001f\u007f-\u009f\u2028\u2029\u202a-\u202e\u2066-\u2069]/gu;

// Never put raw escape/bidi controls in the confirmation dialog.
function preview(text: string) {
  return text.slice(0, 2048).replace(controls, (c) => {
    if (c === '\n') return '↵\n';
    if (c === '\r') return '␍';
    if (c === '\t') return '⇥';
    return `\\u${c.charCodeAt(0).toString(16).padStart(4, '0')}`;
  });
}

export function bindInput(
  parent: HTMLElement,
  term: Terminal,
  session: ReturnType<typeof openSession>,
  prompt: (p?: PastePrompt) => void,
  warn: (message: string) => void,
) {
  let disposed = false;
  let reading = false;
  let confirming = false;
  let pasting = false;
  const visible = () => !disposed && parent.getClientRects().length > 0;
  const available = () => visible() && !term.options.disableStdin && !confirming &&
    !document.querySelector('.buffer-search:focus-within');
  const focus = () => { if (visible() && !confirming) term.focus(); };
  const issue = (e: unknown) => { if (!disposed) warn(message(e)); };
  const data = term.onData((value) => {
    if (!available()) return;
    if (pasting) session.paste(value);
    else session.write(encoder.encode(value));
  });
  const binary = term.onBinary((value) => {
    if (available()) session.write(Uint8Array.from(value, (c) => c.charCodeAt(0)));
  });

  function copy() {
    if (!visible() || confirming) return;
    const text = term.getSelection();
    if (text) void call('write_clipboard', { text }).catch(issue);
    else warn('请先选择要复制的终端文字');
    focus();
  }
  function deliver(text: string) {
    if (!available()) return;
    // One paste() for the entire selection, even when IPC splits it into smaller writes.
    pasting = true;
    try { term.paste(text); } finally { pasting = false; }
    focus();
  }
  async function paste(nativeText?: string) {
    if (!available() || reading) return;
    reading = true;
    try {
      const text = nativeText ?? (await call<{ text: string | null }>('read_clipboard', {
        automatic: false, since: null,
      })).text;
      if (!available()) return;
      if (!text) return warn('剪贴板中没有可粘贴的文字');
      const bytes = new Blob([text]).size;
      if (bytes > 1024 * 1024) return warn('单次粘贴上限为 1 MiB，未发送任何内容。请分段粘贴或使用文件上传。');
      if (bytes <= 4096 && !text.match(controls)) return deliver(text);
      confirming = true;
      prompt({
        preview: preview(text), bytes, truncated: text.length > 2048,
        finish(accept) {
          if (!confirming || disposed) return;
          confirming = false;
          prompt();
          if (accept) deliver(text);
          focus();
        },
      });
    } catch (e) { issue(e); } finally { reading = false; }
  }

  // Capture on the parent before xterm's textarea and element handlers. The native
  // menu and context menu use ClipboardEvent; handled keydowns cancel the default.
  const onPaste = (event: ClipboardEvent) => {
    event.preventDefault();
    event.stopImmediatePropagation();
    void paste(event.clipboardData?.getData('text/plain'));
  };
  const onCopy = (event: ClipboardEvent) => {
    event.preventDefault();
    event.stopImmediatePropagation();
    copy();
  };
  const beforeInput = (event: InputEvent) => {
    if (event.inputType === 'insertFromPaste' || event.inputType === 'insertFromDrop') {
      event.preventDefault();
      event.stopImmediatePropagation();
    }
  };
  parent.addEventListener('paste', onPaste, true);
  parent.addEventListener('copy', onCopy, true);
  parent.addEventListener('beforeinput', beforeInput, true);
  term.attachCustomKeyEventHandler((event) => {
    if (event.type !== 'keydown' || event.isComposing) return true;
    const modifier = isWindows
      ? event.ctrlKey && event.shiftKey && !event.metaKey
      : event.metaKey && !event.ctrlKey && !event.shiftKey;
    if (!modifier || event.altKey) return true;
    const key = event.key.toLowerCase();
    if (key !== 'c' && key !== 'v') return true;
    event.preventDefault();
    event.stopPropagation();
    if (!event.repeat) {
      if (key === 'c') copy();
      else void paste();
    }
    return false;
  });
  return {
    copy, paste, focus,
    dispose() {
      disposed = true;
      data.dispose();
      binary.dispose();
      parent.removeEventListener('paste', onPaste, true);
      parent.removeEventListener('copy', onCopy, true);
      parent.removeEventListener('beforeinput', beforeInput, true);
    },
  };
}
