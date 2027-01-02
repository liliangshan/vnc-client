import { useEffect, useRef, useState } from 'react';
import { Authenticate, type Answer, type Challenge } from '../lib/Authenticate';
import { call, changedHostKeyMessage, message, type Failure } from '../lib/api';
import { Icon } from '../lib/ui';
import { FilePanel } from './FilePanel';
import { useFileDrops, type DropTarget } from './drop';

type Info = { hostId: string; name: string; address: string; username: string; port: number; remember: boolean; ready: boolean };

export default function FileWindow() {
  const [host, setHost] = useState<Info>();
  const [challenge, ask] = useState<Challenge>();
  const [error, fail] = useState('');
  const [warning, notify] = useState('');
  const [jobs, count] = useState(0);
  const drop = useRef<DropTarget>(null);
  useFileDrops(drop);
  const busy = useRef(false);
  const close = () => void call('close_files').catch((e) => notify(message(e)));

  async function connect(info: Info, fingerprint?: string, login?: Answer) {
    if (busy.current) return;
    busy.current = true;
    if (login) {
      info = { ...info, remember: login.remember };
      setHost(info);
    }
    ask(undefined);
    fail('');
    try {
      const warning = await call<string | null>('files_connect', { fingerprint, login });
      setHost({ ...info, ready: true });
      if (warning) notify(warning);
    } catch (e) {
      const f = e as Failure;
      const key = f.kind === 'hostKeyUnknown' ? f.hostKey?.fingerprint : undefined;
      if (key || f.secret === 'sshPassword' || f.secret === 'passphrase') {
        ask({ failure: f, remember: info.remember,
          answer: (value) => void connect(info, key, key ? undefined : value) });
      } else fail(f.kind === 'hostKeyChanged' ? changedHostKeyMessage(f) : message(e));
    } finally { busy.current = false; }
  }
  useEffect(() => {
    let disposed = false;
    void call<Info>('files_info').then((info) => {
      if (disposed) return;
      setHost(info);
      if (!info.ready) void connect(info);
    }).catch((e) => fail(message(e)));
    return () => { disposed = true; };
  }, []);

  return <main className="file-window" data-state={host?.ready ? 'online' : error ? 'failed' : challenge ? 'challenge' : 'connecting'}>
    <header className="toolbar" data-tauri-drag-region>
      <button onClick={() => void call('focus_window', { label: 'main' }).catch((e) => notify(message(e)))}>
        <Icon name="left" size={15} /> 主机
      </button>
      <Icon name="folder" />
      <strong>{host?.name || host?.address || '文件'}</strong>
      {host && <small>{host.username}@{host.address}:{host.port}</small>}
      <div className="grow" data-tauri-drag-region />
      {!!jobs && <small>{jobs} 项传输中</small>}
      <button className="danger" onClick={close}>关闭窗口</button>
    </header>
    {host?.ready ? <FilePanel standalone drop={drop} visible toggle={close} count={count} notify={notify} /> :
      <section className="center">
        {error ? <>
          <p role="alert">{error}</p>
          {host && <button className="primary" onClick={() => void connect(host)}>重新连接</button>}
        </> : <p role="status">{challenge ? '等待 SSH 验证' : '正在连接 SFTP…'}</p>}
      </section>}
    {host && challenge && <Authenticate host={host} challenge={challenge} cancel={close} />}
    {warning && <button className="toast" onClick={() => notify('')}>{warning}<Icon name="close" /></button>}
  </main>;
}
