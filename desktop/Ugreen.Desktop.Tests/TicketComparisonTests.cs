using Ugreen.Desktop;

internal static class TicketComparisonTests
{
    public static void Run(Action<bool, string> check)
    {
        var now = DateTimeOffset.Parse("2026-11-30T15:00:00+08:00");
        var date = DateTimeOffset.Parse("2026-11-30T00:00:00+08:00");
        TicketUser[] users = [new("self", "本人", "engineer"), new("c", "同班", "engineer"), new("a", "早班", "engineer"),
            new("b", "晚班", "engineer"), new("off", "离线", "engineer"), new("assistant", "助理", "assistant_engineer")];
        TicketShiftDefinition[] definitions = [new("C", "C班", "09:00", "18:30", "12:00", "13:30"), new("A", "A班", "08:30", "16:30", null, null), new("B", "B班", "16:00", "24:00", null, null)];
        TicketSchedule[] schedules = [new("self", date, "C"), new("c", date, "C"), new("a", date, "A"), new("b", date, "B"), new("off", date, "C"), new("assistant", date, "C")];
        var data = new TicketRealtime(true, now, new([new("本人", 8, true), new("同班", 7, true), new("早班", 1, true), new("晚班", 0, true), new("离线", 0, false), new("未匹配", 0, true), new("助理", 0, true)]));
        TicketComparison Compare(string mode, string[]? excluded = null) => TicketStatus.Compare(data, users, schedules, definitions, "self", "本人", mode, excluded ?? [], now);
        TicketReception Receive(TicketComparison c) => TicketStatus.Reception(data, "本人", 2, now, true, c);
        var same = Compare("same_shift");
        check(same.Names.SequenceEqual(new[] { "同班" }) && Receive(same).Reminder == TicketReminder.None, "默认同班次排除早班低接待、班前、离线、助理及未匹配账号");
        var all = Compare("all_online");
        check(all.Names.Length == 2 && Receive(all).Reminder == TicketReminder.Gap && Receive(all).OtherOnlineMinimum == 1, "全部在线仍需实际当班，差值使用范围内最低值");
        check(Compare("exclude_shifts", ["A"]).Names.SequenceEqual(same.Names), "单独排除 A 班后避免早班差值告警");
        check(Compare("exclude_shifts", ["C"]).Names.SequenceEqual(new[] { "早班" }), "排除本人班次只排除同事，不移除本人基准");
        var empty = Compare("exclude_shifts", ["A1", "A", "C", "B1", "B"]);
        check(empty.Available && empty.Names.Length == 0 && Receive(empty).Reminder == TicketReminder.None && Receive(empty).OnlineCount == 6, "全部排除停止比较，但在线总人数不改变且不误报仅本人");
        var failed = TicketStatus.Compare(data, null, schedules, definitions, "self", "本人", "same_shift", [], now);
        check(!failed.Available && Receive(failed).Available && Receive(failed).Reminder == TicketReminder.None, "人员失败只暂停比较，不影响在线统计");
        var tracker = new TicketNoticeTracker();
        var shift = TicketStatus.Shift(schedules, definitions, "self", now);
        check(tracker.Observe(new(Receive(all), shift), now)?.Kind == TicketNoticeKind.Gap, "范围内首次超量发送提醒");
        tracker.Observe(new(Receive(failed), shift), now);
        check(tracker.Observe(new(Receive(all), shift), now) == null, "人员数据失败恢复不重置接待去重");
        users = [.. users, new("duplicate", "同班", "engineer")];
        check(Compare("same_shift").Names.Length == 0, "重名映射无法唯一确定时不参与比较");
        users = users[..^1]; schedules = [.. schedules, new("c", date, "A")];
        check(Compare("same_shift").Names.Length == 0, "同日重复排班不猜测班次");
        schedules = schedules[..^1];
        now = now.AddHours(-2); data = data with { UpdatedAt = now };
        check(Compare("same_shift").Names.Length == 1, "班内休息且在线仍参与当前班次比较");
        now = now.AddHours(4); data = data with { UpdatedAt = now };
        check(Compare("all_online").Names.Order().SequenceEqual(new[] { "同班", "晚班" }.Order()), "到下班边界移除早班，上班后纳入晚班");
        data = data with { Engineers = new([new("本人", 7, false), new("同班", 7, true), new("早班", 1, true)]) };
        var resume = Receive(Compare("same_shift"));
        check(resume.Reminder == TicketReminder.Resume && resume.OtherOnlineMinimum == 7, "持平上线沿用相同比较范围");
        tracker = new(); tracker.Observe(new(resume, shift), now);
        tracker.Observe(new(Receive(Compare("exclude_shifts", ["C"])), shift), now);
        check(tracker.Observe(new(resume, shift), now) == null, "切换排除设置不重置连续离线已提示标记");
        definitions = [new("B", "跨日班", "22:00", "06:00", null, null)];
        now = DateTimeOffset.Parse("2026-12-01T01:00:00+08:00");
        schedules = [new("self", date, "B"), new("c", date, "B"), new("a", date.AddDays(1), "B")];
        data = data with { UpdatedAt = now };
        check(Compare("same_shift").Names.SequenceEqual(new[] { "同班" }), "跨月凌晨使用前一天真实班次，不混入今晚排班");
        now = now.AddHours(5); data = data with { UpdatedAt = now };
        check(!Compare("same_shift").Available, "班次结束边界停止比较");
    }
}
