using System.Globalization;
using System.Text.Json.Serialization;

namespace Ugreen.Desktop;

internal sealed record TicketIdentity(string Id, string Username);
internal sealed record TicketUser(string Id, string Username, string Role, string? Name = null);
internal sealed record TicketComparison(bool Available, string[] Names, string Label, string Error = "", string[]? ResumeNames = null);
internal sealed record TicketSession(string Token, TicketIdentity User);
internal sealed record TicketEngineer(string Name, int? Recep, bool? Online, string? RealName = null);
internal sealed record TicketTeam(TicketEngineer[]? Rows);
internal sealed record TicketRealtime(bool Success, DateTimeOffset? UpdatedAt, TicketTeam? Engineers);
internal sealed record TicketSchedule(
    [property: JsonPropertyName("engineer_id")] string EngineerId,
    [property: JsonPropertyName("schedule_date")] DateTimeOffset ScheduleDate,
    [property: JsonPropertyName("shift_code")] string ShiftCode);
internal sealed record TicketShiftDefinition(
    [property: JsonPropertyName("shift_code")] string Code,
    [property: JsonPropertyName("shift_name")] string Name,
    [property: JsonPropertyName("start_time")] string Start,
    [property: JsonPropertyName("end_time")] string End,
    [property: JsonPropertyName("break_start")] string? BreakStart,
    [property: JsonPropertyName("break_end")] string? BreakEnd);

internal enum TicketReminder { None, Alone, Gap, Resume }
internal sealed record TicketReception(bool Available, int OnlineCount = 0, int? Count = null,
    bool SelfOnline = false, TicketReminder Reminder = TicketReminder.None, string Fact = "",
    bool SelfOffline = false, int? OtherOnlineMinimum = null, bool ComparisonAvailable = true, string ComparisonLabel = "全部在线",
    int? ResumeMinimum = null)
{
    public string Badge => Available ? $"在线 {OnlineCount} · 接待 {Count?.ToString() ?? "—"}" : "在线 — · 接待 —";
    public string Text => Available ? $"在线 {OnlineCount} 人" + (Count is { } count ? $" · 今日接待 {count} 个" : " · 未匹配本人") : "工单数据暂不可用";
    // 气泡上一行已有本人接待量；系统通知单独出现，才补足接待量上下文。
    public string NotificationText => Reminder == TicketReminder.Resume
        ? $"今日接待 {Count} 个，{ComparisonLabel}范围最低 {ResumeMinimum} 个，可上线接待。"
        : Reminder == TicketReminder.Gap && Count is { } count ? $"今日接待 {count} 个，{ComparisonLabel}范围最低 {OtherOnlineMinimum} 个，多 {count - OtherOnlineMinimum} 个。" : Fact;
}
internal sealed record TicketShiftView(string Title, string Countdown = "", string Encouragement = "", DateTimeOffset? ActiveEnd = null);
internal sealed record TicketDisplay(TicketReception Reception, TicketShiftView Shift)
{
    // 保留业务气泡的四行限制：先保留原有异常/任务，再放班次、倒计时、人数，最后才是鼓励。
    public string Compose(string business, bool hasPriority)
    {
        var lines = hasPriority ? business.Split('\n', StringSplitOptions.RemoveEmptyEntries).ToList() : new List<string>();
        lines.Add(Shift.Title);
        if (Shift.Countdown.Length > 0) lines.Add(Shift.Countdown);
        lines.Add(Reception.Text);
        var last = Reception.Fact.Length > 0 ? Reception.Fact : Shift.Encouragement;
        if (last.Length > 0) lines.Add(last);
        return string.Join('\n', lines.Where(x => x.Length > 0).Take(4));
    }
}

internal sealed record TicketDutyPerson(string Name, int? Count, bool? Online, bool IsSelf, string ShiftCode);
internal sealed record TicketDutyRoster(TicketDutyPerson[] People, string Error = "");

/// <summary>
/// 工单状态只陈述统计和排班事实，不改变接待状态。北京时间与可传入时钟集中在这里，
/// 避免把 UTC 排班日期、24:00 或账号偏好误当成当天实际班次。
/// </summary>
internal static class TicketStatus
{
    public static readonly TimeSpan BeijingOffset = TimeSpan.FromHours(8);
    public static DateOnly Date(DateTimeOffset time) => DateOnly.FromDateTime(time.ToOffset(BeijingOffset).DateTime);

