import { createRef, useCallback, useEffect, useRef, useState, type RefObject } from 'react';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { FilePanel } from '../files/FilePanel';
import { useFileDrops, type DropTarget } from '../files/drop';
import { Authenticate } from '../lib/Authenticate';
import { call, message, sessionStates } from '../lib/api';
import { isWindows } from '../lib/platform';
import { Icon, Modal } from '../lib/ui';
import { AppearanceTools, useAppearance, type Appearance } from './Appearance';
import { terminalShortcut } from './shortcuts';
import { TerminalPane, type Pane } from './TerminalPane';
import type { PastePrompt } from './input';
import type { HostChoice, Info, Screen, Size, Snapshot } from './session';
import './terminal.css';

type Tab = {
  host: Info;
  pane: RefObject<Pane | null>;
  drop: RefObject<DropTarget | null>;
  filesReady: boolean;
  panel: boolean;
  jobs: number;
  pending: boolean;
  screen: Screen;
  size: Size;
  warning: string;
  paste?: PastePrompt;
  sendingPaste?: boolean;
};
const name = (host: HostChoice) => host.name || host.address;
const ended = (screen: Screen) => ['exited', 'stopped', 'disconnected', 'failed'].includes(screen.state);
const newTab = (host: Info): Tab => ({
  drop: createRef<DropTarget>(), filesReady: false, panel: false, jobs: 0, pending: false,
  host, pane: createRef<Pane>(), screen: { state: 'connecting', text: '正在打开终端…' },
  size: { cols: 80, rows: 24 }, warning: '',
});

// Keep both the xterm instance and its callbacks stable across window snapshots.
function TabContent({ tab, active, appearance, patch, patchFiles }: {
  appearance: Appearance;
  tab: Tab;
  active: boolean;
  patch: (host: Info, update: Partial<Tab>) => void;
  patchFiles: (drop: Tab['drop'], update: Partial<Tab>) => void;
}) {
  const { host, screen, paste, pane, drop } = tab;
  const show = useCallback((screen: Screen) => patch(host,
    screen.state === 'startingShell' || screen.state === 'online' ? { screen, filesReady: true } : { screen }
  ), [host, patch]);
  const count = useCallback((jobs: number) => patchFiles(drop, { jobs }), [drop, patchFiles]);
  const toggle = useCallback((panel: boolean) => patchFiles(drop, { panel }), [drop, patchFiles]);
  const awaiting = useCallback((pending: boolean) => patchFiles(drop, { pending }), [drop, patchFiles]);
  const setSize = useCallback((size: Size) => patch(host, { size }), [host, patch]);
  const prompt = useCallback((paste?: PastePrompt) => patch(host, { paste }), [host, patch]);
  const warn = useCallback((warning: string) => patch(host, { warning }), [host, patch]);
  const sendingPaste = useCallback((sendingPaste: boolean) => patch(host, { sendingPaste }), [host, patch]);
  return (
    <section className="terminal-panel" hidden={!active} data-tab-id={host.tabId}
      role="tabpanel" aria-label={name(host)} data-state={screen.state}>
      <TerminalPane appearance={appearance} key={host.generation} host={host} active={active} controller={pane}
        show={show} setSize={setSize} prompt={prompt} warn={warn} sendingPaste={sendingPaste} />
      {tab.filesReady && <FilePanel drop={drop} terminal={host} activeTab={active}
        visible={tab.panel} count={count} toggle={toggle} awaiting={awaiting} notify={warn} />}
      {active && screen.challenge && <Authenticate host={host} challenge={screen.challenge} cancel={screen.challenge.cancel} />}
      {active && paste && screen.state === 'online' && (
        <Modal title="确认粘贴到终端？" cancel={() => paste.finish(false)}>
          <p>这段文字包含换行、控制字符或超过 4 KiB，可能立即执行命令。请核对内容和目标主机。</p>
          <p className="mono">{host.username}@{host.address}:{host.port} · {paste.bytes} 字节</p>
          <pre className="paste-preview">{paste.preview}</pre>
          {paste.truncated && <p>仅显示前 2,048 个字符，确认后将粘贴全部内容。</p>}
          <div className="actions">
            <button type="button" onClick={() => paste.finish(false)}>取消</button>
            <button type="button" className="primary" onClick={() => paste.finish(true)}>确认粘贴</button>
          </div>
        </Modal>
      )}
    </section>
  );
}

