using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;

namespace Ugreen.Desktop;

public sealed class ProAdminRow : INotifyPropertyChanged
{
    internal ProAdminRow(ProAdminLog log, bool downloaded) { Log = log; Status = downloaded ? "已下载" : ""; }
    internal ProAdminLog Log { get; }
    public string Name => Log.Name;
    public string Summary => Log.Summary;
    private string _status = "";
    public string Status { get => _status; set { if (_status == value) return; _status = value; PropertyChanged?.Invoke(this, new(nameof(Status))); } }
    private bool _selected;
    public bool Selected { get => _selected; set { if (_selected == value) return; _selected = value; PropertyChanged?.Invoke(this, new(nameof(Selected))); } }
    public event PropertyChangedEventHandler? PropertyChanged;
}

// 只保留当前程序会话的查询条件，不持久化设备 SN；小窗关闭后再次打开仍能继续选择。
internal sealed class CloudPickerState
{
    public bool Initialized { get; set; }
    public string Serial { get; set; } = "";
    public DateOnly From { get; set; }
    public DateOnly To { get; set; }
    public string Type { get; set; } = "firmware";
    public bool Expanded { get; set; }
    public ProAdminLog[] Logs { get; set; } = [];
    public HashSet<string> Selected { get; set; } = [];
}

/// <summary>
/// 选择窗口只持有查询请求；下载交给主窗口后立即关闭，不等待或取消已交接的传输。
/// 关闭查询先取消并等待，迟到结果不能改写其他设备或新窗口的条件。
/// </summary>
internal sealed partial class ProAdminWindow : Window
{
    private readonly MainWindow _owner;
    private ProAdminClient Client => _owner.CloudClient;
    private readonly WindowAppearance _appearance;
    private readonly ObservableCollection<ProAdminRow> _rows = [];
    private readonly CancellationTokenSource _lifetime = new();
    private Task? _operation, _closeTask;
    private bool _closed, _closing, _starting = true, _started, _sizePending, _presented;
    private (bool Expanded, int Count, string Status, bool Login, uint Dpi, int WorkWidth, int WorkHeight, double FilterWidth)? _layoutKey;
    private bool _sync = true; // 初始化绑定和 ItemsSource 时不把空控件反写到保留的查询条件。
    private double? _manualWidth, _manualHeight;
    private string _serialText = "";
    private TextBox? _serialEditor;
    private CancellationTokenSource? _queryCancellation;
    private int _pasteSequence;
    private bool _handedOff;
    private bool _directoryAvailable;
    private string _directoryPath = "";
    private string _directoryFailure = "";
    private enum Pending { None, Query, Latest, Selected }
    private Pending _pending;
    private Pending _queuedInput;
    private TaskItem? _pendingTask;
    internal bool Busy => _starting || _operation is { IsCompleted: false } || _closing;

