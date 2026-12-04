using System.Drawing;
using System.Runtime.InteropServices;

namespace Ugreen.Desktop;

/// <summary>
/// 状态气泡与球体共用 UI 线程和绘图管线，独立的只读 HWND 完全鼠标穿透，不覆盖拖放目标。
/// 机器人汇报业务，标记与名单汇报工单；仅后台有任务时自动常驻，真实任务资格始终保留。
/// 通知复用同一个气泡，暂时覆盖工作状态；拖入（包括无效内容）、拖动和菜单期间一起收起。
/// 通知结束后按任务或真实鼠标命中恢复，不重复发送系统通知或重播内容更新动画。
/// </summary>
internal sealed partial class FloatingBallWindow
{
    private readonly string _statusClassName = "NasDiagStatusBubble_" + Environment.ProcessId;
    private nint _statusWindow;
    private bool _statusRegistered, _statusDirty = true, _darkTheme, _dropInside, _menuOpen, _hasWork, _autoReport;
    private string _statusText = "服务初始化中", _ticketStatusText = "";
    private readonly FloatingBallStatusInteraction _statusInteraction = new();
    private FloatingBallStatusSource _statusContentSource;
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

    private void SetStatus(string text, string ticketText, bool dark)
    {
        if (_statusText == text && _ticketStatusText == ticketText && _darkTheme == dark) return;
        _statusText = text; _ticketStatusText = ticketText; _darkTheme = dark; _statusDirty = true;
        // 仅重画内容，不重置悬停延迟或入场进度；一秒耗时刷新不会让气泡反复闪现。
        if (_statusOpacity > 0) PaintStatus();
    }

    private nint StatusHoverWindow()
    {
        if (!GetCursorPos(out var point)) return 0;
        var hit = WindowFromPoint(point);
        return hit == _window || hit == _ticketWindow && _ticketStatusText.Length > 0 && !TicketObscured ? hit : 0;
    }
    private void ScheduleStatus() => ResumeStatus();

    private void ShowStatus()
    {
        if (!CanShowStatus || _statusWindow == 0) return;
        if (_statusTarget > 0) { if (_statusDirty) PaintStatus(); return; }
        // 先标记展开目标再取得当前耗时：回调会更新任务资格，不能递归展开或先画出旧秒数。
        _statusTarget = 1;
        StatusOpening?.Invoke();
        if (!CanShowStatus || !_notice && _statusInteraction.Source == FloatingBallStatusSource.None) { HideStatus(); return; }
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
        else FadeStatus(0);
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
            var text = _notice ? _noticeText : _statusContentSource == FloatingBallStatusSource.Ticket && _ticketStatusText.Length > 0 ? _ticketStatusText : _statusText;
            var layout = FloatingBallStatus.Layout(text, ball.Rectangle, MonitorInfoFor(MonitorFromWindow(_window, 2)).Work.Rectangle, _dpi, _statusTicketBounds);
            if (layout.Bounds.IsEmpty) { HideStatus(); return; }
            var image = FloatingBallStatus.Render(text, layout, _dpi, _darkTheme, _state == FloatingBallState.Warning);
            _statusImage?.Dispose(); _statusImage = image; _statusLayout = layout; _statusDirty = false;
            // 保留完整文件名与状态供系统辅助功能读取，视觉省略只影响位图。
            SetWindowTextW(_statusWindow, (_notice ? "NAS诊断助手 · 通知 — " : "NAS诊断助手 · 状态汇报 — ") + text);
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
        if (_notice) { ShowStatus(); return; }
        var anchor = StatusHoverWindow();
        if (anchor != 0)
        {
            var track = new MouseTracking { Size = (uint)Marshal.SizeOf<MouseTracking>(), Flags = 2, Window = anchor };
            TrackMouseEvent(ref track);
        }
        var hovered = anchor == 0 ? FloatingBallStatusSource.None : anchor == _window ? FloatingBallStatusSource.Business : FloatingBallStatusSource.Ticket;
        var now = Environment.TickCount64;
        _statusInteraction.Update(hovered, _hasWork, _autoReport, _statusOpacity > 0, now);
        if (_statusInteraction.Pending) SetTimer(_window, 3, _statusInteraction.RemainingDelay(now), 0);
        else KillTimer(_window, 3);
        if (_statusInteraction.Source == FloatingBallStatusSource.None)
        {
            if (!_statusInteraction.Pending) HideStatus(false);
            return;
        }
        if (_statusContentSource != _statusInteraction.Source)
        {
            _statusContentSource = _statusInteraction.Source;
            _statusDirty = true;
        }
        if (anchor == _window) _hovering = true;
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
