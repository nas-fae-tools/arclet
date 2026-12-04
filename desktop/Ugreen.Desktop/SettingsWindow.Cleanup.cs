using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;

namespace Ugreen.Desktop;

public sealed partial class SettingsWindow
{
    private async void CleanupFolder_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not Button { Tag: WatchFolderItem row } || _scanning || row.Busy || !ScanCanSubmit(row.Path)) return;
        // 与分析扫描共用窗口内的只读预览状态，避免两个迟到结果同时打开确认窗。
        _scanning = row.Busy = row.Cleaning = true;
        UpdateFields();
        var acceptedCleanup = false;
        try
        {
            string[] outputs, sources;
            if (_owner.IsPreview)
            {
                outputs = [System.IO.Path.Combine(row.Path, "diag_example")];
                // 只读预览使用长路径和数百条明细，覆盖默认小窗口的裁切与列表虚拟化。
                sources = Enumerable.Range(0, 470).Select(i => System.IO.Path.Combine(row.Path, "较长的示例日志子目录",
                    $"diag_示例设备_较长的原始日志包名称_20261204_{i:D3}.tgz")).ToArray();
            }
            else
            {
                Feedback("正在查找可清理的日志包和解压结果…");
                var result = await _owner.CoreRequestAsync("cleanup_list", new { root = row.Path, mode = "manual" });
                if (!ScanCanSubmit(row.Path)) return;
                outputs = result.GetProperty("outputs").EnumerateArray().Select(p => p.GetString()!).ToArray();
                sources = result.GetProperty("sources").EnumerateArray().Select(p => p.GetString()!).ToArray();
            }
            if (outputs.Length + sources.Length == 0)
            {
                Feedback("没有可清理的日志包或解压结果；活动任务、目录输入及无法确认身份的客户端产物会保留。");
                return;
            }
            var paths = await ConfirmCleanupAsync(row.Path, sources, outputs);
            if (paths.Length == 0 || !ScanCanSubmit(row.Path)) return;
            if (_owner.IsPreview) { Feedback("已演示清理，实际文件未删除"); return; }
            Feedback("正在清理…");
            var accepted = await _owner.CoreRequestAsync("cleanup", new { root = row.Path, mode = "manual", paths });
            acceptedCleanup = accepted.GetBoolean();
            if (!acceptedCleanup) Feedback("清理正在进行或服务已停止，请稍后重试。");
        }
        catch (Exception ex) { if (!_closed) Feedback(ex.Message); }
        finally
        {
            _scanning = false;
            if (!acceptedCleanup) row.Busy = row.Cleaning = false;
            if (!_closed) UpdateFields();
        }
    }

    // 两个类别独立选择；明细只读且默认收起，避免数百个包挤占确认窗口。
    private async Task<string[]> ConfirmCleanupAsync(string root, string[] sources, string[] outputs)
    {
        var packages = new CheckBox { Content = $"日志包：{sources.Length} 个", IsEnabled = sources.Length > 0, IsChecked = sources.Length > 0 };
        var results = new CheckBox { Content = $"解压结果：{outputs.Length} 个", IsEnabled = outputs.Length > 0, IsChecked = outputs.Length > 0 };
        AutomationProperties.SetAutomationId(packages, "CleanupPackages");
        AutomationProperties.SetAutomationId(results, "CleanupResults");
        var content = new StackPanel { Spacing = 8 };
        var folder = new TextBlock { Text = root, TextWrapping = TextWrapping.Wrap, MaxLines = 2, TextTrimming = TextTrimming.CharacterEllipsis };
        ToolTipService.SetToolTip(folder, root);
        content.Children.Add(folder);
        content.Children.Add(packages); content.Children.Add(results);
        content.Children.Add(new TextBlock
        {
            Text = _owner.IsPreview ? "仅演示，不删除文件。实际清理包含未分析日志包，删除后无法恢复。" : "日志包包含未分析的包。删除后无法恢复，请确认已保留所需日志。",
            TextWrapping = TextWrapping.Wrap, Style = (Style)Application.Current.Resources["Description"]
        });
        var details = new Expander { Header = "查看明细", HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch };
        AutomationProperties.SetAutomationId(details, "CleanupDetails");
        var body = new ScrollViewer
        {
            Content = content, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, VerticalScrollMode = ScrollMode.Enabled,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, HorizontalScrollMode = ScrollMode.Disabled,
            HorizontalContentAlignment = HorizontalAlignment.Stretch, ZoomMode = ZoomMode.Disabled, IsTabStop = false
        };
        AutomationProperties.SetAutomationId(body, "CleanupDialogBody");
        ListView? list = null;
        content.Children.Add(details);
        var dialog = new ContentDialog
        {
            XamlRoot = SettingsRoot.XamlRoot, Title = "清理监控文件夹", Content = body,
            RequestedTheme = SettingsRoot.ActualTheme, PrimaryButtonText = $"清理 {sources.Length + outputs.Length} 项",
            CloseButtonText = "取消", DefaultButton = ContentDialogButton.Close
        };
        var xamlRoot = dialog.XamlRoot;
        var finished = false;
        var layoutQueued = false;
        var revealRequested = false;
        var hasExpanded = false;
        // 仅约束此弹窗的原生背景宽度；ContentDialog 自身承载整窗遮罩，不能给它设置 Width。
        var initialWidth = Math.Max(1, Math.Min(480, xamlRoot.Size.Width - 32));
        dialog.Resources["ContentDialogMinWidth"] = initialWidth;
        dialog.Resources["ContentDialogMaxWidth"] = initialWidth;
        dialog.Resources["ContentDialogMaxHeight"] = Math.Max(1, xamlRoot.Size.Height - 32);

        void FitLayout()
        {
            dialog.ApplyTemplate();
            if (VisualTreeHelper.GetChildrenCount(dialog) == 0 || VisualTreeHelper.GetChild(dialog, 0) is not FrameworkElement template ||
                template.FindName("BackgroundElement") is not Border frame || template.FindName("Title") is not ContentControl title ||
                template.FindName("CommandSpace") is not Grid commands || VisualTreeHelper.GetParent(title) is not Grid top) return;
            var width = Math.Max(1, Math.Min(480, xamlRoot.Size.Width - 32));
            var height = Math.Max(1, xamlRoot.Size.Height - 32);
            frame.MinWidth = frame.MaxWidth = frame.Width = width;
            frame.MinHeight = Math.Min(frame.MinHeight, height);
            frame.MaxHeight = height;
            var innerWidth = Math.Max(1, width - frame.BorderThickness.Left - frame.BorderThickness.Right);
            var contentWidth = Math.Max(1, innerWidth - top.Padding.Left - top.Padding.Right - top.BorderThickness.Left - top.BorderThickness.Right);
            title.Measure(new Size(contentWidth, double.PositiveInfinity));
            commands.Measure(new Size(innerWidth, double.PositiveInfinity));
            // 使用当前主题的真实标题、内边距和按钮区测量值；正文单独滚动，按钮不参与滚动。
            var chrome = title.DesiredSize.Height + commands.DesiredSize.Height + top.Padding.Top + top.Padding.Bottom +
                top.BorderThickness.Top + top.BorderThickness.Bottom + frame.BorderThickness.Top + frame.BorderThickness.Bottom;
            body.MaxHeight = Math.Max(1, height - chrome);
            if (list != null) list.Height = Math.Min(200, body.MaxHeight);
            if (template.FindName("PrimaryButton") is Button confirm) AutomationProperties.SetAutomationId(confirm, "CleanupConfirm");
            if (template.FindName("CloseButton") is Button cancel) AutomationProperties.SetAutomationId(cancel, "CleanupCancel");
        }
        void QueueLayout(bool reveal)
        {
            if (finished || _closed) return;
            revealRequested |= reveal;
            if (layoutQueued) return;
            layoutQueued = true;
            dialog.DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
            {
                try
                {
                    if (finished || _closed) return;
                    FitLayout();
                    dialog.UpdateLayout();
                    if (!revealRequested) return;
                    revealRequested = false;
                    FrameworkElement target = details.IsExpanded && list != null ? list : details;
                    var offset = target.TransformToVisual(content).TransformPoint(new Point()).Y;
                    // 只移动正文视口，不触发外层原生弹窗的 BringIntoView，也不重置列表自身的滚动位置。
                    body.ChangeView(null, Math.Clamp(offset, 0, body.ScrollableHeight), null, true);
                }
                finally { layoutQueued = false; }
            });
        }
        void Loaded(object sender, RoutedEventArgs args) => QueueLayout(false);
        void RootChanged(XamlRoot sender, XamlRootChangedEventArgs args) => QueueLayout(details.IsExpanded);
        // 展开动画结束及收起后的实际尺寸变化，再把明细或展开按钮带入视口。
        void DetailsSizeChanged(object sender, SizeChangedEventArgs args) => QueueLayout(hasExpanded);
        // 展开时才创建明细集合，固定视口保留原生虚拟化，不为每个路径生成常驻控件。
        details.Expanding += (_, _) =>
        {
            hasExpanded = true;
            if (list == null)
            {
                list = new ListView
                {
                    ItemsSource = sources.Select(p => new CleanupDetailItem("日志包", p)).Concat(outputs.Select(p => new CleanupDetailItem("解压结果", p))).ToArray(),
                    ItemTemplate = (DataTemplate)SettingsShell.Resources["CleanupDetailTemplate"], SelectionMode = ListViewSelectionMode.None,
                    Height = 200, HorizontalContentAlignment = HorizontalAlignment.Stretch
                };
                AutomationProperties.SetAutomationId(list, "CleanupDetailList");
                AutomationProperties.SetName(list, "清理候选明细");
                details.Content = list;
            }
            QueueLayout(true);
        };
        details.Collapsed += (_, _) => QueueLayout(true);
        body.Loaded += Loaded;
        xamlRoot.Changed += RootChanged;
        details.SizeChanged += DetailsSizeChanged;
        void UpdateSelection()
        {
            var count = (packages.IsChecked == true ? sources.Length : 0) + (results.IsChecked == true ? outputs.Length : 0);
            dialog.PrimaryButtonText = $"清理 {count} 项";
            dialog.IsPrimaryButtonEnabled = count > 0 && ScanCanSubmit(root);
        }
        packages.Checked += (_, _) => UpdateSelection(); packages.Unchecked += (_, _) => UpdateSelection();
        results.Checked += (_, _) => UpdateSelection(); results.Unchecked += (_, _) => UpdateSelection();
        _cleanupDialog = dialog;
        try
        {
            if (await dialog.ShowAsync() != ContentDialogResult.Primary || !ScanCanSubmit(root)) return [];
            return (packages.IsChecked == true ? sources : []).Concat(results.IsChecked == true ? outputs : []).ToArray();
        }
        finally
        {
            finished = true;
            body.Loaded -= Loaded;
            xamlRoot.Changed -= RootChanged;
            details.SizeChanged -= DetailsSizeChanged;
            _cleanupDialog = null;
        }
    }
}

public sealed record CleanupDetailItem(string Kind, string Path)
{
    public string Description => $"{Kind}：{Path}";
}
