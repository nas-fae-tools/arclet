using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace Ugreen.Desktop;

public sealed partial class MainWindow
{
    private sealed record ClientFile(string Path, string Role);
    private readonly HashSet<TaskItem> _previewDeletedSources = [];

    private void AddClientDeleteMenu(MenuFlyout menu, TaskItem task)
    {
        if (task.State is TaskState.Waiting or TaskState.Running || task.Cloud is { Active: true } or { RegistrationPending: true } || task.Source.Length == 0) return;
        if (task.Cloud is { CanRetry: true } retry && !(retry.NeedsExtract && retry.Stage == CloudTransferStage.PendingResume)) return;
        var ranges = new MenuFlyoutSubItem { Text = "删除文件…", Icon = new SymbolIcon(Symbol.Delete), IsEnabled = false };
        menu.Items.Add(ranges);
        menu.Opened += async (_, _) =>
        {
            try
            {
                string previewId = "";
                ClientFile[] files;
                if (IsPreview)
                {
                    List<ClientFile> examples = [];
                    if (!_previewDeletedSources.Contains(task)) examples.Add(new(task.Source, "source"));
                    if (task.Cloud is { DecodedArchive.Length: > 0 } mobile) examples.Add(new(mobile.DecodedArchive, "archive"));
                    if (task.Output.Length > 0) examples.Add(new(task.Output, "output"));
                    files = examples.ToArray();
                }
                else
                {
                    var preview = await CoreRequestAsync("client_delete_preview", new { source = task.Source, expected_output = task.IsClientExtract ? task.Output : task.Cloud?.DecodedDirectory ?? "" });
                    previewId = preview.GetProperty("preview_id").GetString()!;
                    files = preview.GetProperty("targets").EnumerateArray().Select(item => new ClientFile(item.GetProperty("path").GetString()!, item.GetProperty("role").GetString()!)).ToArray();
                }
                string[] labels = ["仅原包", "仅处理结果", "原包和处理结果"];
                for (var index = 0; index < labels.Length; index++)
                {
                    var scope = index;
                    var selected = files.Where(file => scope == 2 || (file.Role == "source") == (scope == 0)).ToArray();
                    if (selected.Length == 0 || scope == 2 && !(files.Any(file => file.Role == "source") && files.Any(file => file.Role != "source"))) continue;
                    var option = new MenuFlyoutItem { Text = labels[scope] };
                    AutomationProperties.SetAutomationId(option, new[] { "DeleteClientSource", "DeleteClientOutput", "DeleteClientBoth" }[scope]);
                    option.Click += async (_, _) => await ConfirmClientDeleteAsync(task, previewId, scope, selected);
                    ranges.Items.Add(option);
                }
                ranges.IsEnabled = ranges.Items.Count > 0;
            }
            catch (Exception ex) { ToolTipService.SetToolTip(ranges, ex.Message); AutomationProperties.SetHelpText(ranges, ex.Message); }
        };
    }

    private async Task ConfirmClientDeleteAsync(TaskItem task, string previewId, int scope, ClientFile[] files)
    {
        var text = string.Join("\n\n", files.Select(file => (file.Role switch { "source" => "原始日志包", "archive" => "解密 ZIP", _ => "处理结果目录" }) + "\n" + file.Path));
        var paths = new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
        AutomationProperties.SetAutomationId(paths, "DeletePaths");
        var dialog = new ContentDialog { XamlRoot = ShellRoot.XamlRoot, RequestedTheme = ShellRoot.ActualTheme,
            Title = IsPreview ? "删除示例文件？" : "删除客户端日志文件？", PrimaryButtonText = "删除", CloseButtonText = "取消", DefaultButton = ContentDialogButton.Close,
            Content = new ScrollViewer { MaxHeight = Math.Max(60, Math.Min(260, ShellRoot.ActualHeight - 180)), Content = paths, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled } };
        try
        {
            if (await dialog.ShowAsync() != ContentDialogResult.Primary) return;
            if (IsPreview)
            {
                if (scope == 0 && task.Output.Length > 0) _previewDeletedSources.Add(task);
                else { _previewDeletedSources.Remove(task); Tasks.Remove(task); RefreshEmptyState(); }
                Feedback("已更新示例任务，实际文件保留");
                return;
            }
            await CoreRequestAsync("client_delete", new { preview_id = previewId, scope });
            Feedback($"已删除 {files.Length} 项客户端文件");
        }
        catch (Exception ex) { Feedback("客户端文件删除未完成：" + ex.Message, error: true); AppendLog(ex.Message); }
    }
}
