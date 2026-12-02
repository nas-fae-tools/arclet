using System.Drawing;
using System.Runtime.InteropServices;

namespace Ugreen.Desktop;

internal sealed partial class FloatingBallWindow
{
    private readonly string _ticketClassName = "NasDiagTicketBadge_" + Environment.ProcessId;
    private nint _ticketWindow;
    private bool _ticketRegistered;
    private string _ticketBadge = "";
    private Bitmap? _ticketImage;
    private string _ticketPaintKey = "";
    private Point _ticketPoint;
    private bool _ticketNotice;
    private TicketDutyRoster _ticketRoster = new([]);
    private TicketBadgeLayout _ticketLayout;
    private readonly TicketBadgeInteraction _ticketInteraction = new();
    private bool _ticketPressed;
    private int _ticketVersion;
    private string _ticketMeasureKey = "";
    private Size _ticketHeader;

    public void SetTicketBadge(string text, TicketDutyRoster roster)
    {
        if (_ticketBadge == text && _ticketRoster.Error == roster.Error && _ticketRoster.People.SequenceEqual(roster.People)) return;
        _ticketBadge = text;
        _ticketRoster = roster; _ticketVersion++;
        if (text.Length == 0) CloseTicketRoster();
        PaintTicketBadge();
    }

    private nint ProcessTicketMessage(nint window, uint message, nuint wParam, nint lParam)
    {
        switch (message)
        {
            case 0x21: return 3; // 标记可点击，但仍然不激活窗口或夺走编辑焦点。
            case 0x201: _ticketPressed = true; SetCapture(window); return 0;
            case 0x202:
                var pressed = _ticketPressed; _ticketPressed = false; ReleaseCapture();
                if (pressed && GetCursorPos(out var cursor) && _ticketLayout.Header.Contains(cursor.X - _ticketPoint.X, cursor.Y - _ticketPoint.Y))
                {
                    if (_ticketInteraction.Toggle()) { HideStatus(); SetTimer(_window, 5, 50, 0); }
                    else { KillTimer(_window, 5); ResumeStatus(); }
                    PaintTicketBadge();
                }
                return 0;
            case 0x215: _ticketPressed = false; return 0;
            case 0x20A:
                if (_ticketInteraction.Expanded)
                {
                    _ticketInteraction.Scroll((short)((wParam >> 16) & 0xFFFF), _ticketRoster.People.Length, _ticketLayout.VisibleRows);
                    PaintTicketBadge();
                }
                return 0;
        }
        return DefWindowProcW(window, message, wParam, lParam);
    }

    private void TicketPointerTick()
    {
        if (!_ticketInteraction.Expanded) { KillTimer(_window, 5); return; }
        GetWindowRect(_window, out var ball);
        // 只在展开期间检查组合区域，不安装全局鼠标钩子，也不吞掉其它窗口的点击。
        var inside = GetCursorPos(out var point) && (ball.Rectangle.Contains(point) || _ticketLayout.Bounds.Contains(point));
        if (_ticketInteraction.ShouldClose(inside, Environment.TickCount64)) { CloseTicketRoster(); ResumeStatus(); }
    }

