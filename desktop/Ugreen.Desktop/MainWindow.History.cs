using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;

namespace Ugreen.Desktop;

public sealed partial class MainWindow
{
    private readonly TaskHistoryView _historyView = new();
    private Dictionary<string, TaskItem> _projectedTasks = new(StringComparer.OrdinalIgnoreCase);
    private ScrollViewer? _taskScroll;
    private bool _loadMorePending, _restoringTaskScroll;
    private int _taskScrollVersion;
    private double _lastTaskOffset;

    private TaskItem? FocusedHistoryTask()
    {
        var focused = FocusManager.GetFocusedElement(ShellRoot.XamlRoot) as DependencyObject;
        while (focused != null && focused is not ListViewItem) focused = VisualTreeHelper.GetParent(focused);
        return (focused as ListViewItem)?.Content as TaskItem;
    }

    private string[] ProtectedHistoryRows() => TaskList.SelectedItems.Cast<TaskItem>()
        .Concat(FocusedHistoryTask() is { } focused ? [focused] : []).Select(TaskKey).Distinct(StringComparer.OrdinalIgnoreCase).ToArray();

    private void ApplyHistoryRows(bool animate = false)
    {
        var focused = FocusedHistoryTask();
        var retiringLink = FocusManager.GetFocusedElement(ShellRoot.XamlRoot) is Button { Name: "TaskRelatedButton" } &&
            focused != null && _historyView.Details(TaskKey(focused)).Count <= 1;
        var ordered = _historyView.Visible.Select(row => _projectedTasks[row.Id]).ToArray();
        foreach (var task in ordered) task.UpdateRelated(_historyView.Details(TaskKey(task)));
        if (!VisibleTasks.SequenceEqual(ordered)) UpdateTaskTransitions(animate);
        ApplyTaskRows(ordered);
        UpdateTaskRowVisuals();
        // 最新代表更换或只剩一份时原份数按钮会隐藏，焦点留在原输出行，不能落到新日志。
        if (retiringLink && focused != null && VisibleTasks.Contains(focused))
            (TaskList.ContainerFromItem(focused) as ListViewItem)?.Focus(FocusState.Programmatic);
    }

