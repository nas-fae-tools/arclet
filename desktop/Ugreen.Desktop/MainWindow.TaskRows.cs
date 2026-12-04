using System.ComponentModel;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Animation;
using Microsoft.UI.Input;
using Windows.UI.ViewManagement;

namespace Ugreen.Desktop;

public sealed partial class MainWindow
{
    // 只跟踪已经实现的行容器。行复用时解除订阅并丢弃旧核验结果，不扫描或加载隐藏历史。
    private sealed class TaskRowBinding(TaskItem task)
    {
        public TaskItem Task { get; } = task;
        public TaskSourceLocation.Input? Input;
        public TaskSourceLocation? Location;
        public int CheckVersion;
        public bool Checking;
    }
    private readonly HashSet<Grid> _taskRows = [];
    private Grid? _taskPointerRow, _taskFocusRow, _taskMenuRow;
    private MenuFlyout? _taskMenu;
    private bool _taskRowsClosed;

    private void BindTaskRow(Grid row)
    {
        if (row.Tag is TaskRowBinding previous)
        {
            if (ReferenceEquals(previous.Task, row.DataContext)) return;
            previous.Task.PropertyChanged -= TaskRowPropertyChanged;
        }
        if (_taskMenuRow == row) _taskMenu?.Hide();
        if (_taskPointerRow == row) _taskPointerRow = null;
        if (_taskFocusRow == row) _taskFocusRow = null;
        row.Tag = row.DataContext is TaskItem task ? new TaskRowBinding(task) : null;
        if (row.Tag is TaskRowBinding binding) binding.Task.PropertyChanged += TaskRowPropertyChanged;
        if (row.FindName("TaskLocate") is Button locate) locate.Visibility = Visibility.Collapsed;
        _taskRows.Add(row);
        UpdateTaskRowVisuals();
    }

    private void TaskRow_Unloaded(object sender, RoutedEventArgs e)
    {
        if (sender is not Grid row) return;
        if (row.Tag is TaskRowBinding binding) binding.Task.PropertyChanged -= TaskRowPropertyChanged;
        row.Tag = null; _taskRows.Remove(row);
        if (_taskPointerRow == row) _taskPointerRow = null;
        if (_taskFocusRow == row) _taskFocusRow = null;
        if (_taskMenuRow == row) _taskMenu?.Hide();
        UpdateTaskRowVisuals();
    }

