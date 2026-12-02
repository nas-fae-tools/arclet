using System.Collections.ObjectModel;
using System.ComponentModel;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Windows.Storage.Pickers;

namespace Ugreen.Desktop;

/// <summary>
/// 独立设置窗口使用平级分类，不嵌套设置窗口，也不遮断工作台。
/// 普通编辑同步到共享内存模型；快捷键编辑是候选组合，点击应用才更新当前组合。
/// 目录管理页统一管理监控、原包归档目录与清理；预览不写配置、不注册快捷键、不联网或删除实际文件。
/// </summary>
public sealed partial class SettingsWindow : Window
{
    public PreviewSettings Settings { get; }
    public ObservableCollection<string> WatchFolders { get; }
    public ObservableCollection<WatchFolderItem> FolderRows { get; } = [];
    public IReadOnlyList<string> Keys { get; } = Enumerable.Range('A', 26).Select(c => ((char)c).ToString())
        .Concat(Enumerable.Range(1, 24).Select(n => $"F{n}")).ToArray();
    private bool _ready;
    private double _lastDays;
    private string _section = "general";
    private readonly MainWindow _owner;
    private readonly WindowAppearance _appearance;
    private bool _updatingAppearanceFields;
    private bool _closed, _scanning;
    private bool _updateSourceDraftDirty, _syncUpdateSourceText;
    private ContentDialog? _scanDialog;
    internal bool HasBusinessPopup => _scanning || SettingsRoot.XamlRoot == null ||
        Microsoft.UI.Xaml.Media.VisualTreeHelper.GetOpenPopupsForXamlRoot(SettingsRoot.XamlRoot).Count > 0;

