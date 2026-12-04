using Ugreen.Desktop;

internal static class TicketMatchingTests
{
    public static void Run(Action<bool, string> check)
    {
        var now = DateTimeOffset.Parse("2026-12-04T12:00:00+08:00");
        var target = new TicketUser("target", "账号甲", "engineer", "测试工程师甲");
        var alias = new TicketEngineer("统计昵称甲", 5, true, "测试工程师甲");
        TicketRealtime Data(params TicketEngineer[] rows) => new(true, now, new(rows));
        var original = Data(alias);
        var matched = TicketStatus.MatchStatistics(original, [target])!;
        check(matched.Engineers!.Rows is [{ Name: "账号甲", Recep: 5, Online: true, RealName: "测试工程师甲" }] &&
            matched.UpdatedAt == original.UpdatedAt && matched.Success == original.Success && original.Engineers!.Rows![0] == alias,
            "唯一真实姓名只转换会话视图中的统计昵称，保留原始数据、数量、在线状态和更新时间");

        var other = new TicketUser("other", "账号乙", "engineer", "测试工程师乙");
        var exact = Data(new TicketEngineer("账号甲", 7, false, "测试工程师乙"));
        check(TicketStatus.MatchStatistics(exact, [target, other])!.Engineers!.Rows is [{ Name: "账号甲", Recep: 7, Online: false }],
            "精确用户名优先于指向其他人员的真实姓名");
        check(TicketStatus.MatchStatistics(exact, null) == exact &&
            TicketStatus.Reception(TicketStatus.MatchStatistics(exact, null), "账号甲", 2, now) is { Available: true, Count: 7, SelfOffline: true },
            "人员信息不可用时仍保留精确用户名统计");
        check(TicketStatus.MatchStatistics(Data(new TicketEngineer("账号甲", 0, true)), [target with { Name = null }])!.Engineers!.Rows![0].Name == "账号甲",
            "旧响应缺少真实姓名字段时仍可精确匹配零接待");

        (string Reason, TicketUser[] Users, TicketEngineer[] Rows)[] ambiguous =
        [
            ("统计真实姓名缺失", [target], [alias with { RealName = null }]),
            ("统计真实姓名空白", [target], [alias with { RealName = " " }]),
            ("人员真实姓名缺失", [target with { Name = null }], [alias]),
            ("两端真实姓名并非完全相等", [target with { Name = " 测试工程师甲" }], [alias]),
            ("人员真实姓名重复", [target, other with { Name = target.Name }], [alias]),
            ("统计真实姓名重复", [target, other], [alias, new("账号乙", 2, true, target.Name)]),
            ("人员 ID 重复", [target, other with { Id = target.Id }], [alias]),
            ("人员用户名重复", [target, other with { Username = target.Username }], [alias]),
            ("人员 ID 空白", [target with { Id = " " }], [alias]),
            ("人员用户名空白", [target with { Username = " " }], [alias]),
            ("目标已有精确统计行", [target], [alias, new("账号甲", 9, false)]),
            ("原统计昵称已精确匹配其他人员", [target, other with { Username = alias.Name }], [alias])
        ];
        foreach (var (reason, users, rows) in ambiguous)
        {
            var snapshot = TicketStatus.MatchStatistics(Data(rows), users)!;
            check(snapshot.Engineers!.Rows!.SequenceEqual(rows) && TicketStatus.Reception(snapshot, "", 0, now) is { Available: true, OnlineCount: > 0 },
                reason + "时不猜测关联，保留原统计及在线总人数");
        }
        var duplicate = Data(alias, alias with { Recep = 6, RealName = other.Name });
        var duplicateView = TicketStatus.MatchStatistics(duplicate, [target, other]);
        check(duplicateView == duplicate && !TicketStatus.Reception(duplicateView, target.Username, 2, now).Available,
            "原始统计名称重复不能因姓名转换而绕过统计校验");
        foreach (var invalid in new[] { original with { UpdatedAt = now.AddMinutes(-4) }, original with { UpdatedAt = now.AddMinutes(2) },
            original with { Success = false }, Data(alias with { Recep = null }), Data(alias with { Recep = -1 }), Data(alias with { Online = null }) })
        {
            check(!TicketStatus.Reception(TicketStatus.MatchStatistics(invalid, [target]), target.Username, 2, now).Available,
                "姓名匹配不绕过原有统计时效及字段校验");
        }
    }
}
