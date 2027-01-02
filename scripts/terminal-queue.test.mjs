// node --experimental-strip-types --test scripts/terminal-queue.test.mjs
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { setImmediate as tick } from 'node:timers/promises';
import { inputQueue } from '../src/terminal/queue.ts';

test('a slow writer cannot accept over 64 KiB, and recovers after drain', async () => {
  const gate = Promise.withResolvers();
  const received = [];
  const warnings = [];
  const queue = inputQueue(async (bytes) => {
    received.push(bytes);
    await gate.promise;
  }, (warning) => warnings.push(warning), assert.fail);
  const input = new Uint8Array(65536).fill(65);
  queue.write(input);
  queue.write(Uint8Array.of(66));
  assert.equal(warnings.length, 1);
  assert.equal(received.length, 1);
  gate.resolve();
  await tick();
  assert.equal(received.length, 16);
  assert.ok(received.every((bytes) => bytes.length === 4096));
  queue.write(Uint8Array.of(67));
  await tick();
  assert.deepEqual(received.at(-1), Uint8Array.of(67));
  queue.close();
});

test('one foreground check admits the entire bracketed paste even if the tab then changes', async () => {
  const received = [];
  const states = [];
  const warnings = [];
  const gate = Promise.withResolvers();
  let active = true;
  const queue = inputQueue(async (data) => {
    if (!active) throw Error('inactive tab');
    received.push(data);
    await gate.promise;
  }, (w) => warnings.push(w), (value) => states.push(value));
  const text = '\x1b[200~' + '文🌐'.repeat(13000) + '\x1b[201~';
  queue.paste(text);
  active = false;
  assert.deepEqual(states, [true]);
  gate.resolve();
  await tick();
  assert.deepEqual(received, [text]);
  assert.deepEqual(states, [true, false]);
  assert.deepEqual(warnings, []);
});

test('paste is serialized with binary keys and Enter, with only one paste pending', async () => {
  const received = [];
  const warnings = [];
  const queue = inputQueue(async (data) => { received.push(data); }, (w) => warnings.push(w), () => {});
  const keys = Uint8Array.of(0, 255);
  const enter = Uint8Array.of(13);
  queue.write(keys);
  queue.paste('中文');
  queue.paste('second');
  queue.write(enter);
  await tick();
  assert.deepEqual(received, [keys, '中文', enter]);
  assert.equal(warnings.length, 1);
});

test('close discards a queued paste and any queued keystrokes', async () => {
  const frames = [];
  const states = [];
  const queue = inputQueue(async (bytes) => { frames.push(bytes); }, assert.fail, (v) => states.push(v));
  queue.write(Uint8Array.of(65));
  queue.paste('a'.repeat(65537));
  queue.write(Uint8Array.of(13));
  queue.close();
  await tick();
  assert.deepEqual(frames, [Uint8Array.of(65)]);
  assert.deepEqual(states, [true, false]);
});

test('a rejected paste is not replayed and cannot execute a queued Enter', async () => {
  let calls = 0;
  const warnings = [];
  const states = [];
  const queue = inputQueue(async () => { calls++; throw new Error('offline'); },
    (w) => warnings.push(w), (v) => states.push(v));
  queue.paste('a'.repeat(12288));
  queue.write(Uint8Array.of(13));
  await tick();
  assert.equal(calls, 1);
  assert.equal(warnings.length, 1);
  assert.deepEqual(states, [true, false]);
  queue.close();
});
