'use strict';

function fileCategory(key, label, count, checked) {
  const row = document.createElement('label');
  const input = document.createElement('input');
  input.type = 'checkbox';
  input.name = key;
  input.value = key;
  input.disabled = !count;
  input.checked = Boolean(count && checked);
  input.dataset.count = String(count);
  const title = document.createElement('span');
  title.className = 'file-category-name';
  title.textContent = label;
  const total = document.createElement('span');
  total.className = 'file-category-count';
  total.textContent = count + ' 项';
  row.append(input, title, total);
  return row;
}

function mountFileOperations(request, feedback) {
  const dialog = document.createElement('dialog');
  dialog.className = 'scan-dialog';
  dialog.innerHTML = '<div class="dialog-header directory-dialog-header"><h2 id="file-operation-title"></h2></div><div class="directory-dialog-body"><p class="file-status" role="status"></p><div class="file-categories"></div><details class="file-details"><summary>查看路径明细</summary><ul></ul></details><progress hidden></progress></div><div class="scan-footer"><button type="button" class="file-cancel">取消</button><button type="button" class="primary file-confirm">确认</button></div>';
  dialog.setAttribute("aria-labelledby", "file-operation-title");
  document.body.append(dialog);
  const title = dialog.querySelector('h2');
  const status = dialog.querySelector('.file-status');
  const categories = dialog.querySelector('.file-categories');
  const list = dialog.querySelector('ul');
  const details = dialog.querySelector('details');
  const cancel = dialog.querySelector('.file-cancel');
  const confirm = dialog.querySelector('.file-confirm');
  const progress = dialog.querySelector('progress');
  let plan = null, busy = false, requestNumber = 0, cleanupOpener;
  const labels = { archive: '归档原包', delete: '删除任务文件', cleanup: '清理监控文件夹' };
  function dismiss() {
    if (busy) {
      if (plan?.kind === 'archive') {
        cancel.disabled = true;
        request('archive_cancel').catch(feedback);
      }
      return;
    }
    ++requestNumber;
    const dismissed = plan;
    plan = null;
    closeDialog();
    if (dismissed) request('file_cancel', { id: dismissed.id }).catch(feedback);
  }
  cancel.onclick = dismiss;
  dialog.addEventListener('cancel', event => { event.preventDefault(); dismiss(); });

  categories.onchange = updateDeleteButton;
  function closeDialog() {
    const opener = cleanupOpener;
    cleanupOpener = null;
    dialog.close();
    if (!opener) return;
    const label = opener.getAttribute('aria-label');
    const target = opener.isConnected ? opener :
      [...document.querySelectorAll('#watch-folders button')].find(button => button.getAttribute('aria-label') === label);
    (target || document.querySelector('#add-folder'))?.focus({ preventScroll: true });
  }

  function updateDeleteButton() {
    const count = [...categories.querySelectorAll('input:checked')]
      .reduce((total,input) => total + Number(input.dataset.count), 0);
    confirm.disabled = count === 0;
    confirm.textContent = plan?.kind === 'cleanup' ? '清理 ' + count + ' 项' : '删除';
  }

  confirm.onclick = async () => {
    if (!plan || busy || confirm.disabled) return;
    busy = true;
    const args = { id: plan.id, kind: plan.kind,
      sources: Boolean(categories.querySelector('[name=sources]:checked')),
      results: Boolean(categories.querySelector('[name=results]:checked')) };
    confirm.disabled = true;
    categories.querySelectorAll('input').forEach(input => { input.disabled = true; });
    cancel.disabled = plan.kind !== 'archive';
    status.textContent = plan.kind === 'archive' ? '正在归档…' : '正在核对并删除所选文件…';
    try {
      const outcome = await request('file_confirm', args);
      if (outcome.failures.length) {
        const messages = outcome.failures.join('\n');
        status.textContent = '已完成 ' + outcome.completed + ' 项。\n' + messages;
        feedback('部分文件操作未完成，请查看确认窗口中的原因。');
      } else {
        feedback('已完成 ' + outcome.completed + ' 项。');
        closeDialog();
      }
    } catch (error) { status.textContent = String(error); }
    finally {
      busy = false;
      plan = null;
      cancel.disabled = false;
      if (dialog.open) cancel.textContent = '关闭';
      progress.hidden = true;
    }
  };

  function event(message) {
    if (message.event !== 'archive_progress' || !busy || plan?.kind !== 'archive') return;
    progress.hidden = false;
    progress.max = Math.max(1, message.data.total);
    progress.value = message.data.bytes;
    progress.setAttribute('aria-label', '正在复制 ' + message.data.path.split(/[\\/]/).pop());
  }

  function invalidate(kind) {
    if (!busy && dialog.open && (!plan || plan.kind === kind)) dismiss();
  }

  async function open(kind, params, scope, opener) {
    if (busy) return;
    const sequence = ++requestNumber;
    if (plan) request('file_cancel', { id: plan.id }).catch(feedback);
    plan = null;
    const cleanup = kind === 'cleanup';
    cleanupOpener = cleanup ? opener : null;
    dialog.classList.toggle('directory-dialog', cleanup);
    confirm.classList.toggle('danger-action', cleanup);
    title.textContent = labels[kind];
    confirm.textContent = kind === 'archive' ? '归档' : cleanup ? '清理' : '删除';
    confirm.disabled = true; cancel.disabled = false; cancel.textContent = '取消'; progress.hidden = true;
    categories.replaceChildren(); list.replaceChildren(); details.open = false; details.hidden = true;
    status.textContent = '正在核对可操作的文件…';
    if (!dialog.open) dialog.showModal();
    cancel.focus();
    try {
      const result = await request('file_preview', { kind, task_ids: [], ...params });
      if (sequence !== requestNumber) {
        await request('file_cancel', { id: result.id });
        return;
      }
      plan = { kind, id: result.id };
      const items = result.items.filter(item => !scope || item.directory === (scope === 'results'));
      const valid = items.filter(item => !item.error);
      const prefix = kind === 'archive' ? '归档后保留原解压目录和报告。' : '仅删除此次确认的文件。';
      status.textContent = valid.length ? (cleanup ? '' : prefix) : '没有符合操作条件的文件。';
      if (kind === 'archive') {
        confirm.disabled = !valid.length;
        details.open = true;
      } else {
        const outputs = valid.filter(item => item.directory).length;
        const sources = valid.length - outputs;
        if (scope !== 'results' && (!cleanup || sources)) categories.append(fileCategory('sources', '日志包', sources, true));
        if (scope !== 'sources' && (!cleanup || outputs)) categories.append(fileCategory('results', '解压结果', outputs, true));
        updateDeleteButton();
      }
      if (cleanup) return;
      details.hidden = !items.length;
      for (const item of items) {
        const row = document.createElement('li');
        const path = document.createElement('b');
        path.textContent = item.path;
        row.append(path);
        if (item.error || item.target) {
          const description = document.createElement('div');
          description.textContent = item.error || ((item.resume ? '继续归档至 ' : '归档至 ') + item.target);
          row.append(description);
        }
        list.append(row);
      }
    } catch (error) {
      if (sequence === requestNumber) status.textContent = String(error);
    }
  }

  return { open, event, invalidate };
}
