import { useEffect, useImperativeHandle, useLayoutEffect, useRef, useState, type RefObject } from 'react';
import { Channel } from '@tauri-apps/api/core';
import type { DropTarget } from './drop';
import { open } from '@tauri-apps/plugin-dialog';
import {
  call,
  message,
  type Direction,
  type Listing,
  type Places,
  type Progress,
} from '../lib/api';
import { Icon, Modal } from '../lib/ui';
import { isWindows } from '../lib/platform';

interface Props {
  standalone?: boolean;
  drop: RefObject<DropTarget | null>;
  terminal?: { tabId: string; hostId: string; name: string; address: string; username: string; port: number };
  activeTab?: boolean;
  awaiting?: (pending: boolean) => void;
  visible: boolean;
  toggle: (open: boolean) => void;
  count: (current: number) => void;
  notify: (text: string) => void;
}
interface Conflict {
  source: string;
  name: string;
}
interface Batch {
  direction: Direction;
  sources: string[];
  targetDir: string;
  conflicts: Conflict[];
}
const status = {
  queued: '等待中',
  running: '传输中',
  done: '已完成',
  failed: '失败',
  canceled: '已取消',
};
const active = (p: Progress) => p.state === 'queued' || p.state === 'running';
const join = (dir: string, name: string) => dir.replace(/\/$/, '') + '/' + name;
function bytes(n: number) {
  const i = Math.min(4, Math.floor(Math.log2(Math.max(1, n)) / 10));
  return (n / 1024 ** i).toFixed(i ? 1 : 0) + ' ' + ['B', 'KB', 'MB', 'GB', 'TB'][i];
}