    // 统计昵称与登录用户名可能不同。只在两端真实姓名及目标身份均唯一时补充关联，
    // 精确用户名始终优先；生成会话视图而不改原始快照，不能更新数据时间或掩盖重复统计行。
    internal static TicketRealtime? MatchStatistics(TicketRealtime? data, TicketUser[]? users)
    {
        if (data?.Engineers?.Rows is not { } rows || users == null ||
            rows.Any(x => x == null || string.IsNullOrWhiteSpace(x.Name)) ||
            rows.Select(x => x.Name).Distinct(StringComparer.Ordinal).Count() != rows.Length) return data;
        var matched = rows.Select(row =>
        {
            if (users.Any(x => x.Username == row.Name) || string.IsNullOrWhiteSpace(row.RealName) ||
                rows.Count(x => x.RealName == row.RealName) != 1) return row;
            var candidates = users.Where(x => x.Name == row.RealName).ToArray();
            if (candidates.Length != 1) return row;
            var user = candidates[0];
            if (string.IsNullOrWhiteSpace(user.Id) || string.IsNullOrWhiteSpace(user.Username) ||
                users.Count(x => x.Id == user.Id) != 1 || users.Count(x => x.Username == user.Username) != 1 ||
                rows.Any(x => x.Name == user.Username)) return row;
            return row with { Name = user.Username };
        }).ToArray();
        return data with { Engineers = new(matched) };
    }

    // 值班名单由排班确定，不能用在线统计代替：当班离线的人也必须保留。
    // 复用提醒的区间与唯一映射规则，但不套用接待比较范围或本人是否在线的限制。
    public static TicketDutyRoster DutyRoster(TicketRealtime? data, TicketUser[]? users, TicketSchedule[]? schedules,
        TicketShiftDefinition[]? definitions, string userId, DateTimeOffset now)
    {
        if (users == null) return new([], "人员信息暂不可用");
        if (schedules == null || definitions == null) return new([], "班次信息暂不可用");
        var statisticsAvailable = Reception(data, "", 0, now).Available;
        var people = new List<TicketDutyPerson>();
        foreach (var user in users)
        {
            if (user.Role == "assistant_engineer" || users.Count(x => x.Id == user.Id) != 1 ||
                users.Count(x => x.Username == user.Username) != 1 || ActiveSchedule(schedules, definitions, user.Id, now) is not { } schedule) continue;
            var statistic = statisticsAvailable ? data!.Engineers!.Rows!.SingleOrDefault(x => x.Name == user.Username) : null;
            people.Add(new(user.Username, statistic?.Recep, statistic?.Online, user.Id == userId, schedule.ShiftCode));
        }
        return SortDutyPeople(people);
    }

    internal static TicketDutyRoster SortDutyPeople(IEnumerable<TicketDutyPerson> people) => new(people
        .OrderByDescending(x => x.Count.HasValue).ThenByDescending(x => x.Count)
        .ThenBy(x => x.Name, StringComparer.CurrentCulture).ToArray());

