import { useRef, useState } from 'react';
import { isTauri } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { homepage as repository } from '../../package.json';
import {
  call,
  labels,
  message,
  modes,
  sessionStates,
  title,
  type Host,
  type LoginInput,
  type Secret,
  type WindowInfo,
} from '../lib/api';
import { Icon, Modal } from '../lib/ui';
import { ZoneCodePoster } from '../lib/ZoneCodePoster';
import { credentialStore } from '../lib/platform';

const empty = (): Host => ({
  name: '',
  id: '',
  address: '',
  username: 'ubuntu',
  port: 22,
  auth: 'password',
  keyPath: '',
  vncEnabled: true,
  vncAddress: '127.0.0.1',
  vncPort: 5901,
  viewMode: 'fit',
  uploadDir: '',
  saved: { sshPassword: false, vncPassword: false, passphrase: false },
});
const auth = { password: '密码', key: '密钥文件', agent: 'SSH Agent' } as const;
interface Props {
  hosts: Host[];
  windows: WindowInfo[];
  selected: Host | null;
  select: (host: Host | null) => void;
  start: (host: Host, login?: LoginInput) => Promise<void>;
  refresh: (id?: string) => Promise<void>;
  notify: (message: string) => void;
}
export function Library(props: Props) {
  const { hosts, selected, select, start, windows } = props;
  const form = useRef<HTMLFormElement>(null);
  const connectHost = (h: Host) => {
    if (selected?.id === h.id && form.current) form.current.requestSubmit();
    else if (h.vncEnabled) void start(h);
    else void call('open_terminal', { hostId: h.id }).catch((e) => props.notify(message(e)));
  };
  const [query, search] = useState('');
  const visible = hosts.filter((h) =>
    [title(h), h.address, h.username].join(' ').toLowerCase().includes(query.toLowerCase().trim()),
  );
  const add = () => {
    search('');
    select(null);
  };
  return (
    <main className="library">
      <aside className="sidebar">
        <div className="drag" data-tauri-drag-region />
        <header>
          <strong>我的主机</strong>
          <button title="添加主机" aria-label="添加主机" className="plain" onClick={add}>
            <Icon name="add" />
          </button>
        </header>
        <label className="search">
          <Icon name="search" size={15} />
          <input
            type="search"
            placeholder="搜索主机"
            value={query}
            onChange={(e) => search(e.target.value)}
          />
        </label>
        <nav>
          {visible.map((h) => (
            <button
              key={h.id}
              className={'machine ' + (selected?.id === h.id ? 'selected' : '')}
              onClick={() => select(h)}
              onDoubleClick={() => connectHost(h)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  connectHost(h);
                }
              }}
            >
              <Icon name={h.vncEnabled ? 'monitor' : 'terminal'} size={22} />
              <span>
                <b>{title(h)}</b>
                <small>
                  {h.username}@{h.address}
                </small>
              </span>
            </button>
          ))}
          {!selected && !query && (
            <div className="machine selected">
              <Icon name="add" size={22} />
              <span>新主机</span>
            </div>
          )}
          {query && !visible.length && <p className="muted center">没有匹配的主机</p>}
        </nav>
        <ZoneCodePoster notify={props.notify} />
        {windows.length > 0 && (
          <section className="open-windows">
            <h3>已打开的会话 · {windows.length}</h3>
            {windows.map((w) => (
              <button
                type="button"
                className="plain"
                key={w.tabId ?? w.label}
                data-kind={w.kind} data-tab-id={w.tabId ?? undefined}
                title={`${w.kind === 'terminal' ? '终端' : w.kind === 'files' ? '文件' : '桌面'} · ${w.title}`}
                onClick={() => void call('focus_window', { label: w.label, tabId: w.tabId })
                  .catch((e) => props.notify(message(e)))}
              >
                <Icon name={w.kind === 'terminal' ? 'terminal' : w.kind === 'files' ? 'folder' : 'monitor'} size={16} />
                <span>{w.title}</span>
                {w.kind !== 'desktop' && <small>{sessionStates[w.state]}</small>}
                {w.transfers > 0 && <small title="未完成传输">↑↓ {w.transfers}</small>}
                <Icon name="arrow" size={14} />
              </button>
            ))}
          </section>
        )}
        <footer>
          <Icon name="shield" size={15} /> SSH 加密连接
          <a
            className="repository"
            href={repository}
            target="_blank"
            rel="noopener noreferrer"
            title={repository}
            aria-label="在浏览器中打开 GitHub 仓库"
            onClick={(event) => {
              if (!isTauri()) return;
              event.preventDefault();
              void call('open_repository').catch((error) => props.notify(message(error)));
            }}
          >
            GitHub <Icon name="external" size={13} />
          </a>
        </footer>
      </aside>
      <section className="details">
        <div className="drag" data-tauri-drag-region>
          VNC 客户端
        </div>
        <div className="scroll">
          <Editor form={form} key={selected?.id ?? 'new'} {...props} />
        </div>
      </section>
    </main>
  );
}

