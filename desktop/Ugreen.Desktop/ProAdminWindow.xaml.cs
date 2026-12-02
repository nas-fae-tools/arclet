using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Media;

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
    private (bool Expanded, int Count, string Status, bool Help, uint Dpi, int WorkWidth, int WorkHeight, double FilterWidth)? _layoutKey;
    private bool _sync = true; // 初始化绑定和 ItemsSource 时不把空控件反写到保留的查询条件。
    private string _serialText = "";
    private enum Pending { None, Query, Latest, Selected }
    private Pending _pending;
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
        WindowLayout.Initialize(this, CloudPickerLayout.Width, 80, CloudTitle, owner);
        if (AppWindow.Presenter is OverlappedPresenter presenter)
        { presenter.IsResizable = false; presenter.IsMaximizable = false; }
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
        _serialText = SerialInput.Text;
        owner.WatchFolders.CollectionChanged += FoldersChanged;
        AppWindow.Closing += (sender, args) => { if (!_closed) { args.Cancel = true; _ = CloseAsync(); } };
        Closed += (_, _) => { owner.WatchFolders.CollectionChanged -= FoldersChanged; };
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
            state.Expanded = _owner.Settings.CloudExpandList; state.Initialized = true;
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
        if (_sync || _closed) return;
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
        if (_pendingTask is { } task)
        {
            _pendingTask = null;
            DispatcherQueue.TryEnqueue(async () => await ResolveTaskAsync(task));
        }
        else if (Client.SignedIn && _pending != Pending.None)
        {
            var pending = _pending; _pending = Pending.None;
            DispatcherQueue.TryEnqueue(async () => {
                if (pending == Pending.Latest) await HandOffAsync(null);
                else if (pending == Pending.Selected) await HandOffAsync(LogList.SelectedItems.Cast<ProAdminRow>().Select(r => r.Log).ToArray());
                else await QueryAsync();
            });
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
        if (serial.Length > 0 && !_closing) { ResetDefaults(); await QueryAsync(); }
    }
    private void FoldersChanged(object? sender, System.Collections.Specialized.NotifyCollectionChangedEventArgs e) => Refresh();
    private void SetStatus(string text)
    {
        if (_closed) return;
        StatusText.Text = text; StatusText.Visibility = text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        ToolTipService.SetToolTip(StatusText, text); UpdateFeedback(); ScheduleSize();
    }
    private void UpdateFeedback()
    {
        var feedback = StatusText.Text.Length > 0;
        AccountSettings.Visibility = feedback && !Client.SignedIn ? Visibility.Visible : Visibility.Collapsed;
        FolderSettings.Visibility = feedback && (_owner.WatchFolders.Count == 0 || !Directory.Exists(_owner.WatchFolders[0])) ? Visibility.Visible : Visibility.Collapsed;
        HelpLinks.Visibility = AccountSettings.Visibility == Visibility.Visible || FolderSettings.Visibility == Visibility.Visible ? Visibility.Visible : Visibility.Collapsed;
        FeedbackPanel.Visibility = feedback ? Visibility.Visible : Visibility.Collapsed;
    }
    private void Refresh()
    {
        if (_closed) return;
        var busy = Busy || _owner.CloudAccountBusy;
        UpdateFeedback();
        AccountSettings.IsEnabled = FolderSettings.IsEnabled = !busy;
        QueryButton.IsEnabled = !busy && SerialInput.Text.Trim().Length > 0;
        LatestButton.IsEnabled = QueryButton.IsEnabled && !_owner.CloudDownloadBusy;
        DownloadButton.IsEnabled = !busy && !_owner.CloudDownloadBusy && LogList.SelectedItems.Count > 0;
        SerialInput.IsEnabled = FromDate.IsEnabled = ToDate.IsEnabled = LogType.IsEnabled = LogList.IsEnabled = !busy;
        var queryName = Busy && !_starting ? "正在查询日志" : "查询日志";
        ToolTipService.SetToolTip(QueryButton, queryName);
        AutomationProperties.SetName(QueryButton, queryName);
        QueryProgress.Visibility = Busy && !_starting ? Visibility.Visible : Visibility.Collapsed;
        LogList.Visibility = SelectionFooter.Visibility = _rows.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        SelectionText.Text = $"共 {_rows.Count} 份 · 已选 {LogList.SelectedItems.Count} 份";
        SelectAllLogs.IsEnabled = !busy && _rows.Count > 0;
        SelectAllLogs.IsChecked = LogList.SelectedItems.Count == 0 ? false : LogList.SelectedItems.Count == _rows.Count ? true : null;
        ScheduleSize();
    }
    internal void RefreshAccount()
    {
        if (_closed || _closing) return;
        foreach (var row in _rows) row.Status = _owner.CloudHistory.ExistingPath(row.Log) != null ? "已下载" : "";
        Refresh(); ResumePending();
    }
    private void AccountSettings_Click(object sender, RoutedEventArgs e) => _owner.OpenCloudAccountSettings();
    private bool RequireLogin(Pending pending)
    {
        if (Client.SignedIn) { _pending = Pending.None; return true; }
        _pending = pending; SetStatus("请先在设置中登录日志平台。"); Refresh(); return false;
    }
    private async Task RunQueryAsync(Func<CancellationToken, Task> action)
    {
        if (Busy || _owner.CloudAccountBusy) return;
        if (!_owner.CloudOperationsReady) { SetStatus("正在准备更新或退出，请稍后重试。"); return; }
        if (_owner.IsPreview) { SetStatus("预览模式不查询或下载文件。"); return; }
        try
        {
            // 独立异步边界使 Busy 在查询整个生命周期内有效。
            _operation = QueryCoreAsync(action); Refresh(); _owner.NotifyCloudAccount(); await _operation;
        }
        catch (OperationCanceledException) { }
        catch (Exception ex)
        {
            SetStatus(ex is IOException ? ex.Message : "查询失败，请检查网络后重试。");
            if (ex is ProAdminAuthenticationException) _owner.ExpireCloudAccount();
        }
        finally { _operation = null; if (!_closing) { Refresh(); _owner.NotifyCloudAccount(); } }
    }
    private async Task QueryCoreAsync(Func<CancellationToken, Task> action) { await Task.Yield(); await action(_lifetime.Token); }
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
        var key = (expanded, expanded ? _rows.Count : 0, StatusText.Text, HelpLinks.Visibility == Visibility.Visible, dpi, area.Width, area.Height, filterWidth);
        if (_layoutKey == key) return;
        _layoutKey = key;
        // 隐藏时也计入完整筛选行，收起和展开同宽；首行星号列填满输入区，两个图标靠右。
        var contentWidth = CloudPickerLayout.ContentWidth(filterWidth);
        var width = Math.Max(1, (CloudPickerLayout.OuterWidth(scale, area.Width, contentWidth, frameWidth) - frameWidth) / scale);
        LogList.Height = expanded ? CloudLogDefaults.ListHeight(_rows.Count) : 0;
        CloudContent.Measure(new Windows.Foundation.Size(width, double.PositiveInfinity));
        var fit = CloudPickerLayout.Fit(CloudContent.DesiredSize.Height, LogList.Height, scale, frameHeight, area.Width, area.Height, contentWidth, frameWidth);
        if (fit.ListHeight != LogList.Height)
        {
            LogList.Height = fit.ListHeight;
            CloudContent.Measure(new Windows.Foundation.Size(width, double.PositiveInfinity));
        }
        // 在激活之前也安排一次布局，使首次显示使用最终内容和尺寸。
        CloudContent.Arrange(new Windows.Foundation.Rect(0, 0, width, Math.Max(1, (fit.Height - frameHeight) / scale)));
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
        input.ApplyTemplate();
        if (TemplatePart<Button>(input, "DeleteButton") is { } clear)
        {
            // 原生焦点状态仍可能将按钮设为可见；宽度和透明度同时归零，确保不占位也不溢出图标。
            clear.MinWidth = clear.MaxWidth = clear.Width = 0;
            clear.Padding = new Thickness(0); clear.Opacity = 0; clear.IsHitTestVisible = false;
        }
    }
    private async void Query_Click(object sender, RoutedEventArgs e)
    {
        SetExpanded(true); SavePicker(); await QueryAsync();
    }
    private async void Latest_Click(object sender, RoutedEventArgs e) => await HandOffAsync(null);
    private void Serial_TextChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args)
    {
        if (_sync || _serialText == sender.Text) return;
        _serialText = sender.Text;
        _rows.Clear(); _pending = Pending.None; SetStatus(""); SavePicker(); Refresh();
        if (args.Reason == AutoSuggestionBoxTextChangeReason.UserInput) ShowSerialHistory(sender.Text);
    }
    private void Serial_GotFocus(object sender, RoutedEventArgs e) => ConfigureSerialInput();
    private void Serial_Tapped(object sender, Microsoft.UI.Xaml.Input.TappedRoutedEventArgs e)
    {
        // 仅接受输入文本区域，建议项点击由原生选择逻辑关闭，不能再次展开。
        for (var current = e.OriginalSource as DependencyObject; current != null && current != SerialInput; current = VisualTreeHelper.GetParent(current))
            if (current is TextBox) { ShowSerialHistory(""); break; }
    }
    private void Serial_SuggestionChosen(AutoSuggestBox sender, AutoSuggestBoxSuggestionChosenEventArgs args)
    { sender.Text = args.SelectedItem?.ToString() ?? ""; sender.IsSuggestionListOpen = false; }
    private void Serial_PreviewKeyDown(object sender, Microsoft.UI.Xaml.Input.KeyRoutedEventArgs e)
    {
        if (e.Key == Windows.System.VirtualKey.Down && !SerialInput.IsSuggestionListOpen)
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
    private async void Serial_QuerySubmitted(AutoSuggestBox sender, AutoSuggestBoxQuerySubmittedEventArgs args)
    {
        // 原生建议选择只回填；输入后单独按回车仍沿用下载/查询行为。
        if (args.ChosenSuggestion != null) return;
        if (ListPanel.Visibility == Visibility.Visible) await QueryAsync(); else await HandOffAsync(null);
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
            var logs = await Client.QueryAsync(SerialInput.Text, DateOnly.FromDateTime(from.Date), DateOnly.FromDateTime(to.Date),
                CloudLogDefaults.TypeForIndex(LogType.SelectedIndex), cancellation);
            cancellation.ThrowIfCancellationRequested(); FillRows(logs, selected); SavePicker();
            SetStatus(logs.Count == 0 ? "所选日期内无匹配日志。" : "");
        });
    }
    private async void Download_Click(object sender, RoutedEventArgs e) => await HandOffAsync(LogList.SelectedItems.Cast<ProAdminRow>().Select(r => r.Log).ToArray());
    private async Task HandOffAsync(ProAdminLog[]? logs)
    {
        if (Busy || _owner.CloudDownloadBusy) return;
        if (SerialInput.Text.Trim().Length == 0) { SetStatus("请输入完整设备序列号。"); return; }
        if (logs is { Length: 0 }) { SetStatus("请先勾选要下载的日志。"); return; }
        if (!RequireLogin(logs == null ? Pending.Latest : Pending.Selected)) return;
        try
        {
            var root = _owner.CloudDownloadRoot();
            SavePicker(); _owner.RememberCloudSerial(SerialInput.Text); _owner.BeginCloudDownload(SerialInput.Text, logs, root);
            await CloseAsync(); _owner.ShowRuntimeWindow();
        }
        catch (IOException ex) { SetStatus(ex.Message); }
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
        if (_operation != null) { try { await _operation; } catch (Exception) { } }
        _closed = true; _lifetime.Dispose();
        _owner.WatchFolders.CollectionChanged -= FoldersChanged; Close();
    }
}
