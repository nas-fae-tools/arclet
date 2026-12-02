using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace Ugreen.Desktop;

public sealed partial class MainWindow
{
    // 设备筛选只投影当前集合；不更改最近/全部偏好、不暂停其他设备任务，也不持久化。
    private string _deviceFilterSerial = "";
    private double _unfilteredOffset;

    private void ShowDeviceLogs(TaskItem task)
    {
        var serial = task.AssociationSerial;
        if (serial.Length == 0) return;
        if (_deviceFilterSerial.Length == 0) _unfilteredOffset = FindScroll(TaskList)?.VerticalOffset ?? 0;
        ClearDeviceSelection();
        _deviceFilterSerial = serial;
        SortTasks();
        TaskList.UpdateLayout();
        FindScroll(TaskList)?.ChangeView(null, 0, null, true);
    }

    private void ReturnAllLogs_Click(object sender, RoutedEventArgs e)
    {
        ClearDeviceSelection();
        _deviceFilterSerial = "";
        SortTasks();
        // 等待 ListView 恢复原来的条目范围后再恢复偏移，避免用筛选视口截短原位置。
        DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
        {
            if (_deviceFilterSerial.Length > 0) return;
            TaskList.UpdateLayout();
            FindScroll(TaskList)?.ChangeView(null, _unfilteredOffset, null, true);
        });
    }

    private void ClearDeviceSelection()
    {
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