export default function TerminalWindow() {
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [activeId, select] = useState('');
  const [choices, setChoices] = useState<HostChoice[]>();
  const [filter, setFilter] = useState('');
  const [error, fail] = useState('');
  const appearance = useAppearance(fail);
  const revision = useRef(-1);
  const busy = useRef(false);
  const active = tabs.find((tab) => tab.host.tabId === activeId);
  const screen = active?.screen;
  useFileDrops(active?.drop);
  const issue = (e: unknown) => fail(message(e));
  const patch = useCallback((host: Info, update: Partial<Tab>) => {
    // Object identity is scoped to a single shell attempt, including callbacks
    // that were already queued when a tab was closed or reconnected.
    setTabs((list) => list.map((tab) => tab.host === host ? { ...tab, ...update } : tab));
  }, []);
  // File callbacks can outlive a Shell generation but never their owning tab.
  const patchFiles = useCallback((drop: Tab['drop'], update: Partial<Tab>) => {
    setTabs((list) => list.map((tab) => tab.drop === drop ? { ...tab, ...update } : tab));
  }, []);
  const apply = useCallback((snapshot: Snapshot) => {
    if (snapshot.revision <= revision.current) return;
    revision.current = snapshot.revision;
    setTabs((list) => snapshot.tabs.map((host) =>
      list.find((tab) => tab.host.tabId === host.tabId) ?? newTab(host)));
    select(snapshot.activeTab);
    setChoices(undefined);
  }, []);
  useEffect(() => {
    const win = getCurrentWebview();
    let disposed = false;
    const refresh = () => void call<Snapshot>('terminal_info').then((snapshot) => {
      if (!disposed) apply(snapshot);
    }).catch(issue);
    // Events are notifications only: never use a webview-supplied tab or host snapshot.
    const listen = win.listen('terminal-activated', refresh);
    void listen.then(refresh).catch(issue);
    return () => {
      disposed = true;
      void listen.then((off) => off());
    };
  }, [apply]);
  useEffect(() => {
    document.querySelector('[role=tab][aria-selected=true]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }, [activeId]);

  const change = async (work: () => Promise<Snapshot>) => {
    if (busy.current) return;
    busy.current = true;
    try { apply(await work()); } catch (e) { issue(e); } finally { busy.current = false; }
  };
  const pick = async () => {
    if (document.querySelector('dialog[open]')) return;
    try {
      const hosts = await call<HostChoice[]>('terminal_hosts');
      setFilter('');
      setChoices(hosts.sort((a, b) => Number(b.hostId === active?.host.hostId) - Number(a.hostId === active?.host.hostId)));
    } catch (e) { issue(e); }
  };
  const activate = (tabId: string) => {
    if (activeId === tabId) active?.pane.current?.focus();
    else void call<Snapshot>('terminal_activate', { tabId }).then(apply).catch(issue);
  };
  const close = (tab: Tab) => {
    const current = tab.pane.current;
    void change(async () => {
      const snapshot = current ? await current.close() : await call<Snapshot>('terminal_close_tab', {
        tabId: tab.host.tabId, generation: tab.host.generation,
      });
      if (tab.pending && !snapshot.tabs.some((t) => t.tabId === tab.host.tabId)) {
        fail('原标签已关闭，尚未开始的文件操作已取消');
      }
      return snapshot;
    });
  };
  const reconnect = (tab: Tab) => {
    if (!ended(tab.screen) || busy.current) return;
    const generation = tab.pane.current?.generation() ?? tab.host.generation;
    // Replace just this controller. A second click using the previous host object is ignored.
    const next = newTab({ ...tab.host, generation });
    next.screen.text = '正在开启新的 Shell…';
    patch(tab.host, { host: next.host, pane: next.pane, screen: next.screen, warning: '', paste: undefined, sendingPaste: false });
  };
  const commands = { pick, closeActive: () => { if (active) close(active); },
    find: () => active?.pane.current?.find(), change: appearance.change };
  const actions = useRef(commands);
  actions.current = commands;
  useEffect(() => {
    const closeTab = () => {
      if (!document.querySelector('dialog[open]')) actions.current.closeActive();
    };
    window.addEventListener('terminal-close-active', closeTab);
    const key = (e: KeyboardEvent) => {
      if (e.isComposing || e.altKey || document.querySelector('dialog[open]')) return;
      const action = terminalShortcut(e, isWindows);
      if (!action) return;
      e.preventDefault();
      e.stopPropagation();
      if (e.repeat) return;
      if (action === 'new') void actions.current.pick();
      else if (action === 'close') closeTab();
      else if (action === 'find') actions.current.find();
      else actions.current.change({ kind: action });
    };
    window.addEventListener('keydown', key, true);
    return () => {
      window.removeEventListener('keydown', key, true);
      window.removeEventListener('terminal-close-active', closeTab);
    };
  }, []);
  const visible = choices?.filter((h) => [h.name, h.address, h.username].join(' ').toLowerCase().includes(filter.trim().toLowerCase()));
  return (
    <main className="terminal" data-theme={appearance.value.theme} data-state={screen?.state ?? 'opening'} data-active-tab={activeId}>
      <header className="toolbar" data-tauri-drag-region>
        <button onClick={() => void call('focus_window', { label: 'main' }).catch(issue)}>
          <Icon name="left" size={15} /> 主机
        </button>
        <div className="terminal-tabs" role="tablist" aria-label="终端会话">
          {tabs.map(({ host, screen, jobs, pending, sendingPaste }, i) => (
            <div key={host.tabId} className="terminal-tab" data-current={activeId === host.tabId}>
              <button role="tab" aria-selected={activeId === host.tabId} data-tab-id={host.tabId}
                title={`${host.username}@${host.address}:${host.port} · ${sessionStates[screen.state]}`}
                onClick={() => activate(host.tabId)}>
                <i className={'dot ' + screen.state} />
                <span>{name(host)}</span><small>{screen.state === 'challenge' ? '待验证' : i + 1}</small>
                {sendingPaste && <small role="status">正在粘贴…</small>}
                {jobs > 0 && <small title="未完成传输">↑↓ {jobs}</small>}
                {pending && <small title="文件操作待处理">待处理</small>}
              </button>
              <button aria-label={activeId === host.tabId ? '关闭终端' : `关闭标签 ${i + 1}`}
                onClick={() => close(tabs[i])}><Icon name="close" size={13} /></button>
            </div>
          ))}
        </div>
        <button aria-label="新建终端标签" title={isWindows ? 'Ctrl+Shift+T' : '⌘T'} onClick={pick}>
          <Icon name="add" />
        </button>
        <div className="grow" data-tauri-drag-region />
        <button aria-label="查找当前标签" title={isWindows ? '查找 (Ctrl+Shift+F)' : '查找 (⌘F)'}
          onClick={commands.find}><Icon name="search" size={16} /></button>
        <AppearanceTools {...appearance} />
        <button title={isWindows ? 'Ctrl+Shift+C' : '⌘C'} onClick={() => active?.pane.current?.copy()}>
          <Icon name="copy" size={15} /> 复制
        </button>
        <button title={isWindows ? 'Ctrl+Shift+V' : '⌘V'} disabled={screen?.state !== 'online'}
          onClick={() => active?.pane.current?.paste()}>粘贴</button>
        <button aria-label="远端文件" disabled={!active?.filesReady} aria-pressed={!!active?.panel}
          onClick={() => active && patchFiles(active.drop, { panel: !active.panel })}>
          <Icon name="folder" /> 文件{active?.jobs ? ` (${active.jobs})` : ''}
        </button>
        {active && (ended(active.screen)
          ? <button className="reconnect" onClick={() => reconnect(active)}>重新连接</button>
          : <button className="danger" onClick={() => active.pane.current?.disconnect()}>断开</button>)}
      </header>
      {tabs.map((tab) => <TabContent key={tab.host.tabId} tab={tab} appearance={appearance.value} active={tab === active} patch={patch} patchFiles={patchFiles} />)}
      {active && <footer className="terminal-status">
        <span role="status">{active.screen.text}</span>
        <span>{active.host.username}@{active.host.address}:{active.host.port}</span>
        <span className="grow" />
        <span>UTF-8</span><span className="pty-size">{active.size.cols} × {active.size.rows}</span>
      </footer>}
      {choices && <Modal title="新建终端标签" cancel={() => setChoices(undefined)}>
        <input className="wide" type="search" aria-label="搜索已保存主机" placeholder="搜索主机、地址或用户名"
          value={filter} onChange={(e) => setFilter(e.target.value)} />
        <div className="terminal-hosts">
          {visible?.map((host) => (
            <button key={host.hostId} data-host-id={host.hostId} className="plain"
              onClick={() => void change(() => call('terminal_new_tab', { hostId: host.hostId }))}>
              <Icon name="terminal" />
              <span><b>{name(host)}</b><small>{host.username}@{host.address}:{host.port}</small></span>
              {host.hostId === active?.host.hostId && <small>当前主机</small>}
            </button>
          ))}
          {!visible?.length && <p>没有匹配的已保存主机</p>}
        </div>
        <div className="actions"><button onClick={() => setChoices(undefined)}>取消</button></div>
      </Modal>}
      {(error || active?.warning) && <button className="toast" onClick={() => {
        fail('');
        if (active) patch(active.host, { warning: '' });
      }}>{error || active?.warning}<Icon name="close" /></button>}
    </main>
  );
}
