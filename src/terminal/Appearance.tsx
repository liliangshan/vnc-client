import { useCallback, useEffect, useRef, useState } from 'react';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { call, message } from '../lib/api';
import { isWindows } from '../lib/platform';

export type Appearance = { fontSize: number; theme: 'dark' | 'light' };
export type Change = { kind: 'larger' | 'smaller' | 'resetSize' } | { kind: 'theme'; value: Appearance['theme'] };
export const colors = {
  dark: { background: '#121822', foreground: '#e5ebf5', cursor: '#93c5fd', selectionBackground: '#335684' },
  light: { background: '#f8fafc', foreground: '#172337', cursor: '#124ca3', selectionBackground: '#bcd9ff',
    black: '#222831', red: '#b42130', green: '#126b35', yellow: '#855300', blue: '#184aaf', magenta: '#902985', cyan: '#006579', white: '#566176' },
};

export function useAppearance(fail: (message: string) => void) {
  const [value, set] = useState<Appearance>({ theme: 'dark', fontSize: 14 });
  const writes = useRef(Promise.resolve());
  useEffect(() => {
    let disposed = false;
    let version = 0;
    const read = async () => {
      const id = ++version;
      try {
        const result = await call<Appearance>('terminal_preferences');
        if (!disposed && id === version) set(result);
      } catch (e) { if (!disposed) fail(message(e)); }
    };
    const subscription = getCurrentWebview().listen('terminal-appearance-changed', read);
    void subscription.then(read).catch((e) => fail(message(e)));
    return () => { disposed = true; void subscription.then((off) => off()); };
  }, [fail]);
  const change = useCallback((change: Change) => {
    writes.current = writes.current.then(() => call<void>('change_terminal_preferences', { change }))
      .catch((e) => fail(message(e)));
  }, [fail]);
  return { value, change };
}

export function AppearanceTools({ value, change }: ReturnType<typeof useAppearance>) {
  const light = value.theme === 'light';
  return <div className="appearance" role="group" aria-label="终端外观">
    <button aria-label="减小字号" title={isWindows ? '减小字号' : '减小字号 (⌘−)'}
      disabled={value.fontSize <= 10} onClick={() => change({ kind: 'smaller' })}>−</button>
    <button aria-label="重置字号" title={isWindows ? '重置字号' : '重置字号 (⌘0)'}
      onClick={() => change({ kind: 'resetSize' })}>{value.fontSize}</button>
    <button aria-label="增大字号" title={isWindows ? '增大字号' : '增大字号 (⌘+)'}
      disabled={value.fontSize >= 28} onClick={() => change({ kind: 'larger' })}>+</button>
    <button className="theme" aria-label={light ? '切换到深色' : '切换到浅色'} title="切换终端主题"
      onClick={() => change({ kind: 'theme', value: light ? 'dark' : 'light' })}>
      <svg aria-hidden="true" width="16" height="16" viewBox="0 0 20 20" fill="none" stroke="currentColor" strokeWidth="1.6">
        <circle cx="10" cy="10" r="7.5" /><path fill="currentColor" d="M10 2.5a7.5 7.5 0 0 1 0 15z" />
      </svg>
    </button>
  </div>;
}
