using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;

namespace Ugreen.Desktop;

public sealed partial class MainWindow
{
    // 只保存行内补充结果，不能改写核心状态或因此授予文件操作资格。
    private void TaskFeedback(TaskItem task, string title, string detail)
    {
        if (task.Feedback.Set(title, detail)) AppendLog($"{task.Name}：{title}；{detail}");
        task.Refresh();
    }
    private void OperationFeedback(TaskItem[] tasks, string title, string detail)
    {
        if (tasks.Length == 1) TaskFeedback(tasks[0], title, detail);
        else { Feedback(title + "：" + detail, error: true); AppendLog(title + "：" + detail); }
    }

    private void TaskStatus_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not Button { Tag: TaskItem task } anchor || !task.HasReason) return;
        var reason = task.DetailReason;
        // 原因浮层只解释异常；文件名、路径和处理入口各自留在名称提示与行菜单。
        var content = new Grid { Width = Math.Max(160, Math.Min(320, ShellRoot.ActualWidth - 64)), ColumnSpacing = 8 };
        content.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        content.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        content.Children.Add(new ScrollViewer { Content = DetailText(reason), MaxHeight = 240, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled });
        var copy = new Button { Style = (Style)ShellRoot.Resources["TaskActionButton"], VerticalAlignment = VerticalAlignment.Top,
            Content = new FontIcon { Glyph = "\uE8C8", FontSize = 16 } };
        ToolTipService.SetToolTip(copy, "复制原因"); AutomationProperties.SetName(copy, "复制原因");
        copy.Click += (_, _) => ToolTipService.SetToolTip(copy, CopyText(reason) ? "已复制" : "剪贴板暂不可用，请选择文字复制。");
        Grid.SetColumn(copy, 1); content.Children.Add(copy);
        var flyout = new Flyout { Content = content, Placement = Microsoft.UI.Xaml.Controls.Primitives.FlyoutPlacementMode.Bottom,
            ShouldConstrainToRootBounds = true };
        flyout.Closed += (_, _) => { if (anchor.IsLoaded && anchor.Visibility == Visibility.Visible) anchor.Focus(FocusState.Programmatic); };
        flyout.ShowAt(anchor);
    }

    /// <summary>Popup 浮层不参与主窗口布局；原生关闭和焦点恢复不改变任务行或窗口尺寸。</summary>
    private Flyout ShowDetails(FrameworkElement anchor, string title, string detail)
    {
        var panel = new StackPanel { Spacing = 10, Width = Math.Max(160, Math.Min(360, ShellRoot.ActualWidth - 64)) };
        panel.Children.Add(new TextBlock { Text = title, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap });
        panel.Children.Add(DetailText(detail));
        var flyout = new Flyout { Content = new ScrollViewer { Content = panel, MaxHeight = 420, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled },
            Placement = Microsoft.UI.Xaml.Controls.Primitives.FlyoutPlacementMode.Bottom, ShouldConstrainToRootBounds = true };
        var copy = new Button { Content = "复制详情", HorizontalAlignment = HorizontalAlignment.Left };
        copy.Click += (_, _) =>
        {
            copy.Content = CopyText(title + "\n" + detail) ? "已复制" : "复制失败";
            ToolTipService.SetToolTip(copy, "可直接选择上方文字复制。");
        };
        panel.Children.Add(copy);
        flyout.ShowAt(anchor);
        return flyout;
    }
    private static TextBlock DetailText(string text)
    {
        var body = new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true, FontSize = 12 };
        AutomationProperties.SetAutomationId(body, "FeedbackDetailText");
        return body;
    }
    private static bool CopyText(string text)
    {
        try { var data = new DataPackage(); data.SetText(text); Clipboard.SetContent(data); return true; }
        catch (Exception) { return false; }
    }
    private void AddTaskInfoMenu(MenuFlyout menu, TaskItem task)
    {
        if (menu.Items.Count > 0) menu.Items.Add(new MenuFlyoutSeparator());
        var device = new MenuFlyoutItem { Text = "查看同设备日志", IsEnabled = task.AssociationSerial.Length > 0 };
        AutomationProperties.SetAutomationId(device, "ShowDeviceLogs");
        ToolTipService.SetToolTip(device, device.IsEnabled ? task.AssociationSerial : "尚未识别到可靠的设备序列号");
        AutomationProperties.SetHelpText(device, device.IsEnabled ? task.AssociationSerial : "尚未识别到可靠的设备序列号");
        device.Click += (_, _) => ShowDeviceLogs(task); menu.Items.Add(device);
        AddCopy("复制文件名", task.Name);
        AddCopy("复制路径", task.Cloud?.LocalPath ?? task.Source);
        if (task.HasReason) AddCopy("复制原因", task.DetailReason);
        void AddCopy(string label, string value)
        {
            var item = new MenuFlyoutItem { Text = label, IsEnabled = value.Length > 0 };
            item.Click += (_, _) => { if (!CopyText(value)) TaskFeedback(task, "复制失败", "剪贴板暂不可用，请稍后重试。"); };
            menu.Items.Add(item);
        }
    }
    private void FeedbackSummary_Click(object sender, RoutedEventArgs e)
    {
        var detail = _serviceInterrupted ? (_serviceError.Length > 0 ? _serviceError + "\n" : "") + "恢复服务后可继续监控，中断任务可手动重试。" : _feedbackMessage;
        if (detail.Length == 0 || DropHint.Visibility == Visibility.Visible) return;
        _feedbackTimer.Stop();
        var current = _feedbackMessage;
        var flyout = ShowDetails(FeedbackSummary, _serviceInterrupted ? "分析服务已停止" : "操作提示", detail);
        flyout.Closed += (_, _) => { if (!_serviceInterrupted && !_feedbackError && _feedbackMessage == current && current.Length > 0) _feedbackTimer.Start(); };
    }
}
