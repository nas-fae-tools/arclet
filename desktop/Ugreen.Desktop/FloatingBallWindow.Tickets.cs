using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;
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

    public void SetTicketBadge(string text)
    {
        if (_ticketBadge == text) return;
        _ticketBadge = text;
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
            var cls = new WindowClass { Size = (uint)Marshal.SizeOf<WindowClass>(), Proc = Marshal.GetFunctionPointerForDelegate(_callback), Instance = instance, ClassName = _ticketClassName };
            if (RegisterClassExW(ref cls) == 0) throw Error("无法注册工单人数标记");
            _ticketRegistered = true;
            _ticketWindow = CreateWindowExW(0x080800A8, _ticketClassName, "NAS诊断助手 · 工单人数", 0x80000000, 0, 0, 1, 1, _window, 0, instance, 0);
            if (_ticketWindow == 0) throw Error("无法创建工单人数标记");
        }
        GetWindowRect(_window, out var ball);
        var scale = _dpi / 96f;
        var work = MonitorInfoFor(MonitorFromWindow(_window, 2)).Work.Rectangle;
        var key = $"{_ticketBadge}|{_dpi}|{_darkTheme}|{_accessibility.HighContrast}";
        if (_ticketImage == null || key != _ticketPaintKey)
        {
            using var font = new Font("Segoe UI", 12 * scale, FontStyle.Regular, GraphicsUnit.Pixel);
            using var measuring = new Bitmap(1, 1);
            using var measure = Graphics.FromImage(measuring);
            var width = (int)Math.Ceiling(measure.MeasureString(_ticketBadge, font).Width + 16 * scale);
            var height = (int)Math.Ceiling(23 * scale);
            var image = new Bitmap(width, height, PixelFormat.Format32bppPArgb);
            using var graphics = Graphics.FromImage(image);
            graphics.SmoothingMode = SmoothingMode.AntiAlias;
            graphics.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
            using var path = new GraphicsPath();
            var r = 10 * scale;
            path.AddArc(1, 1, r, r, 180, 90); path.AddArc(width - r - 1, 1, r, r, 270, 90);
            path.AddArc(width - r - 1, height - r - 1, r, r, 0, 90); path.AddArc(1, height - r - 1, r, r, 90, 90); path.CloseFigure();
            using var background = new SolidBrush(_accessibility.HighContrast ? SystemColors.Info : _darkTheme ? Color.FromArgb(26, 39, 51) : Color.FromArgb(249, 252, 255));
            using var foreground = new SolidBrush(_accessibility.HighContrast ? SystemColors.InfoText : _darkTheme ? Color.FromArgb(231, 240, 246) : Color.FromArgb(31, 50, 65));
            using var border = new Pen(_accessibility.HighContrast ? SystemColors.WindowText : Color.FromArgb(140, 110, 160, 170));
            graphics.FillPath(background, path); graphics.DrawPath(border, path);
            graphics.DrawString(_ticketBadge, font, foreground, new PointF(8 * scale, 3 * scale));
            _ticketImage?.Dispose(); _ticketImage = image; _ticketPaintKey = key;
            SetWindowTextW(_ticketWindow, "NAS诊断助手 · 工单人数 — " + _ticketBadge);
        }
        var point = new Point(Math.Clamp(ball.Left + (ball.Right - ball.Left - _ticketImage.Width) / 2, work.Left, Math.Max(work.Left, work.Right - _ticketImage.Width)),
            ball.Bottom + _ticketImage.Height <= work.Bottom ? ball.Bottom : Math.Max(work.Top, ball.Top - _ticketImage.Height));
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
        if (_ticketWindow != 0) { DestroyWindow(_ticketWindow); _ticketWindow = 0; }
        if (_ticketRegistered) { UnregisterClassW(_ticketClassName, GetModuleHandleW(null)); _ticketRegistered = false; }
        _ticketImage?.Dispose(); _ticketImage = null;
    }
}
