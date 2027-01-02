// macOS e2e only. Never pass terminal output or login values to the milestone logger.
async function smokeMulti(label, a, b, _keyPath, stress) {
  const invoke = window.__TAURI_INTERNALS__.invoke;
  const log = (step) => invoke('plugin:event|emit', { event: 'smoke', payload: [label, step] });
  const $ = (s) => document.querySelector(s);
  const all = (s) => [...document.querySelectorAll(s)];
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  let stage = 'initializing';
  function check(ok, name) {
    if (!ok) { stage = name; throw Error(); }
  }
  async function wait(name, test, ms = 12000) {
    stage = name;
    const deadline = Date.now() + ms;
    do {
      const value = await test();
      if (value) return value;
      await sleep(60);
    } while (Date.now() < deadline);
    throw Error();
  }
  const milestone = (name, ms) => wait(name, () => window.milestones?.has(name), ms);
  const click = async (selector) => (await wait(selector, () => $(selector))).click();
  const state = (value) => wait(value, () => $('main.terminal')?.dataset.state === value);
  const active = () => $('main.terminal').dataset.activeTab;
  const panel = (id = active()) => $(`.terminal-panel[data-tab-id="${id}"]`);
  const area = (id) => panel(id).querySelector('textarea');
  const screen = (id) => [...panel(id).querySelectorAll('.xterm-rows > div')]
    .map(row => row.textContent.replaceAll('\u00a0', ' ').trimEnd()).join('\n');
  const contains = (marker) => wait('marker ' + marker, () => screen().includes(marker));
  const info = async () => {
    const snapshot = await invoke('terminal_info');
    return snapshot.tabs.find((t) => t.tabId === snapshot.activeTab);
  };
  const insert = (data, id) => area(id).dispatchEvent(new InputEvent('input', {
    data, inputType: 'insertText', bubbles: true, cancelable: true,
  }));
  function line(text) { insert(text + '\r'); }
  function key(name, code, mods = {}) {
    for (const type of ['keydown', 'keyup']) {
      const event = new KeyboardEvent(type, { key: name, cancelable: true, bubbles: true, ...mods });
      Object.defineProperty(event, 'keyCode', { value: code });
      area().dispatchEvent(event);
    }
  }
  async function deny(command, args) {
    stage = 'deny ' + command;
    try { await invoke(command, args); } catch { return; }
    throw Error();
  }
  function type(input, value) {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
  }
  async function trust(server) {
    const fp = await wait('fingerprint', () => $('dialog code'));
    check(fp.textContent === server.fingerprint, 'unexpected fingerprint');
    await click('dialog .primary');
  }
  async function select(id) {
    await click(`[role=tab][data-tab-id="${id}"]`);
    await wait('switch', () => active() === id);
  }
  async function add(name, shortcut = false) {
    const before = active();
    if (shortcut) key('t', 84, { metaKey: true });
    else await click('[aria-label="新建终端标签"]');
    await wait('choose host', () => $('.terminal-hosts button'));
    check($('.terminal-hosts button').textContent.includes('当前主机'), 'selection priority');
    if (shortcut) { await log('picker'); await sleep(150); }
    type($('dialog input[type=search]'), name);
    const button = await wait('host filter', () => all('.terminal-hosts button').length === 1 && $('.terminal-hosts button'));
    check(button.textContent.includes(name), 'host mismatch');
    button.click();
    await wait('new active tab', () => active() !== before && !$('.terminal-hosts'));
    return active();
  }
  const close = () => click('[aria-label="关闭终端"]');
  async function reconnect(previous) {
    const button = await wait('reconnect available', () => $('.reconnect'));
    button.click(); button.click(); button.click();
    await wait('fresh generation', async () => {
      const next = await info();
      return next.generation !== previous.generation && $('main.terminal').dataset.state === 'online';
    });
    const next = await info();
    check(next.tabId === previous.tabId && +next.generation === +previous.generation + 1, 'duplicate reconnect');
    const stale = { tabId: previous.tabId, generation: previous.generation };
    await deny('terminal_write', { ...stale, bytes: [13] });
    await deny('terminal_resize', { ...stale, cols: 99, rows: 40 });
    await deny('terminal_ack', { ...stale, throughSeq: 1 });
    await deny('terminal_close_tab', stale);
    await deny('terminal_disconnect', stale);
    await sleep(100);
    check(!screen().includes('BEFORE-LOSS'), 'stale output');
    return next;
  }
  try {
    if (label === 'main') {
      const addHost = (server, name) => invoke('save_ssh_host', { host: {
        name, username: 'tester', address: '127.0.0.1', auth: 'password', port: +server.port,
      } });
      const first = await addHost(a, '测试主机 A');
      await addHost(b, '测试主机 B');
      const open = () => invoke('open_terminal', { hostId: first.id, login: { value: a.ssh, remember: true } });
      await open();
      await milestone('three tabs online');
      await wait('three session links', () => all('.open-windows button').length === 3);
      const [, links] = await invoke('library');
      check(links.every(w => w.kind === 'terminal' && w.state === 'online') && new Set(links.map(w => w.tabId)).size === 3, 'library isolation');
      await open();
      await milestone('separate window ready');
      await wait('four session links', () => all('.open-windows button').length === 4);
      await log('sessions'); await sleep(160);
      await deny('focus_window', {label: 'terminal-4', tabId: 'tab-2'});
      await deny('focus_window', {label: 'terminal-1', tabId: 'tab-4'});
      await log('hide first window');
      await milestone('first window hidden');
      await click('.open-windows [data-tab-id="tab-2"]');
      await milestone('A07 restored B');
      await log('test cross-window cleanup');
      await milestone('A14 native destroy pending auth');
      await wait('one window remains', async () => (await invoke('library'))[1].length === 3);
      await log('second window removed');
      await milestone('A12 background and cycles verified', 125000);
      await wait('window released', async () => (await invoke('library'))[1].length === 0);
      for (const h of (await invoke('library'))[0]) await invoke('delete_host', { id: h.id });
      await log('done');
      return;
    }
    if (label === 'terminal-4') {
      await state('online');
      line("printf 'OTHER-%s\\n' WINDOW");
      await contains('OTHER-WINDOW');
      const target = {tabId:'tab-1', generation:'1'};
      await deny('terminal_write', { ...target, bytes: [13] });
      await deny('terminal_activate', { tabId: 'tab-2' });
      await deny('focus_window', {label: 'terminal-1', tabId: 'tab-2'});
      await deny('terminal_close_tab', target);
      await deny('terminal_disconnect', target);
      await log('separate window ready');
      await milestone('test cross-window cleanup');
      check(screen().includes('OTHER-WINDOW') && !screen().includes('FIRST-SHELL'), 'foreign output');
      await add('测试主机 B');
      await wait('no one-time login reuse', () => $('dialog input[aria-label="SSH 密码"]'));
      await log('A14 native destroy pending auth');
      await log('destroy-terminal');
      return;
    }
    check(label === 'terminal-1', 'unexpected window');
    await trust(a);
    await state('online');
    const A = active();
    const firstArea = area();
    const choices = await invoke('terminal_hosts');
    check(choices.length === 2 && choices.every(h => !('keyPath' in h || 'saved' in h || 'auth' in h)), 'host data scope');
    line("localtag=FIRST; printf '%s-SHELL\\n' $localtag");
    await contains('FIRST-SHELL');
    key('a', 65, {metaKey:true});
    const B = await add('测试主机 B', true);
    await trust(b);
    const input = await wait('B independent auth', () => $('dialog input[aria-label="SSH 密码"]'));
    type(input, b.ssh + '-invalid');
    if ($('dialog input[type=checkbox]').checked) await click('dialog input[type=checkbox]');
    await click('dialog .primary');
    const retry = await wait('B retry', () => {
      const next = $('dialog input[aria-label="SSH 密码"]');
      return next !== input && next;
    });
    check(!$('dialog input[type=checkbox]').checked && !retry.value, 'retry reset remember');
    type(retry, b.ssh);
    await click('dialog .primary');
    await state('online');
    check(!(await info()).remember, 'remember not scoped to tab');
    await log('A02 retry retained one-time login choice');
    line("localtag=SECOND; printf '%s-SHELL\\n' $localtag");
    await contains('SECOND-SHELL');
    check(!screen().includes('FIRST-SHELL') && firstArea.readOnly, 'background input enabled');
    const C = await add('测试主机 A');
    await state('online');
    line("printf 'C-%s\\n' ${localtag:-INDEPENDENT}");
    await contains('C-INDEPENDENT');
    check(!screen().includes('SECOND-SHELL'), 'mixed output');
    await select(A);
    check(firstArea === area() && screen().includes('FIRST-SHELL'), 'xterm remounted');
    key('c', 67, {metaKey:true});
    await sleep(160);
    const selection = await invoke('read_clipboard', { automatic:false, since:null });
    check(selection.text?.includes('FIRST-SHELL'), 'selection not preserved');
    await invoke('write_clipboard', {text:''});
    // Read literal PTY bytes, including both xterm markers, without executing the paste.
    line(String.raw`stty -echo -icanon; printf '\033[?2004hREADY-%s\n' PASTE; IFS= read -r -N 12300 -t 6 chunk; stty sane; printf -v expected '%012288d' 0; [[ $chunk == $'\e[200~'"$expected"$'\e[201~' ]] && printf 'PASTE-%s\n' COMPLETE; unset chunk expected`);
    await contains('READY-PASTE');
    const paste = new Event('paste', {bubbles:true, cancelable:true});
    Object.defineProperty(paste, 'clipboardData', {value: {getData: () => '0'.repeat(12288)}});
    area().dispatchEvent(paste);
    await click('dialog .primary');
    await select(B);
    await deny('terminal_write', {tabId:A, generation:'1', paste:'not-active'});
    await deny('terminal_write', {tabId:B, generation:'1', bytes:[1], paste:'mixed'});
    check(!screen().includes('00000000'), 'paste went to B');
    await select(A);
    await contains('PASTE-COMPLETE');
    check(!$('.toast'), 'paste interrupted by tab switch');
    await log('A06 complete bracketed paste across tab switch');
    await select(C);
    await log('tabs'); await sleep(150);
    await log('three tabs online');
    await milestone('hide first window');
    await log('hide-terminal');
    await wait('hide', () => window.testHidden);
    await log('first window hidden');
    await wait('library locate B', () => active() === B);
    await sleep(300);
    await log('verify-restored');
    await wait('native restore', () => window.testRestored);
    check(screen().includes('SECOND-SHELL'), 'wrong restored tab');
    await log('A07 restored B');
    await milestone('second window removed');
    const before = await info();
    line("printf 'BEFORE-%s\\n' LOSS");
    await contains('BEFORE-LOSS');
    await log('interrupt-fixture');
    await state('disconnected');
    check(area().readOnly && screen().includes('BEFORE-LOSS'), 'network read-only');
    insert('echo SHOULD-NOT-REPLAY\r');
    await wait('fixture B restored', () => window.fixtureRestarted);
    let current = await reconnect(before);
    line("printf 'AFTER-%s\\n' ${localtag:-RESET}");
    await contains('AFTER-RESET');
    check(!screen().includes('SHOULD-NOT-REPLAY'), 'replayed input');
    await click('.toolbar .danger');
    await state('stopped');
    check(area().readOnly && screen().includes('AFTER-RESET'), 'manual disconnect read-only');
    current = await reconnect(current);
    line("printf 'CLEAN-%s\\n' EXIT; exit 9");
    await state('exited');
    check($('[role=status]').textContent.includes('9') && area().readOnly, 'normal exit');
    await contains('CLEAN-EXIT');
    await reconnect(current);
    await log('A08 transport loss, manual stop, exit and rapid reconnect');
    await select(C);
    await log('close-menu-tab');
    await wait('closed same-host shell', () => !panel(C) && active() === B);
    await select(A);
    line("printf 'KEPT-%s\\n' $localtag");
    await contains('KEPT-FIRST');
    line("sleep .5; seq -f 'BG-%08g' 110000; for ((i=0;i<900;i++)); do printf 'LIVE-%d\\n' $i; sleep .1; done");
    await select(B);
    const start = Date.now();
    const passive = { tabId: A, generation: '1' };
    await deny('terminal_write', { ...passive, bytes: [13] });
    insert('echo BACKGROUND-INPUT\r', A);
    line("printf 'FOREGROUND-%s\\n' OK");
    await contains('FOREGROUND-OK');
    check(!screen().includes('BG-0000'), 'wrong output destination');
    const cycles = stress ? 20 : 2;
    for (let i = 0; i < cycles; i++) {
      const id = await add('测试主机 A');
      await state('online');
      await close();
      await wait('closed new tab', () => active() === B && !panel(id));
      check((await invoke('terminal_info')).tabs.length === 2, 'unreleased tab');
    }
    await log(`A12 ${cycles} tab cycles, other shell still live`);
    const until = start + (stress ? 62500 : 3300);
    while (Date.now() < until) {
      check(active() === B && firstArea.readOnly && document.activeElement !== firstArea, 'hidden pane received focus');
      await sleep(300);
    }
    await log(`A12 background elapsed ${Math.floor((Date.now() - start) / 1000)} seconds`);
    check(active() === B && firstArea.readOnly && screen().includes('FOREGROUND-OK'), 'background stole focus');
    line("printf 'STILL-%s\\n' RESPONSIVE");
    await contains('STILL-RESPONSIVE');
    await select(A);
    await wait('background progress', () => stress ? /LIVE-[3-8]\d\d/.test(screen()) : /LIVE-\d+/.test(screen()));
    key('c', 67, {ctrlKey:true});
    await sleep(250);
    line("printf 'SYNC-%s\\n' $localtag");
    await contains('SYNC-FIRST');
    check(!screen().includes('BACKGROUND-INPUT') && !screen().includes('STILL-RESPONSIVE'), 'mixed input');
    check(!$('.toast'), 'unexpected warning');
    await log('A07 independent same-host shells and background output');
    await close();
    await wait('last tab', () => active() === B && !panel(A));
    await log('A12 background and cycles verified');
    await close();
  } catch {
    await log('ERROR ' + stage + ' (' + ($('main.terminal')?.dataset.state || 'main') + ')');
  }
}
