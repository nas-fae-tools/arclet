'use strict';

function mountFileOperations(request, feedback) {
  const dialog = document.createElement('dialog');
  dialog.className = 'scan-dialog directory-dialog file-dialog';
  dialog.innerHTML = '<div class="dialog-header directory-dialog-header"><h2 id="file-operation-title"></h2></div><div class="directory-dialog-body"><p class="file-status" role="status"></p><details class="file-details"><summary>查看路径明细</summary><ul></ul></details><progress hidden></progress></div><div class="scan-footer"><button type="button" class="file-cancel">取消</button><button type="button" class="primary file-confirm">确认</button></div>';
  dialog.setAttribute("aria-labelledby", "file-operation-title");
  document.body.append(dialog);
  const title = dialog.querySelector('h2');
  const status = dialog.querySelector('.file-status');
  const list = dialog.querySelector('ul');
  const details = dialog.querySelector('details');
  const cancel = dialog.querySelector('.file-cancel');
  const confirm = dialog.querySelector('.file-confirm');
  const progress = dialog.querySelector('progress');
  let plan = null, busy = false, requestNumber = 0;
  function dismiss() {
    if (busy) {
      if (plan?.kind === 'archive') {
        cancel.disabled = true;
        request('archive_cancel').catch(error => feedback(error, 'error'));
      }
      return;
    }
    ++requestNumber;
    const dismissed = plan;
    plan = null;
    dialog.close();
    if (dismissed) request('file_cancel', { id: dismissed.id }).catch(error => feedback(error, 'error'));
  }
  cancel.onclick = dismiss;
  dialog.addEventListener('cancel', event => { event.preventDefault(); dismiss(); });

  confirm.onclick = async () => {
    if (!plan || busy || confirm.disabled) return;
    busy = true;
    const args = { id: plan.id, kind: plan.kind };
    confirm.disabled = true;
    cancel.disabled = plan.kind !== 'archive';
    status.textContent = plan.kind === 'archive' ? '正在归档…' : '正在核对所选文件…';
    try {
      const outcome = await request(plan.kind === 'documents' ? 'document_delete_confirm' : 'file_confirm', args);
      if (outcome.failures.length) {
        const messages = outcome.failures.join('\n');
        status.textContent = '已完成 ' + outcome.completed + ' 项。\n' + messages;
        feedback('部分文件操作未完成，请查看确认窗口中的原因。', 'error');
      } else {
        feedback('已完成 ' + outcome.completed + ' 项。', 'success');
        dialog.close();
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

  async function open(kind, params) {
    if (busy) return;
    const sequence = ++requestNumber;
    if (plan) request('file_cancel', { id: plan.id }).catch(error => feedback(error, 'error'));
    plan = null;
    const documents = kind === 'documents';
    title.textContent = documents ? '删除刷机包链接文档' : '归档原包';
    confirm.textContent = documents ? '删除' : '归档';
    confirm.classList.toggle('primary', !documents);
    confirm.classList.toggle('destructive', documents);
    confirm.disabled = true; cancel.disabled = false; cancel.textContent = '取消'; progress.hidden = true;
    list.replaceChildren(); details.open = false; details.hidden = true;
    status.textContent = '正在核对可操作的文件…';
    if (!dialog.open) dialog.showModal();
    cancel.focus();
    try {
      const result = documents ? params.document_preview : await request('file_preview', { kind, task_ids: [], ...params });
      if (sequence !== requestNumber) {
        await request('file_cancel', { id: result.id });
        return;
      }
      plan = { kind, id: result.id };
      if (documents) {
        status.textContent = '仅删除下面的刷机包链接 TXT，不删除任何日志包或解压结果。';
        confirm.textContent = '删除 ' + result.documents.length + ' 份文档';
        confirm.disabled = !result.documents.length;
        details.hidden = false;
        details.open = true;
        for (const document of result.documents) { const row = document.createElement('li'); row.textContent = document.path; list.append(row); }
        return;
      }
      const items = result.items;
      const valid = items.filter(item => !item.error);
      const prefix = '归档后保留原解压目录和报告。';
      status.textContent = valid.length ? prefix : '没有符合操作条件的文件。';
      confirm.disabled = !valid.length;
      details.open = true;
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

  return { open, event };
}