    public static TicketReception Reception(TicketRealtime? data, string username, int gap, DateTimeOffset now, bool resumeReminderEnabled = false, TicketComparison? comparison = null)
    {
        var rows = data?.Engineers?.Rows;
        if (data?.Success != true || data.UpdatedAt is not { } updated || now - updated > TimeSpan.FromMinutes(3) ||
            updated - now > TimeSpan.FromMinutes(1) || rows == null ||
            rows.Any(x => x == null || string.IsNullOrWhiteSpace(x.Name) || x.Online == null || x.Recep is null or < 0) ||
            rows.Select(x => x.Name).Distinct(StringComparer.Ordinal).Count() != rows.Length)
            return new(false);
        var online = rows.Where(x => x.Online == true).ToArray();
        var self = rows.SingleOrDefault(x => x.Name == username);
        // 未匹配不是离线；只依据有效统计明确返回的本人 online=false 展示离线形态。
        if (self == null) return new(true, online.Length);
        var otherMinimum = online.Where(x => x.Name != username && (comparison == null || comparison.Available && comparison.Names.Contains(x.Name))).Select(x => x.Recep).Min();
        var available = comparison?.Available ?? true;
        var label = comparison?.Label ?? "全部在线";
        if (self.Online == false)
        {
            // 持平需要等范围内最少的当班同事追上，离线同事也能阻止提前上线提醒。
            var resumeMinimum = rows.Where(x => x.Name != username &&
                (comparison == null || available && comparison.ResumeNames?.Contains(x.Name) == true)).Select(x => x.Recep).Min();
            var ready = resumeReminderEnabled && otherMinimum.HasValue && resumeMinimum is { } lowest && self.Recep <= lowest;
            return new(true, online.Length, self.Recep, Reminder: ready ? TicketReminder.Resume : TicketReminder.None,
                Fact: ready ? self.Recep == resumeMinimum ? "接待已持平，可上线" : "接待低于比较范围最低，可上线" : "当前离线，暂停接待",
                SelfOffline: true, OtherOnlineMinimum: otherMinimum, ComparisonAvailable: available, ComparisonLabel: label, ResumeMinimum: resumeMinimum);
        }
        if (online.Length == 1) return new(true, 1, self.Recep, true, TicketReminder.Alone, "当前仅你在线");
        var difference = self.Recep!.Value - otherMinimum;
        return gap > 0 && difference >= gap
            ? new(true, online.Length, self.Recep, true, TicketReminder.Gap, $"比比较范围最低多 {difference} 个", OtherOnlineMinimum: otherMinimum, ComparisonAvailable: available, ComparisonLabel: label)
            : new(true, online.Length, self.Recep, true, ComparisonAvailable: available, ComparisonLabel: label);
    }

    // 统计使用用户名、排班使用 ID，必须通过唯一映射关联，不能由账号前缀猜测班次。
    public static TicketComparison Compare(TicketRealtime? data, TicketUser[]? users, TicketSchedule[]? schedules,
        TicketShiftDefinition[]? definitions, string userId, string username, string mode, string[] excluded, DateTimeOffset now)
    {
        var label = mode switch { "same_shift" => "同班次", "all_online" => "全部在线", _ => "自定义" };
        if (users == null) return new(false, [], label, "人员信息暂不可用，接待比较已暂停");
        if (schedules == null || definitions == null) return new(false, [], label, "班次信息暂不可用，接待比较已暂停");
        var own = ActiveSchedule(schedules, definitions, userId, now);
        if (own == null) return new(false, [], label, "本人当前排班不明确或未当班，接待比较已暂停");
        if (!Reception(data, username, 2, now).Available) return new(false, [], label, "工单数据暂不可用，接待比较已暂停");
        var names = new List<string>();
        var resumeNames = new List<string>();
        foreach (var engineer in data!.Engineers!.Rows!.Where(x => x.Name != username))
        {
            var matches = users.Where(x => x.Username == engineer.Name).ToArray();
            if (matches.Length != 1 || users.Count(x => x.Id == matches[0].Id) != 1 ||
                matches[0].Role == "assistant_engineer" || matches[0].Id == userId) continue;
            var row = ActiveSchedule(schedules, definitions, matches[0].Id, now);
            if (row == null) continue;
            var include = mode switch
            {
                "same_shift" => row.ShiftCode == own.ShiftCode && Date(row.ScheduleDate) == Date(own.ScheduleDate),
                "all_online" => true,
                "exclude_shifts" => !excluded.Contains(row.ShiftCode),
                _ => false
            };
            if (!include) continue;
            resumeNames.Add(engineer.Name);
            if (engineer.Online == true) names.Add(engineer.Name);
        }
        return new(true, names.ToArray(), label, ResumeNames: resumeNames.ToArray());
    }

    private static TicketSchedule? ActiveSchedule(TicketSchedule[] schedules, TicketShiftDefinition[] definitions, string id, DateTimeOffset now)
    {
        var today = Date(now);
        var rows = schedules.Where(x => x.EngineerId == id && (Date(x.ScheduleDate) == today || Date(x.ScheduleDate) == today.AddDays(-1))).ToArray();
        if (rows.GroupBy(x => Date(x.ScheduleDate)).Any(x => x.Count() != 1)) return null;
        var active = rows.Where(x => x.ShiftCode is not ("休" or "假") && Interval(x, definitions) is { } span && now >= span.Start && now < span.End).ToArray();
        return active.Length == 1 ? active[0] : null;
    }

