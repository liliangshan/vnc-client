import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import '@xterm/xterm/css/xterm.css';
import { message } from '../lib/api';
import { SearchBar } from './SearchBar';
import { colors, type Appearance } from './Appearance';
import { openSession, type Info, type Screen, type Size, type Snapshot } from './session';
import { bindInput, type PastePrompt } from './input';

export interface Pane {
  copy: () => void;
  paste: () => void;
  disconnect: () => void;
  close: () => Promise<Snapshot>;
  generation: () => string;
  focus: () => void;
  find: () => void;
}
interface Props {
  host: Info;
  appearance: Appearance;
  active: boolean;
  controller: RefObject<Pane | null>;
  show: (screen: Screen) => void;
  setSize: (size: Size) => void;
  prompt: (paste?: PastePrompt) => void;
  warn: (message: string) => void;
  sendingPaste: (sending: boolean) => void;
}

export function TerminalPane({ host, appearance, active, controller, show, setSize, prompt, warn, sendingPaste }: Props) {
  const container = useRef<HTMLDivElement>(null);
  const refresh = useRef<() => void>(() => {});
  const [search, setSearch] = useState<Terminal>();
  const configure = useRef<() => void>(() => {});
  const settings = useRef(appearance);
  useLayoutEffect(() => {
    settings.current = appearance;
    if (!active) setSearch(undefined);
    else configure.current();
  }, [active, appearance]);
  useLayoutEffect(() => { refresh.current(); }, [active, search]);
  useEffect(() => {
    const node = container.current!;
    const term = new Terminal({
      cols: 80, rows: 24, scrollback: 5000, disableStdin: true,
      fontFamily: 'Menlo, Consolas, "PingFang SC", "Microsoft YaHei", monospace',
      fontSize: settings.current.fontSize, lineHeight: 1.2, cursorBlink: true, cursorInactiveStyle: 'outline',
      // The local search addon uses xterm's decoration API. No remote API is enabled.
      allowProposedApi: true, theme: colors[settings.current.theme],
      logLevel: 'off', linkHandler: { activate() {} },
    });
    // Never let a remote escape sequence use the local clipboard or create clickable links.
    const blocked = [52, 8].map((code) => term.parser.registerOscHandler(code, () => true));
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(node);
    let disposed = false;
    let timer = 0;
    let session: ReturnType<typeof openSession> | undefined;
    let input: ReturnType<typeof bindInput> | undefined;
    let last: Size | undefined;
    const measure = () => {
      if (disposed || !node.clientWidth || !node.clientHeight) return;
      const dims = fit.proposeDimensions();
      if (!dims || !Number.isFinite(dims.cols) || !Number.isFinite(dims.rows)) return;
      const cols = Math.min(1000, dims.cols);
      const rows = Math.min(500, dims.rows);
      if (last?.cols === cols && last.rows === rows) return;
      term.resize(cols, rows);
      last = { cols, rows };
      setSize(last);
      session?.resize(last);
    };
    const schedule = () => {
      clearTimeout(timer);
      timer = window.setTimeout(measure, 50);
    };
    configure.current = () => {
      term.options.theme = colors[settings.current.theme];
      if (term.options.fontSize !== settings.current.fontSize) {
        term.options.fontSize = settings.current.fontSize;
      }
      schedule();
    };
    const observer = new ResizeObserver(schedule);
    observer.observe(node);
    document.fonts.addEventListener('loadingdone', schedule);
    window.addEventListener('resize', schedule);
    let online = false;
    refresh.current = () => {
      if (disposed) return;
      const visible = node.getClientRects().length > 0;
      term.options.disableStdin = !online || !visible;
      if (!visible) {
        term.blur();
        return;
      }
      measure();
      term.refresh(0, term.rows - 1);
      if (online && !document.querySelector('dialog[open], .buffer-search')) input?.focus();
    };
    const status = (screen: Screen) => {
      if (disposed) return;
      online = screen.state === 'online';
      refresh.current();
      if (!online) prompt();
      show(screen);
    };
    void document.fonts.ready.then(() => {
      if (disposed) return;
      measure();
      session = openSession(host, last ?? { cols: 80, rows: 24 }, status,
        (bytes, consumed) => term.write(bytes, consumed), warn, sendingPaste);
      input = bindInput(node, term, session, prompt, warn);
      controller.current = {
        copy: input.copy, paste: input.paste,
        disconnect: session.disconnect, close: session.close,
        generation: session.generation, focus: input.focus,
        find() {
          if (!node.getClientRects().length) return;
          const field = node.parentElement?.querySelector<HTMLInputElement>('.buffer-search input');
          if (field) { field.focus(); field.select(); }
          else setSearch(term);
        },
      };
    }).catch((e) => status({ state: 'failed', text: message(e) }));
    return () => {
      disposed = true;
      refresh.current = () => {};
      configure.current = () => {};
      controller.current = null;
      observer.disconnect();
      clearTimeout(timer);
      document.fonts.removeEventListener('loadingdone', schedule);
      window.removeEventListener('resize', schedule);
      input?.dispose();
      session?.dispose();
      blocked.forEach((handler) => handler.dispose());
      term.dispose();
    };
  }, [host, controller, show, setSize, prompt, warn, sendingPaste]);
  return <div className="terminal-content">
    {active && search && <SearchBar term={search} close={() => setSearch(undefined)} />}
    <div ref={container} className="pty" data-drop="screen" aria-label="SSH 终端" />
  </div>;
}
