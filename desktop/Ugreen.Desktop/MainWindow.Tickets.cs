using Microsoft.UI.Xaml;

namespace Ugreen.Desktop;

public sealed partial class MainWindow
{
    private TicketClient? _tickets;
    private TicketDisplay? _ticketDisplay;
    private TicketDutyRoster _ticketDutyRoster = new([]);
    private TicketNoticeTracker _ticketNotices = new();
    private TicketSystemNotice _ticketSystemNotice = new();
    private string _ticketUser = "";
    private TicketNotice? _pendingTicketNotice;
    private DateTimeOffset _ticketNoticeUntil;
    private readonly DateTimeOffset _previewTicketEnd = DateTimeOffset.UtcNow.AddMinutes(138);
    private readonly DispatcherTimer _ticketClock = new() { Interval = TimeSpan.FromMinutes(1) };
    private readonly DispatcherTimer _ticketNoticeClock = new() { Interval = TimeSpan.FromSeconds(1) };
    internal TicketClient? Tickets => _tickets;

    private async Task InitializeTicketsAsync()
    {
        _ticketClock.Tick += (_, _) => UpdateTickets();
        _ticketNoticeClock.Tick += (_, _) => TrySendTicketSystemNotice();
        if (IsPreview)
        {
            if (Argument("preview-ticket") != null) { UpdateTickets(); _ticketClock.Start(); }
            return;
        }
        try
        {
            _tickets = new TicketClient(Backgrounds.DataDirectory);
            _tickets.Changed += UpdateTickets;
            await _tickets.StartAsync();
            _ticketClock.Start();
        }
        catch (Exception)
        {
            // 工单可选服务的启动故障不进入分析服务的错误状态，也不阻止用户打开工作台。
            AppendLog("工单会话无法恢复，可在设置中重新登录；日志分析不受影响。");
        }
    }
    private void UpdateTickets()
    {
        if (_exiting) return;
        if (_ticketUser != (_tickets?.Username ?? ""))
        {
            _ticketUser = _tickets?.Username ?? "";
            _ticketNotices = new(); _pendingTicketNotice = null;
            _ticketSystemNotice = new(); _ticketNoticeClock.Stop();
        }
        var now = DateTimeOffset.UtcNow;
        var display = IsPreview ? PreviewTicketDisplay() : _tickets?.SignedIn == true ? _tickets.Display(Settings.TicketReminderGap, now, Settings.TicketResumeReminderEnabled, Settings.TicketComparisonMode, Settings.TicketExcludedShifts) : null;
        // 只在实际当班（含班内休息）展示工单附加信息；班前、休假和班后使用原悬浮球。
        _ticketDisplay = display?.Shift.ActiveEnd != null ? display : null;
        _ticketDutyRoster = IsPreview ? TicketStatus.SortDutyPeople(Enumerable.Range(1, 9).Select(i => new TicketDutyPerson(
            i == 1 ? "示例本人" : $"示例同事 {i}", display?.Reception.Available == true ? i == 1 ? display.Reception.Count : i + 1 : null,
            display?.Reception.Available == true ? i == 1 ? display.Reception.SelfOnline : i != 3 : null, i == 1, i == 1 || i % 2 == 0 ? "A1" : "C")))
            : _tickets?.SignedIn == true ? _tickets.DutyRoster(now) : new([]);
        if (display != null)
        {
            var notice = _ticketNotices.Observe(display, now);
            if (notice != null && (_ticketDisplay != null || notice.Kind == TicketNoticeKind.ShiftEnded))
            {
                _pendingTicketNotice = notice;
                _ticketNoticeUntil = now.AddSeconds(15);
                if (!IsPreview) _ticketSystemNotice.Offer(notice, now);
            }
            if (_ticketDisplay == null && notice?.Kind != TicketNoticeKind.ShiftEnded) _pendingTicketNotice = null;
            if (_pendingTicketNotice is { IsReception: true } pending && pending.Text != display.Reception.Fact) _pendingTicketNotice = null;
        }
        else _pendingTicketNotice = null;
        TrySendTicketSystemNotice();
        _settingsWindow?.UpdateTicketAccount();
        UpdateFloatingBall();
    }
    private void TrySendTicketSystemNotice()
    {
        if (_exiting || IsPreview) { _ticketNoticeClock.Stop(); return; }
        // 不依赖悬浮球是否创建、主窗口是否显示或分析队列；仅坏包告警暂缓系统信息通知。
        var now = DateTimeOffset.UtcNow;
        var display = _tickets?.SignedIn == true ? _tickets.Display(Settings.TicketReminderGap, now, Settings.TicketResumeReminderEnabled, Settings.TicketComparisonMode, Settings.TicketExcludedShifts) : null;
        var text = _ticketSystemNotice.Take(display, now, _system == null || _system.AlertActive);
        if (text.Length > 0) _system?.NotifyInfo("工单状态提醒", text);
        if (_ticketSystemNotice.HasPending) _ticketNoticeClock.Start();
        else _ticketNoticeClock.Stop();
    }
    private TicketDisplay? PreviewTicketDisplay() => Argument("preview-ticket") switch
    {
        "reception" => new(new(true, 6, 2, true), new("A1 · 09:00–18:00", "距下班 2 小时 18 分钟", _previewTicketEnd)),
        "information" => new(new(true, 6, 8, true, TicketReminder.Gap, "比最低多 3 个", OtherOnlineMinimum: 5, ComparisonLabel: "同班次"), new("A1 · 09:00–18:00", "距下班 2 小时 18 分钟", _previewTicketEnd)),
        "unavailable" => new(new(false), new("A1 · 09:00–18:00", "距下班 2 小时 18 分钟", _previewTicketEnd)),
        "off-duty" => new(new(true, 6, 2, true), new("今日休息")),
        "offline" or "resume" or "resume-lower" => new(TicketStatus.Reception(new(true, DateTimeOffset.UtcNow,
            new([new("示例本人", Argument("preview-ticket") == "offline" ? 8 : Argument("preview-ticket") == "resume-lower" ? 4 : 5, false),
                new("示例同事", 5, true), new("示例离线同事", 5, false)])), "示例本人", Settings.TicketReminderGap, DateTimeOffset.UtcNow, Settings.TicketResumeReminderEnabled),
            new("A1 · 09:00–18:00", "距下班 2 小时 18 分钟", _previewTicketEnd)),
        _ => null
    };
    private void TryShowTicketNotice()
    {
        if (_pendingTicketNotice == null) return;
        // 前台只保留系统通知与按需悬停，不因球体现在可见而新增自动工单气泡。
        if (MainWindowForeground) { _pendingTicketNotice = null; return; }
        // 工作期间只走独立系统通知，不在队列结束后补弹球旁提醒打断空闲悬停模式。
        if (Tasks.Any(t => t.State is TaskState.Running or TaskState.Waiting) || _cloudTransfers?.Jobs.Any(j => j.Active) == true) { _pendingTicketNotice = null; return; }
        // 业务任务/异常优先，过期的工单通知不在任务结束后补播；事实仍可在悬停时查看。
        if (DateTimeOffset.UtcNow >= _ticketNoticeUntil) { _pendingTicketNotice = null; return; }
        if (_floatingBall?.ShowTicketNotice(_pendingTicketNotice.Text) == true) _pendingTicketNotice = null;
        // 球体关闭时不积压通知，避免重新启用后重放旧状态。
        else if (!Settings.FloatingBallEnabled) _pendingTicketNotice = null;
    }
}
