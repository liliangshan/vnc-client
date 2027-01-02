// macOS e2e only. Real wall-clock idle: no keystrokes, no SFTP, no periodic Shell commands.
async function idle(label, fixture, _second, _key, _stress, seconds) {
  const invoke = window.__TAURI_INTERNALS__.invoke;
  const log = (step) => invoke('plugin:event|emit', { event: 'smoke', payload: [label, step] });
  const $ = (s) => document.querySelector(s);
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  let stage = 'start';
  async function wait(name, test, limit = 15000) {
    stage = name;
    const until = Date.now() + limit;
    do {
      const value = await test();
      if (value) return value;
      await sleep(150);
    } while (Date.now() < until);
    throw Error();
  }
  try {
    if (label === 'main') {
      const host = await invoke('save_ssh_host', {host: {
        name: '空闲测试', address: '127.0.0.1', port: Number(fixture.port), username: 'tester', auth: 'password',
      }});
      await invoke('open_terminal', {hostId: host.id, login: {value: fixture.ssh, remember: false}});
      await wait('idle driver', () => window.milestones?.has('A08 recovered'), (seconds + 115) * 1000);
      await wait('sessions cleared', async () => !(await invoke('library'))[1].length);
      await invoke('delete_host', {id: host.id});
      await log('done');
      return;
    }
    const fp = await wait('fingerprint', () => $('dialog code'));
    if (fp.textContent !== fixture.fingerprint) throw Error();
    $('dialog .primary').click();
    const state = () => $('main.terminal').dataset.state;
    const info = async () => (await invoke('terminal_info')).tabs[0];
    const contains = (text) => [...document.querySelectorAll('.xterm-rows > div')].some(row => row.textContent.includes(text));
    const line = (s) => $('.pty textarea').dispatchEvent(new InputEvent('input', {
      data: s + '\r', inputType: 'insertText', bubbles: true, cancelable: true,
    }));
    await wait('login', () => state() === 'online');
    const first = await info();
    line("p0_idle_marker=canary_7; printf 'ready-%s\\n' $p0_idle_marker");
    await wait('first marker', () => contains('ready-canary_7'));
    await log('A08 idle started');
    const start = performance.now();
    let next = 300;
    while (performance.now() - start < seconds * 1000) {
      await sleep(1000);
      if (state() !== 'online') throw Error();
      if (performance.now() - start >= next * 1000) {
        await log(`A08 idle checkpoint ${next}s`);
        next += 300;
      }
    }
    stage = 'idle continuity';
    if ((await info()).generation !== first.generation) throw Error();
    line("printf 'resumed-%s\\n' $p0_idle_marker");
    await wait('same Shell', () => contains('resumed-canary_7'));
    await log(`A08 idle verified ${Math.floor((performance.now() - start) / 1000)}s`);
    await log('pause-fixture');
    await wait('fixture paused', () => window.fixturePaused);
    const lost = performance.now();
    await wait('keepalive expiry', () => state() === 'disconnected', 55000);
    const elapsed = Math.floor((performance.now() - lost) / 1000);
    if (elapsed < 15 || !$('.pty textarea').readOnly) throw Error();
    await log(`A08 no response detected ${elapsed}s`);
    line('echo stale_input_93');
    await log('resume-fixture');
    await wait('fixture resumed', () => window.fixtureResumed);
    if (state() !== 'disconnected') throw Error();
    $('.reconnect').click();
    await wait('manual reconnect', () => state() === 'online');
    const current = await info();
    if (current.tabId !== first.tabId || +current.generation !== +first.generation + 1) throw Error();
    line("printf 'new-%s\\n' ${p0_idle_marker:-fresh}");
    await wait('new Shell', () => contains('new-fresh'));
    if (contains('stale_input_93') || contains('resumed-canary_7')) throw Error();
    line('exit 0');
    await wait('clean exit', () => state() === 'exited');
    await log('A08 recovered');
    $('[aria-label="关闭终端"]').click();
  } catch {
    await log('ERROR idle: ' + stage);
  }
}
