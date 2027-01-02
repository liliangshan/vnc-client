// macOS e2e: A is used for interactive tabs, B is reserved for SFTP only.
async function smokeP1(label, a, b) {
  const invoke = window.__TAURI_INTERNALS__.invoke;
  const log = (step) => invoke('plugin:event|emit', { event: 'smoke', payload: [label, step] });
  const $ = (s) => document.querySelector(s);
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  let stage = 'start';
  function check(ok, what) { if (!ok) { stage = what; throw Error(); } }
  async function wait(what, test, ms = 13000) {
    stage = what;
    const until = Date.now() + ms;
    do {
      const value = await test();
      if (value) return value;
      await sleep(60);
    } while (Date.now() < until);
    throw Error();
  }
  const click = async (s) => (await wait(s, () => $(s))).click();
  const milestone = (s) => wait(s, () => window.milestones?.has(s), 35000);
  async function deny(cmd, args) {
    stage = 'deny ' + cmd;
    try { await invoke(cmd, args); } catch { return; }
    throw Error();
  }
  function type(input, value) {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
  }
  const key = (target, key, mods = {}) => target.dispatchEvent(new KeyboardEvent('keydown', {
    key, bubbles: true, cancelable: true, ...mods,
  }));
  async function trust(fixture) {
    const fp = await wait('fingerprint', () => $('dialog code'));
    check(fp.textContent === fixture.fingerprint, 'fingerprint mismatch');
    await click('dialog .primary');
  }
  const sessions = async () => (await invoke('library'))[1];
  const empty = () => wait('no registered sessions', async () => !(await sessions()).length);
  const pane = () => $('.terminal-panel:not([hidden])');
  const area = () => pane().querySelector('.pty textarea');
  const screen = () => [...pane().querySelectorAll('.xterm-rows > div')].map(row =>
    row.textContent.replaceAll('\u00a0', ' ')).join('\n');
  const line = (s) => area().dispatchEvent(new InputEvent('input', {data: s+'\r', inputType:'insertText', bubbles:true}));
  const online = () => wait('online', () => $('.terminal[data-state="online"]'));
  const size = () => $('.pty-size').textContent.split(' × ').map(Number);
  const zoom = () => Number($('[aria-label="重置字号"]').textContent);
  const search = () => $('.buffer-search input');
  const result = () => $('.buffer-search small')?.textContent;
  async function measure(marker) {
    await sleep(240);
    const [cols, rows] = size();
    const box = pane().querySelector('.pty');
    const canvas = pane().querySelector('.xterm-screen');
    const width = canvas.getBoundingClientRect().width;
    const height = canvas.getBoundingClientRect().height;
    check(width <= box.clientWidth && height <= box.clientHeight && cols > 2 && rows > 1, 'canvas outside viewport');
    line(`printf '${marker}:'; stty size`);
    await wait('remote dimensions', () => screen().includes(`${marker}:${rows} ${cols}`));
  }
  try {
    if (label === 'main') {
      await deny('terminal_preferences');
      await deny('files_info');
      type($('input[placeholder="IP 地址或域名"]'), '127.0.0.1');
      type($('input[placeholder="Linux 用户名"]'), 'tester');
      type($('input[type=number]'), b.port);
      type($('input[name=sshPassword]'), b.ssh);
      type($('input[name=vncPassword]'), 'discard-me');
      if ($('input[name=remember]').checked) await click('input[name=remember]');
      await click('#files');
      await click('dialog .primary');
      await milestone('P1 file challenge');
      const [host] = (await invoke('library'))[0];
      await click('.editor [role=switch]');
      await wait('desktop off', () => $('#terminal.primary') && !$('#desktop'));
      const blocked = async () => {
        await deny('save_ssh_host', {host: {id:host.id, port:22}});
        await deny('delete_host', {id:host.id});
      };
      await blocked();
      await log('P1 challenge locked');
      await milestone('P1 transfer active');
      const [link] = await sessions();
      check(link.kind === 'files' && link.tabId === null && link.state === 'online' && link.transfers === 1, 'file counters');
      await blocked();
      await deny('focus_window', {label:link.label, tabId:'tab-1'});
      await click('.open-windows [data-kind=files]');
      await log('P1 session located');
      await milestone('close 1 window 0 1 true');
      await empty();
      check(!Object.values((await invoke('library'))[0][0].saved).some(Boolean), 'one-time login saved');
      await click('#files');
      await milestone('P1 independent file auth');
      check((await invoke('library'))[0][0].vncEnabled === false, 'file entry lost desktop toggle');
      await empty();
      await invoke('delete_host', {id:host.id});
      const first = await invoke('save_ssh_host', {host:{name:'外观测试',address:'127.0.0.1',username:'tester',port:+a.port}});
      const open = () => invoke('open_terminal', {hostId:first.id,login:{value:a.ssh,remember:true}});
      await open();
      await milestone('P1 open second window');
      await open();
      await milestone('P1 preference sync complete');
      await empty();
      await invoke('delete_host', {id:first.id});
      await log('done');
      return;
    }
    if (label === 'files-1') {
      await wait('trust dialog', () => $('dialog code'));
      await log('P1 file challenge');
      await milestone('P1 challenge locked');
      await trust(b);
      const address = await wait('home', () => $('.address input')?.value === '/home/tester' && $('.address input'));
      const blocked = () => document.querySelectorAll('.file-actions button:disabled').length === 3;
      type(address, '/home/tester/missing-directory');
      await wait('block unconfirmed path', blocked);
      address.form.requestSubmit();
      await wait('failed path restored', () => $('.files [role=alert]') && address.value === '/home/tester' && blocked());
      await log('drop');
      await wait('blocked panel drop', () => $('.toast')?.textContent.includes('请先打开远端目录'));
      check(!$('.job'), 'queued to stale path');
      await click('.toast');
      await click('[title="刷新"]');
      await wait('confirmed after refresh', () => address.value === '/home/tester' && !blocked() && !$('.files [role=alert]'));
      await log('P1 unconfirmed and failed upload paths blocked');
      check(!$('.terminal,.xterm,.viewer,.surface,.zonecode-poster'), 'unexpected Shell or desktop');
      const info = await invoke('files_info');
      check(info.ready && !info.remember && !('login' in info || 'vncPort' in info || 'keyPath' in info), 'wrong file scope');
      await deny('terminal_info');
      await deny('terminal_preferences');
      await deny('change_terminal_preferences', {change:{kind:'larger'}});
      await deny('desktop_info');
      await deny('connection_password');
      await deny('read_clipboard', {automatic:false,since:null});
      await deny('remote_places', {tabId:'tab-1'});
      await deny('files_connect', {fingerprint:b.fingerprint});
      await log('drop');
      await wait('directory upload', () => $('.job[data-state=done]'));
      await click('[aria-label="下载 资料"]');
      await wait('directory download', () => document.querySelectorAll('.job[data-state=done]').length === 2);
      await log('file-only'); await sleep(200);
      await log('drop_large');
      await wait('transfer in progress', () => $('.job[data-state=running] progress')?.value > 0);
      await log('P1 transfer active');
      await milestone('P1 session located');
      await click('.toolbar .danger');
      await milestone('close 0 window 0 1 false');
      check($('.job[data-state=running]') && $('.file-window[data-state=online]'), 'canceled close interrupted transfer');
      await log('close_native');
      return;
    }
    if (label === 'files-2') {
      const input = await wait('no password reuse', () => $('dialog input[aria-label="SSH 密码"]'));
      if ($('dialog input[type=checkbox]').checked) await click('dialog input[type=checkbox]');
      type(input, b.ssh + '-invalid');
      await click('dialog .primary');
      await wait('file auth retry', () => $('dialog input[name=secret]') && !input.isConnected);
      check(!$('dialog input[type=checkbox]').checked, 'file retry reset remember');
      await log('P1 independent file auth');
      await click('dialog button[type=button]');
      return;
    }
    if (label === 'terminal-5') {
      await online();
      await wait('loaded preferences', () => zoom() === 16 && $('.terminal[data-theme=light]'));
      check(!search(), 'search leaked across windows');
      await click('[aria-label="切换到深色"]');
      await click('[aria-label="重置字号"]');
      await wait('reset', () => zoom() === 14 && $('.terminal[data-theme=dark]'));
      await log('P1 live theme and font synced');
      await click('[aria-label="关闭终端"]');
      return;
    }
    check(label === 'terminal-3', 'unexpected window');
    await trust(a);
    await online();
    await deny('files_info');
    await deny('change_terminal_preferences', {change:{kind:'theme',value:'light',query:'not allowed'}});
    const first = $('main').dataset.activeTab;
    await measure('BEGIN');
    const [wide] = size();
    await log(`P1 baseline ${wide} columns`);
    line("printf 'SEARCH-%s\\nSEARCH-%s\\n' LOCAL LOCAL; seq 1 85; printf '中文-%s\\n' 匹配");
    await wait('buffer populated', () => screen().includes('中文-匹配'));
    const initial = area();
    key(area(), 'f', {metaKey:true});
    await wait('search focused', () => search() && document.activeElement === search());
    type(search(),'SEARCH-LOCAL');
    await wait('two scrollback results', () => /[12]\/2/.test(result()));
    const position = result();
    key(search(),'Enter');
    await wait('next', () => result() !== position && /[12]\/2/.test(result()));
    key(search(),'Enter',{shiftKey:true});
    await wait('previous', () => result() === position);
    type(search(),'中文-匹配');
    await wait('Chinese match', () => result() === '1/1');
    type(search(),'LOCAL_NEVER_SENT');
    await wait('no result', () => result() === '无匹配');
    key(search(),'Enter'); key(search(),'Escape');
    await wait('focus restored', () => !search() && document.activeElement === area());
    key(area(), '+', {metaKey:true,shiftKey:true});
    await wait('larger', () => zoom() === 15 && size()[0] < wide);
    await log(`P1 enlarged ${size()[0]} columns`);
    key(area(), '-', {metaKey:true});
    await wait('smaller control', () => zoom() === 14);
    await sleep(300);
    await log(`P1 restored ${size()[0]} columns`);
    // DOM renderer rounds its canvas width before computing cell width. The
    // previous column count can affect floor(available / cell) by one column.
    check(Math.abs(size()[0] - wide) <= 1, 'smaller');
    await measure('RESTORED');
    await click('[aria-label="增大字号"]');
    await wait('toolbar zoom', () => zoom() === 15);
    key(area(), '0', {metaKey:true});
    await wait('reset size', () => zoom() === 14);
    await click('[aria-label="增大字号"]');
    await click('[aria-label="增大字号"]');
    await click('[aria-label="切换到浅色"]');
    await wait('light', () => zoom() === 16 && $('.terminal[data-theme=light]'));
    await measure('ZOOM');
    check(!screen().includes('LOCAL_NEVER_SENT') && area() === initial, 'search wrote to PTY or changed instance');
    await click('button[aria-label="查找当前标签"]');
    await wait('search reopened', () => search());
    type(search(),'SEARCH-LOCAL');
    await wait('results after resize', () => /[12]\/2/.test(result()));
    await log('search-p1'); await sleep(200);
    await click('[aria-label="新建终端标签"]');
    await click('.terminal-hosts button');
    await wait('second tab', () => $('main').dataset.activeTab !== first && !search());
    await online();
    await click('button[aria-label="查找当前标签"]');
    await wait('new blank search', () => search()?.value === '');
    type(search(),'SEARCH-LOCAL');
    await wait('tab isolation', () => result() === '无匹配');
    await click(`[role=tab][data-tab-id="${first}"]`);
    await wait('first tab retained', () => area() === initial && !search());
    await measure('BACK');
    await log('P1 open second window');
    await milestone('P1 live theme and font synced');
    await wait('remote preference change', () => zoom() === 14 && $('.terminal[data-theme=dark]') && Math.abs(size()[0] - wide) <= 1);
    await measure('SYNC');
    check((await invoke('terminal_info')).tabs.every(t => t.generation === '1'), 'appearance reconnected Shell');
    await click('[aria-label="切换到浅色"]');
    await click('[aria-label="增大字号"]');
    await wait('non-default saved', () => zoom() === 15 && $('.terminal[data-theme=light]'));
    await log('P1 preference sync complete');
    await log('close_native');
  } catch {
    if (label.startsWith('terminal-')) { await log('search-p1'); await sleep(200); }
    await log('ERROR P1 ' + stage);
  }
}
