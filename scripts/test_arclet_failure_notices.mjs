import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import vm from 'node:vm';

const source = await readFile(new URL('../desktop-tauri/frontend/ball.js', import.meta.url), 'utf8');
const noop = () => {};
const settle = () => new Promise(resolve => setImmediate(resolve));
let saved = [];

const bad = { id: 'archive', state: 'failed', source: 'a.tgz', source_incomplete: true, time: 1, runs: 1 };
const transfer = (id, failure_revision = '1') => ({ log: { id }, stage: '失败', failure_revision });

async function launch(tasks = [], transfers = []) {
  const listeners = new Map();
  const timers = new Map();
  let timerId = 0;
  let status = null;
  let artwork;
  let rejectSave = false;
  const errors = [];
  const context = vm.createContext({
    console,
    window: { __TAURI__: {
      core: { invoke: async (command, args) => {
        if (command === 'ball_status') status = args.status;
        if (command === 'ball_ignored_failures') {
          if (args.keys) {
            if (rejectSave) throw new Error('无法保存本地记录');
            saved = [...args.keys];
          }
          return saved;
        }
        if (command === 'ticket_request') return { view: {} };
        if (command === 'cloud_request') return { transfers };
        if (command === 'core_request') return { tasks, config: {}, monitor: {} };
        if (command === 'ball_operation_error') errors.push(args.message);
        return {};
      } },
      event: { listen: async (event, listener) => listeners.set(event, listener) },
    } },
    ball: { addEventListener: noop, setAttribute: noop },
    document: {
      createElement: () => ({ getContext: () => ({ measureText: text => ({ width: text.length * 9 }) }) }),
      documentElement: {},
    },
    getComputedStyle: () => ({ getPropertyValue: () => '' }),
    performance,
    setTimeout: (run, delay) => { timers.set(++timerId, { run, delay }); return timerId; },
    clearTimeout: id => timers.delete(id),
    setInterval: () => 1,
    clearInterval: noop,
    visible: true,
    hover: false,
    setHoverArtwork: value => { context.hover = value; },
    setArtwork: (state, _, warning) => { artwork = { state, warning }; },
  });
  vm.runInContext(source, context);
  await settle();
  async function emit(event, payload) {
    listeners.get(event)({ payload });
    await settle();
  }
  return {
    emit,
    errors,
    expireReminder: async () => {
      const timer = [...timers.values()].find(item => item.delay === 8000);
      assert.ok(timer, '更新气泡应在 8 秒后收起');
      timer.run();
      await settle();
    },
    rejectSave: () => { rejectSave = true; },
    task: task => emit('core-event', { event: 'task', data: task }),
    cloud: transfers => emit('cloud-state', { transfers }),
    enter: async () => {
      context.ball.onpointerenter({ pointerType: 'mouse' });
      const pending = [...timers.entries()].find(([, timer]) => timer.delay === 300);
      if (pending) {
        timers.delete(pending[0]);
        pending[1].run();
      }
      await settle();
    },
    leave: async () => { context.ball.onpointerleave(); await settle(); },
    status: () => status,
    artwork: () => artwork,
  };
}

const updates = await launch();
const available = { state: 'available', candidate: { version: '1.2.7' } };
await updates.emit('tauri-update', available);
assert.equal(updates.artwork().state, 'update');
assert.equal(updates.status(), null);
await updates.emit('update-reminder', '1.2.7');
assert.equal(updates.status().action.kind, 'update');
await updates.task({ id: 'busy', state: 'running', source: 'demo.tgz' });
assert.equal(updates.status().action, undefined, '任务接管更新气泡');
await updates.expireReminder();
await updates.task({ id: 'busy', state: 'succeeded' });
assert.equal(updates.status(), null);
await updates.emit('tauri-update', { ...available, skipped: true });
await updates.emit('update-reminder', '1.2.7');
assert.equal(updates.status(), null);
assert.equal(updates.artwork().state, 'idle');
await updates.emit('tauri-update', { ...available, automatic: false });
assert.equal(updates.artwork().state, 'idle');

