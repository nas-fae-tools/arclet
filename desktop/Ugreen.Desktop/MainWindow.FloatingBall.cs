using Microsoft.UI.Xaml;

namespace Ugreen.Desktop;

/// <summary>
/// 悬浮球复用工作台的真实状态，按当前状态组织球体悬停内容。
/// 拖入不激活主窗口，不改变完成后选项；所有入队和配置写入继续走已有核心请求。
/// </summary>
public sealed partial class MainWindow
{
    private FloatingBallWindow? _floatingBall;
    private FloatingBallForeground? _floatingForeground;
    private bool _floatingConfigLoaded, _floatingUnavailable;
    private bool MainWindowForeground => _floatingForeground?.IsForeground ?? AppWindow.IsVisible;

    private void InitializeFloatingForeground()
    {
        try
        {
            _floatingForeground = new(WinRT.Interop.WindowNative.GetWindowHandle(this),
                window => _floatingBall?.OwnsWindow(window) == true,
                () => DispatcherQueue.TryEnqueue(() => { if (!_exiting && _floatingForeground != null) UpdateFloatingBall(); }));
        }
        catch (Exception ex)
        {
            // 原生监听失败时保留原来的可见性判断，不影响托盘与日志分析。
            AppendLog($"无法跟随前台窗口切换，悬浮窗暂按主窗口可见性显示，请重启程序后重试：{ex.Message}");
        }
    }

