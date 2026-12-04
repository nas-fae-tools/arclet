namespace Ugreen.Desktop;

/// <summary>
/// 右键分析保持原窗口状态，归档显示窗口并进入统一确认；启动期间请求暂存在 UI 线程队列。
/// 核心初始化后串行处理，归档还需等待窗口树加载；失败明确提示，不自动重试已拒绝的请求。
/// </summary>
public sealed partial class MainWindow
{
    private readonly Queue<(string Path, bool Archive)> _shellInputs = new();
    private readonly HashSet<string> _shellTaskSources = new(StringComparer.OrdinalIgnoreCase);
    private bool _processingShellInputs;

    internal void QueueShellAnalysis(string path)
    {
        if (IsPreview) return;
        _shellInputs.Enqueue((path, false));
        _ = ProcessShellInputsAsync();
    }

    internal void QueueShellArchive(string path)
    {
        if (IsPreview) return;
        _shellInputs.Enqueue((path, true));
        ShowRuntimeWindow();
        _ = ProcessShellInputsAsync();
    }

    private async Task ProcessShellInputsAsync()
    {
        if (_starting || _processingShellInputs) return;
        _processingShellInputs = true;
        try
        {
            while (_shellInputs.TryPeek(out var input))
            {
                // 冷启动或后台分析实例可能先完成核心初始化；归档确认须等窗口树加载。
                // 保留请求，Loaded 后继续，分析入口仍可在隐藏窗口中后台处理。
                if (input.Archive && ShellRoot.XamlRoot == null) return;
                _shellInputs.Dequeue();
                var path = input.Path;
                try
                {
                    RequireShellAnalysisReady();
                    if (input.Archive)
                    {
                        ShowRuntimeWindow();
                        await ArchiveTasksAsync([], [path]);
                        continue;
                    }
                    var result = await CoreRequestAsync("archive_inputs", new { paths = new[] { path } });
                    var paths = result.EnumerateArray().Select(p => p.GetString()!).ToArray();
                    if (paths.Length == 0) throw new IOException("所选目录中未找到文件名包含 diag_ 的日志包。");
                    // 扫描期间可能进入更新准备或服务退出，提交前再次检查现有准入状态。
                    RequireShellAnalysisReady();
                    // 核心事件可能早于入队响应，只在本次会话记住来源，以普通提示报告右键任务失败。
                    var added = paths.Where(_shellTaskSources.Add).ToArray();
                    int count;
                    try { count = (await RequestManualAnalysisAsync(paths)).GetInt32(); }
                    catch { foreach (var source in added) _shellTaskSources.Remove(source); throw; }
                    if (count == 0) foreach (var source in added) _shellTaskSources.Remove(source);
                    Feedback(count == 0 ? "未加入新任务；正在分析或已排队的输入不会重复添加，其他输入请检查路径及当前操作状态。" : $"已加入 {count} 个任务");
                }
                catch (Exception ex)
                {
                    var operation = input.Archive ? "归档" : "分析";
                    var reason = ex is TimeoutException ? $"右键{operation}请求超时，请稍后重试。" : ex.Message;
                    ReportShellFailure($"右键{operation}未执行：{reason}\n所选路径：{path}", $"右键{operation}未执行");
                }
            }
        }
        finally { _processingShellInputs = false; }
    }

    internal void ReportShellFailure(string message, string title = "右键分析未执行")
    {
        Feedback(message, error: true); AppendLog(message);
        if (MainWindowForeground) return;
        if (_floatingBall?.ShowNotice(message) == true) AppendLog("已交由悬浮球显示提示：" + title);
        else if (_system != null) _system.NotifyInfo(title, message);
        else WindowsError.Show(message);
    }

    private void ReportShellTaskFailure(string source, string reason)
    {
        if (_shellTaskSources.Contains(source) && !MainWindowForeground)
        {
            var message = $"日志包分析失败：{reason}\n所选路径：{source}";
            if (_floatingBall?.ShowNotice(message) != true) _system?.NotifyInfo("日志包分析失败", message);
        }
    }

    private void RequireShellAnalysisReady()
    {
        if (_updateWaiting) throw new IOException("正在准备更新，请取消更新后再添加任务。");
        if (_exiting) throw new IOException("程序正在退出，请稍后重新选择日志包或文件夹。");
        if (!RuntimeReady) throw new IOException("分析服务尚未就绪，请打开主窗口恢复服务后重试。");
    }
}
