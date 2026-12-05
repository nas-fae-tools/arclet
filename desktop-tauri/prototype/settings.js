document.querySelector('#close-settings').onclick = () => window.close();
document.querySelector('#settings-view-log').onclick = () => {
  const notice = document.querySelector('#settings-notice');
  try {
    // 从当前点击直接调用同源主窗口，保留弹窗所需的用户操作上下文。
    if (!window.opener || window.opener.closed || !window.opener.openLog()) {
      notice.textContent = '无法打开日志窗口，请从主窗口重试，并允许本站弹出窗口。';
      return;
    }
    notice.textContent = '运行日志已在独立窗口打开，关闭设置不影响查看。';
  } catch {
    notice.textContent = '请使用本地预览服务打开主窗口，再从设置查看运行日志。';
  }
};
document.querySelector('#export-diagnostics').onclick = () => {
  document.querySelector('#settings-notice').textContent = '导出入口预览：正式版本沿用现有导出能力。本原型未收集或导出本机数据。';
};
