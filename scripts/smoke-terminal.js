// Only included in the macOS e2e build. Emit fixed milestones, never terminal contents.
async function smokeTerminal(label, a, b, keyPath, stress) {
  const invoke = window.__TAURI_INTERNALS__.invoke;
  const log = (step) => invoke('plugin:event|emit', { event: 'smoke', payload: [label, step] });
  const $ = (sel) => document.querySelector(sel);
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  let stage = 'start';
  const check = (ok, what) => { if (!ok) { stage = what; throw Error(what); } };
  async function wait(what, test) {
    stage = what;
    const deadline = Date.now() + (what === 'A01 ordered data, resize and exit' ? 130000 : 15000);
    while (Date.now() < deadline) {
      const result = test();
      if (result) return result;
      await sleep(60);
    }
    throw Error('timeout');
  }
  const click = async (sel) => (await wait(sel, () => $(sel))).click();
  function type(el, value) {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, value);
    el.dispatchEvent(new Event('input', { bubbles: true }));
  }
  const state = (value) => wait(value, () => $('.terminal')?.dataset.state === value);
  const milestone = (s) => wait(s, () => window.milestones?.has(s));
  const closed = () => wait('all windows closed', () => !$('.open-windows button'));
  async function denied(cmd, args) {
    stage = 'reject ' + cmd;
    try { await invoke(cmd, args); } catch { return; }
    throw Error('unexpected success');
  }
  async function trust(fixture) {
    const code = await wait('fingerprint', () => $('dialog code'));
    check(code.textContent === fixture.fingerprint, 'fingerprint');
    await click('dialog .primary');
  }
  const close = () => click('[aria-label="关闭终端"]');
  try {
    if (label === 'main') {
      const host = () => invoke('library').then(([hosts]) => hosts[0]);
      const fields = document.querySelectorAll('input[type=number]');
      type($('input[placeholder="IP 地址或域名"]'), '127.0.0.1');
      type($('input[placeholder="Linux 用户名"]'), 'tester');
      type(fields[0], a.port);
      type(fields[1], '');
      type($('input[name=sshPassword]'), a.ssh);
      await click('#terminal');
      await click('dialog button[type=button]');
      check(fields[1].value === '' && $('input[name=sshPassword]').value === a.ssh, 'cancel preserved fields');
      await click('#terminal');
      await click('dialog .primary');
      await milestone('A03 canceled first fingerprint');
      await closed();
      const first = await host();
      check(first.vncPort === 5901 && !first.saved.sshPassword && !first.saved.vncPassword, 'default and flags');
      type($('input[name=sshPassword]'), a.ssh + '-invalid');
      await click('[role=switch]');
      await wait('SSH-only default', () => $('#terminal.primary') && !$('#desktop') && !$('#vnc-settings').getClientRects().length);
      $('.machine').dispatchEvent(new MouseEvent('dblclick', {bubbles:true}));
      await milestone('A02 rejected password');
      check(!(await host()).vncEnabled, 'terminal failed to persist desktop toggle');
      await denied('open_desktop', {hostId:first.id});
      await log('A01 disabled VNC double click opened only SSH');
      check(!(await host()).saved.sshPassword, 'invalid input saved');
      await log('correct password');
      await milestone('A01 PTY online');
      check((await host()).saved.sshPassword && !(await host()).saved.vncPassword, 'remember SSH only');
      await denied('save_ssh_host', { host: { id: first.id, port: 1 } });
      await denied('delete_host', { id: first.id });
      await denied('terminal_info');
      const open = (hostId, value) => invoke('open_terminal', { hostId, login: { value, remember: false } });
      await open(first.id);
      await milestone('A14 cross-window isolation');
      await log('check first PTY');
      await milestone('A01 ordered data, resize and exit');
      await closed();
      const add = (server, auth, name) => invoke('save_ssh_host', { host: {
        address: '127.0.0.1', port: Number(server.port), username: 'tester', name, auth,
        keyPath: auth === 'key' ? keyPath : '',
      } });
      const key = await add(a, 'key', 'key');
      await open(key.id);
      await milestone('A02 canceled secret challenge');
      await closed();
      await open(key.id);
      await milestone('A02 encrypted key');
      await closed();
      const agent = await add(a, 'agent', 'agent');
      await open(agent.id);
      await milestone('A02 isolated agent');
      await closed();
      const noPty = await add(b, 'password', 'no-pty');
      await open(noPty.id, b.ssh);
      await milestone('A09 PTY refused');
      await closed();
      if (stress) {
        for (let i = 0; i < 20; i++) {
          await open(first.id);
          await milestone(`cycle ${i + 1} online`);
          await closed();
          check((await invoke('library'))[1].length === 0, 'session not released');
        }
        await log('A12 twenty single-window cycles released');
      }
      const [hosts] = await invoke('library');
      check(hosts.slice(1).every(h => !Object.values(h.saved).some(Boolean)), 'one-time secret persisted');
      await log('rotate-fixture');
      await wait('key rotation', () => window.fixtureRotated);
      await open(first.id);
      await milestone('A03 changed key refused');
      await closed();
      for (const h of hosts) await invoke('delete_host', { id: h.id });
      await log('done');
      return;
    }
    if (label === 'terminal-1') {
      await wait('first key', () => $('dialog code')?.textContent === a.fingerprint);
      await click('dialog button[type=button]');
      await state('stopped');
      await log('A03 canceled first fingerprint');
      await close();
      return;
    }
    if (label === 'terminal-2') {
      await trust(a);
      const input = await wait('password challenge', () => $('dialog input[aria-label="SSH 密码"]'));
      check($('dialog').innerText.includes('不正确'), 'password not rejected');
      await log('A02 rejected password');
      await milestone('correct password');
      type(input, a.ssh);
      await click('dialog .primary');
      await state('online');
      check(!$('.viewer,.zonecode-poster') && $('.pty .xterm'), 'unexpected viewer');
      const [info] = (await invoke('terminal_info')).tabs;
      check(!JSON.stringify(info).includes(a.ssh) && !('keyPath' in info), 'leaked login');
      await log('A01 PTY online');
      await milestone('check first PTY');
      await log('testing IPC restrictions');
      const { tabId, generation } = info;
      const owner = { tabId, generation };
      await denied('terminal_write', { ...owner, generation: '0', bytes: [32] });
      await denied('terminal_disconnect', { ...owner, tabId: 'unknown' });
      await denied('terminal_resize', { ...owner, cols: 1, rows: 24 });
      await denied('terminal_resize', { ...owner, cols: 80, rows: 501 });
      await denied('terminal_answer', { ...owner, challengeId: '1', answer: { kind: 'cancel' } });
      await denied('connection_password');
      await denied('remote_places');
      await denied('list_remote_dir', { tabId: 'unknown', path: '~' });
      await denied('cancel_transfer', { id: 1 });
      await denied('library');
      await denied('terminal_ack', { ...owner, throughSeq: 999999999 });
      await denied('terminal_ack', { ...owner, generation: '0', throughSeq: 1 });
      const textarea = await wait('xterm textarea', () => $('.pty .xterm-helper-textarea'));
      const screen = () => Array.from(document.querySelectorAll('.pty .xterm-rows > div'),
        row => row.textContent.replaceAll('\u00a0', ' ').trimEnd()).join('\n');
      const contains = (what, text) => wait(what, () => screen().includes(text));
      const key = (name, code, mods = {}) => {
        for (const type of ['keydown', 'keyup']) {
          const event = new KeyboardEvent(type, { key: name, bubbles: true, cancelable: true, ...mods });
          Object.defineProperty(event, 'keyCode', { value: code });
          textarea.dispatchEvent(event);
        }
      };
      const enter = () => key('Enter', 13);
      const insert = (data) => textarea.dispatchEvent(new InputEvent('input', {
        data, inputType: 'insertText', bubbles: true, cancelable: true,
      }));
      const line = (command) => { insert(command); enter(); };
      const compose = async (data) => {
        textarea.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true }));
        textarea.value += data;
        textarea.dispatchEvent(new CompositionEvent('compositionupdate', { data, bubbles: true }));
        textarea.dispatchEvent(new CompositionEvent('compositionend', { data, bubbles: true }));
        await sleep(100);
      };
      const clip = (text) => invoke('write_clipboard', { text });
      const readClip = async () => (await invoke('read_clipboard', { automatic: false, since: null })).text;
      const nativePaste = (text) => {
        const e = new Event('paste', { bubbles: true, cancelable: true });
        Object.defineProperty(e, 'clipboardData', { value: { getData: () => text } });
        check(!textarea.dispatchEvent(e), 'native paste bypass');
      };
      const selectCopy = async () => {
        key('a', 65, { metaKey: true });
        key('c', 67, { metaKey: true });
        await sleep(150);
        return readClip();
      };
      const dimensions = () => $('.pty-size').textContent.split(' × ').map(Number);
      const verifySize = async (name) => {
        const [cols, rows] = dimensions();
        check(cols > 2 && rows > 1, 'invalid visible size');
        line(`printf '${name}:'; stty size`);
        await contains('PTY ' + name, `${name}:${rows} ${cols}`);
      };
      await log(document.hidden ? 'xterm hidden view test clock' : 'xterm foreground view');
      line('tty; printf "TWO-%s\\n" OK');
      await contains('TTY marker', 'TWO-OK');
      check(/\/dev\/pts\/\d+/.test(screen()), 'PTY not allocated');
      await log('terminal text rendered');
      await verifySize('INITIAL');
      for (const action of ['shrink-pty', 'restore-pty']) {
        const [cols, rows] = dimensions();
        await log(action);
        await wait('fit ' + action, () => dimensions()[0] !== cols && dimensions()[1] !== rows);
        await sleep(180);
        await verifySize(action);
      }
      await log('A04 native resize and remote size match');
      line("printf '\\344'; sleep .09; printf '\\270'; sleep .09; printf '\\255\\346\\226\\207\\033['; sleep .09; printf '32mOK\\033[0m\\n'");
      await contains('split bytes', '中文OK');
      check(!screen().includes('\ufffd'), 'invalid UTF-8');
      insert("printf 'INPUT-%s\\n' '");
      await compose('中文输入');
      line("'");
      await contains('IME composition', 'INPUT-中文输入');
      insert('echo ABx');
      key('Backspace', 8);
      key('ArrowLeft', 37);
      insert('C');
      enter();
      await contains('editing', '\nACB\n');
      await log('A05 split UTF-8, ANSI, composition and keys');
      await log('terminal');
      await sleep(200);
      const copied = await selectCopy();
      check(copied?.includes('INPUT-中文输入'), 'copy shortcut');
      await clip('paste-once');
      insert("printf 'SINGLE-%s\\n' '");
      key('v', 86, { metaKey: true });
      await sleep(200);
      line("'");
      await contains('single paste', '\nSINGLE-paste-once\n');
      nativePaste('echo UNEXPECTED\r');
      await click('dialog button[type=button]');
      nativePaste('a\x1bb');
      await wait('escaped preview', () => $('.paste-preview')?.textContent.includes('\\u001b'));
      await click('dialog button[type=button]');
      await clip('x'.repeat(4097));
      await click('button[title="⌘V"]');
      await click('dialog button[type=button]');
      line("printf 'CANCEL-%s\\n' OK");
      await contains('canceled paste', 'CANCEL-OK');
      check(!screen().includes('UNEXPECTED'), 'canceled paste transmitted');
      nativePaste("printf 'MULTI-%s\\n' FIRST\nprintf 'MULTI-%s\\n' SECOND\n");
      await click('dialog .primary');
      await sleep(150);
      check(!screen().includes('\nMULTI-FIRST\n'), 'early execution');
      enter();
      await contains('bracketed paste', 'MULTI-FIRST\nMULTI-SECOND');
      check(screen().split('MULTI-FIRST').length === 2, 'duplicated paste');
      await clip('local-sentinel');
      line("printf '\\033]52;c;cmVtb3Rl\\007\\033]52;c;?\\007\\033]8;;https://example.invalid/\\007LINK\\033]8;;\\007\\n'; printf 'OSC-%s\\n' OK");
      await contains('OSC guard', 'OSC-OK');
      check((await readClip()) === 'local-sentinel' && !$('.pty a'), 'remote clipboard or link');
      await log('A06 selection, single paste, preview, cancel, bracketed paste and OSC guard');
      line('vim -Nu NONE -i NONE -n -c "set showmode"');
      await contains('Vim screen', 'VIM - Vi IMproved');
      insert('i');
      await compose('全屏编辑');
      await contains('Vim input', '全屏编辑');
      await log('vim');
      await sleep(180);
      key('Escape', 27);
      line(':q!');
      await contains('Vim exit', 'OSC-OK');
      line('top -d 1');
      await contains('top screen', 'Tasks:');
      insert('q');
      await sleep(250);
      line("printf 'FULLSCREEN-%s\\n' OK");
      await contains('top exit', 'FULLSCREEN-OK');
      await log('A05 Vim and top entered and exited');
      line("seq -f 'BULK-%06g' 100000; printf 'BURST-%s\\n' OK");
      await contains('burst output', 'BURST-OK');
      const history = await selectCopy();
      const retained = history?.split('\n').filter(s => s.startsWith('BULK-')).length;
      check(retained >= 4990 && retained <= 5000 + dimensions()[1] && history.includes('BULK-100000'), 'scrollback cap');
      await clip('interrupt-sentinel');
      await log(`A12 burst over 1 MiB and bounded scrollback (${retained} data lines including viewport)`);
      line('for ((i=0;i<900;i++)); do printf "STREAM-%d\\n" "$i"; sleep .1; done');
      await contains('stream start', 'STREAM-0');
      if (stress) {
        const limit = Date.now() + 60000;
        while (Date.now() < limit) await sleep(500);
        check(/STREAM-[3-8]\d\d/.test(screen()), 'output stopped');
      } else await contains('stream active', 'STREAM-4');
      key('c', 67, { ctrlKey: true });
      await sleep(250);
      line("printf 'INTERRUPTED-%s\\n' OK");
      await contains('Ctrl+C', 'INTERRUPTED-OK');
      check(await readClip() === 'interrupt-sentinel', 'Ctrl+C copied');
      check(!$('.terminal .toast'), 'unexpected warning');
      await clip('');
      await log(stress ? 'A12 60 seconds of output interrupted' : 'A12 stream interrupted');
      insert('printf "FINAL-%s\\n" ');
      line('OK; exit 7');
      await state('exited');
      await contains('final output', 'FINAL-OK');
      check($('[role=status]').textContent.includes('7'), 'exit data');
      await denied('terminal_write', { ...owner, bytes: [32] });
      await log('A01 ordered data, resize and exit');
    } else if (label === 'terminal-3') {
      await state('online');
      const [{ generation }] = (await invoke('terminal_info')).tabs;
      await denied('terminal_write', { tabId: 'tab-2', generation, bytes: [32] });
      await denied('terminal_close_tab', { tabId: 'tab-2', generation });
      await denied('remote_places', { tabId: 'tab-2' });
      await denied('cancel_transfer', { tabId: 'tab-2', id: 1 });
      await click('.toolbar .danger');
      await state('stopped');
      await log('A14 cross-window isolation');
    } else if (label === 'terminal-4') {
      await wait('pending passphrase', () => $('dialog input[aria-label="密钥口令"]'));
      await click('dialog button[type=button]');
      await state('stopped');
      await log('A02 canceled secret challenge');
    } else if (label === 'terminal-5') {
      const input = await wait('passphrase', () => $('dialog input[aria-label="密钥口令"]'));
      check(!$('dialog input[type=checkbox]').checked, 'remember preference');
      type(input, a.ssh);
      await click('dialog .primary');
      await state('online');
      await log('A02 encrypted key');
    } else if (label === 'terminal-6') {
      await state('online');
      await log('A02 isolated agent');
    } else if (label === 'terminal-7') {
      await trust(b);
      await state('failed');
      check($('[role=status]').textContent.includes('不允许交互式终端'), 'wrong PTY failure');
      await log('A09 PTY refused');
    } else if (stress && /^terminal-(?:[89]|1[0-9]|2[0-7])$/.test(label)) {
      await state('online');
      await log(`cycle ${Number(label.split('-')[1]) - 7} online`);
    } else if (label === (stress ? 'terminal-28' : 'terminal-8')) {
      await state('failed');
      const error = $('[role=status]').textContent;
      check(error.includes('已拒绝连接') && error.includes(a.fingerprint) && !$('dialog'), 'wrong host key error');
      await log('A03 changed key refused');
    } else throw Error('unexpected window');
    await close();
  } catch (checkError) {
    // Never transmit error payloads, SSH inputs or terminal output to the smoke logger.
    const stateName = $('.terminal')?.dataset.state || 'main';
    await log('ERROR ' + stage + ' (' + stateName + (checkError instanceof Error && checkError.message !== 'timeout' ? ' check' : '') + ')');
  }
}