    public static TicketShiftView Shift(TicketSchedule[]? schedules, TicketShiftDefinition[]? definitions,
        string userId, DateTimeOffset now)
    {
        if (schedules == null || definitions == null) return new("班次信息暂不可用");
        var today = Date(now);
        var own = schedules.Where(x => x.EngineerId == userId && (Date(x.ScheduleDate) == today || Date(x.ScheduleDate) == today.AddDays(-1)))
            .OrderByDescending(x => Date(x.ScheduleDate)).ToArray();
        // 前一天的跨午夜班次仍在进行时，优先显示它；今天休息不代表午夜立刻下班。
        var previous = own.FirstOrDefault(x => Date(x.ScheduleDate) == today.AddDays(-1));
        if (previous != null && Interval(previous, definitions) is { } prior && now >= prior.Start && now < prior.End)
            return Working(previous, prior, now);
        var current = own.Where(x => Date(x.ScheduleDate) == today).ToArray();
        if (current.Length == 0) return new("今日未排班");
        if (current.Length != 1) return new("班次信息暂不可用");
        var row = current[0];
        if (row.ShiftCode is "休" or "假") return new(row.ShiftCode == "休" ? "今日休息" : "今日请假", Encouragement: "今天留点时间给自己。");
        var interval = Interval(row, definitions);
        if (interval == null) return new("班次信息暂不可用");
        if (now < interval.Start) return new($"今日 {row.ShiftCode} 班 · {interval.Definition.Start} 开始");
        if (now >= interval.End) return new($"今日班次已结束 · {interval.Definition.End} 结束", Encouragement: "今日班次已结束，辛苦了。");
        return Working(row, interval, now);
    }

    private sealed record ShiftInterval(DateTimeOffset Start, DateTimeOffset End, TicketShiftDefinition Definition);
    private static ShiftInterval? Interval(TicketSchedule row, TicketShiftDefinition[] definitions)
    {
        var found = definitions.Where(x => x.Code == row.ShiftCode).ToArray();
        if (found.Length != 1 || !Minutes(found[0].Start, out var start) || !Minutes(found[0].End, out var end) || start == end) return null;
        var midnight = new DateTimeOffset(Date(row.ScheduleDate).ToDateTime(TimeOnly.MinValue), BeijingOffset);
        if (end <= start) end += 24 * 60;
        return new(midnight.AddMinutes(start), midnight.AddMinutes(end), found[0]);
    }
    private static TicketShiftView Working(TicketSchedule row, ShiftInterval shift, DateTimeOffset now)
    {
        var remaining = shift.End - now;
        var minutes = (int)Math.Floor(remaining.TotalMinutes);
        var countdown = minutes < 1 ? "距下班不足 1 分钟" : minutes >= 60 ? $"距下班 {minutes / 60} 小时 {minutes % 60} 分钟" : $"距下班 {minutes} 分钟";
        var state = "当班";
        var definition = shift.Definition;
        if (Minutes(definition.BreakStart, out var bs) && Minutes(definition.BreakEnd, out var be))
        {
            var midnight = new DateTimeOffset(Date(row.ScheduleDate).ToDateTime(TimeOnly.MinValue), BeijingOffset);
            var startMinute = (int)(shift.Start - midnight).TotalMinutes;
            if (bs < startMinute) bs += 1440;
            if (be < startMinute) be += 1440;
            if (be <= bs) be += 1440;
            if (now >= midnight.AddMinutes(bs) && now < midnight.AddMinutes(be)) state = "班内休息";
        }
        var encouragement = remaining < TimeSpan.FromMinutes(15) ? "快到下班时间了，今天也辛苦了。" :
            remaining < TimeSpan.FromHours(1) ? "今天的班次接近尾声，辛苦啦。" : "辛苦了，按自己的节奏来。";
        return new($"{row.ShiftCode} 班 · {definition.Start}–{definition.End} · {state}", countdown, encouragement, shift.End);
    }
    private static bool Minutes(string? text, out int minutes)
    {
        if (text == "24:00") { minutes = 1440; return true; }
        if (TimeOnly.TryParseExact(text, "HH:mm", CultureInfo.InvariantCulture, DateTimeStyles.None, out var time))
        { minutes = time.Hour * 60 + time.Minute; return true; }
        minutes = 0; return false;
    }
}

