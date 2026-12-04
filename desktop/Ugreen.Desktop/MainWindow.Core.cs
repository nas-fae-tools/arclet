using System.ComponentModel;
using System.Diagnostics;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace Ugreen.Desktop;

/// <summary>
/// 工作台的真实运行分支。事件在 UI 线程更新现有任务对象，系统功能由前端持有，
/// 分析、处理记录和配置写入归属核心。预览仍是独立编译模式，不触碰正式用户数据。
/// </summary>
public sealed partial class MainWindow
{
    public bool IsPreview => App.IsPreview;
    private CoreClient? _core;
    private WindowsIntegration? _system;
    private JsonObject _savedConfig = new();
    private readonly SemaphoreSlim _saveGate = new(1, 1);
    internal Task ClosedTicketSettingsSave { get; set; } = Task.CompletedTask;
    private readonly ReportOpener _reportOpener = new();
    private bool _syncSettings, _exiting, _allowClose, _starting;
    private Task? _historyRefresh;
    private readonly HashSet<string> _startupCompletions = [];
    private sealed record RuntimeFolderStatus(string Path, string State, string Mode, string Error);
    private RuntimeFolderStatus[] _monitorFolders = [];
    private bool _monitorEnabled, _monitorStatusReceived;
    public bool RuntimeReady => IsPreview || (!_starting && !_serviceInterrupted && !_exiting && _core != null);