function Editor({
  hosts,
  selected,
  start,
  refresh,
  select,
  form,
}: Props & { form: React.RefObject<HTMLFormElement | null> }) {
  const [host, set] = useState(() => selected ?? empty());
  const [busy, wait] = useState(false);
  const [error, fail] = useState('');
  const [remove, confirm] = useState(false);
  const [discard, askDiscard] = useState<'terminal' | 'files'>();
  const [forget, clear] = useState(false);
  const [remember, setRemember] = useState(true);
  const [saved, mark] = useState(false);
  const update = (patch: Partial<Host>) => {
    mark(false);
    set((h) => ({ ...h, ...patch }));
  };
  const text = (key: 'name' | 'username' | 'address' | 'keyPath' | 'uploadDir') => ({
    value: host[key],
    onChange: (e: React.ChangeEvent<HTMLInputElement>) => update({ [key]: e.target.value }),
    autoComplete: 'off',
    spellCheck: false,
  });
  const port = (key: 'port' | 'vncPort') => (
    <input
      required
      type="number"
      min="1"
      max="65535"
      value={host[key] || ''}
      onChange={(e) => update({ [key]: Number(e.target.value) })}
    />
  );
  const hasSecret = selected && Object.values(selected.saved).some(Boolean);
  const changed = selected && (
    (['address', 'port', 'username', 'auth', 'keyPath'] as const).some((k) => host[k] !== selected[k]) ||
    (host.vncEnabled && host.vncPort !== selected.vncPort)
  );
  const password = (field: Secret) => {
    const stored = selected?.saved[field] && !changed && !forget;
    return (
      <label key={field}>
        {labels[field]}
        <input
          type="password"
          name={field}
          autoComplete="off"
          spellCheck={false}
          placeholder={
            stored
              ? '已保存，留空沿用原密码'
              : field === 'passphrase'
                ? '未加密的私钥可留空'
                : '可留空，连接时再输入'
          }
          onChange={() => mark(false)}
        />
      </label>
    );
  };
  const save = async (action: 'save' | 'desktop' | 'terminal' | 'files', editor: HTMLFormElement, discardDesktop = false) => {
    if (busy) return;
    // Read only the visible fields, before disabling the form. An empty field is not a deletion.
    const data = new FormData(editor);
    const values: LoginInput['values'] = {};
    for (const field of Object.keys(labels) as Secret[]) {
      const value = data.get(field);
      if (typeof value === 'string' && value.length > 0) values[field] = value;
    }
    const sshOnly = action === 'terminal' || action === 'files';
    if (sshOnly && forget) {
      fail('请先保存清除密码的操作，或取消勾选后再打开会话。');
      return;
    }
    const original = selected ?? empty();
    if (sshOnly && host.vncEnabled && !discardDesktop && (values.vncPassword ||
        (['vncPort', 'viewMode', 'uploadDir'] as const).some((key) => host[key] !== original[key]))) {
      askDiscard(action);
      return;
    }
    const persist = remember && !forget;
    wait(true);
    fail('');
    try {
      const secrets: Partial<Record<Secret, string>> =
        hasSecret && (forget || changed)
          ? { sshPassword: '', passphrase: '', vncPassword: '' }
          : {};
      // Only explicit Save writes without a login. Connect stores each password after authentication.
      if (action === 'save' && persist) Object.assign(secrets, values);
      const { id, name, address, port, username, auth, keyPath, vncEnabled } = host;
      const ssh = { id, name, address, port, username, auth, keyPath, vncEnabled };
      const next = sshOnly
        ? await call<Host>('save_ssh_host', { host: ssh })
        : await call<Host>('save_host', { host: vncEnabled ? host : { ...original, ...ssh }, secrets });
      await refresh(next.id);
      set(next);
      clear(false);
      mark(true);
      editor.querySelectorAll<HTMLInputElement>('input[type="password"]').forEach((input) => {
        input.value = '';
      });
      if (action === 'desktop') await start(next, { values, remember: persist });
      if (sshOnly) {
        const value = auth === 'key' ? values.passphrase : auth === 'password' ? values.sshPassword : undefined;
        await call(action === 'files' ? 'open_files' : 'open_terminal', { hostId: next.id, login: { value, remember: persist } });
      }
    } catch (e) {
      fail(message(e));
    } finally {
      wait(false);
    }
  };
  const del = async () => {
    wait(true);
    confirm(false);
    try {
      await call('delete_host', { id: host.id });
      await refresh();
    } catch (e) {
      fail(message(e));
    } finally {
      wait(false);
    }
  };
  const primary = host.vncEnabled ? 'desktop' : 'terminal';
  return (
    <form
      ref={form}
      className="editor"
      onSubmit={(e) => {
        e.preventDefault();
        const action = (e.nativeEvent as SubmitEvent).submitter?.id;
        void save(action === 'save' || action === 'terminal' || action === 'files' ? action : primary, e.currentTarget);
      }}
    >
      <div className="hero">
        <div className="app-icon">
          {host.vncEnabled ? <><Icon name="monitor" size={39} /><Icon name="up" size={16} /></> : <Icon name="terminal" size={38} />}
        </div>
        <div>
          <h1>{selected ? title(selected) : hosts.length ? '添加主机' : '连接远程主机'}</h1>
          <p>{selected
            ? `双击左侧主机，在新窗口打开${host.vncEnabled ? '远程桌面' : '终端'}`
            : host.vncEnabled ? '通过 SSH 打开终端、文件或远程桌面' : '通过 SSH 打开终端或传输文件'}</p>
        </div>
      </div>
      <fieldset disabled={busy}>
        <legend>SSH 连接</legend>
        <div className="group">
          <label>
            主机名称
            <input {...text('name')} placeholder="可选，默认使用主机地址" />
          </label>
          <div className="split">
            <label>
              主机地址
              <input {...text('address')} required placeholder="IP 地址或域名" />
            </label>
            <label>端口{port('port')}</label>
          </div>
          <label>
            用户名
            <input required {...text('username')} placeholder="Linux 用户名" />
          </label>
          <label>
            认证方式
            <select
              value={host.auth}
              onChange={(e) => update({ auth: e.target.value as Host['auth'] })}
            >
              {Object.entries(auth).map(([k, v]) => (
                <option value={k} key={k}>
                  {v}
                </option>
              ))}
            </select>
          </label>
          {host.auth === 'password' && password('sshPassword')}
          {host.auth === 'key' && (
            <div className="keyrow">
              <label>
                私钥
                <input required {...text('keyPath')} placeholder="选择私钥文件" />
              </label>
              <button
                type="button"
                onClick={async () => {
                  try {
                    const p = await open({ title: '选择 SSH 私钥' });
                    if (p) update({ keyPath: p });
                  } catch (e) {
                    fail(message(e));
                  }
                }}
              >
                选择…
              </button>
            </div>
          )}
          {host.auth === 'key' && password('passphrase')}
        </div>
      </fieldset>
      <fieldset disabled={busy || !host.vncEnabled}>
        <legend className="vnc-heading">
          <label>
            VNC 远程桌面
            <input
              type="checkbox"
              role="switch"
              aria-controls="vnc-settings"
              disabled={busy}
              checked={host.vncEnabled}
              onChange={(e) => {
                update({ vncEnabled: e.target.checked });
                fail('');
              }}
            />
          </label>
        </legend>
        <div className="group" id="vnc-settings" hidden={!host.vncEnabled}>
          <div className="split">
            <label>
              VNC 地址
              <input value="127.0.0.1" title="从 SSH 服务器本机访问 VNC 服务" readOnly />
            </label>
            <label>端口{port('vncPort')}</label>
          </div>
          {password('vncPassword')}
          <label>
            画面大小
            <select
              value={host.viewMode}
              onChange={(e) => update({ viewMode: e.target.value as Host['viewMode'] })}
            >
              {Object.entries(modes).map(([k, v]) => (
                <option key={k} value={k}>
                  {v}
                </option>
              ))}
            </select>
          </label>
          <label>
            上传目录
            <input {...text('uploadDir')} placeholder="默认上传到远端桌面" />
          </label>
        </div>
      </fieldset>
      <div className="tip">
        <Icon name="lock" size={15} />
        <label>
          <input
            type="checkbox"
            name="remember"
            checked={remember && !forget}
            disabled={busy || forget}
            onChange={(e) => {
              setRemember(e.target.checked);
              mark(false);
            }}
          />
          记住新输入的密码（{credentialStore}）
        </label>
        {hasSecret &&
          (changed ? (
            '连接信息已变更，保存后将清除原有密码。'
          ) : (
            <label>
              <input
                type="checkbox"
                checked={forget}
                onChange={(e) => {
                  clear(e.target.checked);
                  mark(false);
                }}
              />{' '}
              清除已保存的密码
            </label>
          ))}
      </div>
      {error && <div role="alert">{error}</div>}
      <div className="actions">
        {selected && (
          <button
            type="button"
            className="plain danger"
            title="删除主机"
            aria-label="删除主机"
            disabled={busy}
            onClick={() => confirm(true)}
          >
            <Icon name="trash" />
          </button>
        )}
        {!selected && hosts.length > 0 && (
          <button type="button" className="plain" disabled={busy} onClick={() => select(hosts[0])}>
            取消
          </button>
        )}
        <span className="grow" />
        <button id={primary} type="submit" className="primary" disabled={busy}>
          {host.vncEnabled
            ? (host.id ? '桌面连接' : '保存并连接桌面')
            : (host.id ? '终端' : '保存并打开终端')}
          <Icon name="arrow" size={15} />
        </button>
        <button id="save" type="submit" disabled={busy || saved}>
          {saved ? '已保存' : !remember || forget ? '仅保存配置' : '保存'}
        </button>
        <button id="files" type="submit" formNoValidate disabled={busy} title="只连接 SFTP，不启动 Shell">
          <Icon name="folder" size={15} /> 文件
        </button>
        {host.vncEnabled && (
          <button id="terminal" type="submit" formNoValidate disabled={busy}>
            {host.id ? '终端' : '保存并打开终端'}
          </button>
        )}
      </div>
      {discard && (
        <Modal title="桌面设置尚未保存" cancel={() => askDiscard(undefined)}>
          <p>{discard === 'files' ? '文件入口' : '终端'}会保存 SSH 配置和远程桌面开关。继续将放弃本次桌面参数修改和 VNC 密码输入，已保存的桌面参数不会更改。</p>
          <div className="actions">
            <button type="button" onClick={() => askDiscard(undefined)}>返回编辑</button>
            <button type="button" className="primary" onClick={() => {
              askDiscard(undefined);
              if (form.current) void save(discard, form.current, true);
            }}>放弃桌面修改并打开</button>
          </div>
        </Modal>
      )}
      {remove && (
        <Modal title="删除主机？" cancel={() => confirm(false)}>
          <p>将移除“{title(host)}”和保存的密码。不会删除远端文件。</p>
          <div className="actions">
            <button type="button" onClick={() => confirm(false)}>
              取消
            </button>
            <button type="button" className="red" onClick={del}>
              删除
            </button>
          </div>
        </Modal>
      )}
    </form>
  );
}
