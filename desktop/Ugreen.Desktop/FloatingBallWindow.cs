using System.ComponentModel;
using System.Drawing;
using System.Runtime.InteropServices;
using Windows.UI.ViewManagement;

namespace Ugreen.Desktop;

/// <summary>
/// 前端 UI 线程持有的异形分层窗口。逐像素透明保留桌面点击，工具窗口不占任务栏，
/// 显示、拖动、状态提示均不激活应用。任务和配置仍归属主窗口及现有 Go 核心。
/// OLE 注册、原生回调、位图和计时器的生命周期随窗口一起释放，不创建后台线程。
/// </summary>
internal sealed partial class FloatingBallWindow : IDisposable
{
    private readonly WindowProc _callback;
    private readonly string _className = "NasDiagFloatingBall_" + Environment.ProcessId;
    private readonly Action<string> _report;
    private readonly FloatingBallDropTarget _dropTarget;
    private readonly UISettings _ui = new();
    private readonly FloatingBallMotion _motion = new();
    private readonly FloatingBallTransformation _transformation = new();
    private ThemeDefinition? _theme;
    private ThemeBallArtwork? _themeArtwork;
    private nint _window, _tooltip, _tipText, _dropPointer;
    private bool _registered, _oleInitialized, _dropRegistered, _visible, _placing, _pressed, _dragged, _hovering, _dropHover, _notice;
    private bool _positionInitialized;
    private uint _dpi = 96;
    private Point _pressPoint, _pressOrigin;
    private FloatingBallPosition? _position;
    private FloatingBallState _state;
    private double? _downloadProgress;
    private string _description = "正在初始化", _noticeText = "";
    private float _pointerX, _pointerY;
    private bool _dropAllowed;
    public bool DropAllowed
    {
        get => _dropAllowed;
        set
        {
            _dropAllowed = value;
            // 核心中断或开始准备更新时立即收起接收舱，不依赖鼠标再移动触发 DragOver。
            if (!value) SetDropHover(false);
        }
    }
    public event Action? Open, Disable, StatusOpening, UpdateRequested, CloudLogsRequested;
    public event Action<FloatingBallPosition>? PositionChanged;
    public event Action<string[]>? Dropped;
    public bool OwnsWindow(nint window) => window != 0 && (window == _window || window == _ticketWindow || window == _statusWindow || window == _tooltip);

    public FloatingBallWindow(Action<string> report, Func<string[], bool> acceptPaths)
    {
        _report = report;
        _callback = ProcessMessage;
        _dropTarget = new FloatingBallDropTarget(paths => DropAllowed && acceptPaths(paths), SetDropHover,
            paths => Dropped?.Invoke(paths), text => { _report(text); ShowNotice(text); }, SetDragPresence);
        try
        {
            FloatingBallArtwork.EnsureAssets();
            var instance = GetModuleHandleW(null);
            var cls = new WindowClass { Size = (uint)Marshal.SizeOf<WindowClass>(), Proc = Marshal.GetFunctionPointerForDelegate(_callback),
                Instance = instance, Cursor = LoadCursorW(0, 32649), ClassName = _className };
            if (RegisterClassExW(ref cls) == 0) throw Error("无法注册悬浮球窗口");
            _registered = true;
            // WS_EX_LAYERED | TOOLWINDOW | NOACTIVATE | TOPMOST；不使用整窗鼠标穿透样式。
            _window = CreateWindowExW(0x08080088, _className, "NAS诊断助手 · 悬浮球", 0x80000000,
                0, 0, 64, 64, 0, 0, instance, 0);
            if (_window == 0) throw Error("无法创建悬浮球窗口");
            _dpi = GetDpiForWindow(_window);
            CreateTooltip(instance);
            CreateStatusWindow(instance);
            // 只有 CoInitialize 不足以注册 OLE 拖放；成对持有 OleInitialize 的引用。
            Marshal.ThrowExceptionForHR(OleInitialize(0));
            _oleInitialized = true;
            _dropPointer = Marshal.GetComInterfaceForObject(_dropTarget, typeof(IFloatingBallDropTarget));
            Marshal.ThrowExceptionForHR(RegisterDragDrop(_window, _dropPointer));
            _dropRegistered = true;
        }
        catch { Dispose(); throw; }
    }

