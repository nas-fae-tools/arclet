import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import vm from 'node:vm';

const noop = () => {};
const gradient = () => ({ addColorStop: noop });
const context = new Proxy({ createRadialGradient: gradient }, {
  get: (target, key) => target[key] ?? noop,
});
const canvas = { width: 256, height: 256, getContext: () => context };
const ball = { dataset: {}, toggleAttribute: noop };
const timers = new Map();
let timerId = 0;
const media = { matches: false, addEventListener: (_, handler) => { media.change = handler; } };
const sandbox = vm.createContext({
  assert, timers, media, performance,
  Image: class { complete = true; naturalWidth = 256; },
  document: { querySelector: id => id === '#ball' ? ball : canvas, createElement: () => canvas },
  window: { addEventListener: noop },
  matchMedia: () => media,
  setTimeout: (callback, delay) => { timers.set(++timerId, { callback, delay }); return timerId; },
  clearTimeout: id => timers.delete(id),
  requestAnimationFrame: () => 1,
  cancelAnimationFrame: noop,
});

const source = await readFile(new URL('../desktop-tauri/frontend/ball-artwork.js', import.meta.url), 'utf8');
vm.runInContext(source + `
  function fireIdleTimer() {
    const { callback } = timers.get(idleTimer);
    timers.delete(idleTimer);
    callback();
  }
  setArtworkVisible(true);
  const first = idleTimer;
  assert.equal(timers.get(first).delay, 2000);
  setArtworkVisible(true);
  setArtwork('reception', false, false, null);
  setArtworkVisible(true);
  assert.equal(idleTimer, first, '重复通知不能推迟待机动作');
  transition = null;
  fireIdleTimer();
  assert.equal(idleMotion.kind, 'hop');
  assert.ok(sampleIdlePose(340).y < -3);
  assert.equal(sampleIdlePose(530).y, 0);
  assert.ok(timers.get(idleTimer).delay >= 4000 && timers.get(idleTimer).delay <= 7000);
  fireIdleTimer();
  assert.notEqual(idleMotion.kind, 'hop');

  idleMotion = { kind: 'lookAround', age: 0 };
  const left = sampleIdlePose(280);
  const right = sampleIdlePose(540);
  assert.ok(left.tilt < 0 && left.gaze < 0 && right.tilt > 0 && right.gaze > 0);
  idleMotion = { kind: 'yawn', age: 0 };
  const yawn = sampleIdlePose(430);
  assert.ok(yawn.y > 0 && yawn.scaleY < 1 && yawn.yawn === 1);

  setArtwork('work', true, false, null);
  assert.equal(idleMotion, null);
  assert.equal(idleTimer, 0);
  setArtwork('idle', false, false, null);
  transition = null;
  fireIdleTimer();
  assert.equal(idleMotion.kind, 'hop');
  media.matches = true;
  media.change();
  assert.equal(idleMotion, null);
  assert.equal(idleTimer, 0);
  draw(1000);
`, sandbox);

console.log('Arclet idle motion: timer, online idle, all three poses, work interruption and reduced motion passed.');