let app = await launch([bad]);
await app.enter();
const single = app.status().lines[0];
assert.equal(single.parts[0], '处理失败 1 份');
assert.equal(single.dismiss.label, '忽略');
await app.leave();
await app.emit('ball-status-hover', true);
assert.equal(app.status().lines[0].parts[0], '处理失败 1 份', '离开球体后仍能点击气泡');
await app.emit('ball-notices-ignored', single.dismiss.keys);
assert.equal(app.status(), null);
assert.deepEqual(app.artwork(), { state: 'idle', warning: false });
await app.task({ ...bad });
assert.equal(app.artwork().warning, false, '重复任务状态不能重新触发提醒');

app = await launch([bad], [transfer('first')]);
assert.equal(app.status().action.label, '重试');
assert.equal(app.status().action.dismiss.label, '忽略');
await app.emit('ball-notices-ignored', app.status().action.dismiss.keys);
assert.equal(app.artwork().warning, false);
app = await launch([{ ...bad, historical: true }], [transfer('first')]);
assert.equal(app.status(), null, '重启后不恢复已忽略的云端提醒');
await app.cloud([transfer('first', '2')]);
assert.equal(app.status().action.id, 'first', '同一下载重试后失败应重新提醒');
await app.task({ ...bad, source_incomplete: false, time: 2, runs: 2 });
await app.enter();
const batch = app.status().lines[0];
assert.equal(batch.parts[0], '处理失败 2 份');
assert.equal(batch.dismiss.label, '忽略当前 2 条');
await app.cloud([transfer('first', '2'), transfer('new')]);
await app.emit('ball-notices-ignored', batch.dismiss.keys);
assert.equal(app.status().action.id, 'new', '汇总只忽略当时显示的失败');
await app.emit('ball-notices-ignored', app.status().action.dismiss.keys);
assert.equal(app.artwork().warning, false);

const auth = { log: { id: 'auth' }, stage: '授权已过期' };
await app.cloud([auth]);
await app.emit('ball-notices-ignored', app.status().action.dismiss.keys);
assert.deepEqual(app.artwork(), { state: 'authorization', warning: true });
await app.cloud([]);
await app.cloud([auth]);
assert.equal(app.status().action.label, '登录并继续', '恢复后再次出现的授权异常应重新提示');
await app.cloud([]);
const monitor = folders => app.emit('core-event', { event: 'monitor_status', data: { folders } });
const folder = { path: 'C:/logs', state: 'unavailable' };
await monitor([folder]);
assert.equal(app.status().lines[0].parts[0], '监控文件夹不可用');
await app.emit('ball-notices-ignored', app.status().lines[0].dismiss.keys);
assert.equal(app.artwork().warning, true);
assert.equal(app.status().lines.some(line => line.dismiss), false);
await monitor([]);
assert.equal(app.artwork().warning, false);
await monitor([folder]);
assert.equal(app.status().lines[0].parts[0], '监控文件夹不可用');
assert.deepEqual(app.errors, []);

const legacy = { log: { id: 'legacy' }, stage: '失败', error: '已存在的失败记录' };
app = await launch([], [legacy]);
app.rejectSave();
await app.emit('ball-notices-ignored', app.status().action.dismiss.keys);
assert.equal(app.status().action.id, 'legacy');
assert.equal(app.artwork().warning, true);
assert.match(app.errors[0], /无法保存本地记录/);
app = await launch([], [{ log: { id: 'decode' }, stage: '解密响应较慢' }]);
await app.enter();
assert.ok(app.status().lines.some(line => line.parts.includes('解密响应较慢')));
await app.leave();
const serviceError = '解密服务暂不可用，原包已保留，可稍后重试。';
await app.cloud([{ ...transfer('decode'), decode_service_error: true, error: serviceError }]);
assert.equal(app.status().action.title, '解密服务异常');
assert.equal(app.status().action.detail, serviceError);
assert.equal(app.status().action.label, '重试');
console.log('Arclet failure notices: single, bulk, retry, reload, hover, persistent warnings, save failure and decode service passed.');