    private void TaskRowPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (sender is not TaskItem task || e.PropertyName != nameof(TaskItem.Source)) return;
        foreach (var row in _taskRows.Where(r => r.Tag is TaskRowBinding b && ReferenceEquals(b.Task, task)))
        {
            var binding = (TaskRowBinding)row.Tag;
            if (binding.Input == task.SourceLocationInput) continue;
            binding.Input = null; binding.Location = null; binding.CheckVersion++;
            if (row.FindName("TaskLocate") is Button locate) locate.Visibility = Visibility.Collapsed;
            if (row == ActiveTaskRow) _ = CheckTaskRowSourceAsync(row);
        }
    }

    private Grid? ActiveTaskRow => _selectionMode ? null : _taskMenuRow ?? _taskPointerRow ?? _taskFocusRow;

    private void TaskRow_PointerEntered(object sender, PointerRoutedEventArgs e)
    {
        if (sender is not Grid row) return;
        var entering = _taskPointerRow != row;
        _taskPointerRow = row;
        UpdateTaskRowVisuals();
        if (entering) _ = CheckTaskRowSourceAsync(row, true);
    }

    private void TaskRow_PointerExited(object sender, PointerRoutedEventArgs e)
    {
        if (sender is not Grid row) return;
        var point = e.GetCurrentPoint(row).Position;
        if (point.X >= 0 && point.X < row.ActualWidth && point.Y >= 0 && point.Y < row.ActualHeight) return;
        if (_taskPointerRow == row) _taskPointerRow = null;
        UpdateTaskRowVisuals();
    }

    private void TaskRow_PointerPressed(object sender, PointerRoutedEventArgs e)
    {
        if (sender is not Grid row) return;
        _taskFocusRow = e.Pointer.PointerDeviceType == PointerDeviceType.Touch ? row : null;
        UpdateTaskRowVisuals();
        if (_taskFocusRow != null) _ = CheckTaskRowSourceAsync(row, true);
    }

    private void TaskRows_GotFocus(object sender, RoutedEventArgs e)
    {
        if (FocusManager.GetFocusedElement(ShellRoot.XamlRoot) is not Control control) return;
        if (control.FocusState is not (FocusState.Keyboard or FocusState.Programmatic)) return;
        var row = RowForTask(FocusedHistoryTask());
        _taskPointerRow = null;
        if (_taskFocusRow == row) { UpdateTaskRowVisuals(); return; }
        _taskFocusRow = row; UpdateTaskRowVisuals();
        if (row != null) _ = CheckTaskRowSourceAsync(row, true);
    }

    private void TaskRows_LostFocus(object sender, RoutedEventArgs e) => DispatcherQueue.TryEnqueue(() =>
    {
        if (_taskRowsClosed) return;
        if (FocusedHistoryTask() == null) { _taskFocusRow = null; UpdateTaskRowVisuals(); }
    });

    private Grid? RowForTask(TaskItem? task) => task == null ? null : _taskRows.FirstOrDefault(row =>
        row.Tag is TaskRowBinding binding && ReferenceEquals(binding.Task, task));

    private void UpdateTaskRowVisuals()
    {
        if (_taskRowsClosed) return;
        var active = ActiveTaskRow;
        var task = (active?.Tag as TaskRowBinding)?.Task;
        var group = task?.RelatedGroupExpanded == true ? task.RelatedGroupKey : "";
        foreach (var row in _taskRows)
        {
            if (row.FindName("TaskActions") is FrameworkElement actions) actions.Visibility = row == active ? Visibility.Visible : Visibility.Collapsed;
            UpdateTaskActionClip(row);
            if (row.FindName("TaskLocate") is Button locate)
                locate.Visibility = (row.Tag as TaskRowBinding)?.Location?.CanReveal == true ? Visibility.Visible : Visibility.Collapsed;
            if (row.FindName("TaskGroupGlow") is Border glow && row.Tag is TaskRowBinding binding)
                glow.Visibility = group.Length > 0 && binding.Task.RelatedGroupKey.Equals(group, StringComparison.OrdinalIgnoreCase)
                    ? Visibility.Visible : Visibility.Collapsed;
        }
    }

    private void TaskActions_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (sender is FrameworkElement actions && VisualTreeHelper.GetParent(actions) is Grid row)
            UpdateTaskActionClip(row);
    }

    private static void UpdateTaskActionClip(Grid row)
    {
        if (row.FindName("TaskText") is not FrameworkElement text ||
            row.FindName("TaskActions") is not FrameworkElement actions) return;
        // Clip 只影响绘制，不改变测量宽度、行高和滚动位置。异步核验增减按钮后由 SizeChanged 重算。
        text.Clip = actions.Visibility == Visibility.Visible && actions.ActualWidth > 0
            ? new RectangleGeometry { Rect = new Windows.Foundation.Rect(0, 0,
                Math.Max(0, actions.TransformToVisual(text).TransformPoint(default).X - 8), text.ActualHeight) }
            : null;
    }

    private async Task CheckTaskRowSourceAsync(Grid row, bool force = false)
    {
        if (_taskRowsClosed || _selectionMode || row.Tag is not TaskRowBinding binding) return;
        var input = binding.Task.SourceLocationInput;
        if (binding.Checking && binding.Input == input) return;
        if (!force && binding.Input == input) return;
        binding.Input = input;
        binding.Checking = true; binding.Location = null;
        var version = ++binding.CheckVersion;
        if (row.FindName("TaskLocate") is Button pending) pending.Visibility = Visibility.Collapsed;
        var location = await Task.Run(() => TaskSourceLocation.Probe(input));
        if (_taskRowsClosed || !ReferenceEquals(row.Tag, binding) || binding.CheckVersion != version || binding.Task.SourceLocationInput != input) return;
        binding.Checking = false;
        binding.Location = location;
        if (row.FindName("TaskLocate") is Button locate)
        {
            locate.Visibility = location.CanReveal ? Visibility.Visible : Visibility.Collapsed;
            ToolTipService.SetToolTip(locate, "定位日志包\n" + location.Path);
            AutomationProperties.SetName(locate, "定位日志包 " + binding.Task.Name);
            AutomationProperties.SetHelpText(locate, "打开所在文件夹并选中原始日志压缩包：" + location.Path);
        }
    }

    private void RelatedPointer_Entered(object sender, PointerRoutedEventArgs e)
    {
        if (sender is Button button && button.Content is StackPanel panel && panel.Children[0] is TextBlock text)
            text.TextDecorations = Windows.UI.Text.TextDecorations.Underline;
    }
    private void RelatedPointer_Exited(object sender, PointerRoutedEventArgs e)
    {
        if (sender is Button button && button.Content is StackPanel panel && panel.Children[0] is TextBlock text)
            text.TextDecorations = Windows.UI.Text.TextDecorations.None;
    }

    private void TaskLocate_Click(object sender, RoutedEventArgs e)
    { if (sender is Button { Tag: TaskItem task }) _ = OpenTaskSourceAsync(task); }

    private async Task OpenTaskSourceAsync(TaskItem task)
    {
        var input = task.SourceLocationInput;
        var location = await Task.Run(() => TaskSourceLocation.Probe(input));
        if (_taskRowsClosed || task.SourceLocationInput != input || !VisibleTasks.Contains(task)) return;
        if (!location.Available) { TaskFeedback(task, "无法定位日志包", location.Hint); return; }
        if (IsPreview) { TaskFeedback(task, "示例日志位置", location.Path); return; }
        try
        {
            if (location.SelectFile) WindowsIntegration.RevealFile(location.Path);
            else
            {
                if (!input.DirectoryInput && input.Source.Length > 0)
                    TaskFeedback(task, "原日志包不存在", location.Hint);
                OpenRuntimePath(location.Path, task);
            }
        }
        catch (Exception ex) { TaskFeedback(task, "无法定位日志包", "请检查日志是否仍存在，以及目录访问权限。\n" + ex.Message); }
        if (RowForTask(task) is { } row) _ = CheckTaskRowSourceAsync(row, true);
    }

    private MenuFlyoutItem TaskSourceMenuItem(TaskItem task)
    {
        var item = new MenuFlyoutItem { Text = "定位日志包", Icon = new SymbolIcon(Symbol.Find), IsEnabled = false };
        AutomationProperties.SetAutomationId(item, "LocateTaskSource");
        item.Loaded += async (_, _) =>
        {
            var input = task.SourceLocationInput;
            var location = await Task.Run(() => TaskSourceLocation.Probe(input));
            if (_taskRowsClosed || task.SourceLocationInput != input || _taskMenu?.Items.Contains(item) != true) return;
            item.Text = location.Label; item.IsEnabled = location.Available;
            ToolTipService.SetToolTip(item, location.Hint);
            AutomationProperties.SetHelpText(item, location.Hint);
        };
        item.Click += async (_, _) => await OpenTaskSourceAsync(task);
        return item;
    }

    private void TaskMore_Click(object sender, RoutedEventArgs e)
    { if (sender is Button { Tag: TaskItem task } button) ShowTaskMenu(task, button); }

    private void ShowTaskMenu(TaskItem task, FrameworkElement anchor, Windows.Foundation.Point? point = null)
    {
        if (_selectionMode) return;
        _taskMenu?.Hide();
        var menu = BuildTaskMenu(task);
        _taskMenu = menu; _taskMenuRow = RowForTask(task); _taskPointerRow = null;
        UpdateTaskRowVisuals();
        menu.Closed += (_, _) =>
        {
            if (!ReferenceEquals(_taskMenu, menu)) return;
            _taskMenu = null; _taskMenuRow = null; UpdateTaskRowVisuals();
        };
        if (point is { } position) menu.ShowAt(anchor, position); else menu.ShowAt(anchor);
    }

    private void UpdateTaskTransitions(bool animate)
    {
        TaskList.ItemContainerTransitions = animate && new UISettings().AnimationsEnabled
            ? new TransitionCollection { new AddDeleteThemeTransition(), new RepositionThemeTransition() }
            : new TransitionCollection();
    }
}
