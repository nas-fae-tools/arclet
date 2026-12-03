using Ugreen.Desktop;

internal static class TicketDutyTests
{
    public static void Run(Action<bool, string> check)
    {
        var now = DateTimeOffset.Parse("2026-12-02T15:00:00+08:00");
        var today = DateTimeOffset.Parse("2026-12-02T00:00:00+08:00");
        TicketUser[] users = [new("s", "本人", "engineer"), new("a", "甲", "engineer"), new("b", "乙", "engineer"),
            new("late", "晚班", "engineer"), new("off", "休假", "engineer"), new("assistant", "助理", "assistant_engineer")];
        TicketShiftDefinition[] definitions = [new("A", "早班", "08:00", "16:00", null, null),
            new("C", "中班", "09:00", "18:30", "12:00", "13:30"), new("B", "晚班", "16:00", "24:00", null, null)];
        TicketSchedule[] schedules = [new("s", today, "C"), new("a", today, "A"), new("b", today, "C"),
            new("late", today, "B"), new("off", today, "假"), new("assistant", today, "C")];
        TicketRealtime? data = new(true, now, new([new("本人", 8, true), new("甲", 0, false), new("乙", 100, true),
            new("晚班", 3, true), new("未匹配", 5, true)]));
        TicketDutyRoster Roster() => TicketStatus.DutyRoster(data, users, schedules, definitions, "s", now);
        var roster = Roster();
        check(roster.People.Length == 3 && roster.People[1] is { Name: "本人", IsSelf: true, Count: 8 } && roster.People[0].Count == 100,
            "名单按当前班次筛选并按接待量倒序，本人与离线人员参与排序");
        check(roster.People.Single(p => p.Name == "甲") is { Count: 0, Online: false, ShiftCode: "A" } && roster.People[1].ShiftCode == "C", "离线和本人各自保留实际班次与接待量");
        check(TicketStatus.Compare(data, users, schedules, definitions, "s", "本人", "same_shift", [], now).Names.Length == 1 && roster.People.Length == 3,
            "名单独立于在线人数与接待比较范围");
        data = data with { Engineers = new([new("本人", 100, true), new("甲", 50, true), new("乙", 0, true)]) };
        check(Roster().People.Select(p => p.Name).SequenceEqual(new[] { "本人", "甲", "乙" }), "统计刷新重新排序，本人接待最多时位于第一行");
        data = data with { Engineers = new([new("本人", 0, true), new("甲", 50, false), new("乙", 100, true)]) };
        check(Roster().People[^1].IsSelf && Roster().People[1].Online == false, "本人接待最少时位于末行，离线不分组");
        data = data with { Engineers = new([new("本人", 5, true), new("甲", 5, false)]) };
        check(Roster().People[^1] is { Name: "乙", Count: null } && Roster().People.Take(2).Select(p => p.Name)
            .SequenceEqual(new[] { "本人", "甲" }.OrderBy(n => n, StringComparer.CurrentCulture)), "同量按姓名，未知接待量排末尾");
        now = now.AddMinutes(-150); data = data with { UpdatedAt = now };
        check(Roster().People.Length == 3, "班内休息仍属于当前值班区间");
        now = today.AddHours(16); data = data with { UpdatedAt = now };
        check(Roster().People.Any(p => p.Name == "晚班") && Roster().People.All(p => p.Name != "甲"), "交班边界按开始包含、结束排除处理");
        data = data with { UpdatedAt = now.AddMinutes(-4) };
        check(Roster().People.Length == 3 && Roster().People.All(p => p.Count == null && p.Online == null), "统计过期保留排班名单，人数和在线状态不沿用旧值");
        data = null;
        check(Roster().People.All(p => p.Count == null), "统计失败不伪造零接待或离线状态");
        check(TicketStatus.DutyRoster(data, null, schedules, definitions, "s", now).Error == "人员信息暂不可用" &&
            TicketStatus.DutyRoster(data, users, null, definitions, "s", now).Error == "班次信息暂不可用", "人员及排班失败明确区分");
        users = [.. users, new("duplicate", "乙", "engineer")];
        check(Roster().People.All(p => p.Name != "乙"), "人员名称映射重复时不猜测统计归属");
        users = users[..^1]; schedules = [.. schedules, new("b", today, "A")];
        check(Roster().People.All(p => p.Name != "乙"), "同日排班冲突不猜测人员当班状态");
        definitions = [new("N", "跨夜班", "22:00", "06:00", null, null)];
        schedules = [new("s", today, "N"), new("a", today, "N"), new("b", today.AddDays(1), "N")];
        now = today.AddDays(1).AddHours(1);
        check(Roster().People.Select(p => p.Name).SequenceEqual(new[] { "本人", "甲" }) && Roster().People.All(p => p.ShiftCode == "N"), "跨夜按前一天真实区间显示班次");
        now = today.AddDays(1).AddHours(6);
        check(Roster().People.Length == 0, "跨夜班次结束立即移除，空名单不展示旧人员");
    }
}
