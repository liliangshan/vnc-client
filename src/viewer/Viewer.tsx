import { useEffect, useRef, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import {
  call,
  type Host,
  type LoginInput,
  type ViewMode,
  labels,
  message,
  modes,
  title,
} from '../lib/api';
import { Icon, Modal } from '../lib/ui';
import { ZoneCodePoster } from '../lib/ZoneCodePoster';
import { credentialStore, isWindows, pasteLabel } from '../lib/platform';
import { FilePanel } from '../files/FilePanel';
import { openDesktop, type Challenge, type Screen } from './session';
import { bindInput } from './input';

function Authenticate({
  host,
  challenge,
  cancel,
}: {
  host: Host;
  challenge: Challenge;
  cancel: () => void;
}) {
  const { failure, answer } = challenge;
  const key = failure.hostKey;
  const label = failure.secret ? labels[failure.secret] : '确认主机身份';
  return (
    <Modal title={label} cancel={cancel}>
      <p className="mono">
        {host.username}@{host.address}:{host.port}
      </p>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const data = new FormData(e.currentTarget);
          answer({ value: String(data.get('secret') ?? ''), remember: data.has('remember') });
        }}
      >
        {key ? (
          <>
            <p>
              首次连接，请通过可信渠道核对服务器的 {key.algorithm} 指纹。确认后会保存在本机。
            </p>
            <code>{key.fingerprint}</code>
          </>
        ) : (
          <>
            <p>{failure.message}</p>
            <input
              className="wide"
              name="secret"
              type="password"
              autoComplete="off"
              required
              aria-label={label}
            />
            <label className="checkbox">
              <input type="checkbox" name="remember" defaultChecked={challenge.remember} /> 将
              {label}存入 {credentialStore}
            </label>
          </>
        )}
        <div className="actions">
          <button type="button" onClick={cancel}>
            取消
          </button>
          <button className="primary">{key ? '信任并继续' : '连接'}</button>
        </div>
      </form>
    </Modal>
  );
}

