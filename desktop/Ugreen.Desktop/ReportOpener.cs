using System.Diagnostics;
using System.Net;
using System.Text.RegularExpressions;

namespace Ugreen.Desktop;

/// <summary>
/// 所有 WinUI 报告入口共用此实例。相同文件版本的并发请求共用一次打开操作，
/// 不同报告串行操作浏览器，避免核对地址时互相切换标签。文件信息只用于判断刷新，
/// 标签是否存在每次重新查询；关闭过的标签不能被“曾经打开”记录阻止重新打开。
/// </summary>
internal sealed class ReportOpener
{
    private readonly Dictionary<string, (ReportInfo Info, Task Task)> _pending = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, (ReportInfo Info, string Title)> _shown = new(StringComparer.OrdinalIgnoreCase);
    private readonly SemaphoreSlim _browserGate = new(1, 1);
    private readonly Func<string, string, bool, Action, ReportActivation> _activate;
    private readonly Action<string> _open;
    private readonly Func<string, string, Action, ReportActivation> _confirm;

    internal ReportOpener(Func<string, string, bool, Action, ReportActivation>? activate = null, Action<string>? open = null,
        Func<string, string, Action, ReportActivation>? confirm = null)
    {
        _activate = activate ?? ((path, title, refresh, verify) => BrowserReportTabs.TryActivate(path, title, refresh, verify,
            _shown.TryGetValue(path, out var shown) ? shown.Title : null));
        _confirm = confirm ?? ((path, title, verify) => BrowserReportTabs.TryConfirm(path, title, verify));
        _open = open ?? (path =>
        {
            using var process = Process.Start(new ProcessStartInfo(path) { UseShellExecute = true });
            // Shell 转交给已有浏览器时可以成功但不返回新的 Process。
        });
    }

    internal Task OpenAsync(string path, ReportInfo info)
    {
        path = Path.GetFullPath(path);
        lock (_pending)
        {
            if (_pending.TryGetValue(path, out var pending) && pending.Info == info) return pending.Task;
            var completion = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            _pending[path] = (info, completion.Task);
            _ = RunAsync(path, info, pending.Task, completion);
            return completion.Task;
        }
    }

    private async Task RunAsync(string path, ReportInfo info, Task? previous, TaskCompletionSource completion)
    {
        Exception? failure = null;
        try
        {
            // 报告重做期间可能还有旧版本请求；先结束旧操作，再核对新版本。
            if (previous != null) { try { await previous; } catch (Exception) { } }
            await _browserGate.WaitAsync();
            try { await Task.Run(() => Open(path, info)); }
            finally { _browserGate.Release(); }
        }
        catch (Exception ex) { failure = ex; }
        finally
        {
            lock (_pending)
                if (_pending.TryGetValue(path, out var pending) && pending.Task == completion.Task) _pending.Remove(path);
            // 清理合并记录后再通知调用者，完成后立刻重开也会重新查询实际标签。
            if (failure == null) completion.SetResult();
            else completion.SetException(failure);
        }
    }

    private void Open(string path, ReportInfo info)
    {
        Verify(path, info);
        var title = ReadTitle(path);
        var refresh = !_shown.TryGetValue(path, out var shown) || shown.Info != info;
        var activation = _activate(path, title, refresh, () => Verify(path, info));
        Verify(path, info);
        if (activation == ReportActivation.CannotActivate)
            throw new IOException("报告已在浏览器中打开，但无法激活或刷新，请切换到浏览器查看。");
        if (activation == ReportActivation.Activated) { _shown[path] = (info, title); return; }

        _open(path);
        // Shell 返回不代表标签已创建；短暂等待实际标签，连续点击仍合并到本次操作。
        // 未能识别时不记“已显示版本”，下次首次复用会刷新，避免保留旧内容。
        // 确认只读当前标签：不能重用主动激活查找，否则每轮恢复/缩回无关窗口，
        // 会在自动打开后反复缩放。Shell 本身负责显示，确认不切标签或改变窗口状态。
        var wait = Stopwatch.StartNew();
        while (wait.Elapsed < TimeSpan.FromSeconds(1))
        {
            Thread.Sleep(100);
            Verify(path, info);
            activation = _confirm(path, title, () => Verify(path, info));
            if (activation == ReportActivation.Activated) { _shown[path] = (info, title); break; }
            if (activation == ReportActivation.CannotActivate) break;
        }
    }

    private static void Verify(string path, ReportInfo info)
    {
        if (ReportFile.Read(path) != info) throw new IOException("报告已变化，请打开最新任务的报告。");
    }

    private static string ReadTitle(string path)
    {
        using var reader = new StreamReader(path);
        var buffer = new char[4096];
        var count = reader.ReadBlock(buffer, 0, buffer.Length);
        var title = Regex.Match(new string(buffer, 0, count), "<title>(.*?)</title>", RegexOptions.IgnoreCase | RegexOptions.Singleline);
        return title.Success ? WebUtility.HtmlDecode(title.Groups[1].Value) : BrowserReportTabs.LegacyTitle;
    }
}
