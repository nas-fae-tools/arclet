namespace Ugreen.Desktop;

/// <summary>
/// 右键入口不激活窗口，启动期间的路径只暂存在内存中。核心完成初始化后串行扫描和入队，
/// 复用手动选择的完整扫描规则与核心准入检查；失败明确提示，不自动重试或恢复已拒绝的请求。
/// </summary>
public sealed partial class MainWindow
{
    private readonly Queue<string> _shellInputs = new();
    private readonly HashSet<string> _shellTaskSources = new(StringComparer.OrdinalIgnoreCase);
    private bool _processingShellInputs;

    internal void QueueShellAnalysis(string path)
    {
        if (IsPreview) return;
        _shellInputs.Enqueue(path);
        _ = ProcessShellInputsAsync();
    }

    private async Task ProcessShellInputsAsync()
    {
        if (_starting || _processingShellInputs) return;
        _processingShellInputs = true;
        try
        {
            while (_shellInputs.TryDequeue(out var path))
            {
                try
                {
                    RequireShellAnalysisReady();
                    var result = await CoreRequestAsync("archive_inputs", new { paths = new[] { path } });
                    var paths = result.EnumerateArray().Select(p => p.GetString()!).ToArray();
                    if (paths.Length == 0) throw new IOException("所选目录中未找到文件名包含 diag_ 的日志包。");
                    // 扫描期间可能进入更新准备或服务退出，提交前再次检查现有准入状态。
                    RequireShellAnalysisReady();
                    // 核心事件可能早于入队响应，只在本次会话记住来源，以普通提示报告右键任务失败。
                    var added = paths.Where(_shellTaskSources.Add).ToArray();
                    int count;
                    try { count = (await CoreRequestAsync("enqueue", new { paths })).GetInt32(); }
                    catch { foreach (var source in added) _shellTaskSources.Remove(source); throw; }
                    if (count == 0) foreach (var source in added) _shellTaskSources.Remove(source);
                    Feedback(count == 0 ? "所选日志包已在任务队列中，无需重复添加。" : $"已加入 {count} 个任务");
                }
                catch (Exception ex)
                {
                    var reason = ex is TimeoutException ? "右键分析请求超时，请稍后重试；目录较大时请缩小范围。" : ex.Message;
                    ReportShellFailure($"右键分析未执行：{reason}\n所选路径：{path}");
                }
            }
        }
        finally { _processingShellInputs = false; }
    }

    internal void ReportShellFailure(string message)
    {
        Feedback(message); AppendLog(message);
        if (_system != null) _system.NotifyInfo("右键分析未执行", message);
        else WindowsError.Show(message);
    }

    private void ReportShellTaskFailure(string source, string reason)
    {
        if (_shellTaskSources.Contains(source)) ReportShellFailure($"日志包分析失败：{reason}\n所选路径：{source}");
    }

    private void RequireShellAnalysisReady()
    {
        if (_updateWaiting) throw new IOException("正在准备更新，请取消更新后再添加任务。");
        if (_exiting) throw new IOException("程序正在退出，请稍后重新选择日志包或文件夹。");
        if (!RuntimeReady) throw new IOException("分析服务尚未就绪，请打开主窗口恢复服务后重试。");
    }
}
