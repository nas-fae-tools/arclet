using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;

namespace Ugreen.Desktop;

/// <summary>
/// 托盘及全局快捷键归属前端窗口，原生窗口子类转发事件到 UI 线程。
/// 快捷键先注册候选，成功后再释放旧组合；注册冲突不会破坏当前可用组合。
/// 告警及解除计时也归属该线程，只闪任务栏、换托盘图标和发气泡，不激活窗口。
/// </summary>
internal sealed class WindowsIntegration : IDisposable
{
    private readonly nint _window, _icon, _alertIcon;
    private readonly SubclassProc _callback;
    private const nuint AlertTimerId = 0x8002;
    private bool _alertActive;
    public bool AlertActive => _alertActive;
    public event Action? AlertChanged;
    private int _hotkeyId;
    private uint _modifiers, _key;
    private readonly uint _taskbarCreated = RegisterWindowMessageW("TaskbarCreated");
    public event Action? Show, Settings, Pause, Exit, Shortcut;
    public event Action<string>? Log;
    public WindowsIntegration(nint window)
    {
        _window = window; _callback = WindowProc;
        if (!SetWindowSubclass(window, _callback, 73, 0)) throw new Win32Exception(Marshal.GetLastWin32Error(), "无法注册窗口消息处理。");
        _icon = LoadImageW(0, Path.Combine(AppContext.BaseDirectory, "Assets", "normal.ico"), 1, 0, 0, 0x50);
        _alertIcon = LoadImageW(0, Path.Combine(AppContext.BaseDirectory, "Assets", "alert.ico"), 1, 0, 0, 0x50);
        var data = IconData();
        if (!Shell_NotifyIconW(0, ref data)) { Dispose(); throw new IOException("无法创建托盘图标，请重新启动 Windows 资源管理器后重试。"); }
    }
    private NotifyIconData IconData() => new()
    {
        Size = (uint)Marshal.SizeOf<NotifyIconData>(), Window = _window, Id = 1, Flags = 7,
        CallbackMessage = 0x8001, Icon = _alertActive && _alertIcon != 0 ? _alertIcon : _icon,
        Tip = _alertActive ? "NAS诊断助手 — 有未处理的异常" : "NAS诊断助手"
    };
    private nint WindowProc(nint window, uint message, nuint wParam, nint lParam, nuint id, nuint data)
    {
        // Restart Manager 的查询必须立即回应；只有确认结束会话才复用正常退出，
        // 让前端先保存设置、取消并等待核心收尾。不能走可能隐藏到托盘的 WM_CLOSE。
        // 仅处理 ENDSESSION_CLOSEAPP，保留普通关机/注销消息的系统处理方式。
        if ((lParam & 1) != 0)
        {
            if (message == 0x11) return 1; // WM_QUERYENDSESSION
            if (message == 0x16) // WM_ENDSESSION
            {
                if (wParam != 0) Exit?.Invoke();
                return 0;
            }
        }
        // 资源管理器重启会移除托盘图标；系统广播后重新加入，避免隐藏窗口无入口。
        if (_taskbarCreated != 0 && message == _taskbarCreated)
        {
            var icon = IconData();
            if (!Shell_NotifyIconW(0, ref icon)) Log?.Invoke("恢复托盘图标失败，请重新启动 Windows 资源管理器后重试。");
        }
        if (message == 0x113 && wParam == AlertTimerId) { ClearAlert(); return 0; } // WM_TIMER
        if (message == 0x312 && (int)wParam == _hotkeyId) { Shortcut?.Invoke(); return 0; }
        if (message == 0x8001)
        {
            if ((int)lParam == 0x402) Log?.Invoke("Windows 已显示气泡通知"); // NIN_BALLOONSHOW：普通信息与异常共享回调。
            else if ((int)lParam is 0x202 or 0x203) Show?.Invoke();
            else if ((int)lParam == 0x205)
            {
                var menu = CreatePopupMenu();
                try
                {
                    AppendMenuW(menu, 0, 1, "显示窗口"); AppendMenuW(menu, 0, 2, "设置");
                    AppendMenuW(menu, 0, 3, "暂停／启用监控"); AppendMenuW(menu, 0x800, 0, null); AppendMenuW(menu, 0, 4, "退出");
                    GetCursorPos(out var point); SetForegroundWindow(_window);
                    var selected = TrackPopupMenu(menu, 0x180, point.X, point.Y, 0, _window, 0);
                    switch (selected) { case 1: Show?.Invoke(); break; case 2: Settings?.Invoke(); break; case 3: Pause?.Invoke(); break; case 4: Exit?.Invoke(); break; }
                    PostMessageW(_window, 0, 0, 0);
                }
                finally { DestroyMenu(menu); }
            }
            return 0;
        }
        return DefSubclassProc(window, message, wParam, lParam);
    }
    /// <summary>
    /// 仅接收核心的坏包告警，不把普通失败升级为提醒。托盘颜色、任务栏闪烁及解除计时始终保留；
    /// 悬浮球接收通知后不再提交系统气泡。回退系统时仍遵循 Windows 通知设置，不把提交视为显示。
    /// </summary>
    public void NotifyAlert(string path, string message, bool showNotification = true)
    {
        _alertActive = true;
        AlertChanged?.Invoke();
        if (_alertIcon == 0) Log?.Invoke("加载橙色托盘图标失败，请检查程序的 Assets/alert.ico 文件。");
        var data = IconData();
        if (showNotification)
        {
            data.Flags |= 0x10; // NIF_INFO：只有回退系统时才发送气泡。
            data.Title = "NAS 日志包处理异常";
            var text = Path.GetFileName(path) + "\n" + message;
            var length = Math.Min(text.Length, 255);
            if (length > 0 && char.IsHighSurrogate(text[length - 1])) length--;
            data.Info = text[..length];
            data.InfoFlags = 2; // NIIF_WARNING
        }
        if (!Shell_NotifyIconW(1, ref data)) Log?.Invoke("更新异常托盘提醒失败，请检查 Windows 资源管理器。");
        else Log?.Invoke((showNotification ? "已请求系统异常提醒：" : "已交由悬浮球显示异常提醒：") + Path.GetFileName(path));
        // 返回值表示调用前窗口是否处于活动状态，并非成功标志；隐藏窗口不因此显示。
        var flash = new FlashWindowInfo { Size = (uint)Marshal.SizeOf<FlashWindowInfo>(), Window = _window, Flags = 2, Count = 6, Timeout = 600 };
        FlashWindowEx(ref flash);
        if (SetTimer(_window, AlertTimerId, 120000, 0) == 0) Log?.Invoke("设置异常提醒解除计时失败，打开主窗口可清除提醒。");
    }
    /// <summary>入口失败及工单事实使用普通信息气泡，不改变坏包告警状态、不闪任务栏、不激活窗口。</summary>
    public void NotifyInfo(string title, string message)
    {
        var data = IconData();
        data.Flags |= 0x10;
        data.Title = title;
        var length = Math.Min(message.Length, 255);
        if (length > 0 && char.IsHighSurrogate(message[length - 1])) length--;
        data.Info = message[..length]; data.InfoFlags = 1;
        if (!Shell_NotifyIconW(1, ref data)) Log?.Invoke("发送系统提示失败，请检查 Windows 资源管理器及通知设置：" + title);
        else Log?.Invoke("已请求系统提示：" + title);
    }
    /// <summary>主动唤起或计时到期只解除系统提醒，任务内的失败原因和日志继续保留。</summary>
    public void ClearAlert()
    {
        if (!_alertActive) return;
        _alertActive = false;
        AlertChanged?.Invoke();
        KillTimer(_window, AlertTimerId);
        var flash = new FlashWindowInfo { Size = (uint)Marshal.SizeOf<FlashWindowInfo>(), Window = _window };
        FlashWindowEx(ref flash);
        var data = IconData();
        if (!Shell_NotifyIconW(1, ref data)) Log?.Invoke("恢复普通托盘图标失败，请检查 Windows 资源管理器。");
        else Log?.Invoke("异常提醒已解除");
    }
    public void ApplyShortcut(bool enabled, bool ctrl, bool alt, bool shift, bool win, string key)
    {
        if (!enabled) { if (_hotkeyId != 0) UnregisterHotKey(_window, _hotkeyId); _hotkeyId = 0; return; }
        var value = key.Length == 1 ? (uint)char.ToUpperInvariant(key[0]) :
            key.StartsWith('F') && int.TryParse(key[1..], out var number) && number is >= 1 and <= 24 ? (uint)(0x6F + number) : 0;
        var modifiers = (alt ? 1u : 0) | (ctrl ? 2u : 0) | (shift ? 4u : 0) | (win ? 8u : 0);
        if (value == 0 || modifiers == 0) throw new ArgumentException("请选择有效修饰键和按键。");
        if (_hotkeyId != 0 && modifiers == _modifiers && value == _key) return;
        var candidate = _hotkeyId == 81 ? 82 : 81;
        if (!RegisterHotKey(_window, candidate, modifiers | 0x4000, value)) throw new Win32Exception(Marshal.GetLastWin32Error(), "组合已被占用，请换一个组合。");
        if (_hotkeyId != 0) UnregisterHotKey(_window, _hotkeyId);
        _hotkeyId = candidate; _modifiers = modifiers; _key = value;
    }
    // 自启沿用原入口名称；只响应用户操作，启动时不会迁移或改写入口。
    public static void SetStartup(bool enabled)
    {
        var link = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Startup), "ugreen-TGZ-Monitor.lnk");
        StartupEntry.Set(enabled, Environment.ProcessPath!, @"Software\Microsoft\Windows\CurrentVersion\Run", "ugreen-TGZ-Monitor", link);
    }
    /// <summary>使用完整 PIDL 定位单个原包，避免 explorer 命令行的逗号、引号和空格解析差异。</summary>
    internal static void RevealFile(string path)
    {
        if (!Path.IsPathFullyQualified(path)) throw new IOException("日志包路径无效，请重新确认原包位置。");
        nint item = 0;
        try
        {
            Marshal.ThrowExceptionForHR(SHParseDisplayName(path, 0, out item, 0, out _));
            Marshal.ThrowExceptionForHR(SHOpenFolderAndSelectItems(item, 0, 0, 0));
        }
        finally { if (item != 0) Marshal.FreeCoTaskMem(item); }
    }
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] private static extern int SHParseDisplayName(string name, nint bindContext, out nint item, uint attributes, out uint actualAttributes);
    [DllImport("shell32.dll")] private static extern int SHOpenFolderAndSelectItems(nint item, uint count, nint children, uint flags);

    public void Dispose()
    {
        ClearAlert();
        if (_hotkeyId != 0) UnregisterHotKey(_window, _hotkeyId);
        var data = IconData(); Shell_NotifyIconW(2, ref data);
        RemoveWindowSubclass(_window, _callback, 73);
        if (_icon != 0) DestroyIcon(_icon);
        if (_alertIcon != 0) DestroyIcon(_alertIcon);
    }
    [UnmanagedFunctionPointer(CallingConvention.Winapi)] private delegate nint SubclassProc(nint window, uint message, nuint wParam, nint lParam, nuint id, nuint data);
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] private struct NotifyIconData
    {
        public uint Size; public nint Window; public uint Id, Flags, CallbackMessage; public nint Icon;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string? Tip;
        public uint State, StateMask;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string? Info;
        public uint Timeout;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string? Title;
        public uint InfoFlags; public Guid Guid; public nint BalloonIcon;
    }
    [StructLayout(LayoutKind.Sequential)] private struct Point { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] private struct FlashWindowInfo
    {
        public uint Size; public nint Window; public uint Flags, Count, Timeout;
    }
    [DllImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool FlashWindowEx(ref FlashWindowInfo info);
    [DllImport("user32.dll", SetLastError = true)] private static extern nuint SetTimer(nint hwnd, nuint id, uint interval, nint callback);
    [DllImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool KillTimer(nint hwnd, nuint id);
    [DllImport("comctl32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool SetWindowSubclass(nint hwnd, SubclassProc callback, nuint id, nuint data);
    [DllImport("comctl32.dll")] private static extern bool RemoveWindowSubclass(nint hwnd, SubclassProc callback, nuint id);
    [DllImport("comctl32.dll")] private static extern nint DefSubclassProc(nint hwnd, uint message, nuint wParam, nint lParam);
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool Shell_NotifyIconW(uint message, ref NotifyIconData data);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern nint LoadImageW(nint instance, string path, uint type, int width, int height, uint flags);
    [DllImport("user32.dll")] private static extern bool DestroyIcon(nint icon);
    [DllImport("user32.dll", SetLastError = true)] private static extern bool RegisterHotKey(nint hwnd, int id, uint modifiers, uint key);
    [DllImport("user32.dll")] private static extern bool UnregisterHotKey(nint hwnd, int id);
    [DllImport("user32.dll")] internal static extern bool SetForegroundWindow(nint hwnd);
    [DllImport("user32.dll")] private static extern nint CreatePopupMenu();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern bool AppendMenuW(nint menu, uint flags, nuint id, string? text);
    [DllImport("user32.dll")] private static extern bool GetCursorPos(out Point point);
    [DllImport("user32.dll")] private static extern uint TrackPopupMenu(nint menu, uint flags, int x, int y, int reserved, nint hwnd, nint rect);
    [DllImport("user32.dll")] private static extern bool DestroyMenu(nint menu);
    [DllImport("user32.dll")] private static extern bool PostMessageW(nint hwnd, uint message, nuint wParam, nint lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern uint RegisterWindowMessageW(string message);
}
