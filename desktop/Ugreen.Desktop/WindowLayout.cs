using System.Runtime.InteropServices;
using System.ComponentModel;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Windowing;
using Windows.Graphics;

namespace Ugreen.Desktop;

/// <summary>
/// 两个窗口共用尺寸、工作区及系统标题栏适配。尺寸使用逻辑像素，
/// Resize 设置外框尺寸，避免重复放大客户区。设置归属主窗口但不阻塞主窗口。
/// 主窗口与设置统一使用原生 Desktop Acrylic；透明效果及实色回退由系统管理。
/// </summary>
internal static class WindowLayout
{
    public static void Initialize(Window window, int width, int height, TitleBar titleBar, Window? owner = null)
    {
        var hwnd = WinRT.Interop.WindowNative.GetWindowHandle(window);
        if (owner != null)
        {
            SetWindowLongPtr(hwnd, -8, WinRT.Interop.WindowNative.GetWindowHandle(owner));
            MinimizeWithOwner(window, owner, hwnd);
        }
        Place(window, width, height, owner);
        window.AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "normal.ico"));
        window.SystemBackdrop = new DesktopAcrylicBackdrop();
        // 清空根背景以透出系统毛玻璃，保留原生控件自己的背景和文字对比度。
        // 高对比度、关闭透明效果或系统不支持时，原生背景控制器自动使用实色。
        if (window.Content is Panel root) root.Background = null;

        // 当前 SDK 的 TitleBar 把系统按钮的物理像素边距直接用于 XAML 逻辑像素，
        // 150% 下会重复放大，导致设置与最小化分离。只校正原生模板的留白列，
        // 保留原生按钮、交互区域和拖动；缩放变化后重新换算，避免布局更新循环。
        void UpdateTitleBarInsets()
        {
            // 最小化时 WinUI 的 RightInset 可暂时为 -8，不能作为 GridLength 写入。
            // 保留上次有效边距，恢复窗口后由现有尺寸/位置事件重新校正。
            if (window.AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } ||
                titleBar.XamlRoot == null || VisualTreeHelper.GetChildrenCount(titleBar) == 0 ||
                VisualTreeHelper.GetChild(titleBar, 0) is not FrameworkElement template) return;
            var captionScale = titleBar.XamlRoot.RasterizationScale;
            if (!double.IsFinite(captionScale) || captionScale <= 0) return;
            var rightInset = window.AppWindow.TitleBar.RightInset / captionScale;
            var leftInset = window.AppWindow.TitleBar.LeftInset / captionScale;
            if (!double.IsFinite(rightInset) || !double.IsFinite(leftInset) || rightInset < 0 || leftInset < 0) return;
            if (template.FindName("RightPaddingColumn") is ColumnDefinition right && right.Width.Value != rightInset)
                right.Width = new GridLength(rightInset);
            if (template.FindName("LeftPaddingColumn") is ColumnDefinition left && left.Width.Value != leftInset)
                left.Width = new GridLength(leftInset);
        }
        var lastScale = GetDpiForWindow(hwnd);
        void WindowChanged(AppWindow sender, AppWindowChangedEventArgs args)
        {
            if (args.DidSizeChange || args.DidPositionChange) window.DispatcherQueue.TryEnqueue(UpdateTitleBarInsets);
        }
        void XamlRootChanged(XamlRoot sender, XamlRootChangedEventArgs args)
        {
            UpdateTitleBarInsets();
            var nextScale = GetDpiForWindow(hwnd);
            if (nextScale == lastScale) return;
            lastScale = nextScale;
            // DPI 变化由原生窗口处理；这里只限制工作区，避免二次缩放或 Resize 循环。
            Constrain(window);
        }
        titleBar.Loaded += (_, _) =>
        {
            UpdateTitleBarInsets();
            var captionRoot = titleBar.XamlRoot;
            captionRoot.Changed += XamlRootChanged;
            // 系统按钮的边距可能晚于 XamlRoot DPI 更新；等原生指标更新后再校正一次。
            window.AppWindow.Changed += WindowChanged;
            window.Closed += (_, _) =>
            {
                captionRoot.Changed -= XamlRootChanged;
                window.AppWindow.Changed -= WindowChanged;
            };
        };
        titleBar.SizeChanged += (_, _) => UpdateTitleBarInsets();
    }
    /// <summary>
    /// 设置没有独立任务栏入口，单独最小化会被 Windows 缩成桌面左下角的标题条。
    /// 在系统执行最小化前转交主窗口，设置只隐藏，保留最大化状态和编辑内容；
    /// 主窗口从任务栏恢复后再显示设置。消息回调只排入 UI 队列，避免原生回调中重入布局。
    /// 委托由关闭事件持有，随设置关闭解除子类和主窗口监听，不延长窗口生命周期。
    /// </summary>
    private static void MinimizeWithOwner(Window window, Window owner, nint hwnd)
    {
        var together = false;
        SubclassProc callback = (handle, message, wParam, lParam, id, data) =>
        {
            if (message == 0x0112 && (wParam & 0xfff0) == 0xf020) // WM_SYSCOMMAND / SC_MINIMIZE
            {
                window.DispatcherQueue.TryEnqueue(() =>
                {
                    window.AppWindow.Hide();
                    owner.AppWindow.Show();
                    together = true;
                    if (owner.AppWindow.Presenter is OverlappedPresenter presenter) presenter.Minimize();
                });
                return 0;
            }
            return DefSubclassProc(handle, message, wParam, lParam);
        };
        if (!SetWindowSubclass(hwnd, callback, 74, 0))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "无法注册设置窗口最小化处理。");
        void OwnerChanged(AppWindow sender, AppWindowChangedEventArgs args)
        {
            if (!together || !args.DidSizeChange || sender.Presenter is not OverlappedPresenter presenter ||
                presenter.State == OverlappedPresenterState.Minimized) return;
            together = false;
            window.AppWindow.Show();
            window.Activate();
        }
        owner.AppWindow.Changed += OwnerChanged;
        window.Closed += (_, _) =>
        {
            owner.AppWindow.Changed -= OwnerChanged;
            RemoveWindowSubclass(hwnd, callback, 74);
        };
    }
    /// <summary>
    /// 重新显示设置时跟随主窗口所在屏幕，保留用户调整后的逻辑尺寸。
    /// 必须先移动再读取目标窗口 DPI：owner DPI 不能用于提前放大待跨屏窗口。
    /// </summary>
    public static void Reposition(Window window, Window owner)
    {
        var scale = GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(window)) / 96.0;
        Place(window, window.AppWindow.Size.Width / scale, window.AppWindow.Size.Height / scale, owner);
    }
    private static void Place(Window window, double width, double height, Window? owner)
    {
        var area = DisplayArea.GetFromWindowId((owner ?? window).AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        // 此次 Move 只确定显示器；原生 WM_DPICHANGED 完成后再计算最终外框尺寸。
        var current = window.AppWindow.Size;
        window.AppWindow.Move(new PointInt32(area.X + Math.Max(0, (area.Width - current.Width) / 2),
            area.Y + Math.Max(0, (area.Height - current.Height) / 2)));
        var scale = GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(window)) / 96.0;
        var size = new SizeInt32((int)Math.Max(1, Math.Min(Math.Round(width * scale), area.Width)),
            (int)Math.Max(1, Math.Min(Math.Round(height * scale), area.Height)));
        var position = owner?.AppWindow.Position ?? new PointInt32(area.X, area.Y);
        var referenceSize = owner?.AppWindow.Size ?? new SizeInt32(area.Width, area.Height);
        window.AppWindow.MoveAndResize(new RectInt32(
            Math.Clamp(position.X + (referenceSize.Width - size.Width) / 2, area.X, area.X + area.Width - size.Width),
            Math.Clamp(position.Y + (referenceSize.Height - size.Height) / 2, area.Y, area.Y + area.Height - size.Height),
            size.Width, size.Height));
    }
    private static void Constrain(Window window)
    {
        var area = DisplayArea.GetFromWindowId(window.AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        var size = window.AppWindow.Size;
        var position = window.AppWindow.Position;
        var width = Math.Min(size.Width, area.Width);
        var height = Math.Min(size.Height, area.Height);
        var x = Math.Clamp(position.X, area.X, area.X + area.Width - width);
        var y = Math.Clamp(position.Y, area.Y, area.Y + area.Height - height);
        if (width != size.Width || height != size.Height || x != position.X || y != position.Y)
            window.AppWindow.MoveAndResize(new RectInt32(x, y, width, height));
    }
    public static void UpdateCaption(Window window, FrameworkElement root)
    {
        var foreground = root.ActualTheme == ElementTheme.Dark ? Colors.White : Colors.Black;
        if (new Windows.UI.ViewManagement.AccessibilitySettings().HighContrast)
            foreground = new Windows.UI.ViewManagement.UISettings().GetColorValue(Windows.UI.ViewManagement.UIColorType.Foreground);
        window.AppWindow.TitleBar.ButtonForegroundColor = foreground;
        window.AppWindow.TitleBar.ButtonBackgroundColor = Colors.Transparent;
        window.AppWindow.TitleBar.ButtonInactiveBackgroundColor = Colors.Transparent;
    }
    [DllImport("user32.dll")] private static extern uint GetDpiForWindow(nint hwnd);
    [DllImport("user32.dll", EntryPoint = "SetWindowLongPtrW")] private static extern nint SetWindowLongPtr(nint hwnd, int index, nint value);
    [UnmanagedFunctionPointer(CallingConvention.Winapi)] private delegate nint SubclassProc(nint window, uint message, nuint wParam, nint lParam, nuint id, nuint data);
    [DllImport("comctl32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool SetWindowSubclass(nint hwnd, SubclassProc callback, nuint id, nuint data);
    [DllImport("comctl32.dll")] private static extern bool RemoveWindowSubclass(nint hwnd, SubclassProc callback, nuint id);
    [DllImport("comctl32.dll")] private static extern nint DefSubclassProc(nint hwnd, uint message, nuint wParam, nint lParam);
}
