using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Ugreen.Desktop;

/// <summary>
/// 行内、批量和资源管理器共用归档确认。预览只读，复制由核心后台串行执行；
/// 取消只发出请求，界面等核心结束事件再解除操作占用，不遗留继续写文件的后台工作。
/// </summary>
public sealed partial class MainWindow
{
    private bool _archiveBusy;
    private ContentDialog? _archiveDialog;
    private TextBlock? _archiveProgressText;

    private async void ArchiveTask_Click(object sender, RoutedEventArgs e)
    {
        if (sender is Button { Tag: TaskItem task } && task.CanArchive) await ArchiveTasksAsync([task]);
    }
    private async void ArchiveSelection_Click(object sender, RoutedEventArgs e) =>
        await ArchiveTasksAsync(TaskList.SelectedItems.Cast<TaskItem>().ToArray());

    private void SetArchiveBusy(bool busy)
    {
        _archiveBusy = busy;
        foreach (var task in Tasks) { task.ArchiveBusy = busy || !RuntimeReady; task.Refresh(); }
        if (!busy) { _archiveDialog?.Hide(); _archiveDialog = null; }
        UpdateSelection();
    }

    internal async Task SetArchiveDirectoryAsync(string path)
    {
        _syncSettings = true;
        try { Settings.ArchiveDirectory = path; }
        finally { _syncSettings = false; }
        if (!IsPreview) await SaveSettingsAsync();
    }

    private ContentDialog ArchiveDialog(string title, object content, string close = "取消") => new()
    {
        Title = title, Content = content, CloseButtonText = close, XamlRoot = ShellRoot.XamlRoot,
        RequestedTheme = ShellRoot.ActualTheme, DefaultButton = ContentDialogButton.Close
    };

    private async Task ArchiveTasksAsync(TaskItem[] selected, string[]? paths = null)
    {
        if (_archiveBusy) { Feedback("归档操作尚未结束，请稍后重试。"); return; }
        // 批量选择可包含失败或活动项，只把核心允许的原包送入确认流程。
        selected = selected.Where(t => t.CanArchive).ToArray();
        if (selected.Length == 0 && (paths == null || paths.Length == 0)) return;
        SetArchiveBusy(true);
        var started = false;
        try
        {
            if (Settings.ArchiveDirectory.Length == 0)
            {
                ShowSettings("monitor");
                if (!await _settingsWindow!.SelectArchiveDirectoryAsync()) return;
                ShowRuntimeWindow();
            }
            if (IsPreview)
            {
                var example = ArchiveDialog("归档原包（预览）", "仅演示归档按钮状态，未移动实际文件。");
                example.PrimaryButtonText = "归档";
                if (await example.ShowAsync() == ContentDialogResult.Primary)
                    foreach (var task in selected) { task.ArchiveState = "completed"; task.CoreCanArchive = false; task.Refresh(); }
                return;
            }
            RequireShellAnalysisReady();
            var loading = ArchiveDialog("正在准备归档", new StackPanel { Spacing = 12, Children = {
                new ProgressRing { IsActive = true, Width = 28, Height = 28 },
                new TextBlock { Text = "正在读取设备序列号并核对原包，大日志包可能需要一些时间。", TextWrapping = TextWrapping.Wrap }
            }});
            _archiveDialog = loading;
            var shown = loading.ShowAsync().AsTask();
            var preview = CoreRequestAsync("archive_preview", new { task_ids = selected.Select(t => t.Id).ToArray(), paths = paths ?? [] });
            JsonElement plan;
            try
            {
                if (await Task.WhenAny(preview, shown) == shown)
                {
                    await CoreRequestAsync("archive_cancel");
                    try { await preview; } catch (IOException) { }
                    Feedback("归档预览已取消"); return;
                }
                plan = await preview;
            }
            finally { loading.Hide(); await shown; _archiveDialog = null; }
            var items = plan.GetProperty("items").EnumerateArray().ToArray();
            var count = items.Count(i => string.IsNullOrEmpty(i.GetProperty("reason").GetString()));
            var rows = new StackPanel { Spacing = 12 };
            rows.Children.Add(new TextBlock { Text = $"归档 {count} 个原包。解压目录和报告保留原位置。", TextWrapping = TextWrapping.Wrap });
            foreach (var item in items)
            {
                var reason = item.GetProperty("reason").GetString();
                var text = item.GetProperty("source").GetString() + "\n" +
                    (string.IsNullOrEmpty(reason) ? $"序列号：{item.GetProperty("serial").GetString()}\n归档到：{item.GetProperty("destination").GetString()}" : $"跳过：{reason}");
                rows.Children.Add(new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true });
            }
            var confirm = ArchiveDialog("归档原包", new ScrollViewer { Content = rows, MaxHeight = 340, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled });
            confirm.PrimaryButtonText = "归档"; confirm.IsPrimaryButtonEnabled = count > 0;
            _archiveDialog = confirm;
            if (await confirm.ShowAsync() != ContentDialogResult.Primary) return;
            _archiveDialog = null;
            RequireShellAnalysisReady();
            await CoreRequestAsync("archive", new { preview_id = plan.GetProperty("id").GetString() });
            started = true;
            if (_archiveBusy)
            {
                _archiveProgressText = new TextBlock { Text = "正在复制原包…", TextWrapping = TextWrapping.Wrap };
                var copying = ArchiveDialog("正在归档原包", _archiveProgressText, "取消归档");
                _archiveDialog = copying;
                await copying.ShowAsync();
                if (_archiveBusy)
                {
                    await CoreRequestAsync("archive_cancel");
                    Feedback("正在取消归档，请等待核心结束；已保存的完整副本会保留。");
                }
            }
        }
        catch (Exception ex) { OperationFeedback(selected, "归档未完成", ex.Message); }
        finally { if (!started) SetArchiveBusy(false); }
    }

    private void ApplyArchiveProgress(JsonElement data)
    {
        var size = data.GetProperty("size").GetInt64();
        var copied = data.GetProperty("copied").GetInt64();
        if (_archiveProgressText != null)
            _archiveProgressText.Text = $"{Path.GetFileName(data.GetProperty("source").GetString())}\n已复制 {copied / 1048576d:F1} / {size / 1048576d:F1} MB";
    }
    private void ApplyArchiveDone(JsonElement data)
    {
        var error = data.GetProperty("error").GetString();
        var source = data.TryGetProperty("source", out var sourceValue) ? sourceValue.GetString() : null;
        if (source != null && Tasks.FirstOrDefault(t => string.Equals(t.Source, source, StringComparison.OrdinalIgnoreCase)) is { } task)
        {
            if (!string.IsNullOrEmpty(error)) TaskFeedback(task, "归档未完成", error);
            else { task.Feedback.Clear(); task.Refresh(); }
            return;
        }
        Feedback(string.IsNullOrEmpty(error) ? $"原包已归档：{data.GetProperty("destination").GetString()}" : $"归档未完成：{error}", error: !string.IsNullOrEmpty(error));
    }
}