    public ProAdminWindow(MainWindow owner)
    {
        _owner = owner;
        InitializeComponent();
        // TextBox 会处理点击事件；接收已处理事件才能让再次点击已聚焦的输入框也展开历史。
        SerialInput.AddHandler(UIElement.TappedEvent, new Microsoft.UI.Xaml.Input.TappedEventHandler(Serial_Tapped), true);
        Title = "云端日志 · NAS诊断助手";
        if (owner.IsPreview) { Title += " · 界面预览"; CloudTitle.Title += " · 界面预览"; }
        ExtendsContentIntoTitleBar = true; SetTitleBar(CloudTitle);
        WindowLayout.Initialize(this, CloudPickerLayout.Width, CloudPickerLayout.Height, CloudTitle, owner, WindowSizeRange.Cloud, (width, height) =>
        {
            _manualWidth = width; _manualHeight = height; _layoutKey = null; ScheduleSize();
        });
        WindowLayout.ScaleContent(this, BodyZoom, CloudPickerLayout.Width, CloudPickerLayout.Height, cloud: true);
        if (AppWindow.Presenter is OverlappedPresenter presenter)
        { presenter.IsResizable = true; presenter.IsMaximizable = false; presenter.IsMinimizable = false; }
        _appearance = new(this, CloudShell, Wallpaper, WallpaperTint, owner.Settings, owner.Backgrounds, owner.Themes, SetStatus);
        CloudShell.ActualThemeChanged += (_, _) => WindowLayout.UpdateCaption(this, CloudShell);
        CloudShell.Loaded += async (_, _) => {
            WindowLayout.UpdateCaption(this, CloudShell);
            ConfigureSerialInput(); ScheduleSize();
            if (!_started)
            {
                _started = true;
                if (CloudShell.XamlRoot is { } root)
                {
                    root.Changed += CloudRootChanged;
                    Closed += (_, _) => root.Changed -= CloudRootChanged;
                }
                await StartAsync();
            }
        };
        AppWindow.Changed += (_, args) => { if (args.DidPositionChange) ScheduleSize(); };
        LogList.ItemsSource = _rows;
        RestorePicker();
        FromDate.DateChanged += (_, _) => FilterChanged();
        ToDate.DateChanged += (_, _) => FilterChanged();
        LogType.SelectionChanged += (_, _) => FilterChanged();
        _serialText = SerialInput.Text;
        owner.WatchFolders.CollectionChanged += FoldersChanged;
        owner.Settings.PropertyChanged += DownloadSettingsChanged;
        AppWindow.Closing += (sender, args) => { if (!_closed) { args.Cancel = true; _ = CloseAsync(); } };
        Closed += (_, _) => { owner.WatchFolders.CollectionChanged -= FoldersChanged; owner.Settings.PropertyChanged -= DownloadSettingsChanged; };
        Refresh();
        SetStatus(_owner.CloudHistory.ReadError.Length > 0 ? _owner.CloudHistory.ReadError : _owner.CloudSerials.ReadError);
    }
    private void RestorePicker()
    {
        var state = _owner.CloudPicker;
        if (!state.Initialized)
        {
            var dates = CloudLogDefaults.Dates(_owner.Settings.CloudQueryDays, DateTimeOffset.UtcNow);
            state.From = dates.From; state.To = dates.To; state.Type = _owner.Settings.CloudListType;
            state.Initialized = true;
        }
        _sync = true;
        SerialInput.Text = state.Serial;
        FromDate.Date = new DateTimeOffset(state.From.ToDateTime(TimeOnly.MinValue));
        ToDate.Date = new DateTimeOffset(state.To.ToDateTime(TimeOnly.MinValue));
        SetType(state.Type); SetExpanded(state.Expanded);
        FillRows(state.Logs, state.Selected);
        _sync = false;
    }
    private void SavePicker()
    {
        if (_sync || _closing || _closed || _handedOff) return;
        var state = _owner.CloudPicker;
        state.Serial = SerialInput.Text;
        if (FromDate.Date is { } from) state.From = DateOnly.FromDateTime(from.Date);
        if (ToDate.Date is { } to) state.To = DateOnly.FromDateTime(to.Date);
        state.Type = CloudLogDefaults.TypeForIndex(LogType.SelectedIndex);
        state.Expanded = ListPanel.Visibility == Visibility.Visible;
        state.Logs = _rows.Select(r => r.Log).ToArray();
        state.Selected = LogList.SelectedItems.Cast<ProAdminRow>().Select(r => r.Log.Id).ToHashSet();
    }
    private void ResetDefaults()
    {
        var dates = CloudLogDefaults.Dates(_owner.Settings.CloudQueryDays, DateTimeOffset.UtcNow);
        FromDate.Date = new DateTimeOffset(dates.From.ToDateTime(TimeOnly.MinValue));
        ToDate.Date = new DateTimeOffset(dates.To.ToDateTime(TimeOnly.MinValue));
        SetType(_owner.Settings.CloudListType);
    }
    private void SetType(string type) => LogType.SelectedIndex = type switch { "" => 1, "client" => 2, "player" => 3, _ => 0 };
    private async Task StartAsync()
    {
        _operation = _owner.InitializeCloudAccountAsync();
        try { await _operation; }
        finally
        {
            _operation = null; _starting = false;
            if (!_closing) { Refresh(); _owner.NotifyCloudAccount(); SerialInput.Focus(FocusState.Programmatic); ResumePending(); }
        }
    }
    internal void Present(TaskItem? task = null)
    {
        if (Busy && !_starting) { Activate(); return; }
        // 所有入口先恢复目标状态并完成布局，不能先显示收起的空壳再展开。
        if (task != null)
        {
            _pending = Pending.None; _pendingTask = task;
            SerialInput.Text = task.AssociationSerial; _serialText = SerialInput.Text;
            FillRows([], []); SetStatus(""); SetExpanded(true);
        }
        ResizeToContent();
        _presented = true;
        Activate();
        if (task != null) ResumePending();
        else SerialInput.Focus(FocusState.Programmatic);
    }
    private void ResumePending()
    {
        if (Busy || _closed || _owner.CloudAccountBusy) return;
        if (_queuedInput != Pending.None)
        {
            var action = _queuedInput; _queuedInput = Pending.None;
            if (action == Pending.Latest) _ = HandOffAsync(null);
            else _ = QueryAsync();
            return;
        }
        if (_pendingTask is { } task)
        {
            _pendingTask = null;
            DispatcherQueue.TryEnqueue(async () => await ResolveTaskAsync(task));
        }
        else if (Client.SignedIn && _pending != Pending.None)
        {
            var pending = _pending; _pending = Pending.None;
            if (pending == Pending.Latest) _ = HandOffAsync(null);
            else if (pending == Pending.Selected) _ = HandOffAsync(LogList.SelectedItems.Cast<ProAdminRow>().Select(r => r.Log).ToArray());
            else _ = QueryAsync();
        }
    }
    private async Task ResolveTaskAsync(TaskItem task)
    {
        if (Busy || _closed) return;
        var serial = "";
        SerialInput.Text = "";
        await RunQueryAsync(async cancellation => {
            SetStatus("正在读取设备序列号…");
            if (task.AssociationSerial.Length > 0) serial = task.AssociationSerial;
            else if (_owner.IsPreview || task.Cloud != null) serial = "";
            else
            {
                var result = await _owner.CoreRequestAsync("task_device", new { task_ids = new[] { task.Id } });
                cancellation.ThrowIfCancellationRequested(); serial = CoreTaskJson.ReadString(result, "device_serial", optional: true);
                if (serial.Length > 0) _owner.DeviceIdentityResolved(task, serial);
            }
            if (serial.Length > 0) SerialInput.Text = serial;
            SetStatus(serial.Length > 0 ? "" : "未识别到设备序列号，请输入后查询。");
        });
        if (serial.Length > 0 && !_closing) { _sync = true; ResetDefaults(); _sync = false; SetExpanded(true); await QueryAsync(); }
    }
    private void FoldersChanged(object? sender, System.Collections.Specialized.NotifyCollectionChangedEventArgs e) => Refresh();
    private void DownloadSettingsChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(PreviewSettings.CloudDownloadDirectory)) Refresh();
    }
    private void SetStatus(string text)
    {
        if (_closed) return;
        StatusText.Text = text; StatusText.Visibility = text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        ToolTipService.SetToolTip(StatusText, text); UpdateFeedback(); ScheduleSize();
    }
    private void UpdateFeedback()
    {
        var feedback = StatusText.Text.Length > 0;
        LoginPrompt.Visibility = _pending != Pending.None && !Client.SignedIn ? Visibility.Visible : Visibility.Collapsed;
        FeedbackPanel.Visibility = feedback ? Visibility.Visible : Visibility.Collapsed;
    }
    private void Refresh()
    {
        if (_closed) return;
        var busy = Busy || _owner.CloudAccountBusy;
        UpdateFeedback();
        RefreshLocation();
        DownloadButton.IsEnabled = !busy && !_owner.CloudDownloadBusy && LogList.SelectedItems.Count > 0;
        SerialInput.IsEnabled = !busy || _queryCancellation != null;
        FromDate.IsEnabled = ToDate.IsEnabled = LogType.IsEnabled = LogList.IsEnabled = !busy;
        QueryProgress.Visibility = Busy && !_starting ? Visibility.Visible : Visibility.Collapsed;
        LogList.Visibility = SelectionFooter.Visibility = _rows.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        SelectionText.Text = $"共 {_rows.Count} 份 · 已选 {LogList.SelectedItems.Count} 份";
        SelectAllLogs.IsEnabled = !busy && _rows.Count > 0;
        SelectAllLogs.IsChecked = LogList.SelectedItems.Count == 0 ? false : LogList.SelectedItems.Count == _rows.Count ? true : null;
        ScheduleSize();
    }
    internal void RefreshLocation(bool recheck = false)
    {
        if (recheck || _directoryPath != _owner.Settings.CloudDownloadDirectory) _directoryFailure = "";
        _directoryPath = _owner.Settings.CloudDownloadDirectory;
        var reason = _directoryFailure;
        _directoryAvailable = false;
        // 写入失败持续显示到用户修复设置或再次提交，普通选中/查询刷新不能把它伪装为可用。
        if (_directoryFailure.Length == 0)
        {
            try { _ = _owner.CloudDownloadRoot(checkWrite: false); _directoryAvailable = _directoryPath.Length > 0; }
            catch (IOException ex) { reason = ex.Message; }
        }
        DownloadLocationIcon.Glyph = _directoryPath.Length > 0 && !_directoryAvailable ? "\uE7BA" : "\uE8B7";
        FolderSettings.Content = _directoryAvailable ? new FontIcon { Glyph = "\uE713", FontSize = 14 } :
            _directoryPath.Length == 0 ? new FontIcon { Glyph = "\uE76C", FontSize = 12 } : "去设置";
        ToolTipService.SetToolTip(DownloadLocation, _directoryAvailable ? $"打开下载目录：{_directoryPath}" : reason);
        AutomationProperties.SetName(DownloadLocation, _directoryAvailable ? $"打开下载目录：{_directoryPath}" : _directoryPath.Length == 0 ? "设置下载位置" : "下载目录不可用，去设置");
        AutomationProperties.SetHelpText(DownloadLocation, reason);
        UpdateLocationPath();
    }
    private void UpdateLocationPath()
    {
        if (!_directoryAvailable) { DownloadLocationText.Text = _directoryPath.Length == 0 ? "设置下载位置" : "下载目录不可用"; return; }
        var width = DownloadLocation.ActualWidth;
        DownloadLocationText.Text = width <= 0 ? _directoryPath : CloudPickerLayout.FitPath(_directoryPath, text => MeasureText(text, DownloadLocation) <= width);
    }
    private void DownloadLocation_SizeChanged(object sender, SizeChangedEventArgs e) => UpdateLocationPath();
    private void DownloadLocation_Click(object sender, RoutedEventArgs e)
    {
        if (!_directoryAvailable) { _owner.ManageCloudFolders(); return; }
        try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(_directoryPath) { UseShellExecute = true }); }
        catch (Exception ex) { SetStatus($"打开下载目录失败：{ex.Message}"); }
    }
    internal void RefreshAccount()
    {
        if (_closed || _closing) return;
        foreach (var row in _rows) row.Status = _owner.CloudHistory.ExistingPath(row.Log) != null ? "已下载" : "";
        Refresh(); ResumePending();
    }
    private void Login_Click(Microsoft.UI.Xaml.Documents.Hyperlink sender, Microsoft.UI.Xaml.Documents.HyperlinkClickEventArgs args) =>
        _owner.LoginCloudAccount(this, CloudShell.RequestedTheme);
    private bool RequireLogin(Pending pending)
    {
        if (_owner.IsPreview || Client.SignedIn) { _pending = Pending.None; return true; }
        _pending = pending; SetExpanded(true); SetStatus(""); Refresh(); return false;
    }
    private async Task RunQueryAsync(Func<CancellationToken, Task> action, bool replaceable = false)
    {
        if (Busy || _owner.CloudAccountBusy) return;
        if (!_owner.CloudOperationsReady) { SetStatus("正在准备更新或退出，请稍后重试。"); return; }
        using var cancellation = CancellationTokenSource.CreateLinkedTokenSource(_lifetime.Token);
        if (replaceable) _queryCancellation = cancellation;
        try
        {
            // 独立异步边界使 Busy 在查询整个生命周期内有效。
            _operation = QueryCoreAsync(action, cancellation.Token); Refresh(); _owner.NotifyCloudAccount(); await _operation;
        }
        catch (OperationCanceledException) { }
        catch (Exception ex)
        {
            if (cancellation.IsCancellationRequested) return;
            if (ex is ProAdminAuthenticationException && replaceable)
            {
                _owner.ExpireCloudAccount(); RequireLogin(Pending.Query);
            }
            else SetStatus(ex is IOException ? ex.Message : "查询失败，请检查网络后重试。");
        }
        finally { _operation = null; _queryCancellation = null; if (!_closing) { Refresh(); _owner.NotifyCloudAccount(); ResumePending(); } }
    }
    private static async Task QueryCoreAsync(Func<CancellationToken, Task> action, CancellationToken token)
    { await Task.Yield(); token.ThrowIfCancellationRequested(); await action(token); }
    private void SetExpanded(bool expanded)
    {
        ListPanel.Visibility = expanded ? Visibility.Visible : Visibility.Collapsed;
        ScheduleSize();
    }
    private void ScheduleSize()
    {
        if (_closed || _closing || !_presented || _sync || _sizePending) return;
        _sizePending = DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () => {
            _sizePending = false;
            if (!_closed && !_closing) ResizeToContent();
        });
    }
    private void CloudRootChanged(XamlRoot sender, XamlRootChangedEventArgs args)
    {
        ScheduleSize();
    }
    private void ResizeToContent()
    {
        if (AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Maximized or OverlappedPresenterState.Minimized }) return;
        var dpi = GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this));
        var scale = dpi / 96.0;
        var area = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        var expanded = ListPanel.Visibility == Visibility.Visible;
        // 原生外框与客户区来自同一时刻；不使用尚未完成布局的 ActualHeight。
        var frameWidth = Math.Max(0, AppWindow.Size.Width - AppWindow.ClientSize.Width);
        var frameHeight = Math.Max(0, AppWindow.Size.Height - AppWindow.ClientSize.Height);
        MeasureControls();
        var filterWidth = FromDate.MinWidth + ToDate.MinWidth + LogType.Width + 24 + MeasureText("至", FromDate) + 24;
        var key = (expanded, expanded ? _rows.Count : 0, StatusText.Text, LoginPrompt.Visibility == Visibility.Visible, dpi, area.Width, area.Height, filterWidth);
        // 隐藏时也计入完整筛选行，收起和展开同宽。
        var contentWidth = CloudPickerLayout.ContentWidth(_manualWidth ?? filterWidth);
        var width = Math.Max(1, (CloudPickerLayout.OuterWidth(scale, area.Width, contentWidth, frameWidth) - frameWidth) / scale);
        var zoom = CloudPickerLayout.Zoom(width);
        var layoutWidth = width / zoom;
        var wrap = layoutWidth < filterWidth;
        var stackDates = wrap && layoutWidth < FromDate.MinWidth + ToDate.MinWidth + 64;
        if (stackDates) FromDate.MinWidth = ToDate.MinWidth = Math.Min(FromDate.MinWidth, Math.Max(1, layoutWidth - 24));
        if (_layoutKey == key) return;
        if (_layoutKey != null) _manualHeight = null;
        _layoutKey = key;
        FilterRow.RowSpacing = 0;
        DateSeparator.Visibility = stackDates ? Visibility.Collapsed : Visibility.Visible;
        Grid.SetColumnSpan(FromDate, stackDates ? 4 : 1);
        Grid.SetColumn(ToDate, stackDates ? 0 : 2);
        Grid.SetColumnSpan(ToDate, stackDates ? 4 : wrap ? 2 : 1);
        Grid.SetRow(ToDate, stackDates ? 1 : 0);
        Grid.SetRow(LogType, stackDates ? 2 : wrap ? 1 : 0);
        Grid.SetColumn(LogType, wrap ? 0 : 3);
        Grid.SetColumnSpan(LogType, wrap ? 4 : 1);
        LogType.HorizontalAlignment = wrap ? HorizontalAlignment.Right : HorizontalAlignment.Stretch;
        LogList.Height = expanded ? CloudLogDefaults.ListHeight(_rows.Count) : 0;
        CloudContent.Measure(new Windows.Foundation.Size(layoutWidth, double.PositiveInfinity));
        DownloadLocationBar.Measure(new Windows.Foundation.Size(layoutWidth, double.PositiveInfinity));
        var locationHeight = DownloadLocationBar.DesiredSize.Height;
        var heightBudget = _manualHeight is { } manualHeight ? Math.Min(area.Height, (int)Math.Round(manualHeight * scale) + frameHeight) : area.Height;
        var fit = CloudPickerLayout.Fit(Math.Max(_manualHeight ?? 0, CloudTitle.Height + (CloudContent.DesiredSize.Height + locationHeight) * zoom), LogList.Height * zoom, scale, frameHeight, area.Width, heightBudget, contentWidth, frameWidth);
        if (fit.ListHeight / zoom != LogList.Height)
        {
            LogList.Height = fit.ListHeight / zoom;
            CloudContent.Measure(new Windows.Foundation.Size(layoutWidth, double.PositiveInfinity));
        }
        // 在激活之前也安排一次布局，使首次显示使用最终内容和尺寸。
        var bodyHeight = Math.Max(0, ((fit.Height - frameHeight) / scale - CloudTitle.Height) / zoom);
        CloudBody.Measure(new Windows.Foundation.Size(layoutWidth, bodyHeight));
        CloudBody.Arrange(new Windows.Foundation.Rect(0, 0, layoutWidth, bodyHeight));
        var size = new Windows.Graphics.SizeInt32(fit.Width, fit.Height);
        if (size.Width != AppWindow.Size.Width || size.Height != AppWindow.Size.Height) AppWindow.Resize(size);
        WindowLayout.Constrain(this);
    }
    [DllImport("user32.dll")] private static extern uint GetDpiForWindow(nint window);
    private static double MeasureText(string text, Control control)
    {
        var label = new TextBlock { Text = text, FontFamily = control.FontFamily, FontSize = control.FontSize,
            FontWeight = control.FontWeight, FontStyle = control.FontStyle, FontStretch = control.FontStretch,
            CharacterSpacing = control.CharacterSpacing };
        label.Measure(new Windows.Foundation.Size(double.PositiveInfinity, double.PositiveInfinity));
        return label.DesiredSize.Width;
    }
    private static T? TemplatePart<T>(DependencyObject root, string name) where T : FrameworkElement
    {
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(root); i++)
        {
            var child = VisualTreeHelper.GetChild(root, i);
            if (child is T part && part.Name == name) return part;
            if (TemplatePart<T>(child, name) is { } nested) return nested;
        }
        return null;
    }
    private void MeasureControls()
    {
        FromDate.ApplyTemplate(); ToDate.ApplyTemplate(); LogType.ApplyTemplate(); ConfigureSerialInput();
        foreach (var date in new[] { FromDate, ToDate })
        {
            var padding = TemplatePart<TextBlock>(date, "DateText")?.Padding ?? new Thickness(12, 0, 0, 2);
            date.MinWidth = Math.Max(132, Math.Ceiling(MeasureText("2000-08-28", date) + padding.Left + padding.Right + 32 + date.BorderThickness.Left + date.BorderThickness.Right));
        }
        var arrowWidth = 38d;
        if (TemplatePart<FrameworkElement>(LogType, "DropDownGlyph") is { } glyph && VisualTreeHelper.GetParent(glyph) is Grid template &&
            template.ColumnDefinitions.ElementAtOrDefault(Grid.GetColumn(glyph)) is { } column && column.Width.IsAbsolute)
            arrowWidth = column.Width.Value;
        LogType.Width = CloudPickerLayout.TypeWidth(MeasureText("全部类型", LogType),
            LogType.Padding.Left + LogType.Padding.Right + LogType.BorderThickness.Left + LogType.BorderThickness.Right, arrowWidth);
    }
    private void ConfigureSerialInput()
    {
        SerialInput.ApplyTemplate();
        var input = TemplatePart<TextBox>(SerialInput, "TextBox");
        if (input == null) return;
        if (!ReferenceEquals(_serialEditor, input))
        {
            if (_serialEditor != null) _serialEditor.Paste -= Serial_Paste;
            _serialEditor = input;
            input.Paste += Serial_Paste;
        }
    }
    private async void Serial_Paste(object sender, TextControlPasteEventArgs args)
    {
        args.Handled = true;
        await PasteSerialAsync((TextBox)sender);
    }
    private async Task PasteSerialAsync(TextBox editor)
    {
        var sequence = ++_pasteSequence;
        var before = editor.Text;
        var start = editor.SelectionStart;
        var length = editor.SelectionLength;
        try
        {
            var clipboard = Clipboard.GetContent();
            if (!clipboard.Contains(StandardDataFormats.Text)) return;
            var pasted = (await clipboard.GetTextAsync()).Trim();
            if (_closing || sequence != _pasteSequence || editor.Text != before) return;
            if (pasted.Any(char.IsControl)) { SetStatus("请只粘贴一个设备序列号。"); return; }
            var serial = before.Remove(start, length).Insert(start, pasted).Trim();
            SerialInput.Text = serial;
            editor.Select(Math.Min(start + pasted.Length, serial.Length), 0);
            UpdateSerial(serial);
            RequestInput(Pending.Query);
        }
        catch (Exception ex) when (ex is System.Runtime.InteropServices.COMException or UnauthorizedAccessException)
        { if (!_closing) SetStatus("无法读取剪贴板，请重新复制序列号后粘贴。"); }
    }
    private void UpdateSerial(string serial)
    {
        if (_serialText == serial) return;
        _serialText = serial;
        _queuedInput = _pending = Pending.None;
        _queryCancellation?.Cancel();
        _rows.Clear(); SetStatus(""); SetExpanded(false); SavePicker(); Refresh();
    }
    private void RequestInput(Pending action)
    {
        if (_closing || _sync || string.IsNullOrWhiteSpace(SerialInput.Text)) return;
        SerialInput.IsSuggestionListOpen = false;
        if (action == Pending.Query) SetExpanded(true);
        SavePicker(); _pending = Pending.None; _queuedInput = action;
        _queryCancellation?.Cancel(); ResumePending();
    }
    private void FilterChanged()
    {
        if (ListPanel.Visibility == Visibility.Visible) RequestInput(Pending.Query);
    }
    private void Serial_TextChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args)
    {
        if (_sync || _serialText == sender.Text) return;
        UpdateSerial(sender.Text);
        if (args.Reason == AutoSuggestionBoxTextChangeReason.UserInput && sender.Text.Length > 0) ShowSerialHistory(sender.Text);
        else if (sender.Text.Length == 0) sender.IsSuggestionListOpen = false;
    }
    private void Serial_GotFocus(object sender, RoutedEventArgs e) => ConfigureSerialInput();
    private void Serial_Tapped(object sender, Microsoft.UI.Xaml.Input.TappedRoutedEventArgs e)
    {
        // 仅接受输入文本区域，建议项点击由原生选择逻辑关闭，不能再次展开。
        for (var current = e.OriginalSource as DependencyObject; current != null && current != SerialInput; current = VisualTreeHelper.GetParent(current))
            if (current is TextBox) { ShowSerialHistory(""); break; }
    }
    private void Serial_SuggestionChosen(AutoSuggestBox sender, AutoSuggestBoxSuggestionChosenEventArgs args)
    { sender.Text = args.SelectedItem?.ToString() ?? ""; }
    private async void Serial_PreviewKeyDown(object sender, Microsoft.UI.Xaml.Input.KeyRoutedEventArgs e)
    {
        if (e.Key == Windows.System.VirtualKey.Insert && _serialEditor != null &&
            Microsoft.UI.Input.InputKeyboardSource.GetKeyStateForCurrentThread(Windows.System.VirtualKey.Shift).HasFlag(Windows.UI.Core.CoreVirtualKeyStates.Down))
        { e.Handled = true; await PasteSerialAsync(_serialEditor); }
        else if (e.Key == Windows.System.VirtualKey.Down && !SerialInput.IsSuggestionListOpen)
        { ShowSerialHistory(""); e.Handled = true; }
        else if (e.Key == Windows.System.VirtualKey.Escape && SerialInput.IsSuggestionListOpen)
        { SerialInput.IsSuggestionListOpen = false; e.Handled = true; }
    }
    private void ShowSerialHistory(string filter)
    {
        var items = _owner.CloudSerials.Match(filter, _owner.Settings.CloudSerialHistoryLimit);
        SerialInput.ItemsSource = items;
        SerialInput.IsSuggestionListOpen = items.Length > 0;
    }
    private void Serial_QuerySubmitted(AutoSuggestBox sender, AutoSuggestBoxQuerySubmittedEventArgs args)
    {
        UpdateSerial(sender.Text);
        RequestInput(args.ChosenSuggestion != null ? Pending.Query : Pending.Latest);
    }
    private void FillRows(IEnumerable<ProAdminLog> logs, HashSet<string> selected)
    {
        var syncing = _sync; _sync = true;
        try
        {
            _rows.Clear();
            foreach (var log in logs)
            {
                var row = new ProAdminRow(log, _owner.CloudHistory.ExistingPath(log) != null) { Selected = selected.Contains(log.Id) }; _rows.Add(row);
                if (row.Selected) LogList.SelectedItems.Add(row);
            }
        }
        finally { _sync = syncing; }
        Refresh();
    }
    private async Task QueryAsync()
    {
        if (SerialInput.Text.Trim().Length == 0) { SetStatus("请输入完整设备序列号。"); return; }
        if (!RequireLogin(Pending.Query)) return;
        await RunQueryAsync(async cancellation => {
            if (FromDate.Date is not { } from || ToDate.Date is not { } to) throw new IOException("请选择上传开始和结束日期。");
            var selected = LogList.SelectedItems.Cast<ProAdminRow>().Select(r => r.Log.Id).ToHashSet();
            SetStatus("");
            _owner.RememberCloudSerial(SerialInput.Text);
            var type = CloudLogDefaults.TypeForIndex(LogType.SelectedIndex);
            IReadOnlyList<ProAdminLog> logs = _owner.IsPreview
                ? [new("preview", SerialInput.Text, "示例日志.zip", type.Length == 0 ? "firmware" : type, "", "", from.ToString("yyyy-MM-dd"))]
                : await Client.QueryAsync(SerialInput.Text.Trim(), DateOnly.FromDateTime(from.Date), DateOnly.FromDateTime(to.Date), type, cancellation);
            cancellation.ThrowIfCancellationRequested(); FillRows(logs, selected); SavePicker();
            SetStatus(logs.Count == 0 ? "所选日期内无匹配日志。" : "");
        }, replaceable: true);
    }
    private async void Download_Click(object sender, RoutedEventArgs e) => await HandOffAsync(LogList.SelectedItems.Cast<ProAdminRow>().Select(r => r.Log).ToArray());
    private async Task HandOffAsync(ProAdminLog[]? logs)
    {
        if (Busy) return;
        if (_owner.CloudDownloadBusy) { SetStatus("已有云端下载正在处理，请完成后重试。"); return; }
        if (SerialInput.Text.Trim().Length == 0) { SetStatus("请输入完整设备序列号。"); return; }
        if (logs is { Length: 0 }) { SetStatus("请先勾选要下载的日志。"); return; }
        if (!RequireLogin(logs == null ? Pending.Latest : Pending.Selected)) return;
        string root;
        try { root = _owner.CloudDownloadRoot(); _directoryFailure = ""; }
        catch (IOException ex) { _directoryFailure = ex.Message; RefreshLocation(); SetStatus(""); return; }
        try
        {
            _owner.BeginCloudDownload(SerialInput.Text.Trim(), logs, root);
            _handedOff = true;
            await CloseAsync();
        }
        catch (IOException ex) { RefreshLocation(); SetStatus(ex.Message); }
    }
    private void Selection_Changed(object sender, SelectionChangedEventArgs e)
    {
        foreach (ProAdminRow row in e.RemovedItems) row.Selected = false;
        foreach (ProAdminRow row in e.AddedItems) row.Selected = true;
        if (!_sync) { SavePicker(); Refresh(); }
    }
    private void RowSelection_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not CheckBox { Tag: ProAdminRow row } box) return;
        if (box.IsChecked == true) { if (!LogList.SelectedItems.Contains(row)) LogList.SelectedItems.Add(row); }
        else LogList.SelectedItems.Remove(row);
    }
    private void SelectAll_Click(object sender, RoutedEventArgs e)
    {
        if (LogList.SelectedItems.Count == _rows.Count) LogList.SelectedItems.Clear(); else LogList.SelectAll();
    }
    private void ManageFolders_Click(object sender, RoutedEventArgs e) => _owner.ManageCloudFolders();
    internal Task CloseAsync() => _closeTask ??= CloseCoreAsync();
    private async Task CloseCoreAsync()
    {
        SavePicker(); _closing = true; _pending = Pending.None; _pendingTask = null; _lifetime.Cancel();
        _owner.CloseCloudLogin(this);
        if (_operation != null) { try { await _operation; } catch (Exception) { } }
        _closed = true; _lifetime.Dispose();
        _owner.WatchFolders.CollectionChanged -= FoldersChanged;
        _owner.Settings.PropertyChanged -= DownloadSettingsChanged; Close();
    }
}