    private void InitializeRuntime()
    {
        Feedback("");
        AppWindow.Closing += RuntimeClosing;
        WatchFolders.CollectionChanged += (_, _) => { if (!_syncSettings) _ = SaveSettingsSafelyAsync(); };
        try
        {
            _system = new WindowsIntegration(WinRT.Interop.WindowNative.GetWindowHandle(this));
            _system.Log += AppendLog;
            _system.AlertChanged += UpdateFloatingBall;
            _system.Show += ShowRuntimeWindow;
            _system.Settings += () => { ShowRuntimeWindow(); ShowSettings(); };
            _system.Pause += () => ToggleMonitor_Click(this, new RoutedEventArgs());
            _system.Exit += () => _ = ExitRuntimeAsync();
            _system.Shortcut += () =>
            {
                if (Settings.ShortcutAction == 1) ShowRuntimeWindow();
                else if (Tasks.Where(t => t.State == TaskState.Succeeded).OrderByDescending(t => t.SortTime).FirstOrDefault() is { } task) OpenTaskFolder(task);
                else { AppendLog("还没有可打开的结果。"); ShowRuntimeWindow(); }
            };
        }
        catch (Exception ex) { App.Diagnostics?.Write("系统集成启动失败", ex); AppendLog($"系统集成启动失败：{ex.Message}"); Feedback(ex.Message, error: true); }
        _ = StartCoreAsync();
    }
    public void ShowRuntimeWindow()
    {
        AppWindow.Show();
        _system?.ClearAlert();
        foreach (var task in Tasks.Where(t => t.State == TaskState.Running)) task.RefreshTiming();
        if (AppWindow.Presenter is OverlappedPresenter presenter) presenter.Restore();
        Activate(); WindowsIntegration.SetForegroundWindow(WinRT.Interop.WindowNative.GetWindowHandle(this));
        UpdateFloatingBall();
        RequestLogScroll();
        _ = RefreshRuntimeHistoryAsync();
    }
    private void RuntimeClosing(AppWindow sender, AppWindowClosingEventArgs args)
    {
        if (_allowClose) return;
        args.Cancel = true;
        if (Settings.CloseMode == 0 && _system != null && !_exiting)
        { AppWindow.Hide(); }
        else _ = ExitRuntimeAsync();
    }
    private async Task ExitRuntimeAsync()
    {
        if (_exiting) return;
        // 先发起最后一次保存，再关闭编辑入口；保存队列等待期间核心仍然存活。
        var backgroundSave = FlushBackgroundSaveAsync();
        var ticketSave = _settingsWindow?.FlushTicketGapAsync() ?? Task.CompletedTask;
        _exiting = true;
        _updatePrompts.Clear(); _updatePromptTimer.Stop();
        _updateWindow?.CloseForExit(); _updateWindow = null;
        App.Diagnostics?.Write("开始退出程序");
        _floatingBall?.Dispose(); _floatingBall = null;
        _settingsWindow?.Close();
        await ShutdownCloudAsync();
        if (_tickets != null) await _tickets.DisposeAsync();
        await backgroundSave;
        await ticketSave;
        await ClosedTicketSettingsSave;
        if (_appearanceWork != null)
        {
            try { await _appearanceWork; }
            catch (Exception ex) { AppendLog($"退出前结束外观操作：{ex.Message}"); }
        }
        await _saveGate.WaitAsync(); _saveGate.Release();
        if (_core != null) await _core.DisposeAsync();
        _system?.Dispose();
        if (App.Instance != null) await App.Instance.DisposeAsync();
        App.Diagnostics?.Write("已完成分析服务及托盘清理，准备关闭窗口");
        _allowClose = true; Close();
    }
    private async Task StartCoreAsync()
    {
        if (_starting || _exiting) return;
        var recovering = _serviceInterrupted;
        _starting = true;
        if (recovering) Feedback("");
        // 初始化可能先推送历史事件；只登记启动服务之前已有的窗口任务。
        var retainedTasks = Tasks.ToArray();
        _monitorStatusReceived = false;
        _monitorFolders = [];
        UpdateMonitorStatus();
        try
        {
            if (_core != null) await _core.DisposeAsync();
            _core = new CoreClient();
            _core.Event += (kind, data) => DispatcherQueue.TryEnqueue(() => ApplyCoreEvent(kind, data));
            _core.Disconnected += reason => DispatcherQueue.TryEnqueue(() =>
            {
                _serviceInterrupted = true;
                _serviceError = reason;
                App.Diagnostics?.Write($"分析服务中断：{reason}");
                SetArchiveBusy(false);
                _settingsWindow?.CompleteCleanup("分析服务已停止，请恢复服务后重新核对清理结果。");
                foreach (var task in Tasks.Where(t => t.State is TaskState.Running or TaskState.Waiting))
                { task.StopTiming(); task.State = TaskState.Interrupted; task.Error = reason; task.Refresh(); }
                UpdateDurationTimer();
                foreach (var completed in Tasks.Where(t => t.State == TaskState.Succeeded)) CheckReport(completed);
                AppendLog(reason); UpdateMonitorStatus();
            });
            var state = await _core.StartAsync(Argument("data-dir"));
            ApplyCoreConfig(state.GetProperty("config"));
            if (!_monitorStatusReceived && state.TryGetProperty("monitor_status", out var monitor)) ApplyMonitorStatus(monitor);
            // 恢复的是当前窗口内存任务的登记，不恢复队列；新核心继续按任务 ID 校验删除。
            foreach (var retained in retainedTasks)
            {
                try
                {
                    var restored = await _core.RequestAsync("restore", new { task = new {
                        id = retained.Id, source = retained.Source, output = retained.Output, directory = retained.IsDirectoryInput,
                        time = retained.Time.ToUniversalTime(), state = retained.State.ToString().ToLowerInvariant(),
                        extracted_at = retained.ExtractedAt?.ToUniversalTime(), historical = retained.Historical, suppress_auto_open = retained.SuppressAutoOpen,
                        output_state = retained.OutputState,
                        stage = retained.Stage, error = retained.Error, summary = retained.Summary,
                        elapsed_ms = retained.ElapsedMilliseconds, attempt = retained.Attempt,
                        report_state = retained.ReportState.ToString().ToLowerInvariant(),
                        report_info = retained.ReportInfo == null ? null : new {
                            size = retained.ReportInfo.Size, write_time = retained.ReportInfo.WriteTime, identity = retained.ReportInfo.Identity
                        }
                    }});
                    ApplyCoreTask(restored, false);
                }
                catch (Exception ex) { AppendLog($"任务登记失败，文件已保留：{retained.Name}；{ex.Message}"); }
            }
            // 登记后再取最终快照，避免把已经被合并的初始化历史重新加回列表。
            if (retainedTasks.Length > 0) state = await _core.RequestAsync("snapshot");
            foreach (var task in state.GetProperty("tasks").EnumerateArray()) ApplyCoreTask(task, false);
            foreach (var completed in Tasks.Where(t => t.State == TaskState.Succeeded)) CheckReport(completed);
            await RestoreClientArtifactsAsync();
            _serviceInterrupted = false;
            _serviceError = "";
            if (recovering) Feedback("");
            await _core.RequestAsync("monitor", new { enabled = Settings.MonitorEnabled });
            UpdateMonitorStatus(); RefreshEmptyState();
        }
        catch (Exception ex) { App.Diagnostics?.Write("分析服务启动失败", ex); _serviceInterrupted = true; _serviceError = ex.Message; AppendLog($"启动分析服务失败：{ex.Message}"); Feedback(ex.Message, error: true); UpdateMonitorStatus(); }
        finally
        {
            // 首次任务事件可能早于 initialize 回复，完成后动作须等真实配置加载完毕，
            // 不能用界面默认值覆盖已有“不自动打开”选择。恢复失败则不打开任何结果。
            _starting = false;
            // 静默启动时窗口尚未 Loaded，监控界面的刷新会提前返回，球体仍需结束初始化。
            UpdateFloatingBall();
            UpdateMonitorStatus();
            if (!_serviceInterrupted)
                foreach (var id in _startupCompletions)
                    if (Tasks.FirstOrDefault(t => t.Id == id && t.State == TaskState.Succeeded) is { } completed)
                        OpenCompletedTask(completed);
            _startupCompletions.Clear();
            InitializeUpdates();
            // 更新重启同样只建立已有文件清单；版本参数不授予全目录补扫资格。
            _ = ProcessShellInputsAsync();
        }
    }
    private void ApplyCoreEvent(string kind, JsonElement data)
    {
        if (_exiting) return;
        switch (kind)
        {
            case "monitor_status": ApplyMonitorStatus(data); break;
            case "task": ApplyCoreTask(data); break;
            case "archive_progress": ApplyArchiveProgress(data); break;
            case "archive_done": ApplyArchiveDone(data); break;
            case "archive_batch_done": SetArchiveBusy(false); break;
            case "alert":
                if (MainWindowForeground) break; // 前台由任务状态承接；后台即使窗口仍可见，也使用球体或系统通知。
                // 右键任务的失败已随 task 事件发出普通提示，不再重复发送告警通知。
                var alertSource = data.GetProperty("source").GetString() ?? "";
                if (_shellTaskSources.Contains(alertSource)) break;
                var alertMessage = data.GetProperty("error").GetString() ?? "";
                var inFloatingBall = _floatingBall?.ShowNotice(Path.GetFileName(alertSource) + "\n" + alertMessage) == true;
                _system?.NotifyAlert(alertSource, alertMessage, !inFloatingBall);
                break;
            case "log":
                var line = data.GetProperty("text").GetString() ?? "";
                AppendLog(line);
                var id = data.GetProperty("task_id").GetString();
                if (Tasks.FirstOrDefault(t => t.Id == id) is { } task) task.Log += line + "\n";
                break;
            case "removed":
                _taskPresentation.Remove(data.GetString()!);
                if (Tasks.FirstOrDefault(t => t.Id == data.GetString()) is { } removed) Tasks.Remove(removed);
                foreach (var result in Tasks.Where(t => !t.IsClientExtract && t.State == TaskState.Succeeded && t.ReportState == ReportState.Available && !File.Exists(t.Report)))
                { result.ReportState = ReportState.Missing; result.Refresh(); }
                RefreshEmptyState(); break;
            case "client_artifacts_removed":
                _cloudTransfers?.ArtifactsRemoved(data.EnumerateArray().Select(p => p.GetString() ?? ""));
                break;
            case "clean_done":
                Feedback(data.GetString() ?? "清理完成");
                _settingsWindow?.CompleteCleanup(data.GetString() ?? "清理完成");
                break;
        }
    }
    private void ApplyMonitorStatus(JsonElement data)
    {
        _monitorEnabled = data.GetProperty("enabled").GetBoolean();
        _monitorFolders = data.GetProperty("folders").EnumerateArray().Select(folder => new RuntimeFolderStatus(
            folder.GetProperty("path").GetString() ?? "", folder.GetProperty("state").GetString() ?? "initializing",
            folder.GetProperty("mode").GetString() ?? "polling", folder.GetProperty("error").GetString() ?? "")).ToArray();
        _monitorStatusReceived = true;
        UpdateMonitorStatus();
    }
    /// <summary>
    /// 状态仅取核心的已生效快照，不用待保存的目录/开关冒充监控成功。
    /// 目录错误显示在任务之外的状态提示中，后台变化不会弹窗或抢焦点。
    /// </summary>
    private void UpdateRuntimeMonitorStatus()
    {
        foreach (var task in Tasks)
        {
            var busy = _archiveBusy || !RuntimeReady;
            if (task.ArchiveBusy != busy) { task.ArchiveBusy = busy; task.Refresh(); }
        }
        var count = _monitorFolders.Length;
        var initializing = _starting || !_monitorStatusReceived || _monitorFolders.Any(f => f.State == "initializing");
        var faulted = _monitorFolders.Any(f => f.State is "partial" or "unavailable");
        var active = RuntimeReady && !initializing && !faulted && _monitorEnabled && count > 0;
        var label = _serviceInterrupted ? "服务已停止" : initializing ? "正在初始化" : count == 0 ? "未配置监控" :
            !_monitorEnabled ? "已暂停" : faulted ? (_monitorFolders.All(f => f.State == "unavailable") ? "监控不可用" : "部分可用") : "监控中";
        // 全局服务错误只在底栏出现；监控入口保留位置和读屏状态，不重复报警。
        var displayLabel = _serviceInterrupted ? "自动监控" : label;
        MonitorStatusText.Text = count > 0 ? $"{displayLabel} · {count} 个文件夹" : displayLabel;
        MonitorActiveDot.Visibility = active ? Visibility.Visible : Visibility.Collapsed;
        MonitorInactiveDot.Visibility = !active && (_serviceInterrupted || !faulted) ? Visibility.Visible : Visibility.Collapsed;
        MonitorErrorIcon.Visibility = !_serviceInterrupted && faulted ? Visibility.Visible : Visibility.Collapsed;
        AutomationProperties.SetName(MonitorButton, $"自动监控：{(count > 0 ? $"{label} · {count} 个文件夹" : label)}");
        ToolTipService.SetToolTip(MonitorButton, count == 0 ? "设置监控文件夹" : string.Join("\n", _monitorFolders.Select(f =>
            $"{f.Path}\n{(f.Error.Length > 0 ? f.Error : f.State == "initializing" ? "正在登记已有日志包" : f.Mode == "polling" ? "兼容轮询，每 10 秒核对" : "原生事件监听")}")));
        ToggleMonitor.Text = _monitorEnabled ? "暂停监控" : "启用监控";
        ToggleMonitor.Icon = new SymbolIcon(_monitorEnabled ? Symbol.Pause : Symbol.Play);
        ToggleMonitor.IsEnabled = RuntimeReady && count > 0;
        ScanMonitor.IsEnabled = RuntimeReady && _monitorEnabled && count > 0;
        CompletionOptions.IsEnabled = RuntimeReady;
        RefreshFeedback();
        _settingsWindow?.RefreshRuntimeState();
        UpdateFloatingBall();
    }
    private void ApplyCoreTask(JsonElement data, bool activityEvent = true)
    {
        string Text(string key) => CoreTaskJson.ReadString(data, key);
        var id = Text("id");
        if (_taskPresentation.IsRemoved(id)) return;
        var task = Tasks.FirstOrDefault(t => t.Id == id);
        var isNew = task == null;
        task ??= new TaskItem { Id = id, Source = Text("source"), Output = Text("output"), IsDirectoryInput = data.GetProperty("directory").GetBoolean(), Time = data.GetProperty("time").GetDateTime().ToLocalTime() };
        var previous = task.State;
        var state = Text("state") switch { "running" => TaskState.Running, "succeeded" => TaskState.Succeeded, "failed" => TaskState.Failed, "interrupted" => TaskState.Interrupted, _ => TaskState.Waiting };
        int? attempt = data.TryGetProperty("attempt", out var processingAttempt) ? processingAttempt.GetInt32() : null;
        if (!isNew && !TaskPresentation.CanApply(previous, task.Attempt, state, attempt, activityEvent)) return;
        if (state is TaskState.Waiting or TaskState.Running && (previous != state || attempt > task.Attempt))
        { task.Feedback.Clear(); task.ResolvedDeviceSerial = ""; }
        task.State = state;
        task.Source = Text("source");
        task.DeviceSerial = CoreTaskJson.ReadString(data, "device_serial", optional: true);
        task.ProcessingKind = CoreTaskJson.ReadString(data, "processing_kind", optional: true);
        var cloudType = CoreTaskJson.ReadString(data, "log_type_label", optional: true);
        if (cloudType.Length == 0 && !task.IsClientExtract) cloudType = CloudHistory.TypeForPath(task.Source);
        if (task.IsClientExtract || cloudType.Length > 0) task.SourceTypeLabel = cloudType;
        else if (task.DeviceSerial.Length > 0 && task.SourceTypeLabel.Length == 0) task.SourceTypeLabel = "固件";
        task.CoreCanArchive = data.TryGetProperty("can_archive", out var canArchive) && canArchive.GetBoolean();
        task.ArchiveState = data.TryGetProperty("archive_state", out var archiveState) ? archiveState.GetString() ?? "" : "";
        task.ArchiveHint = data.TryGetProperty("archive_hint", out var archiveHint) ? archiveHint.GetString() ?? "" : "归档服务尚未就绪";
        task.ArchiveBusy = _archiveBusy || !RuntimeReady;
        task.CoreCanDelete = data.TryGetProperty("can_delete", out var canDelete) ? canDelete.GetBoolean() : null;
        task.Time = data.GetProperty("time").GetDateTime().ToLocalTime();
        task.ExtractedAt = data.TryGetProperty("extracted_at", out var extracted) && extracted.ValueKind == JsonValueKind.String ? extracted.GetDateTime().ToLocalTime() : null;
        task.Historical = data.TryGetProperty("historical", out var historical) && historical.GetBoolean();
        task.PresentationOrder = _taskPresentation.Observe(task.Id, task.State, task.Historical, activityEvent);
        task.SuppressAutoOpen = data.TryGetProperty("suppress_auto_open", out var suppressAutoOpen) && suppressAutoOpen.GetBoolean();
        task.OutputState = data.TryGetProperty("output_state", out var outputState) ? outputState.GetString() ?? "available" : "available";
        task.Stage = Text("stage"); task.Error = Text("error"); task.Summary = Text("summary"); task.Output = Text("output");
        // 兼容缺少计时字段的旧快照；新核心同时提供失败、重试及处理中累计值。
        task.UpdateTiming(data.TryGetProperty("elapsed_ms", out var elapsed) ? elapsed.GetInt64() : task.ElapsedMilliseconds,
            attempt ?? task.Attempt);
        if (isNew || Text("log").Length > 0) task.Log = Text("log");
        if (data.TryGetProperty("report_info", out var report) && report.ValueKind == JsonValueKind.Object)
            task.ReportInfo = new ReportInfo(report.GetProperty("size").GetInt64(), report.GetProperty("write_time").GetInt64(), report.GetProperty("identity").GetString()!);
        task.ReportState = Text("report_state") switch
        {
            "updated" => ReportState.Updated, "missing" => ReportState.Missing, "cleaned" => ReportState.Cleaned,
            "uncertain" => ReportState.Uncertain, "available" => ReportState.Available,
            _ => task.State == TaskState.Succeeded ? ReportState.Uncertain : ReportState.Available
        };
        if (task.IsClientExtract) task.ReportState = ReportState.Available;
        if (isNew) Tasks.Add(task);
        if (task.State == TaskState.Running)
            foreach (var old in Tasks.Where(t => t != task && t.State == TaskState.Succeeded && string.Equals(t.Output, task.Output, StringComparison.OrdinalIgnoreCase)))
            { old.ReportState = ReportState.Uncertain; old.Refresh(); }
        // 恢复后的核心不持有旧会话任务，前端仍需把保留的旧结果标记为已更新。
        if (!task.Historical && task.State == TaskState.Succeeded && task.ReportState == ReportState.Available && (isNew || previous != TaskState.Succeeded))
            foreach (var old in Tasks.Where(t => t != task && t.State == TaskState.Succeeded && string.Equals(t.Output, task.Output, StringComparison.OrdinalIgnoreCase)))
            { old.ReportState = ReportState.Updated; old.Refresh(); }
        task.Refresh(); RequestTaskRefresh();
        if (!task.Historical && task.State == TaskState.Failed && previous != TaskState.Failed) ReportShellTaskFailure(task.Source, task.Error);
        if (!task.Historical && task.State == TaskState.Succeeded && (isNew || previous != TaskState.Succeeded))
        {
            _shellTaskSources.Remove(task.Source);
            if (_starting) _startupCompletions.Add(task.Id);
            else OpenCompletedTask(task);
        }
    }
    private void OpenCompletedTask(TaskItem task)
    {
        if (task.SuppressAutoOpen) return;
        if (task.IsClientExtract) { if (Settings.CompletionMode != 0) OpenTaskFolder(task); return; }
        if (Settings.CompletionMode is 1 or 3) OpenTaskReport(task);
        if (Settings.CompletionMode is 2 or 3) OpenTaskFolder(task);
    }
    public async Task<JsonElement> CoreRequestAsync(string method, object? args = null)
    {
        if (_core == null) throw new IOException("分析服务尚未就绪，请稍后重试。");
        return await _core.RequestAsync(method, args);
    }
    public async Task RuntimeScanAsync()
    {
        try { await CoreRequestAsync("scan"); Feedback("已请求扫描"); }
        catch (Exception ex) { Feedback(ex.Message, error: true); AppendLog(ex.Message); }
    }
    // 拖入、文件选择、Shell 与任务重做共用明确手动意图；成功历史不拦截，活动去重仍由核心执行。
    private Task<JsonElement> RequestManualAnalysisAsync(string[] paths) =>
        CoreRequestAsync("enqueue", new { paths, mode = "reanalyze" });