internal enum TicketNoticeKind { Alone, Gap, ShiftEnded, Resume }
internal sealed record TicketNotice(TicketNoticeKind Kind, string Text)
{
    public bool IsReception => Kind is TicketNoticeKind.Alone or TicketNoticeKind.Gap or TicketNoticeKind.Resume;
}

/// <summary>断网不重置接待提醒；下班提示必须来自同一运行会话实际观察到的跨界，不重放历史通知。</summary>
internal sealed class TicketNoticeTracker
{
    private TicketReminder _lastReason;
    private bool _resumeNotified;
    private DateTimeOffset? _lastEnd;
    public TicketNotice? Observe(TicketDisplay display, DateTimeOffset now)
    {
        TicketNotice? notice = null;
        // 连续离线期间只提醒一次，断网、条件波动或开关切换均不重新武装；只由明确上线解除。
        if (display.Reception.Available && display.Reception.SelfOnline) _resumeNotified = false;
        if (display.Reception.Available && (display.Shift.ActiveEnd != null || display.Shift.Title != "班次信息暂不可用"))
        {
            var reason = display.Shift.ActiveEnd != null ? display.Reception.Reminder : TicketReminder.None;
            if (reason == TicketReminder.Resume && !_resumeNotified)
            {
                notice = new(TicketNoticeKind.Resume, display.Reception.Fact);
                _resumeNotified = true;
            }
            else if (reason is TicketReminder.Alone or TicketReminder.Gap && reason != _lastReason)
                notice = new(reason == TicketReminder.Alone ? TicketNoticeKind.Alone : TicketNoticeKind.Gap, display.Reception.Fact);
            // 人员/排班短暂失败不能重新武装已有接待提醒；全体仅本人在线不依赖比较对象。
            if (display.Reception.ComparisonAvailable || reason == TicketReminder.Alone) _lastReason = reason;
        }
        if (_lastEnd is { } end && now >= end && display.Shift.Title != "班次信息暂不可用")
            notice = new(TicketNoticeKind.ShiftEnded, "今日班次已结束，记得下班打卡。辛苦了。");
        _lastEnd = display.Shift.ActiveEnd;
        return notice;
    }
}

/// <summary>系统通知独立于球体可见性。异常期间仅短暂等待，过期或失效的事实不补发；下班打卡独立于接待统计。</summary>
internal sealed class TicketSystemNotice
{
    private TicketNotice? _pending;
    private DateTimeOffset _until;
    public bool HasPending => _pending != null;
    public void Offer(TicketNotice notice, DateTimeOffset now)
    {
        _pending = notice;
        _until = now.AddSeconds(15);
    }
    public string Take(TicketDisplay? display, DateTimeOffset now, bool blocked)
    {
        if (_pending == null) return "";
        if (now >= _until || display == null)
        { _pending = null; return ""; }
        if (_pending.IsReception)
        {
            var expected = _pending.Kind switch { TicketNoticeKind.Alone => TicketReminder.Alone,
                TicketNoticeKind.Resume => TicketReminder.Resume, _ => TicketReminder.Gap };
            if (display.Shift.ActiveEnd is not { } end || end <= now || !display.Reception.Available ||
                (_pending.Kind == TicketNoticeKind.Resume ? !display.Reception.SelfOffline : !display.Reception.SelfOnline) ||
                display.Reception.Reminder != expected)
            { _pending = null; return ""; }
        }
        else if (display.Shift.ActiveEnd != null || display.Shift.Title == "班次信息暂不可用")
        { _pending = null; return ""; }
        if (blocked) return "";
        var text = _pending.IsReception ? display.Reception.NotificationText : _pending.Text;
        _pending = null; // 提交失败也不重试；Windows 接收请求不代表通知已经实际显示。
        return text;
    }
}
