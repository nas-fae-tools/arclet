using System.Drawing;
using System.Runtime.InteropServices;

namespace Ugreen.Desktop;

/// <summary>
/// 状态气泡与球体共用 UI 线程和绘图管线，独立的只读 HWND 完全鼠标穿透，不覆盖拖放目标。
/// 只有球体本身触发展开；当前状态更新直接重画，拖入、拖动和菜单结束后复核实际命中。
/// </summary>
internal sealed partial class FloatingBallWindow
{
    private readonly string _statusClassName = "NasDiagStatusBubble_" + Environment.ProcessId;
    private nint _statusWindow;
    private bool _statusRegistered, _statusDirty = true, _darkTheme, _dropInside, _menuOpen;
    private string _statusText = "服务初始化中";
    private readonly FloatingBallStatusInteraction _statusInteraction = new();
    private Bitmap? _statusImage;
    private FloatingBallStatusLayout _statusLayout;
    private Rectangle _statusTicketBounds;
    private float _statusOpacity, _statusFrom, _statusTarget;
    private long _statusFadeStart;
    public bool StatusVisible => _statusTarget > 0 && _statusWindow != 0;
    private bool CanShowStatus => _visible && !_pressed && !_dropInside && !_menuOpen;
    private bool AnimateStatus => _ui.AnimationsEnabled;

    private void CreateStatusWindow(nint instance)
    {
        var cls = new WindowClass { Size = (uint)Marshal.SizeOf<WindowClass>(), Proc = Marshal.GetFunctionPointerForDelegate(_callback),
            Instance = instance, ClassName = _statusClassName };
        if (RegisterClassExW(ref cls) == 0) throw Error("无法注册悬浮球状态气泡");
        _statusRegistered = true;
        // WS_EX_LAYERED | TRANSPARENT | TOOLWINDOW | NOACTIVATE | TOPMOST；鼠标和拖放继续命中下层窗口。
        _statusWindow = CreateWindowExW(0x080800A8, _statusClassName, "NAS诊断助手 · 状态汇报", 0x80000000,
            0, 0, 1, 1, _window, 0, instance, 0);
        if (_statusWindow == 0) throw Error("无法创建悬浮球状态气泡");
    }

    private void SetStatus(string text, bool dark)
    {
        if (_statusText == text && _darkTheme == dark) return;
        _statusText = text; _darkTheme = dark; _statusDirty = true;
        // 仅重画内容，不重置悬停延迟或入场进度；一秒耗时刷新不会让气泡反复闪现。
        if (_statusOpacity > 0) PaintStatus();
    }

    private void ShowStatus()
    {
        if (!CanShowStatus || _statusWindow == 0) return;
        if (_statusTarget > 0) { if (_statusDirty) PaintStatus(); return; }
        // 先标记展开目标再取得当前耗时：回调会更新任务资格，不能递归展开或先画出旧秒数。
        _statusTarget = 1;
        StatusOpening?.Invoke();
        if (!CanShowStatus || !_statusInteraction.Showing) { HideStatus(); return; }
        _statusDirty = true;
        FadeStatus(1);
    }

    private void HideStatus(bool immediate = true)
    {
        _statusInteraction.Reset(); KillTimer(_window, 3);
        if (immediate || !AnimateStatus)
        {
            KillTimer(_window, 4); _statusOpacity = _statusTarget = 0;
            if (_statusWindow != 0) ShowWindow(_statusWindow, 0);
        }
        else if (_statusTarget > 0) FadeStatus(0);
    }

    private void FadeStatus(float target)
    {
        _statusFrom = _statusOpacity; _statusTarget = target; _statusFadeStart = Environment.TickCount64;
        if (!AnimateStatus)
        {
            _statusOpacity = target; PaintStatus(); KillTimer(_window, 4);
        }
        else if (_statusOpacity != target) SetTimer(_window, 4, 33, 0);
    }

