// Only embedded in macOS e2e builds. Never log credentials, paths, IPC errors or Shell contents.
async function smokeFiles(label, a, b) {
  const invoke = window.__TAURI_INTERNALS__.invoke;
  const log = (step) => invoke('plugin:event|emit', { event: 'smoke', payload: [label, step] });
  const $ = (s) => document.querySelector(s);
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  let stage = 'setup';
  const check = (ok, test) => { if (!ok) { stage = test; throw Error(); } };
  async function wait(test, ready, ms = 15000) {
    stage = test;
    const end = Date.now() + ms;
    while (Date.now() < end) {
      const result = await ready();
      if (result) return result;
      await sleep(50);
    }
    throw Error();
  }
  const milestone = (key, ms) => wait(key, () => window.milestones?.has(key), ms);
  const active = () => $('main.terminal').dataset.activeTab;
  const panel = (id = active()) => $(`.terminal-panel[data-tab-id="${id}"]`);
  const local = (selector, id) => panel(id)?.querySelector(selector);
  const click = async (s) => (await wait(s, () => $(s))).click();
  const hit = async (s) => (await wait(s, () => local(s))).click();
  const state = (value) => wait(value, () => $('main.terminal')?.dataset.state === value);
  const job = (id, n, state) => local(`.job[data-job-id="${n}"][data-state="${state}"]`, id);
  const running = (id, n) => wait('running with progress', () => job(id, n, 'running')?.querySelector('progress')?.value > 0);
  const home = '/home/tester';
  const folder = home + '/收件';
  const path = (target) => wait(target === home ? 'home ready' : 'upload folder ready', () =>
    local('.files:not([hidden]) .address input')?.value === target && !local('.file-actions button').disabled);
  const files = async () => {
    await click('button[aria-label="远端文件"]:not(:disabled)');
    await path(home);
  };
  const select = async (id) => {
    await click(`[role=tab][data-tab-id="${id}"]`);
    await wait('select', () => active() === id);
  };
  const addB = async () => {
    const prev = active();
    await click('[aria-label="新建终端标签"]');
    (await wait('picker', () => [...document.querySelectorAll('.terminal-hosts button')]
      .find((node) => node.textContent.includes('文件 B')))).click();
    await wait('switch to B', () => active() !== prev);
    return active();
  };
  async function trust(server) {
    const fp = await wait('fixture fingerprint', () => $('dialog code'));
    check(fp.textContent === server.fingerprint, 'wrong fingerprint');
    await click('dialog .primary');
  }
  async function deny(cmd, args) {
    stage = 'deny ' + cmd;
    try { await invoke(cmd, args); } catch { return; }
    throw Error();
  }
  async function measure(mark) {
    await sleep(200);
    const [cols, rows] = $('.pty-size').textContent.split(' × ').map(Number);
    check(cols > 2 && rows > 1, 'zero size');
    local('textarea').dispatchEvent(new InputEvent('input', {
      data: `printf '${mark}:'; stty size\r`, inputType: 'insertText', bubbles: true, cancelable: true,
    }));
    await wait('remote size ' + mark, () => [...panel().querySelectorAll('.xterm-rows > div')]
      .some((row) => row.textContent.replaceAll('\u00a0', ' ').includes(`${mark}:${rows} ${cols}`)));
    return cols;
  }
  try {
    if (label === 'main') {
      const add = (fixture, name) => invoke('save_ssh_host', {host: {
        name, username: 'tester', address: '127.0.0.1', port: Number(fixture.port), auth: 'password',
      }});
      const first = await add(a, '文件 A');
      await add(b, '文件 B');
      await invoke('save_host', { host: { ...first, uploadDir: '~/收件' }, secrets: {} });
      const open = () => invoke('open_terminal', {hostId: first.id, login: {value: a.ssh, remember: false}});
      await open();
      await milestone('A09 opposite restrictions verified', 45000);
      await open();
      await milestone('other window ready');
      await milestone('both queues active', 30000);
      const sessions = (await invoke('library'))[1];
      check(sessions.length === 3 && sessions.map(s => s.transfers).join() === '1,1,0', 'wrong library counters');
      await log('close_native');
      await log('main-hidden');
      await milestone('main-hidden');
      await log('library hidden');
      await milestone('close 4 window 1 1 true', 45000);
      await log('main-restored');
      await milestone('main-restored');
      await wait('empty registry', async () => !(await invoke('library'))[1].length);
      const [hosts] = await invoke('library');
      check(hosts.every(h => !Object.values(h.saved).some(Boolean)), 'one-time credential saved');
      await log('A11 main hidden and restored after last window');
      await open();
      return;
    }
    if (label === 'terminal-4') {
      await state('online');
      await deny('remote_places', {tabId: 'tab-1'});
      await deny('list_remote_dir', {tabId: 'tab-2', path: '~'});
      await deny('create_remote_dir', {tabId: 'tab-1', parent: home, name: 'wrong'});
      await deny('find_conflicts', {tabId: 'tab-1', direction: 'download', targetDir: '', sources: []});
      await log('other window ready');
      await milestone('close 2 app 3 2 false', 40000);
      await deny('cancel_transfer', {tabId: 'tab-2', id: 1});
      await click('.toolbar .danger');
      await state('stopped');
      await log('other window stopping');
      await click('[aria-label="关闭终端"]');
      return;
    }
    if (label === 'terminal-5') {
      await state('online');
      await files();
      await log('panel-large');
      await running(active(), 1);
      await log('try-quit');
      return;
    }
    check(label === 'terminal-1', 'unexpected window');
    await trust(a);
    await state('online');
    const A = active();
    await deny('remote_places');
    await deny('cancel_transfer', {id: 1});
    const wide = await measure('WIDE');
    await files();
    check(await measure('PANEL') < wide, 'panel did not narrow PTY');
    await hit('[title="关闭文件面板"]');
    check(await measure('RESTORE') === wide, 'width not restored');
    await files();
    const address = local('.address input');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(address, home + '/missing');
    address.dispatchEvent(new Event('input', {bubbles:true}));
    await wait('pending path blocks writes', () => panel().querySelectorAll('.file-actions button:disabled').length === 3);
    await log('panel-folder');
    await wait('unconfirmed path drop ignored', () => $('.toast')?.textContent.includes('请先打开远端目录'));
    await click('.toast');
    address.form.requestSubmit();
    await wait('failed path blocks writes', () => local('.files [role=alert]') && address.value === home &&
      panel().querySelectorAll('.file-actions button:disabled').length === 3);
    check(!local('.job'), 'upload to stale target');
    await hit('[title="刷新"]');
    await path(home);
    await log('A10 only confirmed directories allow panel writes');
    await invoke('create_remote_dir', {tabId: A, parent: home, name: '收件'});
    await log('A04 panel resize and remote PTY match');
    const B = await addB();
    await trust(b);
    const input = await wait('password B', () => $('dialog input[aria-label="SSH 密码"]'));
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,b.ssh);
    input.dispatchEvent(new Event('input',{bubbles:true}));
    if ($('dialog input[type=checkbox]').checked) await click('dialog input[type=checkbox]');
    await click('dialog .primary');
    await state('online');
    await click('[aria-label="远端文件"]');
    await wait('SFTP rejection', () => local('.files [role=alert]')?.textContent.includes('SFTP'));
    await measure('ALIVE');
    await state('online');
    await log('switch-subsystem');
    await wait('subsystem changed', () => window.fixtureChanged);
    await hit('[title="刷新"]');
    await path(home);
    const refused = await addB();
    const retry = await wait('new independent password', () => $('dialog input[aria-label="SSH 密码"]'));
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(retry,b.ssh);
    retry.dispatchEvent(new Event('input',{bubbles:true}));
    if ($('dialog input[type=checkbox]').checked) await click('dialog input[type=checkbox]');
    await click('dialog .primary');
    await state('failed');
    check($('[role=status]').textContent.includes('不允许交互式终端'), 'wrong PTY denial');
    await files();
    await click('[aria-label="关闭终端"]');
    await wait('failed tab released', () => !panel(refused) && active() === B);
    await log('A09 opposite restrictions verified');
    await milestone('other window ready');
    await select(A);
    await measure('RETURN');
    await log('panel-large');
    await running(A, 1);
    await select(B);
    await log('panel-large');
    await running(B, 1);
    await log('both queues active');
    await milestone('library hidden');
    await click('[aria-label="关闭终端"]');
    await milestone('close 0 tab 1 1 false');
    await log('close_native');
    await milestone('close 1 window 2 2 false');
    await log('try-quit');
    await milestone('close 2 app 3 2 false');
    await milestone('other window stopping');
    await select(A);
    const before = job(A, 1, 'running').querySelector('progress').value;
    await click('.toolbar .danger');
    await state('stopped');
    await wait('transfer continued without Shell', () => job(A,1,'running')?.querySelector('progress').value > before);
    await click('.reconnect');
    await state('online');
    await path(home);
    await hit('[title="取消传输"]');
    await wait('only A canceled', () => job(A,1,'canceled') && job(B,1,'running'));
    await log('A11 identical job IDs, cancel isolation and reconnect');
    await select(B);
    await hit('[title="取消传输"]');
    await wait('B canceled independently', () => job(B,1,'canceled'));
    await select(A);
    await log('drop');
    await wait('confirm A destination', () => local('.file-confirm')?.textContent.includes(folder) && local('.file-confirm').textContent.includes('文件 A'));
    await log('files'); await sleep(200);
    await select(B);
    check(!local('.file-confirm') && !local('[aria-label="下载 资料"]'), 'destination leaked to B');
    await select(A);
    await hit('.file-confirm .primary');
    await wait('A upload done', () => job(A,2,'done'));
    await hit('[title="默认上传目录"]');
    await path(folder);
    await hit('[aria-label="下载 资料"]');
    await wait('A downloaded', () => job(A,3,'done'));
    await log('panel-folder');
    await wait('A conflict', () => local('.file-confirm')?.textContent.includes('发现同名文件'));
    await log('conflict'); await sleep(200);
    await select(B);
    await hit('[title="刷新"]');
    await path(home);
    check(!local('.file-confirm') && !local('[aria-label="下载 资料"]'), 'conflict went to B');
    await select(A);
    await hit('[title="主目录"]');
    await path(home);
    check(local('.file-confirm').textContent.includes(folder), 'conflict target changed');
    await hit('.file-confirm .actions button:first-child');
    await wait('conflict canceled', () => !local('.file-confirm'));
    check(panel().querySelectorAll('.job').length === 3, 'canceled conflict queued');
    await log('A10 confirmed destination, round trip and conflict cancellation');
    await hit('[aria-label="下载 shared.bin"]');
    await running(A, 4);
    await select(B);
    await hit('[aria-label="下载 shared.bin"]');
    await wait('same destination rejected', () => job(B,2,'failed')?.textContent.includes('正在传输'));
    await select(A);
    await hit('[title="取消传输"]');
    await wait('download canceled', () => job(A,4,'canceled'));
    await log('A11 shared download reservation');
    await log('panel-large');
    await running(A, 5);
    await click('[aria-label="关闭终端"]');
    await milestone('close 3 tab 1 1 true');
    await wait('only B left', () => !panel(A) && active() === B);
    await deny('list_remote_dir', {tabId: A, path:'~'});
    await measure('SURVIVED');
    await log('panel-large');
    await running(B, 3);
    await log('close_native');
  } catch {
    if (label !== 'main') {
      if (local('.files [role=alert]')) stage += local('.files [role=alert]').textContent.includes('SFTP') ? ' (SFTP)' : ' (panel error)';
      await log('files'); await sleep(200);
    }
    await log('ERROR files: ' + stage);
  }
}