    private void RelatedHistory_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not Button { Tag: TaskItem task } button || !_historyView.Toggle(TaskKey(task))) return;
        ApplyHistoryRows(animate: true);
        if (!_historyView.Details(TaskKey(task)).Expanded) button.Focus(FocusState.Programmatic);
    }

    private (string Key, double Top)? CaptureTaskAnchor()
    {
        if (TaskList.ItemsPanelRoot is not { } panel) return null;
        (string Key, double Top)? anchor = null;
        foreach (var item in panel.Children.OfType<ListViewItem>())
        {
            if (item.Content is not TaskItem task || item.ActualHeight <= 0) continue;
            var top = item.TransformToVisual(TaskList).TransformPoint(default).Y;
            if (top + item.ActualHeight > 0 && top < TaskList.ActualHeight && (anchor == null || top < anchor.Value.Top))
                anchor = (TaskKey(task), top);
        }
        return anchor;
    }

    private void RestoreTaskAnchor((string Key, double Top)? anchor, double offset)
    {
        var scroll = FindScroll(TaskList);
        if (anchor is { } row && _projectedTasks.TryGetValue(row.Key, out var target) && VisibleTasks.Contains(target))
        {
            if (TaskList.ContainerFromItem(target) is not ListViewItem)
            {
                TaskList.ScrollIntoView(target, ScrollIntoViewAlignment.Leading);
                TaskList.UpdateLayout();
            }
            if (TaskList.ContainerFromItem(target) is ListViewItem container)
                offset = (scroll?.VerticalOffset ?? offset) + container.TransformToVisual(TaskList).TransformPoint(default).Y - row.Top;
        }
        scroll?.ChangeView(null, offset, null, true);
    }

    private string TaskKey(TaskItem task) => task.Cloud is { } cloud
        ? Tasks.FirstOrDefault(t => t.Id == cloud.CoreTaskId) is { } core ? TaskPresentation.OutputKey(core.Output, core.Id) : "cloud:" + cloud.ViewId
        : TaskPresentation.OutputKey(task.Output, task.Id);

    private void TaskList_Loaded(object sender, RoutedEventArgs e)
    {
        var scroll = FindScroll(TaskList);
        if (scroll == _taskScroll) return;
        if (_taskScroll != null) _taskScroll.ViewChanged -= TaskScroll_ViewChanged;
        _taskScroll = scroll;
        if (scroll != null) { _lastTaskOffset = scroll.VerticalOffset; scroll.ViewChanged += TaskScroll_ViewChanged; }
    }

    private void TaskScroll_ViewChanged(object? sender, ScrollViewerViewChangedEventArgs e)
    {
        if (_taskScroll is not { } scroll) return;
        var movingDown = scroll.VerticalOffset > _lastTaskOffset;
        _lastTaskOffset = scroll.VerticalOffset;
        // 只响应向下浏览；集合扩展和位置恢复引起的布局事件不能连锁加载整个历史库。
        if (!movingDown || _restoringTaskScroll || _loadMorePending || !_historyView.HasMore || scroll.ViewportHeight <= 0 ||
            !HistoryAppendTarget().Ready) return;
        var version = _taskScrollVersion;
        _loadMorePending = DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
        {
            _loadMorePending = false;
            if (_exiting || _restoringTaskScroll || _taskRefreshPending || version != _taskScrollVersion) return;
            var target = HistoryAppendTarget();
            if (target.Ready && (target.TailId == null ? _historyView.Append() : _historyView.AppendAt(target.TailId))) ApplyHistoryRows();
        });
    }

    private (bool Ready, string? TailId) HistoryAppendTarget()
    {
        if (_taskScroll is not { ViewportHeight: > 0 } scroll) return (false, null);
        // 展开区段的末行可能位于整个列表中间；只检查已实现容器，不遍历或创建所有行。
        var tails = new List<(string Id, double Distance)>();
        if (TaskList.ItemsPanelRoot is { } panel)
            foreach (var item in panel.Children.OfType<ListViewItem>())
            {
                if (item.Content is not TaskItem task || !_historyView.IsExpandableTail(TaskKey(task))) continue;
                var top = item.TransformToVisual(TaskList).TransformPoint(default).Y;
                if (top + item.ActualHeight > 0 && top < scroll.ViewportHeight * 2)
                    tails.Add((TaskKey(task), Math.Abs(top + item.ActualHeight - scroll.ViewportHeight)));
            }
        if (tails.Count > 0) return (true, tails.MinBy(t => t.Distance).Id);
        return (_historyView.HasMoreTop && scroll.ScrollableHeight - scroll.VerticalOffset < scroll.ViewportHeight, null);
    }

    private void BeginTaskScrollRestore()
    {
        _restoringTaskScroll = true;
        _taskScrollVersion++;
    }

    private void EndTaskScrollRestore()
    {
        var version = _taskScrollVersion;
        DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
        {
            if (version != _taskScrollVersion) return;
            _lastTaskOffset = FindScroll(TaskList)?.VerticalOffset ?? 0;
            _restoringTaskScroll = false;
        });
    }

    private void ApplyTaskRows(TaskItem[] ordered)
    {
        // 高频进度快照通常不改变顺序；跳过容器、选择、焦点及滚动恢复工作。
        if (VisibleTasks.SequenceEqual(ordered)) { RefreshEmptyState(); return; }
        var selectedOutputs = TaskList.SelectedItems.Cast<TaskItem>().Select(TaskKey).ToHashSet(StringComparer.OrdinalIgnoreCase);
        var focused = FocusManager.GetFocusedElement(ShellRoot.XamlRoot) as DependencyObject;
        while (focused != null && focused is not ListViewItem) focused = VisualTreeHelper.GetParent(focused);
        var focusedTask = (focused as ListViewItem)?.Content as TaskItem;
        var scroll = FindScroll(TaskList);
        var offset = scroll?.VerticalOffset ?? 0;
        // 保存视口首行及行内偏移；仅保存像素偏移会在新任务插入前方时跳到别的历史。
        var anchor = offset > 0 ? CaptureTaskAnchor() : null;
        var restoring = _restoringTaskScroll;
        if (!restoring) BeginTaskScrollRestore();
        _updatingSelection = true;
        try
        {
            TaskPresentation.UpdateVisible(VisibleTasks, ordered, TaskKey);
            if (_selectionMode)
            {
                // 原生全选（含 Ctrl+A）可能把插入项并入选择；严格恢复刷新前的身份集合。
                foreach (var task in TaskList.SelectedItems.Cast<TaskItem>().Where(t => !selectedOutputs.Contains(TaskKey(t))).ToArray())
                    TaskList.SelectedItems.Remove(task);
                var selected = TaskList.SelectedItems.Cast<TaskItem>().ToHashSet();
                foreach (var task in ordered.Where(t => selectedOutputs.Contains(TaskKey(t))))
                    if (selected.Add(task)) TaskList.SelectedItems.Add(task);
            }
            else TaskList.SelectedItem = ordered.FirstOrDefault(t => selectedOutputs.Contains(TaskKey(t)));
        }
        finally { _updatingSelection = false; }
        TaskList.UpdateLayout();
        var byOutput = ordered.ToDictionary(TaskKey, StringComparer.OrdinalIgnoreCase);
        if (focusedTask != null && byOutput.TryGetValue(TaskKey(focusedTask), out var replacement) && focusedTask != replacement)
            (TaskList.ContainerFromItem(replacement) as ListViewItem)?.Focus(FocusState.Programmatic);
        if (!restoring)
        {
            RestoreTaskAnchor(anchor, offset);
            EndTaskScrollRestore();
        }
        RefreshEmptyState();
    }
}
