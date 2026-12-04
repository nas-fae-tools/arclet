using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace Ugreen.Desktop;

public sealed partial class MainWindow
{
    // 设备筛选只投影当前集合；保留全部列表的加载范围，不暂停其他设备任务，也不持久化。
    private string _deviceFilterSerial = "";
    private double _unfilteredOffset;
    private (string Key, double Top)? _unfilteredAnchor;

    private void ShowDeviceLogs(TaskItem task)
    {
        var serial = task.AssociationSerial;
        if (serial.Length == 0) return;
        if (_deviceFilterSerial.Length == 0)
        {
            _unfilteredOffset = FindScroll(TaskList)?.VerticalOffset ?? 0;
            _unfilteredAnchor = _unfilteredOffset > 0 ? CaptureTaskAnchor() : null;
        }
        BeginTaskScrollRestore();
        ClearDeviceSelection();
        _deviceFilterSerial = serial;
        SortTasks();
        TaskList.UpdateLayout();
        FindScroll(TaskList)?.ChangeView(null, 0, null, true);
        EndTaskScrollRestore();
    }

    private void ReturnAllLogs_Click(object sender, RoutedEventArgs e)
    {
        BeginTaskScrollRestore();
        ClearDeviceSelection();
        _deviceFilterSerial = "";
        SortTasks();
        // 等待 ListView 恢复原来的条目范围后再恢复偏移，避免用筛选视口截短原位置。
        DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
        {
            if (_deviceFilterSerial.Length > 0) return;
            TaskList.UpdateLayout();
            RestoreTaskAnchor(_unfilteredAnchor, _unfilteredOffset);
            EndTaskScrollRestore();
        });
    }

    private void ClearDeviceSelection()
    {
        _taskMenu?.Hide(); _taskPointerRow = null; _taskFocusRow = null;
        UpdateTaskRowVisuals();
        if (_selectionMode) TaskList.SelectedItems.Clear();
        SetSelectionMode(false);
        TaskList.SelectedItem = null;
    }

    private static ScrollViewer? FindScroll(DependencyObject root)
    {
        if (root is ScrollViewer found) return found;
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(root); i++)
            if (FindScroll(VisualTreeHelper.GetChild(root, i)) is { } child) return child;
        return null;
    }

    internal void DeviceIdentityResolved(TaskItem task, string serial)
    {
        task.ResolvedDeviceSerial = serial;
        task.Refresh();
        RequestTaskRefresh();
    }
}