    public void SetPosition(FloatingBallPosition? position)
    {
        if (_positionInitialized && position == _position) return;
        _position = position;
        _positionInitialized = true;
        RestorePosition();
    }
    public void SetTheme(ThemeDefinition? theme)
    {
        if (ReferenceEquals(_theme, theme)) return;
        ThemeBallArtwork? artwork = null;
        try { if (theme?.Manifest.FloatingBall != null) artwork = new ThemeBallArtwork(theme); }
        catch (Exception ex) { _report($"主题悬浮球无法读取，已使用内置形象：{ex.Message}"); }
        _theme = theme;
        var previous = _themeArtwork;
        _themeArtwork = _transformation.Assets = artwork;
        _transformation.Snap(FloatingBallTransformation.FormFor(_state, _dropHover));
        previous?.Dispose();
        if (_visible) Render();
        UpdateAnimation();
    }
    public void SetVisible(bool visible)
    {
        if (_window == 0 || _visible == visible) return;
        _visible = visible;
        if (visible)
        {
            _transformation.Snap(FloatingBallTransformation.FormFor(_state));
            RestorePosition(); Render();
            ShowWindow(_window, 4); // SW_SHOWNOACTIVATE
            SetWindowPos(_window, -1, 0, 0, 0, 0, 0x13);
        }
        else
        {
            CloseTicketRoster();
            if (_pressed) { _pressed = false; ReleaseCapture(); }
            _hovering = _dropHover = _dropInside = _notice = false;
            _motion.Step(Environment.TickCount64, _state, false, false, false, false, 0, 0);
            _transformation.Snap(FloatingBallTransformation.FormFor(_state));
            KillTimer(_window, 2); HideTooltip(); HideStatus(); ShowWindow(_window, 0);
        }
        UpdateAnimation();
        PaintTicketBadge();
        if (visible) ResumeStatus();
    }
    public void SetState(FloatingBallState state, string description, string statusText, string ticketText, bool hasWork, bool autoReport, bool darkTheme, double? downloadProgress = null)
    {
        var changed = state != _state;
        var progressChanged = downloadProgress != _downloadProgress;
        _downloadProgress = downloadProgress;
        _hasWork = hasWork;
        _autoReport = autoReport;
        _state = state; _description = description;
        CancelObsoleteTicketNotice();
        UpdateCaption();
        if (_visible && (changed || progressChanged)) Render();
        if (changed) _statusDirty = true;
        SetStatus(statusText, ticketText, darkTheme);
        if (changed && _statusDirty && _statusOpacity > 0) PaintStatus();
        if (changed) UpdateAnimation();
        PaintTicketBadge();
        ResumeStatus();
    }
    /// <summary>可见的悬浮球接收六秒通知；交互期间暂存，返回值用于决定是否回退系统通知。</summary>
    public bool ShowNotice(string text)
    {
        if (_window == 0 || !_visible) return false;
        _ticketNotice = false;
        _noticeText = text;
        _notice = true;
        PaintTicketBadge();
        _statusDirty = true;
        if (_statusOpacity > 0) PaintStatus();
        UpdateOperationTooltip(); ResumeStatus();
        SetTimer(_window, 2, 6000, 0);
        return true;
    }
    private void SetDropHover(bool value)
    {
        if (_dropHover == value) return;
        _dropHover = value;
        UpdateCaption();
        if (_visible) Render();
        UpdateOperationTooltip();
        UpdateAnimation();
    }
    private void UpdateCaption() => SetWindowTextW(_window, "NAS诊断助手 · 悬浮球 — " +
        (_dropHover ? "接收日志包 · 松开加入分析" + (_state == FloatingBallState.Warning ? " · 存在告警" : "") : _description));

