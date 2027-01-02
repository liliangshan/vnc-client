import { lazy, Suspense, useEffect, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { isTauri } from '@tauri-apps/api/core';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { Library } from './hosts/Library';
import { call, message, type Host, type LoginInput, type WindowInfo } from './lib/api';
import { isWindows } from './lib/platform';
import './style.css';

if (isWindows) document.documentElement.classList.add('windows');

const Viewer = lazy(() => import('./viewer/Viewer').then(({ Viewer }) => ({ default: Viewer })));
const FileWindow = lazy(() => import('./files/FileWindow'));
const TerminalWindow = lazy(() => import('./terminal/TerminalWindow'));
const webview = isTauri() ? getCurrentWebview() : null;

function HostManager() {
  const [hosts, setHosts] = useState<Host[]>([]);
  const [windows, setWindows] = useState<WindowInfo[]>([]);
  const [selected, select] = useState<string | null>(null);
  const [error, fail] = useState('');
  const [ready, setReady] = useState(false);
  const request = useRef(0);
  async function refresh(id?: string, preserve = false) {
    const seq = ++request.current;
    const [next, open] = webview ? await call<[Host[], WindowInfo[]]>('library') : [[], []];
    if (seq !== request.current && preserve) return;
    setHosts(next);
    setWindows(open);
    if (!preserve) select(id ?? next[0]?.id ?? null);
    setReady(true);
    fail('');
  }
  useEffect(() => {
    const reload = () => void refresh(undefined, true).catch((e) => fail(message(e)));
    const unlisten = webview?.listen('library-changed', reload);
    void refresh().catch((e) => fail(message(e)));
    window.addEventListener('focus', reload);
    return () => {
      window.removeEventListener('focus', reload);
      void unlisten?.then((off) => off());
    };
  }, []);
  if (!ready && !error) return null;
  return (
    <>
      <Library
        hosts={hosts}
        notify={fail}
        windows={windows}
        selected={hosts.find((h) => h.id === selected) ?? null}
        select={(h) => select(h?.id ?? null)}
        refresh={refresh}
        start={async (host, login) => {
          try {
            await call('open_desktop', { hostId: host.id, login });
          } catch (e) {
            fail(message(e));
          }
        }}
      />
      {error && (
        <button className="toast" onClick={() => fail('')}>
          {error}
        </button>
      )}
    </>
  );
}

function Desktop() {
  const [host, setHost] = useState<Host>();
  const pending = useRef<LoginInput | undefined>(undefined);
  const [error, fail] = useState('');
  useEffect(() => {
    void call<{ host: Host; login: LoginInput | null }>('desktop_info')
      .then((info) => {
        pending.current = info.login ?? undefined;
        setHost(info.host);
      })
      .catch((e) => fail(message(e)));
  }, []);
  const close = () => void call('close_desktop').catch((e) => fail(message(e)));
  if (error)
    return (
      <div className="center">
        <p role="alert">{error}</p>
        <button onClick={close}>关闭窗口</button>
      </div>
    );
  return host ? <Viewer host={host} pending={pending} leave={close} /> : null;
}

createRoot(document.getElementById('root')!).render(
  <Suspense fallback={<div className="center">正在打开…</div>}>
    {webview?.label.startsWith('desktop-') ? <Desktop /> :
      webview?.label.startsWith('files-') ? <FileWindow /> :
      webview?.label.startsWith('terminal-') ? <TerminalWindow /> : <HostManager />}
  </Suspense>,
);