    private void StatusTimer(nuint id)
    {
        if (id == 3)
        {
            KillTimer(_window, 3);
            if (_statusInteraction.Pending) ResumeStatus();
        }
        else if (id == 4)
        {
            var progress = AnimateStatus ? Math.Clamp((Environment.TickCount64 - _statusFadeStart) / 100f, 0, 1) : 1;
            _statusOpacity = _statusFrom + (_statusTarget - _statusFrom) * progress;
            PaintStatus();
            if (progress >= 1) KillTimer(_window, 4);
        }
    }

    private void PaintStatus()
    {
        if (_statusWindow == 0) return;
        // 原生菜单仍会分发任务及计时消息，重画前复核交互状态，避免旧消息重新显示气泡。
        if (!CanShowStatus) { HideStatus(); return; }
        if (_statusOpacity <= 0) { ShowWindow(_statusWindow, 0); return; }
        if (_statusDirty || _statusImage == null)
        {
            GetWindowRect(_window, out var ball);
            var text = _statusText;
            var layout = FloatingBallStatus.Layout(text, ball.Rectangle, MonitorInfoFor(MonitorFromWindow(_window, 2)).Work.Rectangle, _dpi, _statusTicketBounds);
            if (layout.Bounds.IsEmpty) { HideStatus(); return; }
            var image = FloatingBallStatus.Render(text, layout, _dpi, _darkTheme, _state == FloatingBallState.Warning);
            _statusImage?.Dispose(); _statusImage = image; _statusLayout = layout; _statusDirty = false;
            // 保留完整文件名与状态供系统辅助功能读取，视觉省略只影响位图。
            SetWindowTextW(_statusWindow, "NAS诊断助手 · 状态汇报 — " + text);
        }
        DrawLayeredBitmap(_statusWindow, _statusImage, _statusLayout.Bounds.Location, (byte)Math.Round(_statusOpacity * 255));
        ShowWindow(_statusWindow, 4);
    }

    private void SetDragPresence(bool inside)
    {
        _dropInside = inside;
        PaintTicketBadge();
        if (inside) HideStatus();
        else ResumeStatus();
    }

    private void ResumeStatus()
    {
        if (!CanShowStatus || _statusWindow == 0) return;
        var overBall = GetCursorPos(out var point) && WindowFromPoint(point) == _window;
        if (overBall)
        {
            var track = new MouseTracking { Size = (uint)Marshal.SizeOf<MouseTracking>(), Flags = 2, Window = _window };
            TrackMouseEvent(ref track);
        }
        var now = Environment.TickCount64;
        _statusInteraction.Update(overBall, _statusOpacity > 0, now);
        if (_statusInteraction.Pending) SetTimer(_window, 3, _statusInteraction.RemainingDelay(now), 0);
        else KillTimer(_window, 3);
        if (!_statusInteraction.Showing)
        {
            if (!_statusInteraction.Pending) HideStatus(false);
            return;
        }
        _hovering = true;
        ShowStatus();
    }

    private void SetStatusTicketBounds(Rectangle bounds)
    {
        if (_statusTicketBounds == bounds) return;
        _statusTicketBounds = bounds;
        _statusDirty = true;
        if (_statusOpacity > 0) PaintStatus();
    }

    private void RefreshStatusAppearance()
    {
        _statusDirty = true;
        if (!AnimateStatus) { KillTimer(_window, 4); _statusOpacity = _statusTarget; }
        PaintStatus();
    }

    private void DisposeStatus()
    {
        if (_window != 0) { KillTimer(_window, 3); KillTimer(_window, 4); }
        if (_statusWindow != 0) { DestroyWindow(_statusWindow); _statusWindow = 0; }
        if (_statusRegistered) { UnregisterClassW(_statusClassName, GetModuleHandleW(null)); _statusRegistered = false; }
        _statusImage?.Dispose(); _statusImage = null;
    }

    [DllImport("user32.dll")] private static extern nint WindowFromPoint(Point point);
}
