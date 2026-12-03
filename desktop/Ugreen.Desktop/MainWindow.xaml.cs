using System.Collections.ObjectModel;
using System.ComponentModel;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Animation;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace Ugreen.Desktop;

/// <summary>
/// 紧凑工作台按输出目录合并历史与本次任务的展示；普通浏览与批量选择分离，选中不打开详情。
/// 监控状态菜单与分析共用一行，设置入口位于标题栏，独立窗口共享内存设置。
/// 预览模式操作示例数据；正式模式由隐藏 Go 核心执行分析、监控和受保护的删除。
/// </summary>
public sealed partial class MainWindow : Window
{
    public ObservableCollection<TaskItem> Tasks { get; } = [];
    public ObservableCollection<TaskItem> VisibleTasks { get; } = [];
    public ObservableCollection<string> WatchFolders { get; } = [];
    public PreviewSettings Settings { get; } = new();
    private SettingsWindow? _settingsWindow;
    private bool _ready, _serviceInterrupted, _updatingSelection, _selectionMode;
    private bool _selectingInputs;
    private string _feedbackMessage = "", _serviceError = "";
    private bool _feedbackError;
    private readonly DispatcherTimer _feedbackTimer = new() { Interval = TimeSpan.FromSeconds(8) };
    private readonly RunLogLayout _logLayout = new();
    private bool _logScrollPending;
    private bool _selectingLog, _logHasSelection;
    private int _logLength;
    private ScrollViewer? RunLogScroll;
    private const string NameWidthExample = "diag_EC661JJ36230BF38_2609141322.tgz";
    private const int MinimumWindowHeight = 360;
    private readonly DispatcherTimer _durationTimer = new() { Interval = TimeSpan.FromSeconds(1) };
    private bool _showAllRecords;
    private bool _taskRefreshPending;
    private readonly TaskPresentation _taskPresentation = new();

    public MainWindow()
    {
        Backgrounds = new BackgroundFile(Argument("data-dir") ?? (IsPreview ? Path.Combine(AppContext.BaseDirectory, "preview-data") :
            Path.Combine(Environment.GetEnvironmentVariable("APPDATA") ?? Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "ugreen-tgz-monitor")));
        InitializeComponent();
        Themes = new ThemeCatalog(Backgrounds.DataDirectory, message => DispatcherQueue.TryEnqueue(() => ReportAppearanceIssue(message)));
        Visuals = new ThemeVisuals(Settings, Themes, ReportAppearanceIssue);
        Visuals.Changed += UpdateThemedResources;
        _feedbackTimer.Tick += (_, _) => Feedback("");
        _backgroundSaveTimer.Tick += (_, _) => _ = FlushBackgroundSaveAsync();
        RunLogPanel.RegisterPropertyChangedCallback(Expander.IsExpandedProperty, (_, _) =>
        {
            ResizeForRunLog();
            DispatcherQueue.TryEnqueue(FitRunLog);
            LogAutoScrollBar.Visibility = RunLogPanel.IsExpanded ? Visibility.Visible : Visibility.Collapsed;
            RequestLogScroll();
        });
        foreach (var element in new FrameworkElement[] { Workbench, TaskToolbar, DeviceFilterBar, HistoryToggle })
            element.SizeChanged += (_, _) => FitRunLog();
        // 观察已由原生文本控件处理的指针事件，不接管其拖选和滚动。
        RunLog.AddHandler(UIElement.PointerPressedEvent, new PointerEventHandler((_, e) =>
            _selectingLog = e.GetCurrentPoint(RunLog).Properties.IsLeftButtonPressed), true);
        RunLog.AddHandler(UIElement.PointerReleasedEvent, new PointerEventHandler(LogPointerReleased), true);
        RunLog.AddHandler(UIElement.PointerCaptureLostEvent, new PointerEventHandler(LogPointerReleased), true);
        var programTitle = $"NAS诊断助手 v{UpdateClient.CurrentVersion}";
        Title = IsPreview ? programTitle + " · 界面预览" : programTitle;
        MainTitleBar.Title = Title;
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(MainTitleBar);
        // 与 XAML 的 32 像素标题栏同步，避免设置与系统窗口按钮上下错位。
        AppWindow.TitleBar.PreferredHeightOption = TitleBarHeightOption.Standard;
        WindowLayout.Initialize(this, Dimension("preview-width", 600, WindowSizeRange.Main.MinWidth), Dimension("preview-height", 360, MinimumWindowHeight), MainTitleBar, range: WindowSizeRange.Main);
        WindowLayout.ScaleContent(this, BodyZoom, 600, 360);
        Settings.Theme = Theme(Argument("preview-theme"));
        Settings.ThemeId = WindowAppearance.NormalizeTheme(Argument("preview-style"));
        Settings.Background = Argument("preview-background") ?? "";
        _appearance = new WindowAppearance(this, ShellRoot, MainWallpaper, MainWallpaperTint, Settings, Backgrounds, Themes, ReportAppearanceIssue);
        ShellRoot.Loaded += ShellRoot_Loaded;
        ShellRoot.Loaded += (_, _) => { if (IsPreview && Argument("preview-cloud") != null) ShowCloudLogs(); };
        ShellRoot.ActualThemeChanged += (_, _) =>
        {
            WindowLayout.UpdateCaption(this, ShellRoot);
            if (_ready) UpdateFloatingBall();
        };
        Settings.PropertyChanged += Settings_Changed;
        Tasks.CollectionChanged += (_, _) => RequestTaskRefresh();
        Activated += (_, args) =>
        {
            if (!IsPreview && args.WindowActivationState != WindowActivationState.Deactivated) _ = RefreshRuntimeHistoryAsync();
        };
        AppWindow.Changed += (_, args) => { if (args.DidVisibilityChange) UpdateFloatingBall(); };
        _durationTimer.Tick += (_, _) =>
        {
            if (AppWindow.IsVisible)
                foreach (var task in Tasks.Where(t => t.State == TaskState.Running)) task.RefreshTiming();
            // 复用已有耗时节拍；隐藏气泡无需刷新，也不增加核心轮询或后台计时器。
            if (_floatingBall?.StatusVisible == true) UpdateFloatingBall();
        };
        WatchFolders.CollectionChanged += (_, _) => UpdateMonitorStatus();
        Closed += (_, _) => { _floatingBall?.Dispose(); _durationTimer.Stop(); _feedbackTimer.Stop(); _backgroundSaveTimer.Stop(); _updatePromptTimer.Stop(); _updateWindow?.CloseForExit(); _updateCancellation?.Cancel(); Settings.PropertyChanged -= Settings_Changed; Visuals.Changed -= UpdateThemedResources; Visuals.Dispose(); _settingsWindow?.Close(); };
        if (!IsPreview) InitializeRuntime();
        _ = InitializeTicketsAsync();
        Closed += (_, _) => { _ = ShutdownCloudAsync(); };
        Closed += (_, _) => { _ticketClock.Stop(); _ticketNoticeClock.Stop(); if (_tickets != null) { _tickets.Changed -= UpdateTickets; _ = _tickets.DisposeAsync(); } };
    }

