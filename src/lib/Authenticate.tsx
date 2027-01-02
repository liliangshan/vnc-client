import { type Failure, type Host, labels } from './api';
import { credentialStore } from './platform';
import { Modal } from './ui';

export type Answer = { value: string; remember: boolean };
export type Challenge = { failure: Failure; remember: boolean; answer: (answer: Answer) => void };

export function Authenticate({
  host,
  challenge,
  cancel,
}: {
  host: Pick<Host, 'username' | 'address' | 'port'>;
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
