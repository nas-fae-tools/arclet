using System.ComponentModel;
using System.Runtime.InteropServices;
using Ugreen.Desktop;

/// <summary>仅创建未显示、不可激活的窗口核对 HWND 归属，不切换用户前台或发送鼠标输入。</summary>
internal static class FloatingBallForegroundTests
{
    public static void Run(Action<bool, string> check)
    {
        var windows = new List<nint>();
        nint Create(nint owner = 0)
        {
            var window = CreateWindowExW(0x08000080, "STATIC", "NAS诊断助手 · 隔离前台归属测试", 0x80000000, 0, 0, 1, 1, owner, 0, 0, 0);
            if (window == 0) throw new Win32Exception(Marshal.GetLastWin32Error(), "无法创建隔离的隐藏测试窗口。");
            windows.Add(window);
            return window;
        }
        try
        {
            var main = Create();
            var settings = Create();
            var dialog = Create(settings);
            var ball = Create();
            var menu = Create(ball);
            using var foreground = new FloatingBallForeground(main, window => window == ball, () => { });
            var desktop = GetDesktopWindow();
            check(!foreground.ObserveForeground(desktop), "系统桌面的窗口归属不判为本应用前台");
            check(!foreground.ObserveForeground(ball) && !foreground.ObserveForeground(menu), "球体与所属菜单的句柄不把后台状态改成前台");
            check(foreground.ObserveForeground(main) && foreground.ObserveForeground(settings) && foreground.ObserveForeground(dialog), "主窗口、独立设置及所属对话框归入同一应用前台");
            check(foreground.ObserveForeground(menu) && foreground.ObserveForeground(0), "前台菜单及切换中的空句柄保留先前应用状态");
            check(!foreground.ObserveForeground(desktop), "菜单结束回到其他应用后恢复后台判断");
            check(windows.All(window => !IsWindowVisible(window)), "原生归属检查全程使用未显示窗口");
        }
        finally
        {
            foreach (var window in windows.AsEnumerable().Reverse()) DestroyWindow(window);
        }
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern nint CreateWindowExW(uint extendedStyle, string className, string title, uint style, int x, int y, int width, int height, nint owner, nint menu, nint instance, nint parameter);
    [DllImport("user32.dll")] private static extern nint GetDesktopWindow();
    [DllImport("user32.dll")] private static extern bool DestroyWindow(nint window);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(nint window);
}