    private static ElementTheme Theme(string? theme) => theme switch
    {
        "dark" => ElementTheme.Dark, "light" => ElementTheme.Light, _ => ElementTheme.Default
    };
    private static int Dimension(string name, int fallback, int minimum) =>
        int.TryParse(Argument(name), out var value) ? Math.Max(minimum, value) : fallback;
    internal static string? Argument(string name)
    {
        var args = Environment.GetCommandLineArgs();
        for (var i = 1; i < args.Length; i++)
        {
            if (args[i] == $"--{name}" && i + 1 < args.Length) return args[i + 1];
            if (args[i].StartsWith($"--{name}=", StringComparison.Ordinal)) return args[i][(name.Length + 3)..];
        }
        return null;
    }
    private void ShellRoot_Loaded(object sender, RoutedEventArgs e)
    {
        _ = ProcessShellInputsAsync();
        if (_ready) return;
        _ready = true;
        if (IsPreview) ShowPreviewState(Argument("preview-state") ?? "tasks");
        if (Argument("preview-page") is { } page) ShowSettings(page);
        WindowLayout.UpdateCaption(this, ShellRoot);
        UpdateCompletionOptions();
        if (!IsPreview) { _ = CloudTransfers; CloudTransfersChanged(); RefreshEmptyState(); UpdateMonitorStatus(); SortTasks(); }
    }
    private void Settings_Changed(object? sender, PropertyChangedEventArgs e)
    {
        if (!_ready) return;
        if (e.PropertyName == nameof(PreviewSettings.MonitorEnabled)) UpdateMonitorStatus();
        if (e.PropertyName == nameof(PreviewSettings.CompletionMode)) UpdateCompletionOptions();
        if (e.PropertyName is nameof(PreviewSettings.SortOrder) or nameof(PreviewSettings.RecentCount)) SortTasks();
        if (e.PropertyName is nameof(PreviewSettings.FloatingBallEnabled) or nameof(PreviewSettings.FloatingBallPosition)) UpdateFloatingBall();
        if (IsPreview && e.PropertyName == nameof(PreviewSettings.TicketResumeReminderEnabled)) UpdateTickets();
        if (!IsPreview) RuntimeSettingChanged(e.PropertyName);
    }
    // 标题保持一行，时间尾部优先；操作列不参与名称宽度分配。
    private void TaskTitle_SizeChanged(object sender, SizeChangedEventArgs e) => UpdateTaskTitle(sender as FrameworkElement);
    private void TaskTitle_Loaded(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement element) UpdateTaskTitle(element);
    }
    private void TaskMetadata_SizeChanged(object sender, SizeChangedEventArgs e) => UpdateTaskTitle(sender as FrameworkElement);
    private void UpdateDurationTimer()
    {
        if (Tasks.Any(t => t.State == TaskState.Running && t.Attempt > 0)) _durationTimer.Start();
        else _durationTimer.Stop();
    }
    private void TaskRow_DataContextChanged(FrameworkElement sender, DataContextChangedEventArgs args)
    {
        // 模板首次绑定或复用晚于 SizeChanged；等绑定完成再同步原名与可用宽度。
        sender.DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () => UpdateTaskTitle(sender));
    }
    private void UpdateTaskTitle(FrameworkElement? element)
    {
        while (element != null && element.Name != "TaskRow") element = element.Parent as FrameworkElement;
        if (element is not Grid row || row.DataContext is not TaskItem task) return;
        if (row.FindName("TaskNameLine") is Grid name) name.MaxWidth = Math.Max(0, row.ColumnDefinitions[1].ActualWidth);
        if (row.FindName("TaskNameTail") is TextBlock tail) tail.MaxWidth = Math.Max(0, row.ColumnDefinitions[1].ActualWidth);
        if (row.FindName("TaskStageText") is TextBlock stage && row.FindName("TaskTimeLabel") is TextBlock time &&
            row.FindName("TaskDuration") is StackPanel duration)
        {
            time.Measure(new Windows.Foundation.Size(double.PositiveInfinity, double.PositiveInfinity));
            duration.Measure(new Windows.Foundation.Size(double.PositiveInfinity, double.PositiveInfinity));
            var typeWidth = 0d;
            if (row.FindName("TaskTypeSegment") is StackPanel type && type.Visibility == Visibility.Visible)
            { type.Measure(new Windows.Foundation.Size(double.PositiveInfinity, double.PositiveInfinity)); typeWidth = type.DesiredSize.Width; }
            // 时间和耗时使用自然宽度；窄窗口只截断阶段，保留图标、分隔符和右侧操作。
            var width = Math.Max(0, row.ColumnDefinitions[1].ActualWidth - time.DesiredSize.Width -
                (task.DurationVisibility == Visibility.Visible ? duration.DesiredSize.Width : 0) - typeWidth - 40);
            stage.MaxWidth = width;
            if (row.FindName("TaskPlainStageText") is TextBlock plain) plain.MaxWidth = width;
        }
    }
    /// <summary>两个入口编辑同一份完成后设置；监控暂停时手动分析仍可使用。</summary>
    private void UpdateCompletionOptions()
    {
        var options = new[] { CompletionNone, CompletionReport, CompletionFolder, CompletionBoth };
        var selected = Math.Clamp(Settings.CompletionMode, 0, options.Length - 1);
        for (var i = 0; i < options.Length; i++) options[i].IsChecked = i == selected;
        CompletionOptions.Text = $"完成后：{options[selected].Text}";
    }
    private void CompletionMode_Click(object sender, RoutedEventArgs e)
    {
        if (sender is RadioMenuFlyoutItem { Tag: string index } && int.TryParse(index, out var mode))
        {
            Settings.CompletionMode = mode;
        }
    }

    private static string ArchiveStem(string path)
    {
        foreach (var suffix in new[] { ".temp", ".tgz", ".tar.gz" })
            if (path.EndsWith(suffix, StringComparison.OrdinalIgnoreCase)) path = path[..^suffix.Length];
        return path;
    }
    private static TaskItem Example(string name, TaskState state, int minute, string summary = "", string error = "") => new()
    {
        Source = $@"D:\诊断包\{name}", Output = $@"D:\诊断包\{ArchiveStem(name)}",
        Time = DateTime.Today.AddHours(14).AddMinutes(minute), State = state, Summary = summary, Error = error, CoreCanArchive = state is TaskState.Succeeded or TaskState.Interrupted,
        ArchiveHint = state is TaskState.Waiting or TaskState.Running ? "任务结束后才能归档原包。" : "仅归档原包，解压目录和报告保留原位置",
        Log = $"14:{minute:00}:00  {name}：" + (state == TaskState.Failed ? error : summary)
    };
    private void ShowPreviewState(string state)
    {
        Tasks.Clear();
        _previewDeletedSources.Clear();
        WatchFolders.Clear();
        Settings.ArchiveDirectory = state == "empty" ? "" : @"D:\归档";
        _serviceInterrupted = state == "interrupted";
        if (state != "empty")
        {
            WatchFolders.Add(@"D:\诊断包");
            WatchFolders.Add(@"D:\下载");
            Tasks.Add(Example("NAS_001.tgz", TaskState.Succeeded, 20, "扫描 1,580 个文件，命中 12 条记录，用时 38 秒。"));
            var running = Example("NAS_002.tgz", TaskState.Running, 21, "正在解压。");
            running.Stage = "正在解压";
            Tasks.Add(running);
            Tasks.Add(Example("NAS_003.tgz", TaskState.Failed, 12, "解压失败。", "日志包不完整或已损坏，请重新下载。"));
            Tasks.Add(Example("NAS_004.tar.gz", TaskState.Waiting, 22, "等待前一个任务完成。"));
            Tasks.Add(Example(NameWidthExample, TaskState.Succeeded, 4,
                "扫描 946 个文件，未命中规则，用时 21 秒。"));
            if (state == "client-delete")
            {
                Tasks.Clear();
                var pc = Example("Windows.zip", TaskState.Succeeded, 20);
                pc.Output = @"D:\诊断包\Windows";
                pc.ProcessingKind = "client_extract"; pc.SourceTypeLabel = "Windows"; pc.CoreCanDelete = false;
                Tasks.Add(pc);
                var mobile = new CloudTransfer { Serial = "PREVIEW", Directory = @"D:\诊断包", LocalPath = @"D:\诊断包\iOS.zip", DecodedArchive = @"D:\诊断包\iOS-decoded.zip", DecodedDirectory = @"D:\诊断包\iOS-decoded",
                    Log = new("preview", "PREVIEW", "iOS.zip", "client", "iOS", "IOS_CLIENT_LOG", ""), Stage = CloudTransferStage.Done, Status = "已解密" };
                Tasks.Add(new TaskItem { Cloud = mobile, Source = mobile.LocalPath, Output = mobile.DecodedDirectory, State = TaskState.Succeeded });
            }
            if (state == "names")
            {
                // 名称场景只保留下面一个处理中示例，符合串行分析的实际行为。
                Tasks.Remove(running);
                Tasks.Add(Example("diag_EC661JJ36230BF38_2609141345_完整诊断日志包.tgz", TaskState.Succeeded, 3));
                Tasks.Add(Example("客户资料_2026-10-06_DXP4800_完整系统诊断日志包.tgz", TaskState.Succeeded, 2));
                var generating = Example("diag_EC661JJ36230BF38_2609141400.tgz", TaskState.Running, 23);
                generating.Stage = "正在生成诊断报告";
                Tasks.Add(generating);
                // 目录与历史采用真实任务字段，名称验收覆盖已解压记录，不执行文件操作。
                var directory = Example("diag_EC661JJ36230BF38_2609141415_已解压完整诊断日志目录", TaskState.Succeeded, 1);
                directory.Output = directory.Source;
                directory.IsDirectoryInput = true;
                directory.CoreCanArchive = false;
                Tasks.Add(directory);
                var history = Example("diag_EC661JJ36230BF38_2609141430_历史已解压完整诊断日志目录", TaskState.Succeeded, 0);
                history.Output = history.Source;
                history.IsDirectoryInput = true;
                history.Historical = true;
                history.ExtractedAt = history.Time.AddDays(-1);
                history.CoreCanArchive = false;
                Tasks.Add(history);
            }
        }
        if (state is "missing" or "updated" or "cleaned" or "uncertain")
        {
            var task = Tasks.First(t => t.Name == "NAS_001.tgz");
            task.ReportState = state switch
            {
                "missing" => ReportState.Missing, "updated" => ReportState.Updated,
                "cleaned" => ReportState.Cleaned, _ => ReportState.Uncertain
            };
            task.Refresh();
        }
        if (state is "long-error" or "empty-error" or "historical-error")
        {
            var failed = Tasks.First(t => t.State == TaskState.Failed);
            // 覆盖核心原文、无原因及只有失败状态的旧历史，不执行实际分析或写处理记录。
            failed.Historical = state == "historical-error";
            failed.Error = state switch
            {
                "empty-error" => " ",
                "historical-error" => "此前分析失败，详细原因请查看运行日志。",
                _ => "日志包不完整或已损坏，读取归档末尾时失败。请重新下载日志包，并等待文件下载或复制完成后再分析；如果仍然失败，请重新导出日志包。"
            };
            failed.Log = $"14:12:00  {failed.Name}：{failed.Error}";
            failed.Refresh();
        }
        if (_serviceInterrupted)
            foreach (var task in Tasks.Where(t => t.State is TaskState.Waiting or TaskState.Running))
            {
                task.State = TaskState.Interrupted;
                task.Error = "分析服务已停止，恢复后可重试。";
                task.Refresh();
            }
        if (state == "archive")
        {
            // 只构造归档视觉状态，不执行文件操作；核对全局互斥时只有当前复制包显示进度环。
            foreach (var task in Tasks)
            {
                task.ArchiveBusy = true;
                if (task.CoreCanArchive) task.ArchiveHint = "其他原包正在归档，请稍候。";
            }
            var archived = Tasks.First(t => t.Name == "NAS_001.tgz");
            archived.ArchiveState = "completed";
            archived.CoreCanArchive = false;
            archived.ArchiveHint = $@"归档位置：D:\归档\DEVICE001_{DateTime.Now:yyyyMMdd_HHmmss}\{archived.Name}";
            var copying = Tasks.First(t => t.Name == "NAS_004.tar.gz");
            copying.State = TaskState.Interrupted;
            copying.ArchiveState = "copying";
            copying.CoreCanArchive = false;
            copying.ArchiveHint = "正在复制原包，请稍候。";
            foreach (var task in Tasks) task.Refresh();
        }
        Settings.MonitorEnabled = true;
        foreach (var task in Tasks)
            task.UpdateTiming(task.State switch { TaskState.Running => 12000, TaskState.Succeeded => 22700,
                TaskState.Failed => 1250, TaskState.Interrupted => 5800, _ => 0 }, task.State == TaskState.Waiting ? 0 : 1);
        UpdateDurationTimer();
        SortTasks();
        // 单选模式的 SelectedItems 只读，清空选择必须使用 SelectedItem。
        if (_selectionMode) TaskList.SelectedItems.Clear();
        else TaskList.SelectedItem = null;
        RefreshEmptyState();
        UpdateMonitorStatus();
        RunLog.IsReadOnly = false;
        try { RunLog.Document.SetText(TextSetOptions.None, ""); }
        finally { RunLog.IsReadOnly = true; }
        _logLength = 0;
        foreach (var task in Tasks.OrderBy(t => t.Time)) AddLogEntry(task.Log);
        if (_serviceInterrupted) AppendLog("分析服务已停止，未完成任务已标记为中断。");
        SetLogExpanded(false);
        Feedback("");
        if (state == "shortcut-error") { ShowSettings("shortcut"); _settingsWindow?.ShowShortcutConflict(); }
    }
    private void SortTasks()
    {
        if (!_ready) return;
        var cloudViews = CloudTaskViews().ToArray();
        var selected = TaskList.SelectedItems.Cast<TaskItem>().ToArray();
        string Key(TaskItem task) => task.Cloud is { } cloud
            ? Tasks.FirstOrDefault(t => t.Id == cloud.CoreTaskId) is { } core ? TaskPresentation.OutputKey(core.Output, core.Id) : "cloud:" + cloud.ViewId
            : TaskPresentation.OutputKey(task.Output, task.Id);
        var selectedOutputs = selected.Select(Key).ToHashSet(StringComparer.OrdinalIgnoreCase);
        var focused = FocusManager.GetFocusedElement(ShellRoot.XamlRoot) as DependencyObject;
        while (focused != null && focused is not ListViewItem) focused = VisualTreeHelper.GetParent(focused);
        var focusedTask = (focused as ListViewItem)?.Content as TaskItem;
        // 完整任务仍参与日志、恢复和安全保护；数量与选择只计算按输出目录聚合后的代表项。
        var ids = TaskPresentation.Select(Tasks.Select(t => new TaskPresentation.Entry(t.Id, t.Output, t.State, t.Historical, t.Time, t.PresentationOrder)))
            .Select(entry => entry.Id).ToHashSet();
        var representatives = Tasks.Where(t => ids.Contains(t.Id)).ToArray();
        var allRows = representatives.Concat(cloudViews).ToArray();
        foreach (var task in allRows.Where(t => t.Cloud == null))
        {
            var serials = CloudHistory.SerialsForPath(task.Source);
            if (!task.DownloadSerials.SequenceEqual(serials, StringComparer.OrdinalIgnoreCase))
            { task.DownloadSerials = serials; task.Refresh(); }
        }
        var results = allRows.Where(t => t.IsHistoryResult).OrderByDescending(t => t.SortTime).ThenBy(t => t.Output, StringComparer.OrdinalIgnoreCase).ToArray();
        var rows = allRows.ToDictionary(Key, StringComparer.OrdinalIgnoreCase);
        var ordered = TaskPresentation.Visible(allRows.Select(t => new TaskPresentation.Entry(Key(t), t.Output, t.State,
            t.IsHistoryResult, t.SortTime, t.PresentationOrder, t.AssociationSerial)), _deviceFilterSerial,
            Settings.RecentCount, IsPreview || _showAllRecords, Settings.SortOrder == 1).Select(e => rows[e.Id]).ToArray();
        _updatingSelection = true;
        var byOutput = ordered.ToDictionary(Key, StringComparer.OrdinalIgnoreCase);
        var scroll = FindScroll(TaskList);
        var offset = scroll?.VerticalOffset;
        var replaced = TaskPresentation.UpdateVisible(VisibleTasks, ordered, Key);
        if (_selectionMode)
        {
            var existingSelection = TaskList.SelectedItems.Cast<TaskItem>().ToHashSet();
            foreach (var task in ordered.Where(t => selectedOutputs.Contains(Key(t))))
                if (existingSelection.Add(task)) TaskList.SelectedItems.Add(task);
        }
        else TaskList.SelectedItem = ordered.FirstOrDefault(t => selectedOutputs.Contains(Key(t)));
        _updatingSelection = false;
        HistoryToggle.Visibility = _deviceFilterSerial.Length == 0 && !IsPreview && (results.Length > Settings.RecentCount || _showAllRecords) ? Visibility.Visible : Visibility.Collapsed;
        HistoryToggle.Content = _showAllRecords ? $"只显示最近 {Settings.RecentCount} 条" : $"查看全部记录（共 {results.Length} 条）";
        if (replaced)
        {
            TaskList.UpdateLayout();
            if (focusedTask != null && byOutput.TryGetValue(Key(focusedTask), out var replacement) && focusedTask != replacement)
                (TaskList.ContainerFromItem(replacement) as ListViewItem)?.Focus(FocusState.Programmatic);
            if (offset.HasValue) scroll?.ChangeView(null, offset.Value, null, true);
        }
        RefreshEmptyState();

    }

    /// <summary>
    /// 核心事件仍按顺序更新行和执行完成动作，仅合并重复的全列表投影、统计、计时及悬浮球刷新。
    /// 一个低优先级回调吸收同一波新增任务，避免 CollectionChanged 和每条 task 事件重复排序。
    /// </summary>
    private void RequestTaskRefresh()
    {
        if (!_ready || _taskRefreshPending || _exiting) return;
        _taskRefreshPending = DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
        {
            _taskRefreshPending = false;
            if (_exiting) return;
            SortTasks(); UpdateDurationTimer(); UpdateFloatingBall();
        });
    }
    private void HistoryToggle_Click(object sender, RoutedEventArgs e)
    {
        _showAllRecords = !_showAllRecords;
        SortTasks();
        if (!IsPreview) _ = RefreshRuntimeHistoryAsync();
    }
    private void RefreshEmptyState()
    {
        var filtered = _deviceFilterSerial.Length > 0;
        DeviceFilterBar.Visibility = filtered ? Visibility.Visible : Visibility.Collapsed;
        DeviceFilterText.Text = $"{_deviceFilterSerial} · {VisibleTasks.Count} 份";
        EmptyState.Visibility = !filtered && VisibleTasks.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        DeviceEmptyState.Visibility = filtered && VisibleTasks.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        TaskList.Visibility = VisibleTasks.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
        SelectionModeButton.IsEnabled = VisibleTasks.Count > 0;
        TaskToolbar.Visibility = _selectionMode && VisibleTasks.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        if (VisibleTasks.Count == 0) SetSelectionMode(false);
        UpdateSelection();
    }
    private void UpdateMonitorStatus()
    {
        if (!_ready) return;
        if (!IsPreview) { UpdateRuntimeMonitorStatus(); return; }
        // 状态反映实际可用性，缺少目录或服务中断时保留用户的启用偏好。
        // 菜单始终可打开管理文件夹，只禁用当前不可执行的监控和扫描操作。
        var available = !_serviceInterrupted && WatchFolders.Count > 0;
        var active = available && Settings.MonitorEnabled;
        MonitorStatusText.Text = _serviceInterrupted ? "自动监控" : WatchFolders.Count == 0 ? "未配置监控" :
            $"{(active ? "监控中" : "已暂停")} · {WatchFolders.Count} 个文件夹";
        MonitorActiveDot.Visibility = active ? Visibility.Visible : Visibility.Collapsed;
        MonitorInactiveDot.Visibility = !active ? Visibility.Visible : Visibility.Collapsed;
        MonitorErrorIcon.Visibility = Visibility.Collapsed;
        AutomationProperties.SetName(MonitorButton, $"自动监控：{(_serviceInterrupted ? "服务已停止" : MonitorStatusText.Text)}");
        ToolTipService.SetToolTip(MonitorButton, WatchFolders.Count == 0 ? "设置监控文件夹" : string.Join("\n", WatchFolders));
        ToggleMonitor.Text = Settings.MonitorEnabled ? "暂停监控" : "启用监控";
        ToggleMonitor.Icon = new SymbolIcon(Settings.MonitorEnabled ? Symbol.Pause : Symbol.Play);
        ToggleMonitor.IsEnabled = available;
        ScanMonitor.IsEnabled = active;
        RefreshFeedback();
    }
    private void ToggleMonitor_Click(object sender, RoutedEventArgs e)
    {
        if (!_ready || _serviceInterrupted || WatchFolders.Count == 0 || !RuntimeReady) return;
        Settings.MonitorEnabled = !Settings.MonitorEnabled;
        if (IsPreview) AppendLog(Settings.MonitorEnabled ? "示例监控已启用。" : "示例监控已暂停；已入队任务保留。");
    }
    private void ScanMonitor_Click(object sender, RoutedEventArgs e)
    {
        if (!IsPreview) { _ = RuntimeScanAsync(); return; }
        AppendLog("已请求示例扫描，未读取或分析实际文件。");
        Feedback("预览不会扫描或分析文件");
    }
    private void RecoverService_Click(object sender, RoutedEventArgs e)
    {
        if (!IsPreview) { _ = StartCoreAsync(); return; }
        _serviceInterrupted = false;
        Feedback("服务已恢复，中断任务可重试");
        UpdateMonitorStatus();
        AppendLog("示例服务已恢复；中断任务由用户重试。");
    }

    private void TaskList_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_updatingSelection) UpdateSelection();
    }
    private void UpdateSelection()
    {
        if (!_ready) return;
        var count = TaskList.SelectedItems.Count;
        SelectAll.IsChecked = count == 0 ? false : count == VisibleTasks.Count ? true : null;
        SelectAll.IsEnabled = VisibleTasks.Count > 0;
        SelectionText.Text = count == 0 ? $"{VisibleTasks.Count} 项" : $"已选 {count} 项";
        RemoveSelection.IsEnabled = TaskList.SelectedItems.Cast<TaskItem>().Any(t => t.CanRemove);
        CleanupSelection.IsEnabled = TaskList.SelectedItems.Cast<TaskItem>().Any(t => t.CanDelete);
        ArchiveSelection.IsEnabled = !_archiveBusy && TaskList.SelectedItems.Cast<TaskItem>().Any(t => t.CanArchive);
    }
    private void SelectionMode_Changed(object sender, RoutedEventArgs e)
    {
        if (_ready) SetSelectionMode(SelectionModeButton.IsChecked == true);
    }
    private void ShellRoot_KeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (!_selectionMode || e.Key != VirtualKey.Escape || e.Handled) return;
        SetSelectionMode(false);
        e.Handled = true;
    }
    private void SetSelectionMode(bool enabled)
    {
        if (_selectionMode == enabled) return;
        // 只切换原生选择方式，不重建列表；保留已有选择，退出时留下第一项。
        var selected = TaskList.SelectedItems.Cast<TaskItem>().ToArray();
        _selectionMode = enabled;
        _updatingSelection = true;
        TaskList.SelectionMode = enabled ? ListViewSelectionMode.Multiple : ListViewSelectionMode.Single;
        TaskList.IsMultiSelectCheckBoxEnabled = enabled;
        if (enabled)
        {
            foreach (var task in selected)
                if (!TaskList.SelectedItems.Contains(task)) TaskList.SelectedItems.Add(task);
        }
        else TaskList.SelectedItem = selected.FirstOrDefault();
        _updatingSelection = false;
        TaskToolbar.Visibility = enabled ? Visibility.Visible : Visibility.Collapsed;
        SelectionModeButton.IsChecked = enabled;
        ToolTipService.SetToolTip(SelectionModeButton, enabled ? "退出选择（Esc）" : "选择多个任务");
        UpdateSelection();
    }
    private void SelectAll_Click(object sender, RoutedEventArgs e)
    {
        if (!_selectionMode) return;
        var clear = TaskList.SelectedItems.Count == VisibleTasks.Count;
        _updatingSelection = true;
        TaskList.SelectedItems.Clear();
        if (!clear) TaskList.SelectAll();
        _updatingSelection = false;
        UpdateSelection();
    }
    private async void TaskAction_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as Button)?.Tag is not TaskItem task) return;
        await PerformTaskActionAsync(task);
    }
    private async Task PerformTaskActionAsync(TaskItem task)
    {
        if (task.Cloud != null) { CloudTaskAction(task); return; }
        if (task.IsClientExtract)
        {
            if (task.ActionText == "打开目录") OpenTaskFolder(task);
            else if (task.ActionText == "重试解压") QueuePreview(task);
            else if (task.ActionText == "取消") { try { await CoreRequestAsync("client_cancel", new { task_ids = new[] { task.Id } }); } catch (Exception ex) { TaskFeedback(task, "取消未完成", ex.Message); } }
            return;
        }
        if (task.ActionText == "打开报告") OpenTaskReport(task);
        else if (task.ActionText is "重试" or "重新分析") QueuePreview(task);
    }
    private void QueuePreview(TaskItem task)
    {
        if (task.Cloud != null) return;
        if (task.IsClientExtract && !File.Exists(task.Source)) { TaskFeedback(task, "原包不存在", "原日志包不存在，请重新下载后解压。"); return; }
        task.Feedback.Clear();
        if (!IsPreview) { _ = EnqueueInputsAsync([!File.Exists(task.Source) && Directory.Exists(task.Output) ? task.Output : task.Source], owner: task); return; }
        task.State = TaskState.Waiting;
        task.Error = "";
        task.Summary = "已加入预览队列，未执行分析。";
        task.Refresh();
        AppendLog($"{task.Name} 已加入示例队列。");
        SortTasks();
    }
    private void TaskList_DoubleTapped(object sender, DoubleTappedRoutedEventArgs e)
    {
        if (_selectionMode) return;
        var element = e.OriginalSource as DependencyObject;
        while (element != null)
        {
            if (element is Button) return;
            if (element is ListViewItem { Content: TaskItem task })
            {
                if (task.State == TaskState.Succeeded) { if (task.IsClientExtract) OpenTaskFolder(task); else if (task.ReportState == ReportState.Available) OpenTaskReport(task); }
                return;
            }
            element = VisualTreeHelper.GetParent(element);
        }
    }
    private void TaskList_ContextRequested(UIElement sender, ContextRequestedEventArgs e)
    {
        var element = e.OriginalSource as DependencyObject;
        while (element != null && element is not ListViewItem) element = VisualTreeHelper.GetParent(element);
        if (element is not ListViewItem { Content: TaskItem task } container) return;
        e.Handled = true;
        // 云端查询不操作源文件，失败项也可使用；文件操作资格仍沿用核心计算。
        if (_selectionMode) return;
        var menu = new MenuFlyout();
        var firmware = task.Cloud == null && !task.IsClientExtract;
        var failed = firmware && task.State == TaskState.Failed;
        var unavailable = firmware && task.OutputState == "unavailable";
        var reasonFirst = (failed || unavailable) && task.HasReason;
        if (reasonFirst) menu.Items.Add(CopyTaskItem(task, failed ? "复制失败原因" : "复制原因", task.DetailReason));
        var originalAction = task.ActionText;
        if (originalAction.Length > 0)
        {
            var label = originalAction switch
            {
                "取消" when task.IsClientExtract => "取消解压",
                "取消" when task.Cloud?.Stage == CloudTransferStage.Querying => "取消查询",
                "取消" when task.Cloud?.Stage is CloudTransferStage.Waiting or CloudTransferStage.Downloading => "取消下载",
                "取消" => "取消处理",
                "打开目录" => task.Cloud is { NeedsDecode: false } ? "打开下载目录" : "打开日志目录",
                "重试" => "重试分析",
                _ => originalAction
            };
            var icon = originalAction switch { "取消" => Symbol.Cancel, "打开报告" => Symbol.Document, "打开目录" => Symbol.Folder, _ => Symbol.Refresh };
            var action = new MenuFlyoutItem { Text = label, Icon = new SymbolIcon(icon) };
            action.Click += async (_, _) => { if (task.ActionText == originalAction) await PerformTaskActionAsync(task); };
            menu.Items.Add(action);
        }
        if (firmware && task.State == TaskState.Succeeded && !unavailable)
        {
            void Reanalyze() => menu.Items.Add(TaskMenuItem("重新分析", Symbol.Refresh, () => QueuePreview(task)));
            if (originalAction.Length == 0) Reanalyze();
            if (task.OutputState != "missing" && task.Output.Length > 0)
                menu.Items.Add(TaskMenuItem("打开解压目录", Symbol.Folder, () => OpenTaskFolder(task)));
            if (originalAction == "打开报告") Reanalyze();
        }
        var queryFirst = task.Cloud is { Stage: CloudTransferStage.Done } query && (query.Log == null || query.Status == "暂无新固件日志");
        AddTaskInfoMenu(menu, task, reasonFirst, queryFirst);
        var infoCount = menu.Items.Count;
        if (firmware && !failed && task.State is not (TaskState.Waiting or TaskState.Running) && (task.CoreCanArchive || task.ArchiveState is "completed" or "copying"))
        {
            var archive = new MenuFlyoutItem { Text = task.ArchiveText == "归档…" ? "归档原包…" : task.ArchiveText, IsEnabled = task.CanArchive, Icon = new SymbolIcon(Symbol.Save) };
            ToolTipService.SetToolTip(archive, task.ArchiveHint);
            archive.Click += async (_, _) => { if (task.CanArchive) await ArchiveTasksAsync([task]); };
            menu.Items.Add(archive);
        }
        if (task.CanRemove && !failed)
        {
            var remove = TaskMenuItem("从列表移除", Symbol.Remove, () => RemovePreview([task]));
            ToolTipService.SetToolTip(remove, "保留源文件、解压目录和报告");
            menu.Items.Add(remove);
        }
        if (task.IsClientExtract || task.Cloud is { NeedsDecode: true } or { NeedsExtract: true }) AddClientDeleteMenu(menu, task);
        else if (firmware && task.CanDelete)
        {
            if (failed)
            {
                var delete = new MenuFlyoutItem { Text = "删除…", Icon = new SymbolIcon(Symbol.Delete) };
                delete.Click += async (_, _) => { if (task.CanDelete) await DeletePreview([task], 2); };
                menu.Items.Add(delete);
            }
            else
            {
                var cleanup = new MenuFlyoutSubItem { Text = "删除文件", Icon = new SymbolIcon(Symbol.Delete) };
                var ranges = new[] { "仅源日志包", "仅解压文件夹（含报告）", "源日志包和解压文件夹" };
                for (var i = 0; i < ranges.Length; i++)
                {
                    if (task.IsDirectoryInput && i != 1) continue;
                    var option = new MenuFlyoutItem { Text = ranges[i], Tag = task, CommandParameter = i.ToString() };
                    AutomationProperties.SetAutomationId(option, new[] { "DeleteSource", "DeleteOutput", "DeleteBoth" }[i]);
                    option.Click += DeleteScope_Click;
                    cleanup.Items.Add(option);
                }
                menu.Items.Add(cleanup);
            }
        }
        if (menu.Items.Count > infoCount) menu.Items.Insert(infoCount, new MenuFlyoutSeparator());
        if (e.TryGetPosition(container, out var point)) menu.ShowAt(container, point); else menu.ShowAt(container);
    }
    private void TaskList_KeyDown(object sender, KeyRoutedEventArgs e)
    {
        // 原生原因按钮消费自己的键盘激活，不能同时触发行的打开报告。
        var origin = e.OriginalSource as DependencyObject;
        while (origin != null && origin is not ListViewItem)
        { if (origin is Button) return; origin = VisualTreeHelper.GetParent(origin); }
        if (_selectionMode || e.Key != VirtualKey.Enter || e.Handled || TaskList.SelectedItems.Count != 1) return;
        if (TaskList.SelectedItems[0] is TaskItem { State: TaskState.Succeeded, ReportState: ReportState.Available } task)
        { if (task.IsClientExtract) OpenTaskFolder(task); else OpenTaskReport(task); e.Handled = true; }
    }
    private async void DeleteTask_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as Button)?.Tag is TaskItem task && task.CanDelete) await DeletePreview([task], 2);
    }
    private async void CleanupSelection_Click(SplitButton sender, SplitButtonClickEventArgs e) =>
        await DeletePreview(TaskList.SelectedItems.Cast<TaskItem>().ToArray(), 2);
    private async void DeleteScope_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not MenuFlyoutItem option || option.CommandParameter is not string value || !int.TryParse(value, out var scope)) return;
        var selected = option.Tag is TaskItem task ? new[] { task } : TaskList.SelectedItems.Cast<TaskItem>().ToArray();
        await DeletePreview(selected, scope);
    }
    private void RemoveSelection_Click(object sender, RoutedEventArgs e) =>
        RemovePreview(TaskList.SelectedItems.Cast<TaskItem>().ToArray());

    /// <summary>移除只释放本次任务记录，与删除文件分开；活动项继续处理，失败项只能删除。</summary>
    private void RemovePreview(TaskItem[] selected)
    {
        foreach (var task in selected.Where(t => t.Cloud != null && t.CanRemove))
        {
            try { _cloudTransfers?.Remove(task.Cloud!); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException)
            { TaskFeedback(task, "移除未完成", "移除记录未能保存，请检查数据目录权限后重试；文件已保留。"); }
        }
        selected = selected.Where(t => t.Cloud == null).ToArray();
        if (selected.Length == 0) return;
        if (!IsPreview) { _ = RemoveTasksAsync(selected); return; }
        var targets = selected.Where(t => t.CanRemove && Tasks.Contains(t)).ToArray();
        foreach (var task in targets)
        {
            Tasks.Remove(task);
            AppendLog($"移除示例任务 {task.Name}，源日志包、解压文件夹和报告保留。");
        }
        RefreshEmptyState();
        Feedback($"已移除 {targets.Length} 个任务，文件保留" +
            (selected.Length > targets.Length ? $"；已保留 {selected.Length - targets.Length} 项活动或失败任务" : ""));
    }

    /// <summary>
    /// 单项与批量删除的主按钮均默认删除两者，下拉菜单明确选择其它范围。
    /// 原生确认直接展示已选范围及可滚动的路径清单，不折叠、不重复选择，默认聚焦删除。
    /// 这里只移除示例行，真实删除须在用户确认界面后由核心实现路径保护。
    /// </summary>
    private async Task DeletePreview(TaskItem[] selected, int scopeMode)
    {
        var targets = selected.Where(t => t.CanDelete && (scopeMode != 0 || !t.IsDirectoryInput)).ToArray();
        if (targets.Length == 0) { Feedback("当前范围没有可删除项。"); return; }
        var directoryOnly = targets.All(t => t.IsDirectoryInput);
        if (directoryOnly) scopeMode = 1;
        var source = scopeMode is 0 or 2;
        var output = scopeMode is 1 or 2;
        var scope = scopeMode switch { 0 => "源日志包", 1 => "解压文件夹（含报告）", _ => "源日志包和解压文件夹" };
        var paths = new TextBlock { TextWrapping = TextWrapping.Wrap, FontSize = 12, IsTextSelectionEnabled = true };
        AutomationProperties.SetAutomationId(paths, "DeletePaths");
        var fileList = new ScrollViewer
        {
            Content = paths, MaxHeight = 144, HorizontalAlignment = HorizontalAlignment.Stretch,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled
        };
        AutomationProperties.SetAutomationId(fileList, "DeleteFileList");
        var content = new StackPanel { Spacing = 16 };
        if (targets.Length == 1)
        {
            var filename = new TextBlock { Text = targets[0].Name, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap };
            AutomationProperties.SetAutomationId(filename, "DeleteName");
            content.Children.Add(filename);
        }
        var range = new TextBlock
        {
            Text = directoryOnly ? "删除解压文件夹及报告。" : scopeMode switch
            {
                0 => "仅删除源日志包。",
                1 => "删除解压文件夹及报告，保留源包。",
                _ => "删除源日志包、解压文件夹及报告。"
            },
            TextWrapping = TextWrapping.Wrap
        };
        AutomationProperties.SetAutomationId(range, "DeleteScope");
        content.Children.Add(range);
        if (selected.Length > targets.Length)
            content.Children.Add(new TextBlock { Text = $"已跳过 {selected.Length - targets.Length} 项。", TextWrapping = TextWrapping.Wrap, FontSize = 12 });
        if (output && targets.Any(t => t.IsDirectoryInput || !IsPreview && !File.Exists(t.Source)))
            content.Children.Add(new TextBlock { Text = "无源包时，删除后无法恢复。", TextWrapping = TextWrapping.Wrap, FontSize = 12 });
        content.Children.Add(fileList);
        if (IsPreview) content.Children.Add(new TextBlock { Text = "仅演示，不删除文件。", FontSize = 12, TextWrapping = TextWrapping.Wrap });
        var dialog = new ContentDialog
        {
            XamlRoot = ShellRoot.XamlRoot, Title = targets.Length == 1 ? "删除文件？" : $"删除 {targets.Length} 项任务的文件？", Content = content,
            PrimaryButtonText = "删除", CloseButtonText = "取消", DefaultButton = ContentDialogButton.Primary,
            RequestedTheme = ShellRoot.ActualTheme
        };
        // 内容 Loaded 后再聚焦删除，避免初始焦点被可选择文本的路径清单夺走。
        content.Loaded += (_, _) => dialog.DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
        {
            FocusDelete(dialog);
        });
        static bool FocusDelete(DependencyObject root)
        {
            if (root is Button { Name: "PrimaryButton" } delete) return delete.Focus(FocusState.Programmatic);
            for (var i = 0; i < VisualTreeHelper.GetChildrenCount(root); i++)
                if (FocusDelete(VisualTreeHelper.GetChild(root, i))) return true;
            return false;
        }
        paths.Text = string.Join("\n", targets.SelectMany(t =>
            (source && !t.IsDirectoryInput ? new[] { t.Source } : Array.Empty<string>())
            .Concat(output ? new[] { t.Output } : Array.Empty<string>())).Distinct(StringComparer.OrdinalIgnoreCase)
            .Select(path => !IsPreview && !File.Exists(path) && !Directory.Exists(path) ? path + "（已不存在）" : path));
        if (await dialog.ShowAsync() != ContentDialogResult.Primary) return;
        if (!IsPreview) { await DeleteTasksAsync(targets, scopeMode); return; }
        var deleted = 0;
        foreach (var task in targets.Where(t => Tasks.Contains(t) && t.CanDelete))
        {
            Tasks.Remove(task);
            AppendLog($"移除示例任务 {task.Name}，范围：{scope}；实际文件未删除。");
            deleted++;
        }
        RefreshEmptyState();
        Feedback($"已移除 {deleted} 个示例任务，实际文件未删除");
    }

    private void SetLogExpanded(bool expanded) => RunLogPanel.IsExpanded = expanded;

    private void RunLogPanel_Loaded(object sender, RoutedEventArgs e)
    {
        // 只校正当前原生模板实例中的正文状态帧，不改全局动画或复制整套控件模板。
        // 显隐与位移都在同一帧完成，保留原生标题、箭头、焦点和自动化支持。
        if (VisualTreeHelper.GetChildrenCount(RunLogPanel) == 0 || VisualTreeHelper.GetChild(RunLogPanel, 0) is not FrameworkElement root) return;
        foreach (var group in VisualStateManager.GetVisualStateGroups(root).Where(g => g.Name == "ExpandStates"))
        foreach (var state in group.States)
        {
            if (state.Storyboard == null) continue;
            state.Storyboard.Stop();
            foreach (var timeline in state.Storyboard.Children)
            {
                if (timeline is ObjectAnimationUsingKeyFrames visibility)
                    foreach (var frame in visibility.KeyFrames) frame.KeyTime = KeyTime.FromTimeSpan(TimeSpan.Zero);
                if (timeline is DoubleAnimationUsingKeyFrames movement)
                    foreach (var frame in movement.KeyFrames) { frame.Value = 0; frame.KeyTime = KeyTime.FromTimeSpan(TimeSpan.Zero); }
            }
        }
    }

    private void ResizeForRunLog()
    {
        if (!_ready) return;
        if (AppWindow.Presenter is not OverlappedPresenter { State: OverlappedPresenterState.Restored })
        {
            _logLayout.Reset();
            return;
        }
        // 正文不播放位移动画。状态变化时先算完整内容再一次调整外框，
        // 不从 SizeChanged 反推增量，避免先挤压列表再扩大窗口的中间画面。
        var contentHeight = (132 + RunLogPanel.Padding.Top + RunLogPanel.Padding.Bottom + 1) * BodyZoom.Factor;
        var size = AppWindow.Size;
        var position = AppWindow.Position;
        var scale = ShellRoot.XamlRoot.RasterizationScale;
        var area = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        var height = _logLayout.Toggle(RunLogPanel.IsExpanded, contentHeight, size.Height, scale,
            Math.Min(area.Y + area.Height - 16 - position.Y, (int)Math.Floor(WindowSizeRange.Main.MaxHeight * scale)) - size.Height, MinimumWindowHeight);
        if (height != size.Height)
            AppWindow.MoveAndResize(new Windows.Graphics.RectInt32(position.X, position.Y, size.Width, height));
    }
    private void FitRunLog()
    {
        if (!_ready || !RunLogPanel.IsExpanded || Workbench.ActualHeight <= 0) return;
        // 保留一整行任务及日志标题；窗口不能再增高时只缩短可滚动的日志正文。
        var available = Workbench.ActualHeight - Workbench.RowDefinitions[1].ActualHeight - Workbench.RowDefinitions[2].ActualHeight
            - (DeviceFilterBar.Visibility == Visibility.Visible ? DeviceFilterBar.ActualHeight + 4 : 0)
            - 44 - RunLogPanel.Margin.Top - 32 - RunLogPanel.Padding.Top - RunLogPanel.Padding.Bottom - 1;
        RunLog.Height = Math.Clamp(available, 0, 132);
    }
    private void AppendLog(string message) => AddLogEntry($"{DateTime.Now:HH:mm:ss}  {message}");
    private void AddLogEntry(string text)
    {
        // 独立范围追加原文，避免重设整个 Text 丢失用户选择；原生控件负责跨屏拖选。
        var selection = RunLog.Document.Selection;
        var start = selection.StartPosition;
        var end = selection.EndPosition;
        // 原生文档禁止只读状态写入；同步追加期间允许程序写入，结束立即恢复只读。
        RunLog.IsReadOnly = false;
        try
        {
            var range = RunLog.Document.GetRange(_logLength, _logLength);
            range.SetText(TextSetOptions.None, (_logLength == 0 ? "" : "\r") + text);
            range.ParagraphFormat.SetLineSpacing(LineSpacingRule.Exactly, 13.5f);
            range.ParagraphFormat.SpaceAfter = 4;
            _logLength = range.EndPosition;
        }
        finally { RunLog.IsReadOnly = true; }
        if (selection.StartPosition != start || selection.EndPosition != end) selection.SetRange(start, end);
        RequestLogScroll();
    }
    private void RunLog_Loaded(object sender, RoutedEventArgs e)
    {
        // 使用原生编辑控件唯一的内部滚动区域，避免外层 ScrollViewer 截断拖选滚动。
        ScrollViewer? FindScroll(DependencyObject root)
        {
            if (root is ScrollViewer scroll) return scroll;
            for (var i = 0; i < VisualTreeHelper.GetChildrenCount(root); i++)
                if (FindScroll(VisualTreeHelper.GetChild(root, i)) is { } found) return found;
            return null;
        }
        RunLogScroll = FindScroll(RunLog);
        if (RunLogScroll != null) AutomationProperties.SetAutomationId(RunLogScroll, "RunLogScroll");
        RequestLogScroll();
    }
    private void RunLog_SelectionChanged(object sender, RoutedEventArgs e)
    {
        var wasSelected = _logHasSelection;
        _logHasSelection = RunLog.Document.Selection.StartPosition != RunLog.Document.Selection.EndPosition;
        if (wasSelected && !_logHasSelection) RequestLogScroll();
    }
    private void LogPointerReleased(object sender, PointerRoutedEventArgs e)
    {
        _selectingLog = false;
        RequestLogScroll();
    }
    private void LogAutoScroll_Toggled(object sender, RoutedEventArgs e) { if (_ready) RequestLogScroll(); }
    /// <summary>
    /// 合并连续日志的滚动请求，低优先级回调先完成布局，再定位末尾。
    /// 关闭开关、折叠或用户正在选择文本时继续收集日志，保留阅读位置及选择。
    /// 自动滚动仅存在于当前窗口内存，每次启动默认开启。
    /// </summary>
    private void RequestLogScroll()
    {
        if (_logScrollPending || LogAutoScroll?.IsOn != true || !RunLogPanel.IsExpanded ||
            RunLogScroll == null || _selectingLog || _logHasSelection) return;
        _logScrollPending = DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
        {
            _logScrollPending = false;
            if (!LogAutoScroll.IsOn || !RunLogPanel.IsExpanded || RunLogScroll == null || _selectingLog || _logHasSelection) return;
            RunLogScroll.UpdateLayout();
            RunLogScroll.ChangeView(null, RunLogScroll.ScrollableHeight, null, true);
        });
    }
    private void ShowSettings(string section = "general")
    {
        if (_settingsWindow == null)
        {
            var window = new SettingsWindow(this, Settings, WatchFolders);
            window.Closed += (_, _) => { if (_settingsWindow == window) _settingsWindow = null; };
            _settingsWindow = window;
        }
        WindowLayout.Reposition(_settingsWindow, this);
        _settingsWindow.ShowSection(section);
        _settingsWindow.AppWindow.Show();
        _settingsWindow.Activate();
    }
    private void Settings_Click(object sender, RoutedEventArgs e) => ShowSettings();
    private void MonitorSettings_Click(object sender, RoutedEventArgs e) => ShowSettings("monitor");
    private void Feedback(string message, bool error = false)
    {
        if (_feedbackMessage == message && _feedbackError == error) return;
        _feedbackTimer.Stop();
        _feedbackMessage = message;
        _feedbackError = error;
        // 错误等待用户关闭；普通结果短暂显示，服务中断始终优先且不能被关闭。
        if (message.Length > 0 && !error) _feedbackTimer.Start();
        RefreshFeedback();
    }
    private void DismissFeedback_Click(object sender, RoutedEventArgs e) => Feedback("");
    private void RefreshFeedback()
    {
        var dragging = DropHint.Visibility == Visibility.Visible;
        var message = _serviceInterrupted ? (_starting ? "正在恢复分析服务…" : "分析服务已停止") :
            dragging ? "松开以加入本次任务" : _feedbackMessage;
        var detail = _serviceInterrupted ? (_serviceError.Length > 0 ? _serviceError + "\n" : "") +
            "恢复服务后可继续监控，中断任务可手动重试。" : message;
        PreviewFeedback.Text = message.Replace('\r', ' ').Replace('\n', ' ');
        ToolTipService.SetToolTip(PreviewFeedback, message.Length > 0 ? detail : null);
        ToolTipService.SetToolTip(FeedbackSummary, message.Length > 0 ? detail : null);
        AutomationProperties.SetHelpText(FeedbackSummary, detail);
        AutomationProperties.SetHelpText(PreviewFeedback, detail);
        FeedbackIcon.Glyph = _serviceInterrupted || _feedbackError && !dragging ? "\uE7BA" : "\uE946";
        RecoverService.Visibility = _serviceInterrupted ? Visibility.Visible : Visibility.Collapsed;
        RecoverService.IsEnabled = !_starting;
        DismissFeedback.Visibility = !_serviceInterrupted && !dragging && message.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        var visible = message.Length > 0;
        FeedbackBar.Visibility = visible ? Visibility.Visible : Visibility.Collapsed;
        Workbench.Margin = new Thickness(16, 0, 16, visible ? 0 : 8);
    }

    /// <summary>按钮选中的目录是日志包容器，先完整展开再入队；拖入的已解压目录仍走原直接分析流程。</summary>
    private async Task PickAnalysisInputsAsync()
    {
        if (_selectingInputs || !FileOperationsReady) return;
        _selectingInputs = true;
        AnalyzeButton.IsEnabled = EmptyAnalyzeButton.IsEnabled = false;
        try
        {
            var inputs = AnalysisInputPicker.Pick(WinRT.Interop.WindowNative.GetWindowHandle(this));
            if (inputs.Length == 0) return;
            if (IsPreview)
            {
                AddPreviewInputs(inputs.Where(File.Exists));
                Feedback($"已选择 {inputs.Length} 项；预览不会扫描目录或执行分析。");
                return;
            }
            Feedback("正在扫描日志包…");
            var result = await CoreRequestAsync("archive_inputs", new { paths = inputs });
            var paths = result.EnumerateArray().Select(p => p.GetString()!).ToArray();
            if (_exiting) return;
            if (paths.Length == 0) { Feedback("所选目录中未找到文件名包含 diag_ 的日志包。"); return; }
            await EnqueueInputsAsync(paths);
        }
        catch (Exception ex)
        {
            var message = ex is TimeoutException ? "扫描日志包超时，请缩小目录范围后重试。" : $"无法选择或扫描日志包：{ex.Message}";
            Feedback(message, error: true); AppendLog(message);
        }
        finally
        {
            _selectingInputs = false;
            AnalyzeButton.IsEnabled = EmptyAnalyzeButton.IsEnabled = true;
        }
    }
    private async void AnalyzeArchives_Click(object sender, RoutedEventArgs e) => await PickAnalysisInputsAsync();
    private async void EmptyAnalyze_Click(object sender, RoutedEventArgs e) => await PickAnalysisInputsAsync();
    internal static bool IsArchive(string path) => path.EndsWith(".zip", StringComparison.OrdinalIgnoreCase) || path.EndsWith(".tgz", StringComparison.OrdinalIgnoreCase) ||
        path.EndsWith(".tar.gz", StringComparison.OrdinalIgnoreCase) ||
        path.Contains(".tgz", StringComparison.OrdinalIgnoreCase) && path.EndsWith(".temp", StringComparison.OrdinalIgnoreCase);
    private void AddPreviewInputs(IEnumerable<string> paths)
    {
        if (!IsPreview) { _ = EnqueueInputsAsync(paths.ToArray()); return; }
        var added = 0;
        foreach (var path in paths)
        {
            var directory = Directory.Exists(path);
            if (!directory && !IsArchive(path)) continue;
            Tasks.Add(new TaskItem
            {
                Source = path, Output = directory ? path : ArchiveStem(path), IsDirectoryInput = directory,
                State = TaskState.Waiting, Summary = "已加入预览队列，未执行分析。"
            });
            AppendLog($"已选择 {path}，未执行实际分析。");
            added++;
        }
        SortTasks();
        RefreshEmptyState();
        Feedback(added == 0 ? "请选择 TGZ、TGZ.TEMP、TAR.GZ 日志包或已解压的日志文件夹" : $"已加入 {added} 个预览任务");
    }
    private void Workbench_DragOver(object sender, DragEventArgs e)
    {
        if (!e.DataView.Contains(StandardDataFormats.StorageItems)) return;
        e.AcceptedOperation = DataPackageOperation.Copy;
        e.DragUIOverride.Caption = "加入本次任务";
        DropHint.Visibility = Visibility.Visible;
        RefreshFeedback();
        e.Handled = true;
    }
    private void Workbench_DragLeave(object sender, DragEventArgs e) => ResetDrop();
    private void ResetDrop()
    {
        DropHint.Visibility = Visibility.Collapsed;
        RefreshFeedback();
    }
    private async void Workbench_Drop(object sender, DragEventArgs e)
    {
        if (!FileOperationsReady) { ResetDrop(); Feedback("正在准备更新，请取消更新后再添加任务。"); return; }
        var deferral = e.GetDeferral();
        try
        {
            if (e.DataView.Contains(StandardDataFormats.StorageItems))
                AddPreviewInputs((await e.DataView.GetStorageItemsAsync()).Select(item => item.Path));
        }
        catch (Exception ex) { Feedback($"无法读取拖入内容：{ex.Message}", error: true); }
        finally { ResetDrop(); deferral.Complete(); }
    }
}
