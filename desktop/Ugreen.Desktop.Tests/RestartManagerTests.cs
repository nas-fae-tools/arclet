using System.Runtime.InteropServices;
using Ugreen.Desktop;

internal static class RestartManagerTests
{
    // 使用本进程的独立原生窗口验证真实子类回调，不广播系统关闭，也不触碰正式程序。
    internal static void Run(Action<bool, string> check)
    {
        var window = CreateWindowExW(0, "STATIC", "UGREEN Restart Manager 验证", 0,
            0, 0, 100, 100, 0, 0, 0, 0);
        if (window == 0) throw new InvalidOperationException("无法创建关闭通知测试窗口。");
        try
        {
            using var integration = new WindowsIntegration(window);
            var exits = 0;
            integration.Exit += () => exits++;
            check(SendMessageW(window, 0x11, 0, 1) == 1 && exits == 0,
                "Restart Manager 查询立即允许关闭，查询阶段不提前退出");
            SendMessageW(window, 0x16, 0, 1);
            check(exits == 0, "系统取消关闭时不退出程序");
            SendMessageW(window, 0x16, 1, 0);
            check(exits == 0, "安装关闭处理不接管普通系统会话通知");
            SendMessageW(window, 0x16, 1, 1);
            check(exits == 1, "Restart Manager 确认关闭后触发正常退出入口");
        }
        finally { DestroyWindow(window); }
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern nint CreateWindowExW(uint extendedStyle, string className, string title, uint style,
        int x, int y, int width, int height, nint parent, nint menu, nint instance, nint parameter);
    [DllImport("user32.dll")] private static extern nint SendMessageW(nint window, uint message, nuint command, nint data);
    [DllImport("user32.dll")] private static extern bool DestroyWindow(nint window);
}