    private async Task EnqueueInputsAsync(string[] paths, bool floatingBall = false, TaskItem? owner = null)
    {
        try
        {
            var result = await RequestManualAnalysisAsync(paths);
            var message = $"已加入 {result.GetInt32()} 个任务";
            if (result.GetInt32() < paths.Distinct(StringComparer.OrdinalIgnoreCase).Count())
                message += "；正在分析或已排队的输入不会重复添加，未接收的输入请检查路径及当前操作状态";
            if (owner == null) Feedback(message);
            else if (result.GetInt32() == 0) TaskFeedback(owner, "未重复加入", message);
            // 悬浮球用真实等待/运行状态反馈入队成功，避免六秒确认提示遮住整个短任务。
            if (floatingBall) UpdateFloatingBall();
        }
        catch (Exception ex)
        {
            if (owner != null) TaskFeedback(owner, "重试未开始", ex.Message);
            else { Feedback(ex.Message, error: true); AppendLog(ex.Message); }
            if (floatingBall) _floatingBall?.ShowNotice(ex.Message);
        }
    }
    private async void OpenTaskReport(TaskItem task)
    {
        if (task.Cloud != null) return;
        if (IsPreview) { TaskFeedback(task, "示例报告", task.Report); return; }
        if (!CheckReport(task))
        {
            TaskFeedback(task, "报告不可用", task.ReportState switch {
                ReportState.Updated => "报告已更新，请打开最新任务的报告。",
                ReportState.Missing => "报告不存在，请重新分析。",
                ReportState.Cleaned => "报告已清理，请重新分析。",
                _ => "报告归属无法确认，请重新分析。"
            });
            return;
        }
        try { await _reportOpener.OpenAsync(task.Report, task.ReportInfo!); }
        catch (Exception ex)
        {
            CheckReport(task);
            TaskFeedback(task, "打开报告失败", ex.Message);
        }
    }
    private static bool CheckReport(TaskItem task)
    {
        if (task.IsClientExtract || task.OutputState == "unavailable") return false;
        if (!File.Exists(task.Report))
        {
            if (task.ReportState != ReportState.Cleaned) task.ReportState = ReportState.Missing;
            task.Refresh(); return false;
        }
        if (task.ReportState != ReportState.Available) return false;
        try { if (task.ReportInfo != null && ReportFile.Read(task.Report) == task.ReportInfo) return true; }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { }
        task.ReportState = ReportState.Uncertain; task.Refresh(); return false;
    }
    private async void OpenTaskFolder(TaskItem task)
    {
        if (task.Cloud != null) return;
        if (IsPreview) { TaskFeedback(task, "示例目录", task.Output); return; }
        await RefreshRuntimeHistoryAsync();
        if (task.OutputState == "unavailable") { TaskFeedback(task, "目录不可访问", "解压目录暂不可访问，请检查磁盘、网络或访问权限。"); return; }
        if (!Directory.Exists(task.Output)) { TaskFeedback(task, "目录不存在", "解压文件夹不存在，请重新分析。"); return; }
        OpenRuntimePath(task.Output, task);
    }
    /// <summary>窗口激活时后台核验历史；并发激活共用一次刷新，不增加轮询计时器。</summary>
    private Task RefreshRuntimeHistoryAsync()
    {
        if (!RuntimeReady || IsPreview) return Task.CompletedTask;
        // 打开目录也等待正在进行的核验，避免激活事件与用户点击并发时读取旧状态。
        if (_historyRefresh is { IsCompleted: false }) return _historyRefresh;
        return _historyRefresh = RefreshHistoryCoreAsync();
    }
    private async Task RefreshHistoryCoreAsync()
    {
        try
        {
            var state = await CoreRequestAsync("snapshot");
            foreach (var task in state.GetProperty("tasks").EnumerateArray()) ApplyCoreTask(task, false);
            RequestTaskRefresh();
        }
        catch (Exception ex) { AppendLog($"刷新任务记录失败：{ex.Message}"); }
    }
    private void OpenRuntimePath(string path, TaskItem? task = null)
    {
        try { Process.Start(new ProcessStartInfo(path) { UseShellExecute = true }); }
        catch (Exception ex) { if (task != null) TaskFeedback(task, "打开失败", ex.Message); else { Feedback($"打开失败：{ex.Message}", error: true); AppendLog($"打开失败：{path}；{ex.Message}"); } }
    }
    private async Task RemoveTasksAsync(TaskItem[] selected)
    {
        var targets = selected.Where(t => t.Cloud == null && t.CanRemove).ToArray();
        if (targets.Length == 0) return;
        try
        {
            await CoreRequestAsync("remove", new { task_ids = targets.Select(t => t.Id).ToArray() });
            foreach (var task in targets) { _taskPresentation.Remove(task.Id); Tasks.Remove(task); AppendLog($"已移除任务：{task.Name}，文件保留。"); }
            RefreshEmptyState();
        }
        catch (Exception ex) { OperationFeedback(targets, "移除未完成", ex.Message); }
    }
    private async Task DeleteTasksAsync(TaskItem[] selected, int scope)
    {
        try
        {
            await CoreRequestAsync("delete", new { task_ids = selected.Where(t => t.CanDelete).Select(t => t.Id).ToArray(), scope });
            Feedback("删除完成");
        }
        catch (Exception ex) { OperationFeedback(selected, "删除未完成", ex.Message); }
    }

