using System.Runtime.InteropServices;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Windowing;
using Windows.Graphics;

namespace Ugreen.Desktop;

/// <summary>
/// 两个窗口共用尺寸、工作区及系统标题栏适配。尺寸使用逻辑像素，
/// Resize 设置外框尺寸，避免重复放大客户区。两个窗口独立最小化和恢复。
/// 主窗口与设置统一使用原生 Desktop Acrylic；透明效果及实色回退由系统管理。
/// </summary>
internal static class WindowLayout
{
    internal static void ScaleContent(Window window, WindowContentZoom content, int designWidth, int designHeight, bool cloud = false)
    {
        var hwnd = WinRT.Interop.WindowNative.GetWindowHandle(window);
        void Refresh()
        {
            if (IsIconic(hwnd)) return;
            var dpi = GetDpiForWindow(hwnd) / 96d;
            var size = cloud ? window.AppWindow.ClientSize : window.AppWindow.Size;
            // 云端按宽度缩放，查询新增行只增加可用高度，避免测量与自动扩窗相互触发。
            content.SetFactor(cloud ? CloudPickerLayout.Zoom(size.Width / dpi) :
                Math.Min(size.Width / (designWidth * dpi), size.Height / (designHeight * dpi)));
        }
        void Changed(AppWindow sender, AppWindowChangedEventArgs args)
        {
            if (args.DidSizeChange || args.DidPositionChange) Refresh();
        }
        window.AppWindow.Changed += Changed;
        content.Loaded += (_, _) => Refresh();
        window.Closed += (_, _) => window.AppWindow.Changed -= Changed;
        Refresh();
    }
    public static void Initialize(Window window, int width, int height, TitleBar titleBar, Window? owner = null, WindowSizeRange? range = null, Action<double, double>? clientResized = null)
    {
        var hwnd = WinRT.Interop.WindowNative.GetWindowHandle(window);
        if (range is { } limits)
        {
            InstallSizeLimits(window, hwnd, limits, clientResized);
            width = Math.Clamp(width, limits.MinWidth, limits.MaxWidth);
            height = Math.Clamp(height, limits.MinHeight, limits.MaxHeight);
        }
        Place(window, width, height, owner);
        window.AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "normal.ico"));
        window.SystemBackdrop = new DesktopAcrylicBackdrop();
        // 清空根背景以透出系统毛玻璃，保留原生控件自己的背景和文字对比度。
        // 关闭透明效果或系统不支持时，原生背景控制器自动使用实色。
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
    internal static void Constrain(Window window)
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
        window.AppWindow.TitleBar.ButtonForegroundColor = foreground;
        window.AppWindow.TitleBar.ButtonBackgroundColor = Colors.Transparent;
        window.AppWindow.TitleBar.ButtonInactiveBackgroundColor = Colors.Transparent;
    }
    [DllImport("user32.dll")] private static extern uint GetDpiForWindow(nint hwnd);

    // 原生跟踪与最大化在布局前取目标显示器的工作区。程序主动 Resize 及系统贴靠也走相同的物理像素边界。
    private static void InstallSizeLimits(Window window, nint hwnd, WindowSizeRange range, Action<double, double>? clientResized)
    {
        NativeRect dragStart = default;
        bool resized = false;
        nint Handle(nint handle, uint message, nuint wParam, nint lParam, nuint id, nuint data)
        {
            if (message == 0x231) { GetWindowRect(handle, out dragStart); resized = false; }
            if (message == 0x232 && resized && clientResized != null && GetClientRect(handle, out var finalClient))
            {
                var dpiScale = GetDpiForWindow(handle) / 96d;
                clientResized(finalClient.Right / dpiScale, finalClient.Bottom / dpiScale);
            }
            if (message is not (0x24 or 0x46 or 0x214)) return DefSubclassProc(handle, message, wParam, lParam);
            var monitor = new MonitorInfo { Size = Marshal.SizeOf<MonitorInfo>() };
            if (!GetMonitorInfoW(MonitorFromWindow(handle, 2), ref monitor)) return DefSubclassProc(handle, message, wParam, lParam);
            var workWidth = monitor.Work.Right - monitor.Work.Left;
            var workHeight = monitor.Work.Bottom - monitor.Work.Top;
            var frameWidth = 0; var frameHeight = 0;
            if (clientResized != null && GetWindowRect(handle, out var frame) && GetClientRect(handle, out var client))
            {
                frameWidth = Math.Max(0, frame.Right - frame.Left - client.Right);
                frameHeight = Math.Max(0, frame.Bottom - frame.Top - client.Bottom);
            }
            var limits = range.Pixels(GetDpiForWindow(handle) / 96d, Math.Max(1, workWidth - frameWidth), Math.Max(1, workHeight - frameHeight));
            if (message == 0x214)
            {
                resized = true;
                if (wParam is not (4 or 5 or 7 or 8)) return DefSubclassProc(handle, message, wParam, lParam);
                var rect = Marshal.PtrToStructure<NativeRect>(lParam);
                var startWidth = dragStart.Right - dragStart.Left - frameWidth;
                var startHeight = dragStart.Bottom - dragStart.Top - frameHeight;
                if (startWidth <= 0 || startHeight <= 0) return DefSubclassProc(handle, message, wParam, lParam);
                var size = limits.Proportional(startWidth, startHeight, rect.Right - rect.Left - frameWidth, rect.Bottom - rect.Top - frameHeight);
                if (wParam is 4 or 7) rect.Left = rect.Right - size.Width - frameWidth; else rect.Right = rect.Left + size.Width + frameWidth;
                if (wParam is 4 or 5) rect.Top = rect.Bottom - size.Height - frameHeight; else rect.Bottom = rect.Top + size.Height + frameHeight;
                Marshal.StructureToPtr(rect, lParam, false);
                return 1;
            }
            limits = new(limits.MinWidth + frameWidth, limits.MinHeight + frameHeight, limits.MaxWidth + frameWidth, limits.MaxHeight + frameHeight);
            if (message == 0x24)
            {
                var result = DefSubclassProc(handle, message, wParam, lParam);
                var sizes = Marshal.PtrToStructure<MinMaxInfo>(lParam);
                sizes.MinTrack = new(limits.MinWidth, limits.MinHeight);
                sizes.MaxTrack = sizes.MaxSize = new(limits.MaxWidth, limits.MaxHeight);
                sizes.MaxPosition = new(monitor.Work.Left - monitor.Monitor.Left + (workWidth - limits.MaxWidth) / 2,
                    monitor.Work.Top - monitor.Monitor.Top + (workHeight - limits.MaxHeight) / 2);
                Marshal.StructureToPtr(sizes, lParam, false);
                return result;
            }
            var position = Marshal.PtrToStructure<WindowPosition>(lParam);
            if ((position.Flags & 1) == 0 && position.Width > 0 && position.Height > 0 && position.X > -32000 && position.Y > -32000 && !IsIconic(handle))
            {
                // 跨屏 MoveAndResize 的坐标属于目标显示器；等原生 DPI 切换后再限制其尺寸。
                var moving = (position.Flags & 2) == 0;
                var rect = new NativeRect { Left = position.X, Top = position.Y, Right = position.X + position.Width, Bottom = position.Y + position.Height };
                if (!moving || MonitorFromRect(ref rect, 2) == MonitorFromWindow(handle, 2))
                {
                    position.Width = Math.Clamp(position.Width, limits.MinWidth, limits.MaxWidth);
                    position.Height = Math.Clamp(position.Height, limits.MinHeight, limits.MaxHeight);
                    Marshal.StructureToPtr(position, lParam, false);
                }
            }
            return DefSubclassProc(handle, message, wParam, lParam);
        }
        SubclassProc callback = Handle;
        if (!SetWindowSubclass(hwnd, callback, 87, 0)) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error(), "无法设置窗口尺寸范围");
        window.Closed += (_, _) => RemoveWindowSubclass(hwnd, callback, 87);
    }
    [StructLayout(LayoutKind.Sequential)] private struct Point(int x, int y) { public int X = x, Y = y; }
    [StructLayout(LayoutKind.Sequential)] private struct NativeRect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] private struct MonitorInfo { public int Size; public NativeRect Monitor, Work; public uint Flags; }
    [StructLayout(LayoutKind.Sequential)] private struct MinMaxInfo { public Point Reserved, MaxSize, MaxPosition, MinTrack, MaxTrack; }
    [StructLayout(LayoutKind.Sequential)] private struct WindowPosition { public nint Window, After; public int X, Y, Width, Height; public uint Flags; }
    private delegate nint SubclassProc(nint hwnd, uint message, nuint wParam, nint lParam, nuint id, nuint data);
    [DllImport("comctl32.dll", SetLastError = true)] private static extern bool SetWindowSubclass(nint hwnd, SubclassProc callback, nuint id, nuint data);
    [DllImport("comctl32.dll")] private static extern bool RemoveWindowSubclass(nint hwnd, SubclassProc callback, nuint id);
    [DllImport("comctl32.dll")] private static extern nint DefSubclassProc(nint hwnd, uint message, nuint wParam, nint lParam);
    [DllImport("user32.dll")] private static extern bool IsIconic(nint hwnd);
    [DllImport("user32.dll")] private static extern bool GetWindowRect(nint hwnd, out NativeRect rect);
    [DllImport("user32.dll")] private static extern bool GetClientRect(nint hwnd, out NativeRect rect);
    [DllImport("user32.dll")] private static extern nint MonitorFromWindow(nint hwnd, uint flags);
    [DllImport("user32.dll")] private static extern nint MonitorFromRect(ref NativeRect rect, uint flags);
    [DllImport("user32.dll")] private static extern bool GetMonitorInfoW(nint monitor, ref MonitorInfo info);
}
