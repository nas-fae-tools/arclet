using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace Ugreen.Desktop;

/// <summary>
/// 候选清单只在设置窗口内存在，扫描和取消均不提交任务；原生 ListView 负责复选与虚拟化。
/// 明确确认后核心重新验证所选包。窗口关闭、核心失联或目录移除时放弃清单，避免迟到的请求入队。
/// </summary>
public sealed partial class SettingsWindow
{
    private async void ScanFolder_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not Button { Tag: WatchFolderItem row } || _scanning || _closed || row.Busy || !_owner.FileOperationsReady) return;
        if (_owner.IsPreview) { Feedback("预览不会扫描或分析文件"); return; }
        _scanning = row.Busy = true;
        UpdateFields();
        Feedback("正在扫描日志包…");
        try
        {
            var result = await _owner.CoreRequestAsync("scan_candidates", new { root = row.Path });
            if (!ScanCanSubmit(row.Path)) return;
            var candidates = result.GetProperty("candidates").EnumerateArray().Select(item => new ScanCandidateItem(
                item.GetProperty("path").GetString()!, item.GetProperty("size").GetInt64(), item.GetProperty("mtime_ns").GetInt64())).ToArray();
            var summary = $"发现 {result.GetProperty("found").GetInt32()} 个包 · 待分析 {candidates.Length} · 跳过 {result.GetProperty("skipped").GetInt32()}";
            Feedback(summary);
            if (candidates.Length == 0) return;
            var paths = await SelectScanCandidatesAsync(candidates, summary);
            if (paths.Length == 0 || !ScanCanSubmit(row.Path)) return;
            Feedback(await _owner.ScanWatchFolderAsync(row.Path, paths));
        }
        catch (Exception ex) { if (!_closed) Feedback(ex.Message); }
        finally
        {
            _scanning = row.Busy = false;
            if (!_closed) UpdateFields();
        }
    }

    private bool ScanCanSubmit(string root) => !_closed && _owner.FileOperationsReady && WatchFolders.Contains(root, StringComparer.OrdinalIgnoreCase);

    private async Task<string[]> SelectScanCandidatesAsync(ScanCandidateItem[] candidates, string summary)
    {
        var list = new ListView
        {
            ItemsSource = candidates, ItemTemplate = (DataTemplate)SettingsShell.Resources["ScanCandidateTemplate"],
            SelectionMode = ListViewSelectionMode.Multiple, IsMultiSelectCheckBoxEnabled = true,
            Height = Math.Clamp(SettingsRoot.ActualHeight - 250, 80, 320), HorizontalContentAlignment = HorizontalAlignment.Stretch
        };
        AutomationProperties.SetAutomationId(list, "ScanCandidateList");
        AutomationProperties.SetName(list, "待分析日志包");
        var summaryText = new TextBlock { Text = summary, TextWrapping = TextWrapping.Wrap };
        AutomationProperties.SetAutomationId(summaryText, "ScanSummary");
        var all = new Button { Content = "全选", Padding = new Thickness(10, 4, 10, 4) };
        var clear = new Button { Content = "取消全选", Padding = new Thickness(10, 4, 10, 4) };
        AutomationProperties.SetAutomationId(all, "SelectAllScanCandidates");
        AutomationProperties.SetAutomationId(clear, "ClearScanCandidates");
        all.Click += (_, _) => list.SelectAll();
        clear.Click += (_, _) => list.SelectedItems.Clear();
        var toolbar = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        toolbar.Children.Add(all); toolbar.Children.Add(clear);
        var content = new StackPanel { Spacing = 10 };
        content.Children.Add(summaryText); content.Children.Add(toolbar); content.Children.Add(list);
        content.Children.Add(new TextBlock
        {
            Text = "多包只更新任务列表；单包沿用“完成后”设置。", TextWrapping = TextWrapping.Wrap,
            Style = (Style)Application.Current.Resources["Description"]
        });
        var dialog = new ContentDialog
        {
            XamlRoot = SettingsRoot.XamlRoot, Title = "选择日志包", Content = content,
            RequestedTheme = SettingsRoot.ActualTheme, PrimaryButtonText = "分析所选（0）",
            IsPrimaryButtonEnabled = false, CloseButtonText = "取消", DefaultButton = ContentDialogButton.Close
        };
        list.SelectionChanged += (_, _) =>
        {
            dialog.PrimaryButtonText = $"分析所选（{list.SelectedItems.Count}）";
            dialog.IsPrimaryButtonEnabled = list.SelectedItems.Count > 0 && !_closed && _owner.FileOperationsReady;
        };
        _scanDialog = dialog;
        try
        {
            if (await dialog.ShowAsync() != ContentDialogResult.Primary) return [];
            return list.SelectedItems.Cast<ScanCandidateItem>().Select(item => item.Path).ToArray();
        }
        finally { _scanDialog = null; }
    }

}

/// <summary>只读候选行使用核心返回的真实修改时间及大小，完整路径用于区分不同子目录中的同名包。</summary>
public sealed record ScanCandidateItem(string Path, long Size, long Modified)
{
    public string Name => System.IO.Path.GetFileName(Path);
    public string Metadata => $"{DateTimeOffset.FromUnixTimeMilliseconds(Modified / 1_000_000).LocalDateTime:yyyy-MM-dd HH:mm} · {SizeText}";
    private string SizeText => Size >= 1L << 30 ? $"{Size / (double)(1L << 30):0.#} GB" :
        Size >= 1L << 20 ? $"{Size / (double)(1L << 20):0.#} MB" : Size >= 1024 ? $"{Size / 1024d:0.#} KB" : $"{Size} B";
}