export function Viewer({
  host,
  pending,
  leave,
}: {
  host: Host;
  pending: React.RefObject<LoginInput | undefined>;
  leave: () => void;
}) {
  const surface = useRef<HTMLDivElement>(null);
  const session = useRef<ReturnType<typeof openDesktop> | null>(null);
  const input = useRef<ReturnType<typeof bindInput> | null>(null);
  const [screen, show] = useState<Screen>({ state: 'busy', text: '正在连接…' });
  const [connected, setConnected] = useState(false);
  const [panel, toggle] = useState(false);
  const [mode, view] = useState<ViewMode>(host.viewMode);
  const [sync, changeSync] = useState(false);
  const [warning, notify] = useState('');
  const [count, setCount] = useState(0);
  const [help, showHelp] = useState(false);
  const close = leave;
  const library = () =>
    void call('focus_window', { label: 'main' }).catch((e) => notify(message(e)));
  const { rfb } = screen;
  const connecting = screen.state === 'busy' && !screen.challenge;
  useEffect(() => {
    const desktop = openDesktop(
      host,
      surface.current!,
      show,
      () => setConnected(true),
      notify,
      pending.current,
    );
    pending.current = undefined;
    session.current = desktop;
    return desktop.close;
  }, [host, pending]);
  useEffect(() => {
    if (!rfb) return;
    const binding = bindInput(surface.current!, rfb, sync, notify);
    input.current = binding;
    return binding.cleanup;
  }, [rfb, sync]);
  useEffect(() => {
    if (rfb) {
      rfb.scaleViewport = mode !== 'actual';
      rfb.resizeSession = mode === 'resize';
    }
  }, [mode, rfb]);
  useEffect(() => {
    if (warning) {
      const timeout = setTimeout(() => notify(''), 6000);
      return () => clearTimeout(timeout);
    }
  }, [warning]);
  const full = async () => {
    try {
      const win = getCurrentWindow();
      await win.setFullscreen(!(await win.isFullscreen()));
    } catch (e) {
      notify(message(e));
    }
  };
  return (
    <main className="viewer">
      <header className="toolbar" data-tauri-drag-region>
        <button onClick={library} title={isWindows ? '显示主机列表' : '显示主机列表 (⌘L)'} aria-label="显示主机列表">
          <Icon name="left" size={15} /> 主机
        </button>
        <div
          className="session-title"
          data-tauri-drag-region
          title={`${host.username}@${host.address}:${host.port}`}
        >
          <i className={'dot ' + screen.state} />
          <b>
            {title(host)} · #{getCurrentWindow().label.slice('desktop-'.length)}
          </b>
        </div>
        <div className="grow" data-tauri-drag-region />
        <select
          aria-label="画面大小"
          value={mode}
          onChange={(e) => view(e.target.value as ViewMode)}
        >
          {Object.entries(modes).map(([k, v]) => (
            <option key={k} value={k}>
              {v}
            </option>
          ))}
        </select>
        <button
          disabled={!rfb}
          title="快捷键与剪贴板"
          aria-label="快捷键与剪贴板"
          onClick={() => showHelp(true)}
        >
          <Icon name="keyboard" size={20} />
        </button>
        <button
          title={pasteLabel}
          aria-label={pasteLabel}
          disabled={!rfb}
          onClick={() => input.current?.paste()}
        >
          <Icon name="copy" />
        </button>
        <button title="切换全屏" aria-label="切换全屏" onClick={full}>
          <Icon name="full" />
        </button>
        <button disabled={!connected} aria-pressed={panel} onClick={() => toggle((v) => !v)}>
          <Icon name="folder" />
          文件{count > 0 ? ` (${count})` : ''}
        </button>
        <button className="danger" onClick={close}>
          断开
        </button>
      </header>
      <div className="workspace">
        <div className="screen" data-drop="screen">
          <div className="surface" ref={surface} />
          {!rfb && (
            <div className="connection">
              {connecting ? (
                <ZoneCodePoster notify={notify} />
              ) : (
                <Icon name={screen.state === 'failed' ? 'warn' : 'monitor'} size={40} />
              )}
              <div className="connection-status" role="status">
                {connecting && (
                  <span className="connecting-indicator" aria-hidden="true" />
                )}
                {screen.text}
              </div>
              <div className="actions">
                <button onClick={close}>关闭窗口</button>
                {!screen.challenge && screen.state === 'failed' && (
                  <button className="primary" onClick={() => session.current?.retry()}>
                    重新连接
                  </button>
                )}
              </div>
            </div>
          )}
        </div>
        {connected && (
          <FilePanel visible={panel} toggle={toggle} count={setCount} notify={notify} />
        )}
      </div>
      {warning && (
        <button className="toast" onClick={() => notify('')}>
          {warning}
          <Icon name="close" />
        </button>
      )}
      {screen.challenge && <Authenticate host={host} challenge={screen.challenge} cancel={close} />}
      {help && (
        <Modal title="快捷键与剪贴板" cancel={() => showHelp(false)}>
          <p>
            {isWindows
              ? 'Ctrl+C / Ctrl+V 在远端复制、粘贴。Linux 终端请使用 Ctrl+Shift+C / Ctrl+Shift+V。'
              : '⌘ C / V / X / A / Z / S / F 对应远端 Ctrl 组合键。终端内复制、粘贴请加按 ⇧，避免中断进程。'}
          </p>
          <label className="checkbox">
            <input type="checkbox" checked={sync} onChange={(e) => changeSync(e.target.checked)} />{' '}
            此次会话双向同步文字
          </label>
          <p>
            仅在远程画面获得焦点时同步。请勿复制敏感内容。
            {isWindows
              ? '从本机切回桌面后，点击工具栏的“粘贴本机剪贴板文字”按钮发送文字。'
              : '若 Mac 未允许自动读取，仍可使用 ⌘ V 主动发送文字。'}
          </p>
          <div className="actions">
            <button
              onClick={() => {
                showHelp(false);
                rfb?.sendCtrlAltDel();
              }}
            >
              发送 Ctrl + Alt + Del
            </button>
            <button
              className="primary"
              onClick={() => {
                showHelp(false);
                requestAnimationFrame(() => rfb?.focus());
              }}
            >
              完成
            </button>
          </div>
        </Modal>
      )}
    </main>
  );
}