    private nint ProcessMessage(nint window, uint message, nuint wParam, nint lParam)
    {
        try
        {
            if (window == _ticketWindow) return ProcessTicketMessage(window, message, wParam, lParam);
            if (window == _statusWindow)
                return message == 0x84 ? -1 : message == 0x21 ? 3 : DefWindowProcW(window, message, wParam, lParam);
            switch (message)
            {
                case 0x21: return 3; // WM_MOUSEACTIVATE: MA_NOACTIVATE
                case 0x201: // WM_LBUTTONDOWN
                    GetCursorPos(out _pressPoint); GetWindowRect(window, out var start);
                    _pressOrigin = new Point(start.Left, start.Top); _pressed = true; _dragged = false;
                    HideTooltip(); HideStatus(); SetCapture(window); Render(); UpdateAnimation(); return 0;
                case 0x200: // WM_MOUSEMOVE
                    if (_pressed)
                    {
                        GetCursorPos(out var cursor);
                        var dx = cursor.X - _pressPoint.X; var dy = cursor.Y - _pressPoint.Y;
                        _dragged |= Math.Abs(dx) >= GetSystemMetricsForDpi(68, _dpi) || Math.Abs(dy) >= GetSystemMetricsForDpi(69, _dpi);
                        if (_dragged) MoveWithinWorkArea(_pressOrigin.X + dx, _pressOrigin.Y + dy, MonitorFromPoint(cursor, 2));
                    }
                    else
                    {
                        GetCursorPos(out var cursor); GetWindowRect(window, out var rect);
                        var x = (cursor.X - rect.Left) * 2f / PixelSize - 1;
                        var y = (cursor.Y - rect.Top) * 2f / PixelSize - 1;
                        var changed = !_hovering || x != _pointerX || y != _pointerY;
                        _pointerX = x; _pointerY = y;
                        if (!_hovering)
                        {
                            _hovering = true;
                            var track = new MouseTracking { Size = (uint)Marshal.SizeOf<MouseTracking>(), Flags = 2, Window = window };
                            TrackMouseEvent(ref track);
                            ScheduleStatus();
                        }
                        // 分层窗口重绘也可能触发鼠标命中复查；静止指针不重复绘制，避免消息循环。
                        if (changed) { Render(); UpdateAnimation(); }
                    }
                    return 0;
                case 0x202: // WM_LBUTTONUP
                    if (!_pressed) return 0;
                    _pressed = false; ReleaseCapture();
                    PaintTicketBadge();
                    if (_dragged)
                    {
                        GetWindowRect(window, out var final);
                        var monitor = MonitorInfoFor(MonitorFromWindow(window, 2));
                        _position = FloatingBallPosition.Capture(monitor.Device, monitor.Work.Rectangle, final.Rectangle);
                        PositionChanged?.Invoke(_position);
                        Render(); UpdateAnimation();
                        ResumeStatus();
                    }
                    else if (_state == FloatingBallState.UpdateReady) UpdateRequested?.Invoke();
                    else Open?.Invoke();
                    return 0;
                case 0x215: // WM_CAPTURECHANGED: 外部取消拖动时恢复已保存位置。
                    if (_pressed) { _pressed = false; RestorePosition(); Render(); UpdateAnimation(); ResumeStatus(); }
                    return 0;
                case 0x2A3:
                    _hovering = false; ResumeStatus(); if (!_notice) HideTooltip();
                    Render(); UpdateAnimation(); return 0;
                case 0x205: ShowMenu(); return 0;
                case 0x113:
                    if (wParam == 1) { Render(); UpdateAnimation(); }
                    if (wParam == 2)
                    {
                        KillTimer(window, 2); _notice = false; _statusDirty = true;
                        PaintTicketBadge();
                        if (_statusOpacity > 0) PaintStatus();
                        UpdateOperationTooltip(); ResumeStatus();
                    }
                    if (wParam is 3 or 4) StatusTimer(wParam);
                    if (wParam == 5 && _ticketFading) PaintTicketBadge();
                    return 0;
                case 0x2E0: // WM_DPICHANGED: 原生建议位置只使用一次，按新 DPI 重绘。
                    _dpi = (uint)(wParam & 0xFFFF);
                    if (!_placing)
                    {
                        var suggested = Marshal.PtrToStructure<NativeRect>(lParam);
                        MoveWithinWorkArea(suggested.Left, suggested.Top, MonitorFromWindow(window, 2));
                    }
                    RefreshStatusAppearance();
                    return 0;
                case 0x7E: // WM_DISPLAYCHANGE
                case 0x1A: // WM_SETTINGCHANGE: 工作区和系统动画设置。
                    if (!_placing && !_pressed) { RestorePosition(); if (_visible) Render(); UpdateAnimation(); }
                    RefreshStatusAppearance();
                    return 0;
                case 0x10: Disable?.Invoke(); return 0;
            }
        }
        catch (Exception ex)
        {
            // 不允许异常跨过原生窗口过程；停止动画并保留托盘、主窗口入口。
            KillTimer(window, 1);
            HideStatus();
            _report("悬浮球操作失败：" + ex.Message);
            ShowNotice("悬浮球操作失败，请从托盘打开主窗口查看日志。");
        }
        return DefWindowProcW(window, message, wParam, lParam);
    }

