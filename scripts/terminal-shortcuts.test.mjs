import assert from 'node:assert/strict';
import { test } from 'node:test';
import { terminalShortcut } from '../src/terminal/shortcuts.ts';

const mac = { metaKey: true };
const win = { ctrlKey: true, shiftKey: true };
const action = (key, modifiers, windows = false) => terminalShortcut({ key, ...modifiers }, windows);

test('macOS search and zoom do not duplicate native Cmd+W or consume control keys', () => {
  for (const [key, expected] of [['f','find'], ['t','new'], ['=','larger'], ['-','smaller'], ['0','resetSize']]) {
    assert.equal(action(key, mac), expected);
  }
  assert.equal(action('+', { ...mac, shiftKey: true }), 'larger');
  for (const key of ['c', 'v', 'w', 'q']) assert.equal(action(key, mac), undefined);
  assert.equal(action('f', { ctrlKey: true }), undefined);
});

test('Windows search requires Ctrl+Shift, ordinary Shell and IME input stay untouched', () => {
  for (const [key, expected] of [['F','find'], ['T','new'], ['W','close']]) {
    assert.equal(action(key, win, true), expected);
    assert.equal(action(key, {ctrlKey:true}, true), undefined);
    assert.equal(action(key, {...win, altKey:true}, true), undefined);
    assert.equal(action(key, {...win, isComposing:true}, true), undefined);
    assert.equal(action(key, {...mac, isComposing:true}), undefined);
  }
  for (const key of ['c','v','0','+','-']) assert.equal(action(key, win, true), undefined);
});
