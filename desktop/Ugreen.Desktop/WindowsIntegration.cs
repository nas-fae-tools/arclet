using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;

namespace Ugreen.Desktop;

/// <summary>
/// 托盘及全局快捷键归属前端窗口，原生窗口子类转发事件到 UI 线程。
/// 快捷键先注册候选，成功后再释放旧组合；注册冲突不会破坏当前可用组合。
/// </summary>
internal sealed class WindowsIntegration : IDisposable
{
    private readonly nint _window, _icon;
    private readonly SubclassProc _callback;
    private int _hotkeyId;
    private uint _modifiers, _key;
    private readonly uint _taskbarCreated = RegisterWindowMessageW("TaskbarCreated");
    public event Action? Show, Settings, Pause, Exit, Shortcut;
    public WindowsIntegration(nint window)
    {
        _window = window; _callback = WindowProc;
        if (!SetWindowSubclass(window, _callback, 73, 0)) throw new Win32Exception(Marshal.GetLastWin32Error(), "无法注册窗口消息处理。");
        _icon = LoadImageW(0, Path.Combine(AppContext.BaseDirectory, "Assets", "normal.ico"), 1, 0, 0, 0x50);
        var data = IconData();
        if (!Shell_NotifyIconW(0, ref data)) { Dispose(); throw new IOException("无法创建托盘图标，请重新启动 Windows 资源管理器后重试。"); }
    }
    private NotifyIconData IconData() => new()
    {
        Size = (uint)Marshal.SizeOf<NotifyIconData>(), Window = _window, Id = 1, Flags = 7,
        CallbackMessage = 0x8001, Icon = _icon, Tip = "NAS诊断助手"
    };
    private nint WindowProc(nint window, uint message, nuint wParam, nint lParam, nuint id, nuint data)
    {
        // 资源管理器重启会移除托盘图标；系统广播后重新加入，避免隐藏窗口无入口。
        if (_taskbarCreated != 0 && message == _taskbarCreated) { var icon = IconData(); Shell_NotifyIconW(0, ref icon); }
        if (message == 0x312 && (int)wParam == _hotkeyId) { Shortcut?.Invoke(); return 0; }
        if (message == 0x8001)
        {
            if ((int)lParam is 0x202 or 0x203) Show?.Invoke();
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
    public void Dispose()
    {
        if (_hotkeyId != 0) UnregisterHotKey(_window, _hotkeyId);
        var data = IconData(); Shell_NotifyIconW(2, ref data);
        RemoveWindowSubclass(_window, _callback, 73);
        if (_icon != 0) DestroyIcon(_icon);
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