    private void RestorePosition()
    {
        if (_window == 0) return;
        var primary = MonitorFromPoint(new Point(0, 0), 1);
        var selected = primary;
        var saved = _position;
        if (saved != null)
        {
            var found = false;
            MonitorEnum callback = (nint monitor, nint dc, ref NativeRect rect, nint data) =>
            {
                if (string.Equals(MonitorInfoFor(monitor).Device, saved.Monitor, StringComparison.OrdinalIgnoreCase))
                { selected = monitor; found = true; }
                return true;
            };
            EnumDisplayMonitors(0, 0, callback, 0);
            if (!found) saved = null;
        }
        var info = MonitorInfoFor(selected);
        _placing = true;
        try
        {
            // 先进入目标显示器再读取窗口真实 DPI，避免把主屏比例套用到其它屏幕。
            SetWindowPos(_window, 0, info.Work.Left, info.Work.Top, 0, 0, 0x15);
            _dpi = GetDpiForWindow(_window);
            var point = FloatingBallPosition.Restore(info.Work.Rectangle, PixelSize, (int)Math.Round(16 * _dpi / 96.0), saved);
            SetWindowPos(_window, 0, point.X, point.Y, PixelSize, PixelSize, 0x14);
        }
        finally { _placing = false; }
    }
    private int PixelSize => (int)Math.Round(FloatingBallArtwork.LogicalSize * _dpi / 96.0);
    private void MoveWithinWorkArea(int x, int y, nint monitor)
    {
        var work = MonitorInfoFor(monitor).Work.Rectangle;
        GetWindowRect(_window, out var current);
        if (current.Left == x && current.Top == y && current.Right - current.Left == PixelSize) return;
        _placing = true;
        try
        {
            SetWindowPos(_window, 0, x, y, 0, 0, 0x15);
            _dpi = GetDpiForWindow(_window);
            SetWindowPos(_window, 0, Math.Clamp(x, work.Left, Math.Max(work.Left, work.Right - PixelSize)),
                Math.Clamp(y, work.Top, Math.Max(work.Top, work.Bottom - PixelSize)), PixelSize, PixelSize, 0x14);
            Render();
        }
        finally { _placing = false; }
    }
    private void Render()
    {
        var now = Environment.TickCount64;
        var animate = _ui.AnimationsEnabled;
        _transformation.Step(FloatingBallTransformation.FormFor(_state, _dropHover), now, animate, _pressed);
        var pose = _motion.Step(now, _state, animate,
            _hovering, _pressed, _dropHover, _pointerX, _pointerY);
        using var bitmap = FloatingBallArtwork.Render(PixelSize, _dropHover ? FloatingBallState.Drop : _state,
            pose.Cycle, pose, _transformation.Image, _transformation.Animating, _state == FloatingBallState.Warning, _themeArtwork, _downloadProgress);
        GetWindowRect(_window, out var rect);
        DrawLayeredBitmap(_window, bitmap, new Point(rect.Left, rect.Top), 255);
        PaintTicketBadge();
    }
    private static void DrawLayeredBitmap(nint window, Bitmap bitmap, Point destination, byte opacity)
    {
        var dc = CreateCompatibleDC(0);
        if (dc == 0) throw Error("无法创建悬浮球绘图环境");
        nint handle = 0, previous = 0;
        try
        {
            handle = bitmap.GetHbitmap(Color.FromArgb(0)); previous = SelectObject(dc, handle);
            var source = Point.Empty;
            var size = new Size(bitmap.Width, bitmap.Height);
            var blend = new Blend { Alpha = opacity, Format = 1 };
            if (!UpdateLayeredWindow(window, 0, ref destination, ref size, dc, ref source, 0, ref blend, 2))
                throw Error("无法绘制透明悬浮球");
        }
        finally
        {
            if (previous != 0) SelectObject(dc, previous);
            if (handle != 0) DeleteObject(handle);
            DeleteDC(dc);
        }
    }
    private void UpdateAnimation()
    {
        if (_window == 0) return;
        if (_visible && !_pressed && (_transformation.Animating || _motion.FrameDelay > 0))
            SetTimer(_window, 1, _transformation.Animating ? 33u : _motion.FrameDelay, 0);
        else KillTimer(_window, 1);
    }