    private void RuntimeSettingChanged(string? property)
    {
        if (_syncSettings || _starting) return;
        if (property == nameof(PreviewSettings.BackgroundTransparency)) { QueueBackgroundSave(); return; }
        if (property is nameof(PreviewSettings.Ctrl) or nameof(PreviewSettings.Alt) or nameof(PreviewSettings.Shift) or nameof(PreviewSettings.Win) or nameof(PreviewSettings.Key) or nameof(PreviewSettings.AppliedShortcut) or nameof(PreviewSettings.Theme)) return;
        _ = SaveSettingsSafelyAsync();
    }
    private async Task<bool> SaveSettingsSafelyAsync()
    {
        try { await SaveSettingsAsync(); return true; }
        catch (Exception ex)
        {
            AppendLog($"设置未保存：{ex.Message}"); _floatingBall?.ShowNotice($"设置未保存：{ex.Message}");
            _settingsWindow?.ShowRuntimeFeedback($"保存设置失败：{ex.Message}");
            return false;
        }
    }
    private JsonObject CandidateConfig(bool shortcut)
    {
        // 已移除的 WinUI 选项 recent_count、clean_sources 沿用旧值，不以界面默认值覆盖。
        var next = (JsonObject)_savedConfig.DeepClone();
        next["watch_dirs"] = JsonSerializer.SerializeToNode(WatchFolders.ToArray());
        next["monitor_enabled"] = Settings.MonitorEnabled;
        next["archive_dir"] = Settings.ArchiveDirectory;
        next["autostart"] = Settings.Autostart; next["close_to_tray"] = Settings.CloseMode == 0;
        next["open_mode"] = new[] { "none", "report", "folder", "both" }[Settings.CompletionMode];
        next["recent_sort"] = Settings.SortOrder == 1 ? "old" : "new";
        next["cloud_query_days"] = Settings.CloudQueryDays;
        next["cloud_list_type"] = Settings.CloudListType;
        next["cloud_expand_list"] = Settings.CloudExpandList;
        next["cloud_serial_history_limit"] = Settings.CloudSerialHistoryLimit;
        next["cloud_download_dir"] = Settings.CloudDownloadDirectory;
        next["ticket_reminder_gap"] = Settings.TicketReminderGap;
        next["ticket_resume_reminder_enabled"] = Settings.TicketResumeReminderEnabled;
        next["ticket_comparison_mode"] = Settings.TicketComparisonMode;
        next["ticket_excluded_shifts"] = JsonSerializer.SerializeToNode(Settings.TicketExcludedShifts);
        next["clean_enabled"] = Settings.CleanupEnabled; next["clean_days"] = (int)Settings.RetentionDays;
        next["update_check"] = Settings.UpdateCheck;
        next["ui_theme"] = Settings.ThemeId; next["ui_background"] = Settings.Background;
        next["ui_background_transparency"] = Settings.BackgroundTransparency;
        next["floating_ball_enabled"] = Settings.FloatingBallEnabled;
        next["floating_ball_position"] = JsonSerializer.SerializeToNode(Settings.FloatingBallPosition);
        next["hotkey_enabled"] = Settings.ShortcutEnabled; next["hotkey_action"] = Settings.ShortcutAction == 1 ? "list" : "open";
        if (shortcut)
        { next["hotkey_ctrl"] = Settings.Ctrl; next["hotkey_alt"] = Settings.Alt; next["hotkey_shift"] = Settings.Shift; next["hotkey_win"] = Settings.Win; next["hotkey_key"] = Settings.Key; }
        return next;
    }
    public async Task SaveSettingsAsync(bool shortcut = false, string? background = null, string? theme = null, string? updateSource = null, int? ticketGap = null, bool? ticketResume = null, string? ticketMode = null, string[]? ticketExcluded = null, string? cloudDirectory = null)
    {
        if (_syncSettings) return;
        if (!RuntimeReady) throw new IOException("分析服务尚未就绪，请稍后修改设置。");
        await _saveGate.WaitAsync();
        var previous = (JsonObject)_savedConfig.DeepClone();
        JsonObject? next = null;
        try
        {
            next = CandidateConfig(shortcut);
            if (background != null) next["ui_background"] = background;
            if (theme != null) next["ui_theme"] = theme;
            if (updateSource != null) next["tool_store_url"] = updateSource;
            if (ticketGap != null) next["ticket_reminder_gap"] = ticketGap.Value;
            if (ticketResume != null) next["ticket_resume_reminder_enabled"] = ticketResume.Value;
            if (ticketMode != null) next["ticket_comparison_mode"] = ticketMode;
            if (ticketExcluded != null) next["ticket_excluded_shifts"] = JsonSerializer.SerializeToNode(ticketExcluded);
            if (cloudDirectory != null)
            {
                // 新目录与默认位置一次提交，保存失败不能留下只加监控或只改下载位置的半次操作。
                next["cloud_download_dir"] = cloudDirectory;
                var roots = next["watch_dirs"]!.Deserialize<string[]>()!;
                if (!roots.Contains(cloudDirectory, StringComparer.OrdinalIgnoreCase))
                    next["watch_dirs"] = JsonSerializer.SerializeToNode(roots.Append(cloudDirectory).ToArray());
            }
            ApplySystemConfig(next, previous);
            var saved = await CoreRequestAsync("config", new { config = next });
            _savedConfig = JsonNode.Parse(saved.GetRawText())!.AsObject();
            _syncSettings = true;
            try
            {
                if (cloudDirectory != null && !WatchFolders.Contains(cloudDirectory, StringComparer.OrdinalIgnoreCase)) WatchFolders.Add(cloudDirectory);
                Settings.CloudDownloadDirectory = _savedConfig["cloud_download_dir"]?.GetValue<string>() ?? "";
            }
            finally { _syncSettings = false; }
            // 保存成功后才裁剪本地历史，落盘失败回滚设置时不能提前丢掉记录。
            if (previous["cloud_serial_history_limit"]?.GetValue<int>() != _savedConfig["cloud_serial_history_limit"]?.GetValue<int>())
                TrimCloudSerials(_savedConfig["cloud_serial_history_limit"]?.GetValue<int>() ?? 5);
            if (ticketGap != null || ticketResume != null || ticketMode != null || ticketExcluded != null)
            {
                _syncSettings = true;
                try
                {
                    if (ticketMode != null) Settings.TicketComparisonMode = ticketMode;
                    if (ticketExcluded != null) Settings.TicketExcludedShifts = ticketExcluded;
                    if (ticketGap != null) Settings.TicketReminderGap = ticketGap.Value;
                    if (ticketResume != null) Settings.TicketResumeReminderEnabled = ticketResume.Value;
                }
                finally { _syncSettings = false; }
                UpdateTickets();
            }
            if (updateSource != null)
            {
                _syncSettings = true;
                try { Settings.ToolStoreURL = updateSource; }
                finally { _syncSettings = false; }
            }
            if (theme != null)
            {
                // 当前主题删除前先持久化默认选择，成功后才通知外观，避免重复自动保存。
                _syncSettings = true;
                try { Settings.ThemeId = theme; }
                finally { _syncSettings = false; }
                UpdateFloatingBall();
            }
            if (background != null)
            {
                // 在保存队列释放前发布新背景，避免其它设置保存到尚未提交的图片副本。
                _syncSettings = true;
                try { Settings.Background = background; }
                finally { _syncSettings = false; }
            }
            if (previous["ui_background"]?.GetValue<string>() is { Length: > 0 } oldBackground &&
                oldBackground != _savedConfig["ui_background"]?.GetValue<string>()) RemoveBackgroundCopy(oldBackground);
            if (shortcut) Settings.AppliedShortcut = ShortcutLabel(_savedConfig);
            Feedback("");
            _settingsWindow?.ShowRuntimeFeedback("");
        }
        catch (Exception ex)
        {
            _backgroundSaveTimer.Stop(); _backgroundDirty = false;
            try { if (next != null) ApplySystemConfig(previous, next); } catch (Exception restore) { AppendLog($"恢复系统设置失败：{restore.Message}"); }
            ApplyCoreConfig(JsonSerializer.SerializeToElement(previous));
            Feedback($"保存设置失败：{ex.Message}", error: true);
            _settingsWindow?.ShowRuntimeFeedback($"保存设置失败：{ex.Message}");
            throw;
        }
        finally { _saveGate.Release(); }
    }
    private void ApplySystemConfig(JsonObject config, JsonObject previous)
    {
        bool Flag(string name) => config[name]?.GetValue<bool>() ?? false;
        _system?.ApplyShortcut(Flag("hotkey_enabled"), Flag("hotkey_ctrl"), Flag("hotkey_alt"), Flag("hotkey_shift"), Flag("hotkey_win"), config["hotkey_key"]?.GetValue<string>() ?? "O");
        if (config["autostart"]?.GetValue<bool>() != previous["autostart"]?.GetValue<bool>())
            WindowsIntegration.SetStartup(Flag("autostart"));
    }
    private static string ShortcutLabel(JsonObject config)
    {
        var parts = new List<string>();
        foreach (var part in new[] { ("hotkey_ctrl", "Ctrl"), ("hotkey_alt", "Alt"), ("hotkey_shift", "Shift"), ("hotkey_win", "Win") })
            if (config[part.Item1]?.GetValue<bool>() == true) parts.Add(part.Item2);
        parts.Add(config["hotkey_key"]?.GetValue<string>() ?? "O");
        return string.Join(" + ", parts);
    }
    private void ApplyCoreConfig(JsonElement config)
    {
        _syncSettings = true;
        try
        {
            var c = JsonNode.Parse(config.GetRawText())!.AsObject(); _savedConfig = c;
            Settings.ThemeId = WindowAppearance.NormalizeTheme(c["ui_theme"]?.GetValue<string>());
            Settings.Background = c["ui_background"]?.GetValue<string>() ?? "";
            var transparency = c["ui_background_transparency"]?.GetValue<int>() ?? 80;
            Settings.BackgroundTransparency = transparency is >= 0 and <= 100 ? transparency : 80;
            Settings.ArchiveDirectory = c["archive_dir"]?.GetValue<string>() ?? "";
            Settings.FloatingBallEnabled = c["floating_ball_enabled"]?.GetValue<bool>() ?? true;
            var position = c["floating_ball_position"]?.Deserialize<FloatingBallPosition>();
            Settings.FloatingBallPosition = position is { Monitor.Length: > 0 } && double.IsFinite(position.X) && double.IsFinite(position.Y) ? position : null;
            bool Flag(string key) => c[key]?.GetValue<bool>() ?? false;
            Settings.MonitorEnabled = c["monitor_enabled"]?.GetValue<bool>() ?? true;
            Settings.Autostart = Flag("autostart"); Settings.CloseMode = Flag("close_to_tray") ? 0 : 1;
            Settings.CompletionMode = Array.IndexOf(new[] { "none", "report", "folder", "both" }, c["open_mode"]?.GetValue<string>() ?? "report");
            if (Settings.CompletionMode < 0) Settings.CompletionMode = 1;
            Settings.SortOrder = c["recent_sort"]?.GetValue<string>() == "old" ? 1 : 0;
            var cloudDays = c["cloud_query_days"]?.GetValue<int>() ?? 1;
            Settings.CloudQueryDays = CloudLogDefaults.ValidDays(cloudDays) ? cloudDays : 1;
            var cloudType = c["cloud_list_type"]?.GetValue<string>() ?? "firmware";
            Settings.CloudListType = CloudLogDefaults.ValidType(cloudType) ? cloudType : "firmware";
            Settings.CloudExpandList = Flag("cloud_expand_list");
            var serialLimit = c["cloud_serial_history_limit"]?.GetValue<int>() ?? 5;
            Settings.CloudSerialHistoryLimit = ProAdminRecentSerials.ValidLimit(serialLimit) ? serialLimit : 5;
            Settings.CloudDownloadDirectory = c["cloud_download_dir"]?.GetValue<string>() ?? "";
            Settings.TicketReminderGap = Math.Clamp(c["ticket_reminder_gap"]?.GetValue<int>() ?? 2, 0, 100);
            Settings.TicketResumeReminderEnabled = Flag("ticket_resume_reminder_enabled");
            Settings.TicketComparisonMode = c["ticket_comparison_mode"]?.GetValue<string>() ?? "same_shift";
            Settings.TicketExcludedShifts = c["ticket_excluded_shifts"]?.Deserialize<string[]>() ?? [];
            Settings.CleanupEnabled = Flag("clean_enabled"); Settings.RetentionDays = Math.Clamp(c["clean_days"]?.GetValue<int>() ?? 3, 1, 90);
            Settings.UpdateCheck = c["update_check"]?.GetValue<bool>() ?? true;
            // 默认地址由核心配置层提供；显式空值表示停用更新服务。
            Settings.ToolStoreURL = c["tool_store_url"]?.GetValue<string>()?.Trim() ?? "";
            Settings.ShortcutEnabled = Flag("hotkey_enabled"); Settings.ShortcutAction = c["hotkey_action"]?.GetValue<string>() == "list" ? 1 : 0;
            Settings.Ctrl = Flag("hotkey_ctrl"); Settings.Alt = Flag("hotkey_alt"); Settings.Shift = Flag("hotkey_shift"); Settings.Win = Flag("hotkey_win"); Settings.Key = c["hotkey_key"]?.GetValue<string>() ?? "O";
            Settings.AppliedShortcut = ShortcutLabel(c);
            WatchFolders.Clear(); foreach (var path in c["watch_dirs"]!.AsArray()) WatchFolders.Add(path!.GetValue<string>());
            try { _system?.ApplyShortcut(Settings.ShortcutEnabled, Settings.Ctrl, Settings.Alt, Settings.Shift, Settings.Win, Settings.Key); }
            catch (Exception ex) { AppendLog($"快捷键未启用：{ex.Message}"); }
        }
        finally { _syncSettings = false; }
        _floatingConfigLoaded = true;
        UpdateFloatingBall();
    }
}