    private void CloseTicketRoster()
    {
        KillTimer(_window, 5);
        var pressed = _ticketPressed; _ticketPressed = false;
        if (pressed) ReleaseCapture();
        if (!_ticketInteraction.Close()) return;
        PaintTicketBadge();
    }
    // 球旁工单提示低于原有错误/通知，不覆盖六秒坏包提醒；系统通知由主窗口独立提交。
    public bool ShowTicketNotice(string text)
    {
        if (_notice || !CanShowStatus || _hasWork || _state is not (FloatingBallState.Idle or FloatingBallState.Reception or FloatingBallState.Information or FloatingBallState.Offline)) return false;
        var shown = ShowNotice(text);
        _ticketNotice = shown;
        return shown;
    }
    private void CancelTicketNoticeForWork()
    {
        if (!_ticketNotice || !_hasWork && _state is (FloatingBallState.Idle or FloatingBallState.Reception or FloatingBallState.Information or FloatingBallState.Offline)) return;
        _ticketNotice = _notice = false;
        KillTimer(_window, 2);
        _statusDirty = true;
    }
    private void PaintTicketBadge()
    {
        if (!_visible || _ticketBadge.Length == 0)
        {
            if (_ticketWindow != 0) ShowWindow(_ticketWindow, 0);
            return;
        }
        if (_ticketWindow == 0)
        {
            var instance = GetModuleHandleW(null);
            var cls = new WindowClass { Size = (uint)Marshal.SizeOf<WindowClass>(), Proc = Marshal.GetFunctionPointerForDelegate(_callback), Instance = instance, Cursor = LoadCursorW(0, 32649), ClassName = _ticketClassName };
            if (RegisterClassExW(ref cls) == 0) throw Error("无法注册工单人数标记");
            _ticketRegistered = true;
            // 不再设置 TRANSPARENT，仅这个标记/名单接收鼠标；球体与业务气泡的命中保持原样。
            _ticketWindow = CreateWindowExW(0x08080088, _ticketClassName, "NAS诊断助手 · 工单人数", 0x80000000, 0, 0, 1, 1, _window, 0, instance, 0);
            if (_ticketWindow == 0) throw Error("无法创建工单人数标记");
        }
        GetWindowRect(_window, out var ball);
        var work = MonitorInfoFor(MonitorFromWindow(_window, 2)).Work.Rectangle;
        var measureKey = $"{_ticketBadge}|{_dpi}";
        if (_ticketMeasureKey != measureKey)
        { _ticketHeader = TicketBadgeArtwork.MeasureHeader(_ticketBadge, _dpi); _ticketMeasureKey = measureKey; }
        _ticketLayout = TicketBadgeLayout.Create(ball.Rectangle, work, _ticketHeader, _ticketRoster.People.Length, _ticketInteraction.Expanded, _dpi);
        _ticketInteraction.LimitOffset(_ticketRoster.People.Length, _ticketLayout.VisibleRows);
        var key = $"{measureKey}|{_darkTheme}|{_ticketVersion}|{_ticketInteraction.Expanded}|{_ticketInteraction.Offset}|{_ticketLayout.Bounds.Size}|{_ticketLayout.Header.Top}";
        if (_ticketImage == null || key != _ticketPaintKey)
        {
            var image = TicketBadgeArtwork.Render(_ticketLayout, _ticketBadge, _ticketRoster, _ticketInteraction.Offset, _dpi, _darkTheme, _ticketInteraction.Expanded);
            _ticketImage?.Dispose(); _ticketImage = image; _ticketPaintKey = key;
            var detail = !_ticketInteraction.Expanded ? "点击查看值班人员" : _ticketRoster.Error.Length > 0 ? _ticketRoster.Error :
                string.Join("；", _ticketRoster.People.Select(p => $"{p.Name}{(p.Online == false ? "，离线" : "")}，今日接待 {p.Count?.ToString() ?? "—"}"));
            SetWindowTextW(_ticketWindow, "NAS诊断助手 · 工单人数 — " + _ticketBadge + " · " + detail);
        }
        var point = _ticketLayout.Bounds.Location;
        // 球体动画不改变文字位图；位置或配色不变时不重复创建 GDI 位图。
        if (_ticketPoint != point || key != _ticketDrawnKey)
        {
            DrawLayeredBitmap(_ticketWindow, _ticketImage, point, 255);
            _ticketPoint = point; _ticketDrawnKey = key;
        }
        ShowWindow(_ticketWindow, 4);
    }
    private string _ticketDrawnKey = "";
    private void DisposeTicketBadge()
    {
        if (_window != 0) KillTimer(_window, 5);
        if (_ticketWindow != 0) { DestroyWindow(_ticketWindow); _ticketWindow = 0; }
        if (_ticketRegistered) { UnregisterClassW(_ticketClassName, GetModuleHandleW(null)); _ticketRegistered = false; }
        _ticketImage?.Dispose(); _ticketImage = null;
    }
}