    private void CreateTooltip(nint instance)
    {
        _tooltip = CreateWindowExW(0x08000088, "tooltips_class32", "", 0x80000003, 0, 0, 0, 0, _window, 0, instance, 0);
        if (_tooltip == 0) throw Error("无法创建悬浮球提示");
        var tool = Tool();
        SendToolMessage(_tooltip, 0x432, 0, ref tool); // TTM_ADDTOOLW
        SendMessageW(_tooltip, 0x418, 0, 320); // TTM_SETMAXTIPWIDTH
    }
    private ToolInfo Tool() => new() { Size = (uint)Marshal.SizeOf<ToolInfo>(), Flags = 0xA0, Window = _window, Id = 1, Text = _tipText };
    private void ShowTooltip(string text)
    {
        if (!_visible || _tooltip == 0) return;
        var previous = _tipText;
        _tipText = Marshal.StringToHGlobalUni(text);
        var tool = Tool();
        SendToolMessage(_tooltip, 0x439, 0, ref tool); // TTM_UPDATETIPTEXTW
        if (previous != 0) Marshal.FreeHGlobal(previous);
        GetWindowRect(_window, out var rect);
        var work = MonitorInfoFor(MonitorFromWindow(_window, 2)).Work.Rectangle;
        var tipWidth = (int)(320 * _dpi / 96.0);
        var x = rect.Left > work.Left + tipWidth ? rect.Left - tipWidth : rect.Right + 8;
        x = Math.Clamp(x, work.Left, Math.Max(work.Left, work.Right - tipWidth));
        SendMessageW(_tooltip, 0x412, 0, (nint)((x & 0xFFFF) | ((rect.Top & 0xFFFF) << 16)));
        SendToolMessage(_tooltip, 0x411, 1, ref tool); // TTM_TRACKACTIVATE
    }
    private void HideTooltip()
    {
        if (_tooltip == 0) return;
        var tool = Tool(); SendToolMessage(_tooltip, 0x411, 0, ref tool);
    }
    private void UpdateOperationTooltip()
    {
        if (!_visible || _pressed || _menuOpen) HideTooltip();
        else if (_dropHover) ShowTooltip("松开加入分析");
        else HideTooltip();
    }
    private void ShowMenu()
    {
        // TrackPopupMenu 会继续分发窗口消息；重复右键不能嵌套菜单并提前解除气泡抑制。
        if (_menuOpen) return;
        _menuOpen = true; PaintTicketBadge(); HideTooltip(); HideStatus();
        var menu = CreatePopupMenu();
        var foreground = GetForegroundWindow();
        try
        {
            AppendMenuW(menu, 0, 1, "打开主窗口");
            AppendMenuW(menu, 0, 3, "云端日志");
            AppendMenuW(menu, 0, 2, "关闭悬浮球");
            GetCursorPos(out var point);
            SetForegroundWindow(_window); // 仅主动打开菜单时临时前置，保证点击外部可关闭菜单。
            var selected = TrackPopupMenu(menu, 0x180, point.X, point.Y, 0, _window, 0);
            if (selected == 1) Open?.Invoke();
            else if (selected == 3) CloudLogsRequested?.Invoke();
            else
            {
                if (selected == 2) Disable?.Invoke();
                if (foreground != 0 && GetForegroundWindow() == _window) SetForegroundWindow(foreground);
            }
            PostMessageW(_window, 0, 0, 0);
        }
        finally { DestroyMenu(menu); _menuOpen = false; PaintTicketBadge(); UpdateOperationTooltip(); ResumeStatus(); }
    }
    private static MonitorInfo MonitorInfoFor(nint monitor)
    {
        var info = new MonitorInfo { Size = (uint)Marshal.SizeOf<MonitorInfo>(), Device = "" };
        if (!GetMonitorInfoW(monitor, ref info)) throw Error("无法读取悬浮球所在显示器");
        return info;
    }
    private static Win32Exception Error(string text) => new(Marshal.GetLastWin32Error(), text);
    public void Dispose()
    {
        DisposeTicketBadge();
        DisposeStatus();
        if (_window != 0)
        {
            KillTimer(_window, 1); KillTimer(_window, 2);
            if (_dropRegistered) { RevokeDragDrop(_window); _dropRegistered = false; }
            if (_tooltip != 0) { DestroyWindow(_tooltip); _tooltip = 0; }
            DestroyWindow(_window); _window = 0;
        }
        if (_dropPointer != 0) { Marshal.Release(_dropPointer); _dropPointer = 0; }
        if (_tipText != 0) { Marshal.FreeHGlobal(_tipText); _tipText = 0; }
        if (_registered) { UnregisterClassW(_className, GetModuleHandleW(null)); _registered = false; }
        if (_oleInitialized) { OleUninitialize(); _oleInitialized = false; }
        _transformation.Dispose();
        _themeArtwork?.Dispose(); _themeArtwork = null;
        GC.KeepAlive(_callback); GC.KeepAlive(_dropTarget);
    }

