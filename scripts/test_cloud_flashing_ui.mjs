// 轻量回归直接运行产品函数，不启动浏览器、不连平台、不增加产品测试开关。
import vm from 'node:vm';
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';

const source = readFileSync(new URL('../desktop-tauri/frontend/cloud.js', import.meta.url), 'utf8');
const controls = new Map();
function element(id) {
  if (!controls.has(id)) controls.set(id, { value: '', disabled: false, readOnly: false, textContent: '', hidden: false });
  return controls.get(id);
}
const context = vm.createContext({
  $: element, input: element('input'), customer: element('customer'), from: {}, to: {}, type: {},
  presetButtons: [element('preset')], directoryButton: {}, directoryMenu: { close() {} }, closeSuggestions() {},
  message() {}, selection() {}, renderCloudAccount() {},
  platform: { directory: 'C:\\synthetic' }, busy: false, handingOff: false, request: null,
});
vm.runInContext(source.slice(source.indexOf('let flashingIntent'), source.indexOf('let layoutFrame')), context);
vm.runInContext("confirmFlashing = async () => true; input.value = 'SYNTHETIC0000001';", context);
let generated = 0, saved = 0, mode = 'save_failure';
context.request = async (action, args) => {
  if (action === 'flashing_prepare' || action === 'flashing_retarget') {
    return { id: 1, serial: args.serial, path: 'C:\\synthetic\\file.txt', overwrite: mode === 'overwrite' };
  }
  if (action === 'flashing_execute') {
    generated++;
    if (mode === 'auth') throw '尚未登录日志平台，请登录后重试。';
    return { pending_save: true, id: 1, error: 'synthetic disk error', serial: 'SYNTHETIC0000001' };
  }
  if (action === 'flashing_save') { saved++; return { saved: true }; }
  if (action === 'flashing_discard') return true;
  throw new Error(action);
};
await vm.runInContext('generateFlashing()', context);
assert.equal(generated, 1);
assert.equal(vm.runInContext('flashingIntent.pendingSave', context), true);
await vm.runInContext('generateFlashing()', context);
assert.equal(generated, 1, '保存重试不得再次生成');
assert.equal(saved, 1);
assert.equal(vm.runInContext('flashingIntent', context), null);

mode = 'auth';
await vm.runInContext('generateFlashing()', context);
assert.equal(vm.runInContext('flashingLogin', context), true);
assert.equal(vm.runInContext('flashingIntent.serial', context), 'SYNTHETIC0000001');
assert.equal(vm.runInContext('flashingIntent.root', context), 'C:\\synthetic');
vm.runInContext("flashingLogin = false; flashingIntent = null; input.value = 'invalid';", context);
const before = generated;
await vm.runInContext('generateFlashing()', context);
assert.equal(generated, before, '非法 SN 不得请求生成');

mode = 'overwrite';
vm.runInContext("input.value = 'SYNTHETIC0000001'; confirmFlashing = async () => false;", context);
await vm.runInContext('generateFlashing()', context);
assert.equal(generated, before, '覆盖取消不得请求生成');
assert.equal(vm.runInContext('flashingIntent', context), null);

mode = 'save_failure';
vm.runInContext('confirmFlashing = async () => true;', context);
let release;
const request = context.request;
context.request = async (action, args) => {
  if (action === 'flashing_prepare') await new Promise(resolve => { release = resolve; });
  return request(action, args);
};
const first = vm.runInContext('generateFlashing()', context);
await vm.runInContext('generateFlashing()', context);
release();
await first;
assert.equal(generated, before + 1, '重复点击不得发起第二次生成');
console.log('PASS cloud.js: 保存重试、固定登录意图、非法 SN、覆盖取消及重复点击');

const appSource = readFileSync(new URL('../desktop-tauri/frontend/app.js', import.meta.url), 'utf8');
const operations = [];
const app = vm.createContext({
  isDocument: task => task.kind === 'flashing_link',
  request: async (...args) => { operations.push(args); return { completed: 1, failures: [] }; },
  cloudRequest: async () => { throw new Error('unexpected cloud deletion'); },
  removeTask: async () => { throw new Error('文档不能由日志删除 fallback 隐藏'); },
  feedback() {}, feedbackError(error) { throw new Error(error); },
});
vm.runInContext(readFileSync(new URL('../desktop-tauri/frontend/task-history.js', import.meta.url), 'utf8'), app);
vm.runInContext(appSource.slice(appSource.indexOf('function deletionSummary'), appSource.indexOf('function addDeleteOptions')), app);
app.entries = [
  { task: { id: 'document-synthetic', kind: 'flashing_link' }, sources: false, results: false },
  { task: { id: 'rust-synthetic' }, sources: true, results: false },
];
app.previousTasks = new Map(app.entries.map(({task}) => [task.id, task]));
app.confirmFileDeletion = async plans => {
  assert.deepEqual(Array.from(plans, plan => plan.task.id), ['rust-synthetic']);
  return false;
};
await vm.runInContext('runFileDeletion(entries, true, false)', app);
assert.equal(operations.length, 0);
app.confirmFileDeletion = async () => true;
await vm.runInContext('runFileDeletion(entries, true, false)', app);
assert.equal(operations.length, 1);
assert.equal(operations[0][0], 'task_delete');
assert.deepEqual([...operations[0][1].task_ids], ['rust-synthetic']);
console.log('PASS app.js: 混合多选仅删除日志类别时保留文档与登记');
