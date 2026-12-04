using System.ComponentModel;
using System.Runtime.InteropServices;

namespace Ugreen.Desktop;

/// <summary>
/// 监听真实前台及主窗口最小化事件而不轮询。所属对话框可以位于另一进程；球体原生菜单短暂获得焦点时，
/// 保留之前的应用前台状态，避免打开菜单反过来隐藏球体或改变任务气泡模式。
/// </summary>
internal sealed class FloatingBallForeground : IDisposable
{
    private readonly nint _mainWindow;
    private readonly Func<nint, bool> _ignore;
    private readonly WinEventProc _callback;
    private nint _hook, _minimizeHook;
    private bool _applicationActive;

    public FloatingBallForeground(nint mainWindow, Func<nint, bool> ignore, Action changed)
    {
        _mainWindow = mainWindow;
        _ignore = ignore;
        _callback = (_, kind, window, _, _, _, _) => { if (kind == 3 || window == _mainWindow) changed(); };
        // EVENT_SYSTEM_FOREGROUND，WINEVENT_OUTOFCONTEXT：回调在注册线程的消息循环派发。
        _hook = SetWinEventHook(3, 3, 0, _callback, 0, 0, 0);
        if (_hook == 0) throw new Win32Exception(Marshal.GetLastWin32Error(), "无法监听前台窗口切换。");
        // 设置窗口独立在前台时，主窗口最小化不会切换前台 HWND，需单独监听本进程的最小化边界。
        _minimizeHook = SetWinEventHook(0x16, 0x17, 0, _callback, (uint)Environment.ProcessId, 0, 0);
        if (_minimizeHook == 0)
        {
            var error = Marshal.GetLastWin32Error();
            Dispose();
            throw new Win32Exception(error, "无法监听主窗口最小化与恢复。");
        }
        _ = IsForeground;
    }

    public bool IsForeground => ObserveForeground(GetForegroundWindow()) && IsWindowVisible(_mainWindow) && !IsIconic(_mainWindow);

    // HWND 归属判定不依赖窗口是否显示，后台测试可使用隐藏窗口核验菜单避让而不抢焦点。
    internal bool ObserveForeground(nint window)
    {
        var owner = GetAncestor(window, 3); // GA_ROOTOWNER
        if (window != 0 && !_ignore(window) && !_ignore(owner))
        {
            GetWindowThreadProcessId(window, out var process);
            GetWindowThreadProcessId(owner, out var ownerProcess);
            _applicationActive = process == Environment.ProcessId || ownerProcess == Environment.ProcessId;
        }
        return _applicationActive;
    }

    public void Dispose()
    {
        if (_minimizeHook != 0) { UnhookWinEvent(_minimizeHook); _minimizeHook = 0; }
        if (_hook != 0) { UnhookWinEvent(_hook); _hook = 0; }
        GC.KeepAlive(_callback);
    }

    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    private delegate void WinEventProc(nint hook, uint kind, nint window, int objectId, int childId, uint thread, uint time);
    [DllImport("user32.dll", SetLastError = true)] private static extern nint SetWinEventHook(uint eventMin, uint eventMax, nint module, WinEventProc callback, uint process, uint thread, uint flags);
    [DllImport("user32.dll")] private static extern bool UnhookWinEvent(nint hook);
    [DllImport("user32.dll")] private static extern nint GetForegroundWindow();
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(nint window, out uint process);
    [DllImport("user32.dll")] private static extern nint GetAncestor(nint window, uint flags);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(nint window);
    [DllImport("user32.dll")] private static extern bool IsIconic(nint window);
}
