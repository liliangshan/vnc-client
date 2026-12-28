async function smoke(label, fixture, second) {
  const invoke = window.__TAURI_INTERNALS__.invoke;
  const log = (payload) =>
    invoke('plugin:event|emit', { event: 'smoke', payload: [label, payload] });
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const query = (sel) => document.querySelector(sel);
  async function wait(sel, check = () => true) {
    for (let i = 0; i < 120; i++) {
      const node = query(sel);
      if (node && check(node)) return node;
      await sleep(100);
    }
    throw Error('timeout ' + sel + ' ' + document.body.innerText.slice(0, 450));
  }
  function type(input, value) {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
  }
  const click = async (sel) => (await wait(sel)).click();
  const milestone = (key) => wait('body', () => window.milestones?.has(key));
  const count = (n) =>
    wait('.library', () => document.querySelectorAll('.open-windows button').length === n);
  const online = async () => {
    await wait('.dot.online');
    await wait('.surface canvas', (el) => el.width > 500);
    if (query('.zonecode-poster')) throw Error('Poster still visible over desktop');
  };
  const checkPoster = async (parent) => {
    const poster = await wait(`${parent} .zonecode-poster`);
    const image = poster.querySelector('img');
    await image.decode();
    const source = new URL(image.src);
    if (
      poster.href !== 'https://code.hlwidc.com/' ||
      image.clientWidth === 0 ||
      image.naturalWidth !== 1600 ||
      image.naturalHeight !== 800 ||
      source.host !== location.host ||
      source.protocol !== location.protocol
    ) {
      throw Error('Unexpected ZoneCode poster or destination');
    }
  };
  const ssh = () => query('.editor input[name=sshPassword]');
  const desktop = () => query('.editor input[name=vncPassword]');
  async function add(server, name) {
    type(query('input[placeholder^="可选，默认"]'), name);
    type(query('input[placeholder="IP 地址或域名"]'), '127.0.0.1');
    type(query('input[placeholder="Linux 用户名"]'), 'tester');
    const ports = document.querySelectorAll('input[type=number]');
    if (ports[0].value !== '22' || ports[1].value !== '5901')
      throw Error('Unexpected new host SSH or VNC port');
    type(ports[0], server.port);
    if (ssh()?.type !== 'password' || desktop()?.type !== 'password')
      throw Error('Missing login inputs');
    type(ssh(), server.ssh);
    type(desktop(), server.vnc);
    await sleep(100);
    await click('.editor .primary');
  }
  async function trust(server) {
    const fp = await wait('dialog code');
    if (query('.zonecode-poster')) throw Error('Poster visible during authentication');
    if (fp.textContent !== server.fingerprint) throw Error('Unexpected local fixture fingerprint');
    await click('dialog .primary');
    await online();
  }
  try {
    if (label === 'main') {
      const repo = query('.sidebar footer a.repository');
      if (!repo || repo.href !== 'https://github.com/liliangshan/vnc-client')
        throw Error('Missing project repository link');
      await checkPoster('.sidebar');
      await log('home');
      await sleep(450);
      await add(fixture, '测试桌面 A');
      await count(1);
      await milestone('A connected');
      await click('button[aria-label="添加主机"]');
      await sleep(150);
      await add(second, '测试桌面 B');
      await count(2);
      await milestone('B connected');
      await log('both');
      await sleep(450);
      const [hosts, windows] = await invoke('library');
      if (hosts.length !== 2 || windows.length !== 2 || windows[0].label === windows[1].label)
        throw Error('Expected two distinct windows');
      for (const h of hosts)
        if (!h.saved.sshPassword || !h.saved.vncPassword)
          throw Error('Missing saved password flags');
      for (const f of [fixture, second])
        if (JSON.stringify(hosts).includes(f.ssh) || JSON.stringify(hosts).includes(f.vnc))
          throw Error('Unexpected password in host metadata');
      await click('.open-windows button');
      await milestone('only A reconnected');
      await count(1);
      await log('B closed');
      await wait('.open-windows button',()=>document.hasFocus());
      await click('.open-windows button');
      await log('A selected');
      await count(0);
      await click('.machine');
      await sleep(150);
      if (ssh().value || desktop().value) throw Error('Password unexpectedly filled back in');
      query('.machine').dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
      await count(1);
      await count(0);
      await milestone('saved login');
      await click('.editor .tip input:not([name])');
      await click('#save');
      await wait('#save', (n) => n.disabled && n.textContent === '已保存');
      await click('.editor input[name=remember]');
      type(desktop(), fixture.vnc);
      await click('.editor .primary');
      await count(1);
      await count(0);
      const once = (await invoke('library'))[0][0];
      if (once.saved.sshPassword || once.saved.vncPassword) throw Error('One-time input saved');
      if (!query('.editor input[name=remember]').checked)
        await click('.editor input[name=remember]');
      type(ssh(), fixture.ssh);
      type(desktop(), fixture.vnc);
      await click('#save');
      await wait('#save', (n) => n.disabled && n.textContent === '已保存');
      if (ssh().value || desktop().value) throw Error('Secret left in editor after save');
      await click('.editor .primary');
      await count(1);
      await count(0);
      for (let left = 1; left >= 0; left--) {
        await click('.editor .danger');
        await click('dialog .red');
        await wait('.library', () => document.querySelectorAll('button.machine').length === left);
      }
      await log('done');
      return;
    }
    if (label === 'desktop-2') {
      await trust(second);
      await sleep(350);
      await invoke('create_remote_dir', { parent: '/home/tester/桌面', name: '仅第二台' });
      await click('button[aria-pressed]');
      await wait('button[aria-label="下载 仅第二台"]');
      const firstCanvas = query('canvas');
      await log('B connected');
      await milestone('only A reconnected');
      if (!query('.dot.online') || query('canvas') !== firstCanvas || query('.job'))
        throw Error('B was interrupted or received a transfer from A');
      await log('independent session and transfers verified');
      await log('close_native');
      return;
    }
    if (label !== 'desktop-1') {
      if (label === 'desktop-4') {
        const prompt = await wait('dialog input[aria-label="SSH 密码"]');
        if (query('dialog input[type=checkbox]').checked) throw Error('Remember preference lost');
        type(prompt, fixture.ssh);
        await click('dialog .primary');
      }
      await online();
      await sleep(300);
      await log(
        label === 'desktop-3'
          ? 'saved login'
          : label === 'desktop-4'
            ? 'one-time login'
            : 'save first, connect later',
      );
      await click('.toolbar .danger');
      return;
    }
    await trust(fixture);
    await sleep(400);
    await log('A connected');
    await milestone('B connected');
    await wait('.dot.online', () => document.hasFocus());
    await log('drop');
    await wait('.job', (e) => e.innerText.includes('已完成'));
    await wait('button[aria-label="下载 资料"]');
    await log('directory uploaded');
    await log('desktop');
    await sleep(600);
    await click('button[aria-label="下载 资料"]');
    await wait('.jobs', (e) => e.innerText.split('已完成').length === 3);
    await log('directory downloaded');
    await log('drop');
    await click('dialog .primary');
    await wait('button[aria-label="下载 资料 (2)"]');
    await log('keep both');
    await log('drop');
    await click('dialog .danger');
    await wait('.jobs', (e) => e.innerText.split('已完成').length === 5);
    await log('overwrite confirmed');
    await log('drop_large');
    await click('button[title="取消传输"]');
    await wait('.job', (e) => e.innerText.includes('已取消'));
    await log('cancellation confirmed');
    await log('interrupt');
    await wait('.dot.busy');
    await checkPoster('.connection');
    await log('connecting');
    await online();
    await log('only A reconnected');
    await milestone('B closed');
    await click('button[aria-label="显示主机列表"]');
    await milestone('A selected');
    await wait('.dot.online', () => document.hasFocus());
    await log('returned to A');
    await click('button[aria-label="快捷键与剪贴板"]');
    await click('dialog input[type=checkbox]');
    await click('dialog .primary');
    await sleep(150);
    query('.surface canvas').focus();
    await log('clipboard focus '+document.hasFocus()+' '+document.activeElement.tagName);
    await wait('.surface canvas', (el) => document.hasFocus() && document.activeElement === el);
    await sleep(300);
    await invoke('write_clipboard', { text: '中文剪贴板测试' });
    await click('button[aria-label="粘贴 Mac 剪贴板文字"]');
    await sleep(500);
    await log('check_clipboard');
    let received = false;
    for (let i = 0; i < 35; i++) {
      await sleep(100);
      const clip = await invoke('read_clipboard', { automatic: false, since: null });
      if (clip.text === '远端复制测试') {
        received = true;
        break;
      }
    }
    if (!received)
      throw Error(
        'Linux to Mac clipboard not received; focus: ' +
          document.hasFocus() +
          ' ' +
          document.activeElement.tagName,
      );
    await log('Linux to Mac UTF-8 verified');
    const full = () => invoke('plugin:window|is_fullscreen', { label });
    for (const expected of [true, false]) {
      await click('button[aria-label="切换全屏"]');
      for (let t = 0; t < 25 && (await full()) !== expected; t++) await sleep(100);
      if ((await full()) !== expected) throw Error('fullscreen transition failed');
      await sleep(700);
    }
    await log('fullscreen on and off');
    await click('.toolbar .danger');
  } catch (e) {
    await log('ERROR ' + (e.message || String(e)));
  }
}