    [UnmanagedFunctionPointer(CallingConvention.Winapi)] private delegate nint WindowProc(nint window, uint message, nuint wParam, nint lParam);
    private delegate bool MonitorEnum(nint monitor, nint dc, ref NativeRect rect, nint data);
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] private struct WindowClass
    { public uint Size, Style; public nint Proc; public int ClassExtra, WindowExtra; public nint Instance, Icon, Cursor, Background, Menu; public string ClassName; public nint SmallIcon; }
    [StructLayout(LayoutKind.Sequential)] private struct NativeRect
    { public int Left, Top, Right, Bottom; public readonly Rectangle Rectangle => Rectangle.FromLTRB(Left, Top, Right, Bottom); }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] private struct MonitorInfo
    { public uint Size; public NativeRect Monitor, Work; public uint Flags; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string Device; }
    [StructLayout(LayoutKind.Sequential)] private struct MouseTracking { public uint Size, Flags; public nint Window; public uint HoverTime; }
    [StructLayout(LayoutKind.Sequential, Pack = 1)] private struct Blend { public byte Operation, Flags, Alpha, Format; }
    [StructLayout(LayoutKind.Sequential)] private struct ToolInfo
    { public uint Size, Flags; public nint Window; public nuint Id; public NativeRect Rect; public nint Instance, Text, Param, Reserved; }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] private static extern nint GetModuleHandleW(string? module);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern ushort RegisterClassExW(ref WindowClass cls);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern bool UnregisterClassW(string cls, nint instance);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern nint CreateWindowExW(uint exStyle, string cls, string title, uint style, int x, int y, int width, int height, nint parent, nint menu, nint instance, nint parameter);
    [DllImport("user32.dll")] private static extern nint LoadCursorW(nint instance, nint name);
    [DllImport("user32.dll")] private static extern nint DefWindowProcW(nint window, uint message, nuint wParam, nint lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern bool SetWindowTextW(nint window, string text);
    [DllImport("user32.dll")] private static extern bool DestroyWindow(nint window);
    [DllImport("user32.dll")] private static extern bool ShowWindow(nint window, int command);
    [DllImport("user32.dll")] private static extern bool SetWindowPos(nint window, nint after, int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll")] private static extern bool GetWindowRect(nint window, out NativeRect rect);
    [DllImport("user32.dll")] private static extern bool GetCursorPos(out Point point);
    [DllImport("user32.dll")] private static extern nint SetCapture(nint window);
    [DllImport("user32.dll")] private static extern bool ReleaseCapture();
    [DllImport("user32.dll")] private static extern bool TrackMouseEvent(ref MouseTracking track);
    [DllImport("user32.dll")] private static extern uint GetDpiForWindow(nint window);
    [DllImport("user32.dll")] private static extern int GetSystemMetricsForDpi(int index, uint dpi);
    [DllImport("user32.dll")] private static extern nuint SetTimer(nint window, nuint id, uint interval, nint callback);
    [DllImport("user32.dll")] private static extern bool KillTimer(nint window, nuint id);
    [DllImport("user32.dll")] private static extern nint MonitorFromWindow(nint window, uint flags);
    [DllImport("user32.dll")] private static extern nint MonitorFromPoint(Point point, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern bool GetMonitorInfoW(nint monitor, ref MonitorInfo info);
    [DllImport("user32.dll")] private static extern bool EnumDisplayMonitors(nint dc, nint clip, MonitorEnum callback, nint data);
    [DllImport("user32.dll", EntryPoint = "SendMessageW")] private static extern nint SendToolMessage(nint window, uint message, nuint wParam, ref ToolInfo info);
    [DllImport("user32.dll")] private static extern nint SendMessageW(nint window, uint message, nuint wParam, nint lParam);
    [DllImport("user32.dll")] private static extern nint GetForegroundWindow();
    [DllImport("user32.dll")] private static extern bool SetForegroundWindow(nint window);
    [DllImport("user32.dll")] private static extern nint CreatePopupMenu();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern bool AppendMenuW(nint menu, uint flags, nuint id, string text);
    [DllImport("user32.dll")] private static extern uint TrackPopupMenu(nint menu, uint flags, int x, int y, int reserved, nint window, nint rect);
    [DllImport("user32.dll")] private static extern bool DestroyMenu(nint menu);
    [DllImport("user32.dll")] private static extern bool PostMessageW(nint window, uint message, nuint wParam, nint lParam);
    [DllImport("user32.dll", SetLastError = true)] private static extern bool UpdateLayeredWindow(nint window, nint destinationDC, ref Point destination, ref Size size, nint sourceDC, ref Point source, uint key, ref Blend blend, uint flags);
    [DllImport("gdi32.dll", SetLastError = true)] private static extern nint CreateCompatibleDC(nint dc);
    [DllImport("gdi32.dll")] private static extern nint SelectObject(nint dc, nint obj);
    [DllImport("gdi32.dll")] private static extern bool DeleteObject(nint obj);
    [DllImport("gdi32.dll")] private static extern bool DeleteDC(nint dc);
    [DllImport("ole32.dll")] private static extern int OleInitialize(nint reserved);
    [DllImport("ole32.dll")] private static extern void OleUninitialize();
    [DllImport("ole32.dll")] private static extern int RegisterDragDrop(nint window, nint target);
    [DllImport("ole32.dll")] private static extern int RevokeDragDrop(nint window);
}