export function FilePanel({ drop, standalone = false, terminal, activeTab = true, visible, toggle, count, notify, awaiting }: Props) {
  // This component belongs to one immutable tab+host pair, not a Shell generation.
  const tabId = terminal?.tabId;
  const remote = <T,>(command: string, args: Record<string, unknown> = {}) =>
    call<T>(command, tabId ? { ...args, tabId } : args);
  const [listing, setListing] = useState<Listing>();
  const [path, edit] = useState('');
  const [error, fail] = useState('');
  const [busy, load] = useState(false);
  const [hidden, showHidden] = useState(false);
  const [create, creating] = useState('');
  const [drag, highlight] = useState('');
  const [batch, choose] = useState<Batch>();
  const [destination, confirm] = useState<{ sources: string[]; targetDir: string }>();
  const [tasks, report] = useState<Progress[]>([]);
  const dir = useRef('');
  const request = useRef(0);
  const pending = useRef(false);
  const setPending = (value: boolean) => {
    pending.current = value;
    awaiting?.(value);
  };
  const mounted = useRef(true);
  const places = useRef<Places | null>(null);
  const jobs = tasks.filter(active).length;
  // The address bar is editable. Only a matching, successfully loaded listing
  // can supply a new write target; dir.current is only for navigation/retry.
  const target = visible && !busy && listing?.path === path ? listing.path : undefined;
  const refreshAfterUpload = useRef<number | undefined>(undefined);
  useEffect(() => {
    if (jobs !== 0 || refreshAfterUpload.current === undefined) return;
    // A user navigation started after the upload must win over this deferred refresh.
    const unchanged = refreshAfterUpload.current === request.current;
    refreshAfterUpload.current = undefined;
    if (unchanged && visible && target) void browse(target);
  }, [jobs, tasks]);
  useEffect(() => count(jobs), [jobs, count]);
  useLayoutEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; request.current++; };
  }, []);
  const issue = (e: unknown) => {
    if (!mounted.current) return;
    if (!terminal) return notify(message(e));
    if (!standalone) toggle(true);
    fail(message(e));
  };
  async function location() {
    if (!places.current) places.current = await remote<Places>('remote_places');
    return places.current;
  }
  async function browse(to?: string | Promise<string>) {
    const key = ++request.current;
    load(true);
    fail('');
    try {
      const path = (await to) || dir.current || (terminal || standalone ? '~' : (await location()).uploadDir);
      if (key !== request.current) return;
      const next = await remote<Listing>('list_remote_dir', { path });
      if (key !== request.current) return;
      dir.current = next.path;
      setListing(next);
      edit(next.path);
    } catch (e) {
      if (key !== request.current) return;
      setListing(undefined);
      edit(dir.current);
      fail(message(e) + (dir.current ? '。已恢复上次路径，请刷新或重新打开目录。' : ''));
    } finally {
      if (key === request.current) load(false);
    }
  }
  // Before a reopened panel can receive edits or drops, mark its cached path busy.
  useLayoutEffect(() => {
    if (visible) void browse();
  }, [visible]);
  async function enqueue(data: Batch, policy: 'skip' | 'keepBoth' | 'overwrite' = 'skip') {
    choose(undefined);
    const conflicts = new Set(data.conflicts.map((c) => c.source));
    if (!standalone) toggle(true);
    try {
      for (const source of data.sources) {
        if (!mounted.current) break;
        const existing = conflicts.has(source);
        if (existing && policy === 'skip') continue;
        const job = {
          source,
          direction: data.direction,
          targetDir: data.targetDir,
          onConflict: existing ? policy : 'fail',
        };
        const channel = new Channel<Progress>((p) => {
          if (!mounted.current || p.tabId !== tabId) return;
          report((list) => [p, ...list.filter((it) => it.id !== p.id)].sort((a, b) => b.id - a.id));
          if (p.state === 'done' && p.direction === 'upload') refreshAfterUpload.current = request.current;
          if (p.error && !terminal) notify(p.error);
        });
        await remote('start_transfer', { job, onProgress: channel });
      }
    } catch (e) {
      issue(e);
    } finally {
      setPending(false);
    }
  }
  function reserve() {
    if (pending.current) {
      notify('请先处理上一批文件');
      return false;
    }
    setPending(true);
    return true;
  }
  async function check(direction: Direction, sources: string[], targetDir: string) {
    if (!mounted.current) return;
    confirm(undefined);
    try {
      const conflicts = await remote<Conflict[]>('find_conflicts', { direction, sources, targetDir });
      if (!mounted.current) return;
      const next = { direction, sources, targetDir, conflicts };
      if (conflicts.length) choose(next);
      else await enqueue(next);
    } catch (e) {
      setPending(false);
      issue(e);
    }
  }
  async function prepare(direction: Direction, sources: string[], destinationDir?: string) {
    if (!reserve()) return;
    if (terminal) toggle(true);
    try {
      const targetDir = destinationDir || (direction === 'upload'
        ? (await location()).uploadDir : await call<string>('downloads_dir'));
      if (!mounted.current) return;
      if (terminal && !destinationDir && direction === 'upload') confirm({ sources, targetDir });
      else await check(direction, sources, targetDir);
    } catch (e) {
      setPending(false);
      issue(e);
    }
  }
  useImperativeHandle(drop, () => ({
    highlight,
    upload(paths, zone) {
      if (zone === 'panel' && !target) {
        notify('请先打开远端目录');
        return;
      }
      void prepare('upload', paths, zone === 'panel' ? target : undefined);
    },
  }));
  async function pick(directory = false) {
    const targetDir = target;
    if (!targetDir || !reserve()) return;
    try {
      const paths = await open({
        multiple: true,
        directory,
        title: directory ? '上传文件夹' : '上传文件',
      });
      if (!mounted.current) return;
      if (paths?.length) await check('upload', paths, targetDir);
      else setPending(false);
    } catch (e) {
      setPending(false);
      issue(e);
    }
  }
  const entries = (listing?.entries ?? [])
    .filter((e) => hidden || !e.name.startsWith('.'))
    .sort(
      (a, b) =>
        Number(b.isDir) - Number(a.isDir) ||
        a.name.localeCompare(b.name, 'zh-CN', { numeric: true }),
    );
  const cancelBatch = () => {
    setPending(false);
    confirm(undefined);
    choose(undefined);
  };
  const blocked = !target;
  const conflict = batch && (
    <>
          <p>
            {batch.targetDir} 中已有“{batch.conflicts[0].name}”
            {batch.conflicts.length > 1 ? `等 ${batch.conflicts.length} 项` : ''}
            。选择覆盖会替换同名文件，合并同名文件夹。
          </p>
          <div className="actions">
            <button onClick={cancelBatch}>取消</button>
            <button onClick={() => void enqueue(batch)}>跳过</button>
            <button className="danger" onClick={() => void enqueue(batch, 'overwrite')}>
              覆盖
            </button>
            <button className="primary" onClick={() => void enqueue(batch, 'keepBoth')}>
              保留两份
            </button>
          </div>
    </>
  );
  return (
    <>
      {drag === 'screen' && (
        <div className="drop-banner">
          <Icon name="upload" />
          {terminal ? '松开后确认上传目标' : `上传到${places.current?.uploadDir || '默认上传目录'}`}
        </div>
      )}
      <aside
        className={'files ' + (drag === 'panel' ? 'highlight' : '')}
        hidden={!visible}
        data-drop="panel"
      >
        <header>
          <strong>远端文件{terminal ? ` · ${terminal.name || terminal.address}` : ''}</strong>
          <span className="grow" />
          <button className="plain" title="主目录" onClick={() => void browse('~')}>
            <Icon name="home" />
          </button>
          <button
            className="plain"
            title="默认上传目录"
            onClick={() => void browse(location().then((p) => p.uploadDir))}
          >
            <Icon name="monitor" />
          </button>
          <button className="plain" title="刷新" onClick={() => void browse()}>
            <Icon name="refresh" />
          </button>
          {!standalone && <button className="plain" title="关闭文件面板" onClick={() => toggle(false)}>
            <Icon name="close" />
          </button>}
        </header>
        {terminal && (destination || batch) && (
          <section className="file-confirm" role="dialog" aria-label={destination ? '确认上传目标' : '发现同名文件'}>
            <b>{destination ? '确认上传目标' : '发现同名文件'}</b>
            <p>{terminal.name} · {terminal.username}@{terminal.address}:{terminal.port}</p>
            {destination && <>
              <p>上传 {destination.sources.length} 项到 <bdi>{destination.targetDir}</bdi>，不会在终端执行。</p>
              <div className="actions">
                <button onClick={cancelBatch}>取消</button>
                <button className="primary" onClick={() => void check('upload', destination.sources, destination.targetDir)}>确认上传</button>
              </div>
            </>}
            {conflict}
          </section>
        )}
        <form
          className="address"
          onSubmit={(e) => {
            e.preventDefault();
            void browse(path);
          }}
        >
          <button
            type="button"
            title="上级目录"
            className="plain"
            disabled={blocked || listing?.path === '/'}
            onClick={() => void browse(join(dir.current, '..'))}
          >
            <Icon name="left" />
          </button>
          <input
            aria-label="远端路径"
            value={path}
            readOnly={busy}
            placeholder="输入路径并回车"
            onChange={(e) => edit(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Escape') edit(dir.current);
            }}
          />
        </form>
        <div className="file-actions">
          <button className="primary" disabled={blocked} onClick={() => void pick()}>
            <Icon name="upload" size={15} />
            上传文件
          </button>
          <button disabled={blocked} onClick={() => void pick(true)}>
            上传文件夹
          </button>
          <button disabled={blocked} title="新建文件夹" onClick={() => target && creating(target)}>
            <Icon name="newFolder" />
          </button>
        </div>
        {error && <div role="alert">{error}</div>}
        <div className="entries">
          {busy && <p className="muted center">正在读取目录…</p>}
          {!busy && listing && !target && <p className="muted center">按回车打开目录，或按 Esc 恢复路径</p>}
          {target &&
            entries.map((e) => {
              const path = join(target, e.name);
              const download = () => void prepare('download', [path]);
              return (
                <div className="entry" key={e.name}>
                  <button
                    className="plain entry-info"
                    title={
                      e.name +
                      (e.modified ? ' · ' + new Date(e.modified * 1000).toLocaleString() : '')
                    }
                    onClick={() => (e.isDir ? void browse(path) : download())}
                  >
                    <Icon name={e.isDir ? 'folder' : 'file'} size={18} />
                    <span>
                      {e.name}
                      {e.isLink ? ' ↗' : ''}
                    </span>
                    {!e.isDir && <small>{bytes(e.size)}</small>}
                  </button>
                  <button
                    className="plain"
                    title="保存到本机下载目录"
                    aria-label={'下载 ' + e.name}
                    onClick={download}
                  >
                    <Icon name="download" size={15} />
                  </button>
                </div>
              );
            })}
          {target && !entries.length && (
            <div className="empty">
              <Icon name="folder" size={32} />
              拖入文件即可上传到此目录
            </div>
          )}
        </div>
        <label className="checkbox">
          <input type="checkbox" checked={hidden} onChange={(e) => showHidden(e.target.checked)} />
          显示隐藏文件
        </label>
        {!!tasks.length && (
          <section className="jobs">
            <header>
              传输记录
              <span className="grow" />
              <button className="plain" onClick={() => report((t) => t.filter(active))}>
                清除已结束
              </button>
            </header>
            <div className="job-list">
              {tasks.map((p) => (
                <div key={p.id} className="job" data-job-id={p.id} data-state={p.state}>
                  <div>
                    <Icon name={p.direction} size={16} />
                    <b title={p.result ?? p.name}>{p.name}</b>
                    <small>{status[p.state]}</small>
                    {active(p) && (
                      <button
                        className="plain"
                        title="取消传输"
                        onClick={() => void remote('cancel_transfer', { id: p.id }).catch(issue)}
                      >
                        <Icon name="close" />
                      </button>
                    )}
                    {p.state === 'done' && p.direction === 'download' && (
                      <button
                        className="plain"
                        title={isWindows ? '在文件资源管理器中显示' : '在访达中显示'}
                        onClick={() => void call('reveal_file', { path: p.result }).catch(issue)}
                      >
                        <Icon name="folder" />
                      </button>
                    )}
                  </div>
                  {active(p) && (
                    <>
                      <progress max={p.totalBytes || 1} value={p.doneBytes} />
                      <small>
                        {bytes(p.doneBytes)} / {bytes(p.totalBytes)} · {p.doneFiles}/{p.totalFiles}{' '}
                        个文件
                      </small>
                    </>
                  )}
                  {p.error && <small className="danger">{p.error}</small>}
                </div>
              ))}
            </div>
          </section>
        )}
      </aside>
      {activeTab && create && (
        <Modal title="新建文件夹" cancel={() => creating('')}>
          <form
            onSubmit={async (e) => {
              e.preventDefault();
              const name = new FormData(e.currentTarget).get('name');
              creating('');
              try {
                await remote('create_remote_dir', { parent: create, name });
                await browse();
              } catch (err) {
                issue(err);
              }
            }}
          >
            <input className="wide" required name="name" placeholder="输入文件夹名称" />
            <div className="actions">
              <button type="button" onClick={() => creating('')}>
                取消
              </button>
              <button className="primary">创建</button>
            </div>
          </form>
        </Modal>
      )}
      {!terminal && batch && (
        <Modal title="发现同名文件" cancel={cancelBatch}>{conflict}</Modal>
      )}
    </>
  );
}
