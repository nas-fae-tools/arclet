using System.Collections.ObjectModel;
using System.ComponentModel;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.Storage.Pickers;

namespace Ugreen.Desktop;

/// <summary>
/// 独立设置窗口只有四个平级分类，不嵌套设置窗口，也不遮断工作台。
/// 普通编辑同步到共享内存模型；快捷键编辑是候选组合，点击应用才更新当前组合。
/// 预览不写配置、不注册系统快捷键，清理和已有包分析只演示确认步骤。
/// </summary>
public sealed partial class SettingsWindow : Window
{
    public PreviewSettings Settings { get; }
    public ObservableCollection<string> WatchFolders { get; }
    public IReadOnlyList<string> Keys { get; } = Enumerable.Range('A', 26).Select(c => ((char)c).ToString())
        .Concat(Enumerable.Range(1, 24).Select(n => $"F{n}")).ToArray();
    private bool _ready;
    private double _lastDays;
    private string _section = "general";
    private readonly MainWindow _owner;

    public SettingsWindow(MainWindow owner, PreviewSettings settings, ObservableCollection<string> folders)
    {
        _owner = owner;
        Settings = settings;
        WatchFolders = folders;
        _lastDays = settings.RetentionDays;
        InitializeComponent();
        if (!_owner.IsPreview)
        {
            SettingsFeedback.Text = "设置有效后自动保存";
            MonitorScopeHint.Text = "只处理监控期间新增或变化的日志包；移除文件夹不会删除文件。";
        }
        Title = "设置 · NAS诊断助手";
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(SettingsTitleBar);
        WindowLayout.Initialize(this, 580, 440, SettingsTitleBar, owner);
        SettingsShell.RequestedTheme = Settings.Theme;
        SettingsShell.ActualThemeChanged += (_, _) => WindowLayout.UpdateCaption(this, SettingsShell);
        SettingsRoot.Loaded += (_, _) =>
        {
            WindowLayout.UpdateCaption(this, SettingsShell);
            FolderList.SelectedIndex = WatchFolders.Count > 0 ? 0 : -1;
            // SelectorBar 首次加载会选择默认项，再应用调用方请求的分类。
            ShowSection(_section);
        };
        Settings.PropertyChanged += Settings_Changed;
        WatchFolders.CollectionChanged += Folders_Changed;
        Closed += (_, _) => { Settings.PropertyChanged -= Settings_Changed; WatchFolders.CollectionChanged -= Folders_Changed; };
        _ready = true;
        UpdateFields();
        UpdateSettingsPanel();
    }
    public void ShowSection(string section)
    {
        _section = section;
        SettingsSections.SelectedItem = section switch
        {
            "monitor" => MonitorSection, "shortcut" => ShortcutSection,
            "cleanup" => CleanupSection, _ => GeneralSection
        };
        UpdateSettingsPanel();
    }
    private void UpdateSettingsPanel()
    {
        GeneralPanel.Visibility = SettingsSections.SelectedItem == GeneralSection ? Visibility.Visible : Visibility.Collapsed;
        MonitorPanel.Visibility = SettingsSections.SelectedItem == MonitorSection ? Visibility.Visible : Visibility.Collapsed;
        ShortcutPanel.Visibility = SettingsSections.SelectedItem == ShortcutSection ? Visibility.Visible : Visibility.Collapsed;
        CleanupPanel.Visibility = SettingsSections.SelectedItem == CleanupSection ? Visibility.Visible : Visibility.Collapsed;
    }
    private void SettingsSections_SelectionChanged(SelectorBar sender, SelectorBarSelectionChangedEventArgs args)
    { if (_ready) UpdateSettingsPanel(); }
    private void Settings_Changed(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(PreviewSettings.Theme)) SettingsShell.RequestedTheme = Settings.Theme;
        if (_ready) UpdateFields();
    }
    private void Folders_Changed(object? sender, System.Collections.Specialized.NotifyCollectionChangedEventArgs e) => UpdateFields();
    private void UpdateFields()
    {
        var runtimeReady = _owner.RuntimeReady;
        SettingsScroll.IsEnabled = runtimeReady;
        MonitorEnabled.IsEnabled = runtimeReady;
        ShortcutFields.IsEnabled = Settings.ShortcutEnabled;
        RetentionDays.IsEnabled = Settings.CleanupEnabled;
        MonitorFields.IsEnabled = runtimeReady && Settings.MonitorEnabled;
        FolderEmptyHint.Visibility = WatchFolders.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        RemoveFolder.IsEnabled = FolderList.SelectedItem != null;
        ScanFolders.IsEnabled = ExistingArchives.IsEnabled = WatchFolders.Count > 0;
        ShortcutApplied.Text = $"当前组合：{Settings.AppliedShortcut}";
    }
    public void RefreshRuntimeState() => UpdateFields();
    private void PreviewSetting_Changed(object sender, RoutedEventArgs e) { if (_ready && _owner.IsPreview) Feedback("预览设置已更新"); }
    private void MonitorEnabled_Toggled(object sender, RoutedEventArgs e) { if (_ready) { UpdateFields(); if (_owner.IsPreview) Feedback("预览设置已更新"); } }
    private void ShortcutEnabled_Toggled(object sender, RoutedEventArgs e) { if (_ready) UpdateFields(); }
    private void CleanupEnabled_Toggled(object sender, RoutedEventArgs e) { if (_ready) UpdateFields(); }
    private void FolderList_SelectionChanged(object sender, SelectionChangedEventArgs e) { if (_ready) UpdateFields(); }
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
        if (_owner.IsPreview) Feedback("预览设置已更新");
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
            FolderList.SelectedItem = folder.Path;
            if (_owner.IsPreview) Feedback("已加入预览，未启动实际监控");
        }
        catch (Exception ex) { Feedback($"无法添加文件夹：{ex.Message}"); }
    }
    private void RemoveFolder_Click(object sender, RoutedEventArgs e)
    {
        if (FolderList.SelectedItem is not string folder) return;
        WatchFolders.Remove(folder);
        FolderList.SelectedIndex = WatchFolders.Count > 0 ? 0 : -1;
        Feedback(_owner.IsPreview ? "已停止预览监控，未删除文件" : "已移除监控文件夹，文件保留");
    }
    private async void ScanNow_Click(object sender, RoutedEventArgs e)
    {
        if (_owner.IsPreview) Feedback("预览不会扫描或分析文件");
        else await _owner.RuntimeScanAsync();
    }
    private async void AnalyzeExisting_Click(object sender, RoutedEventArgs e)
    {
        if (FolderList.SelectedItem is not string folder) return;
        if (!_owner.IsPreview)
        {
            try
            {
                var result = await _owner.CoreRequestAsync("existing", new { paths = new[] { folder } });
                var paths = result.EnumerateArray().Select(p => p.GetString()!).ToArray();
                if (paths.Length == 0) { Feedback("没有可分析的已有日志包"); return; }
                if (await ShowDialog($"分析 {paths.Length} 个已有日志包？", string.Join("\n", paths), "加入队列") == ContentDialogResult.Primary)
                { await _owner.CoreRequestAsync("enqueue", new { paths }); Feedback("已加入队列"); }
            }
            catch (Exception ex) { Feedback(ex.Message); }
            return;
        }
        if (await ShowDialog("分析已有日志包？", $"示例清单：\n{folder}\\NAS_001.tgz\n{folder}\\NAS_003.tgz\n\n预览不会扫描或分析文件。", "加入队列") == ContentDialogResult.Primary)
            Feedback("已演示加入队列，未执行分析");
    }
    private async void CleanupNow_Click(object sender, RoutedEventArgs e)
    {
        if (!_owner.IsPreview)
        {
            try
            {
                var result = await _owner.CoreRequestAsync("cleanup_list");
                var paths = result.EnumerateArray().Select(p => p.GetString()!).ToArray();
                if (paths.Length == 0) { Feedback("没有需要清理的过期解压文件夹"); return; }
                if (await ShowDialog($"清理 {paths.Length} 个过期解压文件夹？", string.Join("\n", paths) + "\n\n文件夹中的报告会一起清理，源日志包和日志文件夹保留。", "清理") == ContentDialogResult.Primary)
                {
                    Feedback("正在清理…");
                    var accepted = await _owner.CoreRequestAsync("cleanup", new { paths });
                    if (!accepted.GetBoolean()) Feedback("清理正在进行或服务已停止，请稍后重试。");
                }
            }
            catch (Exception ex) { Feedback(ex.Message); }
            return;
        }
        if (await ShowDialog("清理过期解压文件夹？", "示例文件夹：\nD:\\诊断包\\NAS_000\nD:\\诊断包\\NAS_older\n\n文件夹中的报告会一起清理，源日志包和日志文件夹保留。\n预览不会删除实际文件。", "清理") == ContentDialogResult.Primary)
            Feedback("已演示清理，实际文件未删除");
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
    private async void Help_Click(object sender, RoutedEventArgs e) => await new ContentDialog
    {
        XamlRoot = SettingsRoot.XamlRoot, Title = "使用说明", CloseButtonText = "关闭", DefaultButton = ContentDialogButton.Close,
        RequestedTheme = SettingsRoot.ActualTheme,
        Content = new TextBlock
        {
            TextWrapping = TextWrapping.Wrap,
            Text = "点击“分析…”可在系统窗口多选日志包和存放日志包的文件夹，再点击系统“打开”按钮。双击文件夹用于浏览。所选文件夹递归查找日志包，每包分别入队；排除链接和所选根目录下的 Temp。也可直接拖入日志包或已解压的日志文件夹分析。任务仅保留本次运行。\n\n" +
                "监控菜单提供暂停、扫描和文件夹管理。运行日志显示在主窗口底部，展开后的标题右侧可切换自动滚动。上下拖选可跨屏复制，也可按 Ctrl+A / Ctrl+C；选中文字时暂停自动跟随。\n\n" +
                "长文件名优先保留完整序列号，悬停可查看完整文件名。\n\n" +
                "点击“选择”进行批量操作，按 Esc 退出。“移除任务”保留文件；批量删除默认删除源日志包和解压文件夹，点箭头可选择范围，确认后执行。损坏日志包只提供“删除”，默认删除两者。\n\n" +
                "监控菜单与常规设置共享“完成后”选项，适用于自动监控和手动分析，默认打开报告。\n\n" +
                "日志包解压至旁边的同名文件夹，报告位于 report/report.html。" +
                (_owner.IsPreview ? "\n\n当前为界面预览，使用示例任务；不会分析、删除文件或修改正式配置。" : "\n\n关闭窗口可驻留托盘；托盘菜单的“退出”会停止监控和分析。")
        }
    }.ShowAsync();
    private void Feedback(string message) => SettingsFeedback.Text = message;
    public void ShowRuntimeFeedback(string message) => Feedback(message);
}