    public SettingsWindow(MainWindow owner, PreviewSettings settings, ObservableCollection<string> folders)
    {
        _owner = owner;
        Settings = settings;
        WatchFolders = folders;
        _lastDays = settings.RetentionDays;
        InitializeComponent();
        if (_owner.IsPreview) SettingsTitleBar.Title = "设置 · 界面预览";
        Title = "设置 · NAS诊断助手";
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(SettingsTitleBar);
        WindowLayout.Initialize(this, 580, 350, SettingsTitleBar, owner);
        _appearance = new WindowAppearance(this, SettingsShell, SettingsWallpaper, SettingsWallpaperTint, Settings, owner.Backgrounds, owner.Themes, Feedback);
        _appearance.Changed += UpdateAppearanceFields;
        owner.Themes.Changed += RebuildImportedThemes;
        owner.Visuals.Changed += UpdateThemedLogo;
        SettingsShell.ActualThemeChanged += (_, _) => WindowLayout.UpdateCaption(this, SettingsShell);
        SettingsRoot.Loaded += (_, _) =>
        {
            WindowLayout.UpdateCaption(this, SettingsShell);
            // SelectorBar 首次加载会选择默认项，再应用调用方请求的分类。
            ShowSection(_section);
            _ = LoadThemeThumbnailsAsync();
            RebuildImportedThemes();
            UpdateThemedLogo();
        };
        Settings.PropertyChanged += Settings_Changed;
        AppWindow.Closing += (_, _) => { CommitCloudSerialLimit(); _ = FlushTicketGapAsync(); };
        WatchFolders.CollectionChanged += Folders_Changed;
        Closed += (_, _) => { CloseTicketSettings(); _closed = true; _owner.CloseCloudLogin(); _owner.Tickets?.CancelLogin(); TicketPassword.Password = ""; _scanDialog?.Hide(); _themeReplaceDialog?.Hide(); _themeDeleteDialog?.Hide(); AiThemeHelp.Hide(); Settings.PropertyChanged -= Settings_Changed; WatchFolders.CollectionChanged -= Folders_Changed; _appearance.Changed -= UpdateAppearanceFields; owner.Themes.Changed -= RebuildImportedThemes; owner.Visuals.Changed -= UpdateThemedLogo; };
        UsageHelp.Closed += (_, _) => { if (!_closed) OpenHelpButton.Focus(FocusState.Programmatic); };
        AiThemeHelp.Closed += (_, _) => { if (!_closed) AiThemeButton.Focus(FocusState.Programmatic); };
        _ready = true;
        UpdateFields();
        UpdateSettingsPanel();
    }
    public void ShowSection(string section)
    {
        _section = section;
        SettingsSections.SelectedItem = section switch
        {
            "monitor" or "cleanup" => MonitorSection, "shortcut" => ShortcutSection,
            "appearance" => AppearanceSection, "update" => UpdateSection, "tickets" => TicketSection, "cloud" => CloudSection, _ => GeneralSection
        };
        UpdateSettingsPanel();
    }
    private void UpdateSettingsPanel()
    {
        GeneralPanel.Visibility = SettingsSections.SelectedItem == GeneralSection ? Visibility.Visible : Visibility.Collapsed;
        AppearancePanel.Visibility = SettingsSections.SelectedItem == AppearanceSection ? Visibility.Visible : Visibility.Collapsed;
        MonitorPanel.Visibility = SettingsSections.SelectedItem == MonitorSection ? Visibility.Visible : Visibility.Collapsed;
        ShortcutPanel.Visibility = SettingsSections.SelectedItem == ShortcutSection ? Visibility.Visible : Visibility.Collapsed;
        UpdatePanel.Visibility = SettingsSections.SelectedItem == UpdateSection ? Visibility.Visible : Visibility.Collapsed;
        TicketPanel.Visibility = SettingsSections.SelectedItem == TicketSection ? Visibility.Visible : Visibility.Collapsed;
        CloudPanel.Visibility = SettingsSections.SelectedItem == CloudSection ? Visibility.Visible : Visibility.Collapsed;
        if (SettingsSections.SelectedItem == CloudSection) _ = _owner.InitializeCloudAccountAsync();
        UpdateCloudAccount();
        SettingsScroll.ChangeView(null, 0, null, true);
        RefreshUpdateState();
    }
    private void ShortcutChord_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        // Auto 列可能把子网格撑出可见区域，因此以滚动视口判断是否需要换行。
        var width = SettingsScroll.ViewportWidth - ShortcutFields.Margin.Left - ShortcutFields.Margin.Right;
        var fits = ShortcutModifiers.DesiredSize.Width + ShortcutKeyActions.DesiredSize.Width + 8 <= width;
        Grid.SetRow(ShortcutKeyActions, fits ? 0 : 1);
        Grid.SetColumn(ShortcutKeyActions, fits ? 1 : 0);
    }
    private void SettingsSections_SelectionChanged(SelectorBar sender, SelectorBarSelectionChangedEventArgs args)
    { if (_ready) UpdateSettingsPanel(); }
    private void Settings_Changed(object? sender, PropertyChangedEventArgs e)
    {
        if (_ready) UpdateFields();
    }
    private void Folders_Changed(object? sender, System.Collections.Specialized.NotifyCollectionChangedEventArgs e) => UpdateFields();
    private void UpdateFields()
    {
        var runtimeReady = _owner.RuntimeReady;
        UpdateTicketAccount();
        UpdateCloudAccount();
        ArchiveDirectoryText.Text = Settings.ArchiveDirectory;
        ToolTipService.SetToolTip(ArchiveDirectoryText, Settings.ArchiveDirectory);
        ArchiveFolderList.Visibility = Settings.ArchiveDirectory.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
        var archiveAction = Settings.ArchiveDirectory.Length == 0 ? "添加归档文件夹" : "更换归档文件夹";
        ToolTipService.SetToolTip(ChooseArchiveDirectory, archiveAction + "…");
        AutomationProperties.SetName(ChooseArchiveDirectory, archiveAction);
        ArchiveDirectoryIcon.Glyph = Settings.ArchiveDirectory.Length == 0 ? "\uE8F4" : "\uE8B7";
        ArchiveDirectorySlot.Key = Settings.ArchiveDirectory.Length == 0 ? "add-folder" : "change-folder";
        OpenArchiveDirectory.IsEnabled = ClearArchiveDirectory.IsEnabled = Settings.ArchiveDirectory.Length > 0;
        GeneralPanel.IsEnabled = ShortcutPanel.IsEnabled = runtimeReady;
        AppearancePanel.IsEnabled = runtimeReady && !_owner.AppearanceBusy;
        UpdateAppearanceFields();
        MonitorPanel.IsEnabled = _owner.FileOperationsReady;
        MonitorEnabled.IsEnabled = runtimeReady;
        ShortcutFields.IsEnabled = Settings.ShortcutEnabled;
        UpdateChoiceMenus();
        RetentionDays.IsEnabled = Settings.CleanupEnabled;
        MonitorFields.IsEnabled = _owner.FileOperationsReady;
        FolderEmptyHint.Visibility = WatchFolders.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        foreach (var removed in FolderRows.Where(r => !WatchFolders.Contains(r.Path, StringComparer.OrdinalIgnoreCase)).ToArray()) FolderRows.Remove(removed);
        foreach (var path in WatchFolders)
            if (!FolderRows.Any(r => r.Path.Equals(path, StringComparison.OrdinalIgnoreCase))) FolderRows.Add(new WatchFolderItem(path));
        foreach (var row in FolderRows) row.Refresh(_owner.WatchFolderStatus(row.Path), _owner.WatchFolderDescription(row.Path), _owner.FileOperationsReady, !_scanning);
        ShortcutApplied.Text = $"当前组合：{Settings.AppliedShortcut}";
        RefreshUpdateState();
    }
    // 点击才写回共享模型；刷新只同步显示，避免单选状态变化触发重复保存。
    private void UpdateChoiceMenus()
    {
        UpdateChoiceMenu(CloseMode, "关闭窗口时", Settings.CloseMode, [SettingsCloseMode0, SettingsCloseMode1]);
        UpdateChoiceMenu(CompletionMode, "完成后", Settings.CompletionMode, [SettingsCompletionMode0, SettingsCompletionMode1, SettingsCompletionMode2, SettingsCompletionMode3]);
        UpdateChoiceMenu(SortOrder, "列表顺序", Settings.SortOrder, [SettingsSortOrder0, SettingsSortOrder1]);
        UpdateChoiceMenu(ShortcutAction, "快捷键触发后", Settings.ShortcutAction, [SettingsShortcutAction0, SettingsShortcutAction1]);
    }
    private static void UpdateChoiceMenu(DropDownButton button, string label, int value, RadioMenuFlyoutItem[] items)
    {
        var selected = Math.Clamp(value, 0, items.Length - 1);
        for (var i = 0; i < items.Length; i++) items[i].IsChecked = i == selected;
        button.Content = items[selected].Text;
        AutomationProperties.SetName(button, $"{label}：{items[selected].Text}");
    }
    private void CloseMode_Click(object sender, RoutedEventArgs e)
    {
        if (sender is RadioMenuFlyoutItem { Tag: string index } && int.TryParse(index, out var value)) Settings.CloseMode = value;
    }
    private void CompletionMode_Click(object sender, RoutedEventArgs e)
    {
        if (sender is RadioMenuFlyoutItem { Tag: string index } && int.TryParse(index, out var value)) Settings.CompletionMode = value;
    }
    private void SortOrder_Click(object sender, RoutedEventArgs e)
    {
        if (sender is RadioMenuFlyoutItem { Tag: string index } && int.TryParse(index, out var value)) Settings.SortOrder = value;
    }
    private void ShortcutAction_Click(object sender, RoutedEventArgs e)
    {
        if (sender is RadioMenuFlyoutItem { Tag: string index } && int.TryParse(index, out var value)) Settings.ShortcutAction = value;
    }
    public void RefreshRuntimeState() => UpdateFields();
    private void UpdateAppearanceFields()
    {
        _updatingAppearanceFields = true;
        ThemeSystem.IsChecked = Settings.ThemeId == "system";
        ThemeObsidian.IsChecked = Settings.ThemeId == "obsidian";
        ThemeSoftlight.IsChecked = Settings.ThemeId == "softlight";
        ThemeStarry.IsChecked = Settings.ThemeId == "starry";
        foreach (var card in _importedCards) card.IsChecked = (string)card.Tag == Settings.ThemeId;
        BackgroundTransparency.Value = Settings.BackgroundTransparency;
        BackgroundTransparencyValue.Text = $"{Settings.BackgroundTransparency}%";
        _updatingAppearanceFields = false;
        BackgroundTransparencyPanel.Visibility = Settings.Background.Length > 0 || _owner.Themes.Find(Settings.ThemeId)?.Manifest.Background != null ? Visibility.Visible : Visibility.Collapsed;
        ResetBackground.IsEnabled = Settings.Background.Length > 0;
        BackgroundPreview.Source = _appearance.Background;
        BackgroundPreview.Opacity = _appearance.BackgroundOpacity;
        BackgroundDefaultHint.Visibility = _appearance.Background == null ? Visibility.Visible : Visibility.Collapsed;
        BackgroundDefaultHint.Text = _owner.Themes.Find(Settings.ThemeId) != null || Settings.ThemeId is "obsidian" or "softlight" or "starry" ? "主题底色" : "系统毛玻璃";
        BackgroundHint.Text = _appearance.Warning;
        BackgroundHint.Visibility = BackgroundHint.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
    }
    private async Task LoadThemeThumbnailsAsync()
    {
        try
        {
            ObsidianThumbnail.Source = await WindowAppearance.LoadBitmapAsync(WindowAppearance.ThemeImage("obsidian"), 480);
            SoftlightThumbnail.Source = await WindowAppearance.LoadBitmapAsync(WindowAppearance.ThemeImage("softlight"), 480);
            StarryThumbnail.Source = await WindowAppearance.LoadBitmapAsync(WindowAppearance.ThemeImage("starry"), 480);
        }
        catch (Exception ex) { Feedback($"主题预览图无法读取：{ex.Message}"); }
    }
    private void ThemeCard_Click(object sender, RoutedEventArgs e)
    {
        if (!_ready || _updatingAppearanceFields || sender is not Microsoft.UI.Xaml.Controls.Primitives.ToggleButton { Tag: string id }) return;
        Settings.ThemeId = id;
        UpdateAppearanceFields();
    }
    private void BackgroundTransparency_Changed(object sender, RangeBaseValueChangedEventArgs e)
    {
        if (!_ready || _updatingAppearanceFields) return;
        Settings.BackgroundTransparency = (int)Math.Round(e.NewValue);
    }
    private async void ChooseBackground_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            var picker = new FileOpenPicker();
            WinRT.Interop.InitializeWithWindow.Initialize(picker, WinRT.Interop.WindowNative.GetWindowHandle(this));
            foreach (var extension in new[] { ".png", ".jpg", ".jpeg" }) picker.FileTypeFilter.Add(extension);
            if (await picker.PickSingleFileAsync() is { } file) await _owner.ChangeBackgroundAsync(file.Path);
        }
        catch (Exception ex) { Feedback($"无法设置背景图片：{ex.Message}"); }
    }
    private async void ResetBackground_Click(object sender, RoutedEventArgs e)
    {
        try { await _owner.ChangeBackgroundAsync(null); }
        catch (Exception ex) { Feedback($"无法恢复主题背景：{ex.Message}"); }
    }
    private void MonitorEnabled_Toggled(object sender, RoutedEventArgs e) { if (_ready) UpdateFields(); }
    private void ShortcutEnabled_Toggled(object sender, RoutedEventArgs e) { if (_ready) UpdateFields(); }
    private void CleanupEnabled_Toggled(object sender, RoutedEventArgs e) { if (_ready) UpdateFields(); }
    private void RecentCount_Changed(NumberBox sender, NumberBoxValueChangedEventArgs args)
    {
        if (!_ready) return;
        if (!double.IsFinite(sender.Value) || sender.Value < 1 || sender.Value > 20 || sender.Value != Math.Truncate(sender.Value))
        {
            sender.Value = Settings.RecentCount;
            Feedback("最近记录数量需为 1–20 的整数");
            return;
        }
        Settings.RecentCount = (int)sender.Value;
    }
    private void RetentionDays_Changed(NumberBox sender, NumberBoxValueChangedEventArgs args)
    {
        if (!_ready) return;
        if (!double.IsFinite(sender.Value) || sender.Value < 1 || sender.Value > 90 || sender.Value != Math.Truncate(sender.Value))
        {
            sender.Value = _lastDays;
            Feedback("保留天数需为 1–90 的整数");
            return;
        }
        _lastDays = sender.Value;
    }
    private async void ApplyShortcut_Click(object sender, RoutedEventArgs e)
    {
        var keys = new List<string>();
        if (Settings.Ctrl) keys.Add("Ctrl");
        if (Settings.Alt) keys.Add("Alt");
        if (Settings.Shift) keys.Add("Shift");
        if (Settings.Win) keys.Add("Win");
        if (keys.Count == 0 || !Keys.Contains(Settings.Key))
        {
            ShortcutError.Text = "请选择修饰键和按键。";
            ShortcutError.Visibility = Visibility.Visible;
            return;
        }
        keys.Add(Settings.Key);
        var candidate = string.Join(" + ", keys);
        if (!_owner.IsPreview)
        {
            try { await _owner.SaveSettingsAsync(true); ShortcutError.Visibility = Visibility.Collapsed; Feedback("快捷键已应用"); }
            catch (Exception ex) { ShortcutError.Text = $"{candidate} 无法应用：{ex.Message}"; ShortcutError.Visibility = Visibility.Visible; }
            return;
        }
        // F9 是预览中的冲突示例。失败只反馈候选组合，不覆盖原可用组合。
        if (candidate == "Ctrl + Alt + F9") { ShowShortcutConflict(); return; }
        Settings.AppliedShortcut = candidate;
        ShortcutError.Visibility = Visibility.Collapsed;
        Feedback("预览组合已应用，未注册系统快捷键");
    }
    public void ShowShortcutConflict()
    {
        ShowSection("shortcut");
        Settings.ShortcutEnabled = true;
        Settings.Ctrl = Settings.Alt = true;
        Settings.Shift = Settings.Win = false;
        Settings.Key = "F9";
        ShortcutError.Text = "Ctrl + Alt + F9 已被占用，请换一个组合。";
        ShortcutError.Visibility = Visibility.Visible;
        Feedback("示例冲突，原组合保留");
    }
    private async void AddFolder_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            var picker = new FolderPicker();
            WinRT.Interop.InitializeWithWindow.Initialize(picker, WinRT.Interop.WindowNative.GetWindowHandle(this));
            picker.FileTypeFilter.Add("*");
            if (await picker.PickSingleFolderAsync() is not { } folder) return;
            if (!WatchFolders.Contains(folder.Path, StringComparer.OrdinalIgnoreCase)) WatchFolders.Add(folder.Path);
            if (_owner.IsPreview) Feedback("已加入预览，未启动实际监控");
        }
        catch (Exception ex) { Feedback($"无法添加文件夹：{ex.Message}"); }
    }
    private void RemoveFolder_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not Button { Tag: WatchFolderItem row } || !_owner.FileOperationsReady || row.Busy) return;
        WatchFolders.Remove(row.Path);
        Feedback(_owner.IsPreview ? "已停止预览监控，未删除文件" : "已移除监控文件夹，文件保留");
    }
    private async void CleanupFolder_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not Button { Tag: WatchFolderItem row } || row.Busy) return;
        row.Busy = row.Cleaning = true; UpdateFields();
        var acceptedCleanup = false;
        try
        {
            if (!_owner.IsPreview)
            {
                var result = await _owner.CoreRequestAsync("cleanup_list", new { root = row.Path, mode = "all" });
                var outputs = result.GetProperty("outputs").EnumerateArray().Select(p => p.GetString()!).ToArray();
                var sources = result.GetProperty("sources").EnumerateArray().Select(p => p.GetString()!).ToArray();
                if (outputs.Length + sources.Length == 0)
                {
                    Feedback(Settings.CleanSources ? "没有可清理的解压结果或已分析源包；未分析或已变化的源包会保留。" : "没有可清理的解压结果；清理已分析源包需开启“同时删除源日志包”。");
                    return;
                }
                var sections = new List<string>();
                if (outputs.Length > 0) sections.Add("解压文件夹及报告：\n" + string.Join("\n", outputs));
                if (sources.Length > 0) sections.Add("源日志包：\n" + string.Join("\n", sources));
                var message = string.Join("\n\n", sections) + "\n\n删除后无法恢复，请确认保留了所需日志。";
                if (await ShowDialog($"清理 {outputs.Length} 个文件夹、{sources.Length} 个源包？", message, "清理") == ContentDialogResult.Primary)
                {
                    Feedback("正在清理…");
                    var accepted = await _owner.CoreRequestAsync("cleanup", new { root = row.Path, mode = "all", paths = outputs.Concat(sources).ToArray() });
                    acceptedCleanup = accepted.GetBoolean();
                    if (!acceptedCleanup) Feedback("清理正在进行或服务已停止，请稍后重试。");
                }
                return;
            }
            if (await ShowDialog("清理文件夹？", $"示例文件夹：\n{row.Path}\\NAS_000\n\n对应源包：\n{row.Path}\\NAS_000.tgz\n\n仅演示，不删除文件。", "清理") == ContentDialogResult.Primary)
                Feedback("已演示清理，实际文件未删除");
        }
        catch (Exception ex) { Feedback(ex.Message); }
        finally { if (!acceptedCleanup) row.Busy = row.Cleaning = false; UpdateFields(); }
    }
    private async Task<ContentDialogResult> ShowDialog(string title, string message, string primary)
    {
        return await new ContentDialog
        {
            XamlRoot = SettingsRoot.XamlRoot, Title = title,
            Content = new ScrollViewer { MaxHeight = 240, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
                Content = new TextBlock { Text = message, TextWrapping = TextWrapping.Wrap } },
            PrimaryButtonText = primary, CloseButtonText = "取消", DefaultButton = ContentDialogButton.Close,
            RequestedTheme = SettingsRoot.ActualTheme
        }.ShowAsync();
    }
    private void Help_Click(object sender, RoutedEventArgs e)
    {
        UsageContent.MaxWidth = Math.Max(160, Math.Min(400, SettingsRoot.ActualWidth - 64));
        UsageScroll.MaxHeight = Math.Max(72, SettingsRoot.ActualHeight - 128);
        UsagePreviewHint.Visibility = _owner.IsPreview ? Visibility.Visible : Visibility.Collapsed;
        UsageContent.RequestedTheme = SettingsRoot.ActualTheme;
        FlyoutBase.ShowAttachedFlyout((FrameworkElement)sender);
    }
    private void CloseUsageHelp_Click(object sender, RoutedEventArgs e) => UsageHelp.Hide();
    private void Feedback(string message)
    {
        SettingsFeedback.Text = message;
        SettingsFeedback.Visibility = message.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        ToolTipService.SetToolTip(SettingsFeedback, message.Length > 0 ? message : null);
    }
    public void ShowRuntimeFeedback(string message)
    {
        Feedback(message); UpdateFields();
    }
    public void CompleteCleanup(string message)
    {
        foreach (var row in FolderRows.Where(r => r.Cleaning)) row.Busy = row.Cleaning = false;
        ShowRuntimeFeedback(message);
    }
    public void RefreshUpdateState()
    {
        if (CurrentVersionText == null) return;
        CurrentVersionText.Text = "版本 " + UpdateClient.CurrentVersion;
        UpdateStatusText.Text = _owner.UpdateStatusText;
        UpdateStatusText.Visibility = string.IsNullOrWhiteSpace(UpdateStatusText.Text) || UpdateStatusText.Text == "尚未检查更新" ? Visibility.Collapsed : Visibility.Visible;
        UpdateNotes.Text = _owner.Updates.Available?.Notes ?? "";
        UpdateNotes.Visibility = string.IsNullOrWhiteSpace(UpdateNotes.Text) ? Visibility.Collapsed : Visibility.Visible;
        CheckUpdate.IsEnabled = !_owner.UpdateSourceBusy && _owner.RuntimeReady;
        if (!_updateSourceDraftDirty) SetUpdateSourceText(Settings.ToolStoreURL);
        UpdateSource.IsEnabled = SaveUpdateSource.IsEnabled = CheckUpdate.IsEnabled;
        EditUpdateSource.IsEnabled = CheckUpdate.IsEnabled;
        ToolTipService.SetToolTip(EditUpdateSource, string.IsNullOrWhiteSpace(Settings.ToolStoreURL)
            ? "修改工具商店（当前已停用）" : "修改工具商店：" + Settings.ToolStoreURL);
        InstallUpdate.Visibility = _owner.Updates.Available != null ? Visibility.Visible : Visibility.Collapsed;
        InstallUpdate.IsEnabled = CheckUpdate.IsEnabled;
        CancelUpdate.Visibility = _owner.UpdateInProgress ? Visibility.Visible : Visibility.Collapsed;
        UpdateProgress.Visibility = _owner.UpdateInProgress ? Visibility.Visible : Visibility.Collapsed;
        UpdateProgress.Value = _owner.Updates.Progress;
        UpdateCheckEnabled.IsEnabled = _owner.RuntimeReady;
    }
    private void SetUpdateSourceText(string source)
    {
        _syncUpdateSourceText = true;
        try { UpdateSource.Text = source; }
        finally { _syncUpdateSourceText = false; }
    }
    private void EditUpdateSource_Click(object sender, RoutedEventArgs e)
    {
        _updateSourceDraftDirty = false;
        SetUpdateSourceText(Settings.ToolStoreURL);
        UpdateSourceError.Visibility = Visibility.Collapsed;
        UpdateSourceEditor.Visibility = UpdateSourceEditor.Visibility == Visibility.Visible ? Visibility.Collapsed : Visibility.Visible;
        if (UpdateSourceEditor.Visibility == Visibility.Visible) UpdateSource.Focus(FocusState.Programmatic);
    }
    private void UpdateSource_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (!_ready || _syncUpdateSourceText) return;
        _updateSourceDraftDirty = true;
        UpdateSourceError.Visibility = Visibility.Collapsed;
    }
    private async void SaveUpdateSource_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            UpdateSourceError.Visibility = Visibility.Collapsed;
            await _owner.SaveUpdateSourceAsync(UpdateSource.Text);
            _updateSourceDraftDirty = false;
            SetUpdateSourceText(Settings.ToolStoreURL);
            // 保存即收起；后续检查失败通过原有状态区反馈，不重新占用编辑空间。
            UpdateSourceEditor.Visibility = Visibility.Collapsed;
            EditUpdateSource.Focus(FocusState.Programmatic);
            await _owner.CheckUpdatesAsync(true);
        }
        catch (Exception ex)
        {
            UpdateSourceError.Text = ex.Message;
            UpdateSourceError.Visibility = Visibility.Visible;
        }
    }
    private async void CheckUpdate_Click(object sender, RoutedEventArgs e) => await _owner.CheckUpdatesAsync(true);
    private async void InstallUpdate_Click(object sender, RoutedEventArgs e) => await _owner.InstallUpdateAsync();
    private void CancelUpdate_Click(object sender, RoutedEventArgs e) => _owner.CancelUpdate();
}