    private void UpdateFloatingBall()
    {
        if (_syncSettings || !IsPreview && !_floatingConfigLoaded) return;
        var foreground = MainWindowForeground;
        var visible = !_exiting && Settings.FloatingBallEnabled && (!foreground || _ticketDisplay != null);
        if (visible && _floatingBall == null && !_floatingUnavailable)
        {
            try
            {
                _floatingBall = new FloatingBallWindow(AppendLog, paths => paths.All(p => Directory.Exists(p) || IsArchive(p)));
                _floatingBall.Open += ShowRuntimeWindow;
                // 仅唤起共享云端窗口，主工作台继续隐藏；菜单命令在关闭原生菜单后调度。
                _floatingBall.CloudLogsRequested += () => DispatcherQueue.TryEnqueue(() => ShowCloudLogs());
                _floatingBall.UpdateRequested += () => _ = StartFloatingUpdateAsync();
                _floatingBall.StatusOpening += UpdateFloatingBall;
                _floatingBall.Disable += () => Settings.FloatingBallEnabled = false;
                _floatingBall.PositionChanged += position => Settings.FloatingBallPosition = position;
                _floatingBall.Dropped += paths => DispatcherQueue.TryEnqueue(() => _ = AnalyzeFloatingInputsAsync(paths));
                _floatingBall.OperationFailed += message => DispatcherQueue.TryEnqueue(() => ReportFloatingOperationFailure(message));
            }
            catch (Exception ex)
            {
                _floatingUnavailable = true;
                AppendLog($"悬浮球启动失败，可从托盘打开主窗口：{ex.Message}");
            }
        }
        if (_floatingBall == null) return;
        _floatingBall.SetTheme(Visuals.Theme);
        _floatingBall.SetPosition(Settings.FloatingBallPosition);
        var running = Tasks.FirstOrDefault(t => t.State == TaskState.Running);
        var queued = Tasks.Count(t => t.State == TaskState.Waiting);
        var cloud = _cloudTransfers?.Jobs.FirstOrDefault(j => j.Active && j.Stage != CloudTransferStage.Waiting)
            ?? _cloudTransfers?.Jobs.FirstOrDefault(j => j.Active);
        var cloudFailure = _cloudTransfers?.Jobs.LastOrDefault(j => j.Stage == CloudTransferStage.Failed && j.CoreTaskId.Length == 0);
        var monitorEnabled = IsPreview ? Settings.MonitorEnabled : _monitorEnabled;
        var monitorFaulted = _monitorFolders.Any(f => f.State is "partial" or "unavailable");
        var state = FloatingBallTransformation.ResolveState(_serviceInterrupted || monitorFaulted || _system?.AlertActive == true || cloudFailure != null,
            running != null, queued > 0, _starting, monitorEnabled, cloud != null);
        if (state == FloatingBallState.Idle && !UpdateInProgress && AvailableUpdate != null)
            state = FloatingBallState.UpdateReady;
        if (state == FloatingBallState.Idle && !_updateWaiting && _ticketDisplay?.Reception is { Available: true, SelfOffline: true })
            state = FloatingBallState.Offline;
        if (state == FloatingBallState.Idle && !_updateWaiting && _ticketDisplay is { Reception: { Available: true, SelfOnline: true } } ticket)
            state = ticket.Reception.Reminder == TicketReminder.None ? FloatingBallState.Reception : FloatingBallState.Information;
        var description = _serviceInterrupted ? "分析服务已停止，点击主窗口恢复" : _starting ? "分析服务正在初始化" :
            _updateWaiting ? "正在准备更新，暂不接收新任务" : monitorFaulted ? "监控文件夹不可用，点击查看" :
            _system?.AlertActive == true ? "日志包处理异常，点击查看原因" : cloudFailure != null ? "云端日志操作失败，点击主窗口重试" :
            cloud != null ? $"{cloud.Name} · {cloud.Status}" : running != null ?
                $"{running.Stage} · 等待 {queued} 个任务" : queued > 0 ? $"等待分析 · {queued} 个任务" :
            !monitorEnabled ? "自动监控已暂停，仍可手动拖入分析" : state == FloatingBallState.UpdateReady ? $"发现新版本 {AvailableUpdate!.Version} · 点击立即更新" : state == FloatingBallState.Offline ? "工单账号离线 · 暂停接待" : WatchFolders.Count == 0 ? "就绪 · 未配置自动监控" : "就绪 · 自动监控中";
        _floatingBall.DropAllowed = FileOperationsReady;
        // 汇报与机器人形态独立：异常优先，但保留正在处理的任务；暂停只描述自动监控。
        var status = _serviceInterrupted ? "分析服务已停止" : monitorFaulted ? "监控文件夹不可用" :
            _system?.AlertActive == true ? "日志包处理异常" : _starting ? "服务初始化中" : _updateWaiting ? "准备更新 · 暂停接收" :
            running != null || queued > 0 ? "" : !monitorEnabled ? "监控已暂停 · 可手动分析" :
            WatchFolders.Count == 0 ? "就绪 · 未配置监控" : "就绪 · 监控中";
        var statusText = FloatingBallStatus.Format(status, running?.Name, running?.Stage ?? "",
            running?.Attempt > 0 ? running.DurationText : "", queued, !monitorEnabled);
        // 下载与分析可能同时进行；下载形态优先，气泡仍保留实际分析摘要，异常不会被进度盖住。
        if (cloud != null || cloudFailure != null)
        {
            var shown = cloud ?? cloudFailure!;
            var headline = cloudFailure != null ? "云端日志操作失败 · 点击主窗口重试" : !monitorEnabled ? "监控已暂停 · 下载继续" : "";
            if (_serviceInterrupted || monitorFaulted || _system?.AlertActive == true || _starting || _updateWaiting) headline = status;
            var analysis = running != null ? $"分析：{running.Name} · {running.Stage}" : queued > 0 ? $"等待分析 · {queued} 个任务" : "";
            statusText = FloatingBallStatus.FormatCloud(headline, shown.Name,
                cloud != null ? cloud.Status : shown.Error,
                _cloudTransfers!.Jobs.Count(j => j != cloud && j.Active), analysis);
        }
        if (state == FloatingBallState.UpdateReady)
            statusText = $"发现新版本 {AvailableUpdate!.Version}\n点击立即更新";
        statusText = FloatingBallStatus.ForState(state, statusText, _ticketDisplay?.Tooltip, _updateWaiting);
        _floatingBall.SetState(state, description, statusText,
            ShellRoot.ActualTheme == ElementTheme.Dark, cloud?.DownloadProgress);
        _floatingBall.SetTicketBadge(_ticketDisplay?.Reception.Badge ?? "", _ticketDutyRoster);
        _floatingBall.SetVisible(visible);
    }

    private void ReportFloatingOperationFailure(string message)
    {
        Feedback(message, error: true);
        AppendLog(message);
        if (!MainWindowForeground) _system?.NotifyInfo("悬浮球操作未完成", message);
    }

    private async Task AnalyzeFloatingInputsAsync(string[] paths)
    {
        if (!FileOperationsReady)
        {
            ReportFloatingOperationFailure(_updateWaiting ? "正在准备更新，请取消更新后再添加任务。" : "分析服务尚未就绪，请打开主窗口恢复服务后重试。");
            return;
        }
        if (IsPreview)
        {
            AddPreviewInputs(paths);
            Feedback("已加入预览任务，未执行实际分析。");
            UpdateFloatingBall();
        }
        else await EnqueueInputsAsync(paths, true);
    }
}
