using System.Net;
using System.Drawing;
using System.Net.Http.Json;
using System.Text;
using System.Text.Json;
using Ugreen.Desktop;

internal static class TicketTests
{
    public static async Task RunAsync()
    {
        void Check(bool condition, string message) { if (!condition) throw new Exception(message); Console.WriteLine(message); }
        var now = DateTimeOffset.Parse("2026-11-30T18:00:00+08:00");
        TicketRealtime Data(params TicketEngineer[] rows) => new(true, now, new(rows));
        TicketComparisonTests.Run(Check);
        TicketDutyTests.Run(Check);
        TicketMatchingTests.Run(Check);
        UpdatePromptTests.Run(Check);
        var normal = Data(new("本人", 4, true), new("同事", 3, true), new("离线", 0, false));
        Check(TicketStatus.Reception(normal, "本人", 2, now) is { OnlineCount: 2, Reminder: TicketReminder.None }, "在线人数排除离线账号，差值不足阈值不提醒");
        var gap = TicketStatus.Reception(Data(new("本人", 5, true), new("同事", 3, true)), "本人", 2, now);
        Check(gap.Badge == "在线 2 · 接待 5" && new TicketReception(false).Badge == "在线 — · 接待 —", "常驻标记同时展示在线人数与本人今日接待量，不可用时不保留旧数值");
        Check(gap.Reminder == TicketReminder.Gap && gap.Fact.Contains("多 2 个"), "差值等于阈值时展示事实");
        Check(TicketStatus.Reception(normal, "本人", 1, now).Reminder == TicketReminder.Gap, "调整阈值立即改变事实条件");
        var gapDisabled = TicketStatus.Reception(normal, "本人", 0, now);
        Check(gapDisabled is { Available: true, Count: 4, Reminder: TicketReminder.None }, "阈值为零关闭差值提醒但保留有效统计");
        Check(TicketStatus.Reception(Data(new("本人", 102, true), new("同事", 3, true)), "本人", 100, now).Reminder == TicketReminder.None &&
            TicketStatus.Reception(Data(new("本人", 103, true), new("同事", 3, true)), "本人", 100, now).Reminder == TicketReminder.Gap, "上限100仍按差值达到阈值判断");
        Check(TicketStatus.Reception(Data(new TicketEngineer("本人", 0, true)), "本人", 0, now).Reminder == TicketReminder.Alone &&
            TicketStatus.Reception(Data(new("本人", 3, false), new("同事", 3, true)), "本人", 0, now, true).Reminder == TicketReminder.Resume, "关闭差值提醒不关闭仅本人在线和持平上线提醒");
        Check(TicketStatus.Reception(Data(new TicketEngineer("本人", 0, true)), "本人", 2, now).Reminder == TicketReminder.Alone, "零接待且仅本人在线也展示事实");
        Check(TicketStatus.Reception(normal, "未知", 2, now) is { Available: true, SelfOnline: false, Count: null }, "未匹配本人时保留在线人数但不提醒");
        Check(TicketStatus.Reception(Data(new("本人", 10, false), new("同事", 0, true)), "本人", 2, now).Reminder == TicketReminder.None, "本人离线不触发接待差值提醒");
        Check(!TicketStatus.Reception(normal with { UpdatedAt = now.AddMinutes(-4) }, "本人", 2, now).Available &&
            !TicketStatus.Reception(Data(new TicketEngineer("本人", null, true)), "本人", 2, now).Available, "过期或缺失字段不能作为当前数据");

        var definitions = new[] { new TicketShiftDefinition("B", "B班", "16:00", "24:00", null, null),
            new TicketShiftDefinition("C", "C班", "09:00", "18:30", "12:00", "13:30"),
            new TicketShiftDefinition("夜", "夜班", "22:00", "06:00", "00:30", "01:00") };
        TicketSchedule Row(string date, string code) => new("id", DateTimeOffset.Parse(date), code);
        var rows = new[] { Row("2026-11-29T16:00:00Z", "B") };
        TicketShiftView Shift(DateTimeOffset time, TicketSchedule[]? selected = null) => TicketStatus.Shift(selected ?? rows, definitions, "id", time);
        var active = Shift(now);
        VerifyResume(now, active, Check);
        Check(active.ActiveEnd == DateTimeOffset.Parse("2026-12-01T00:00:00+08:00") && active.Countdown == "距下班 6 小时 0 分钟", "UTC 排班日期按北京时间匹配，24:00 正确落到次日");
        Check(Shift(now.AddHours(-3)).Title.Contains("16:00 开始"), "上班前显示实际开始时间");
        Check(Shift(now.AddHours(6)) is { ActiveEnd: null, Countdown: "" }, "下班边界不出现负数倒计时");
        Check(Shift(now.AddHours(5).AddMinutes(59).AddSeconds(30)).Countdown == "距下班不足 1 分钟", "最后一分钟保持准确文字");
        Check(Shift(now.AddHours(5).AddMinutes(50)).Countdown == "距下班 10 分钟", "不足一小时的倒计时保持简短准确");
        Check(Shift(now.AddHours(-5), [Row("2026-11-29T16:00:00Z", "C")]) is { Title: "C · 09:00–18:30", ActiveEnd: not null }, "班内休息仍展示实际值班时段，班次不添加班字");
        Check(Shift(DateTimeOffset.Parse("2026-12-01T00:45:00+08:00"), [Row("2026-11-29T16:00:00Z", "夜"), Row("2026-11-30T16:00:00Z", "休")]) is { Title: "夜 · 22:00–次日06:00", ActiveEnd: not null }, "跨月前一日夜班及跨午夜休息优先于今日休息，时段标明次日");
        Check(Shift(now, [Row("2026-11-29T16:00:00Z", "假")]).Title == "今日请假" && Shift(now, []).Title == "今日未排班" &&
            TicketStatus.Shift(null, definitions, "id", now).Title == "班次信息暂不可用", "请假、未排班和读取失败分别表达");

        var display = new TicketDisplay(gap, active);
        Check(display.Tooltip == "B · 16:00–次日00:00 · 在线\n距下班 6 小时 0 分钟\n比最低多 2 个", "工单详情合并班次、跨夜时段和本人状态，差值提醒使用三行精简文案");
        Check((display with { Reception = TicketStatus.Reception(normal, "本人", 2, now) }).Tooltip == "B · 16:00–次日00:00 · 在线\n距下班 6 小时 0 分钟", "没有提醒时只有两行，不重复人数、接待量或鼓励语");
        foreach (var unavailable in new[] { new TicketReception(false), TicketStatus.Reception(normal, "未匹配", 2, now) })
            Check((display with { Reception = unavailable }).Tooltip == "B · 16:00–次日00:00 · 状态未知\n距下班 6 小时 0 分钟", "统计失效或未匹配本人明确显示未知，仍保留有效值班时间");
        Check((display with { Shift = new("今日休息") }).Tooltip == "", "没有当前有效值班区间时不展示工单详情");
        var tracker = new TicketNoticeTracker();
        Check(tracker.Observe(display, now) is { Kind: TicketNoticeKind.Gap, Text: var fact } && fact == gap.Fact && tracker.Observe(display, now) == null, "相同条件持续时只提示一次");
        tracker.Observe(display with { Reception = new(false) }, now);
        Check(tracker.Observe(display, now) == null, "短暂数据不可用不重置接待提醒");
        tracker.Observe(display with { Reception = new(true) }, now);
        Check(tracker.Observe(display, now)?.Text == gap.Fact, "真实恢复正常后再次符合条件可重新提醒");
        Check(tracker.Observe(display with { Reception = gap with { Count = 9, Fact = "比其他在线最低多 6 个" } }, now) == null, "接待差值继续增大也不重复通知");
        var alone = display with { Reception = new(true, 1, 5, true, TicketReminder.Alone, "当前仅你在线") };
        Check(tracker.Observe(alone, now) is { Kind: TicketNoticeKind.Alone } && tracker.Observe(alone, now) == null, "提醒原因切换到仅本人在线时仅提示一次");
        Check(tracker.Observe(display with { Shift = new("班次信息暂不可用") }, now) == null && tracker.Observe(alone, now) == null, "班次短暂失效不重置去重");
        var offDuty = display with { Shift = new("今日休息") };
        Check(new TicketNoticeTracker().Observe(offDuty, now) == null, "非值班时不触发接待提醒");
        var finished = display with { Shift = Shift(now.AddHours(6)) };
        Check(tracker.Observe(finished, now.AddHours(6)) is { Kind: TicketNoticeKind.ShiftEnded, Text: "今日班次已结束，记得下班打卡。辛苦了。" } && tracker.Observe(finished, now.AddHours(6)) == null, "运行中跨过结束时间仅提示一次，保留完整下班打卡文案");
        Check(new TicketNoticeTracker().Observe(finished, now.AddHours(6)) == null, "启动时不补发历史下班通知");

        var notification = new TicketSystemNotice();
        var gapNotice = new TicketNotice(TicketNoticeKind.Gap, gap.Fact);
        notification.Offer(gapNotice, now);
        Check(notification.Take(display with { Reception = gapDisabled }, now, false) == "" && !notification.HasPending,
            "设为零后取消等待发送的差值通知");
        notification.Offer(gapNotice, now);
        Check(notification.Take(display, now, false) == gap.NotificationText && notification.Take(display, now, false) == "", "系统通知独立消费一次，不依赖悬浮球、主窗口和分析队列");
        notification.Offer(new(TicketNoticeKind.Alone, alone.Reception.Fact), now);
        Check(notification.Take(alone, now, false) == "当前仅你在线", "仅本人在线同样发送普通系统通知");
        var clockOut = new TicketNotice(TicketNoticeKind.ShiftEnded, "今日班次已结束，记得下班打卡。辛苦了。");
        notification.Offer(clockOut, now.AddHours(6));
        Check(notification.Take(finished with { Reception = new(false) }, now.AddHours(6), false) == clockOut.Text && !notification.HasPending, "实际跨过下班时间发送一次打卡提醒，不依赖接待统计是否有效");
        notification.Offer(clockOut, now);
        Check(notification.Take(display, now, false) == "" && !notification.HasPending, "排班改变仍在当班时不发送旧的下班打卡通知");
        notification.Offer(gapNotice, now);
        Check(notification.Take(display, now, true) == "" && notification.HasPending, "坏包告警期间暂缓工单系统通知");
        Check(notification.Take(display, now.AddSeconds(14), false) == gap.NotificationText, "异常及时解除时发送仍有效的工单事实");
        notification.Offer(gapNotice, now);
        Check(notification.Take(display, now.AddSeconds(15), true) == "" && !notification.HasPending && notification.Take(display, now.AddSeconds(16), false) == "", "等待达到十五秒即丢弃，异常解除后不重播过期提醒");
        foreach (var invalid in new TicketDisplay?[] { null, offDuty, display with { Reception = new(false) },
            display with { Reception = new(true, 1, 5) }, display with { Reception = gap with { Reminder = TicketReminder.None } }, alone,
            display with { Shift = new("当班", ActiveEnd: now) } })
        {
            notification.Offer(gapNotice, now);
            Check(notification.Take(invalid, now, false) == "" && !notification.HasPending, "待发提醒在退出、离岗、失效、本人离线、条件恢复或原因改变后不补发");
        }

        // 回归用户截图：第四行的差值和单位必须完整保留，不能靠省略号隐藏提醒的关键数字。
        foreach (var dpi in new[] { 96u, 144u, 192u })
        {
            var size = (int)(64 * dpi / 96);
            var layout = FloatingBallStatus.Layout(display.Tooltip, new Rectangle(900, 400, size, size), new Rectangle(0, 0, 1920, 1080), dpi);
            using var bitmap = new Bitmap(1, 1);
            using var graphics = Graphics.FromImage(bitmap);
            using var font = new Font("Segoe UI", 13, FontStyle.Regular, GraphicsUnit.Pixel);
            using var format = new StringFormat(StringFormat.GenericTypographic) { FormatFlags = StringFormatFlags.NoWrap | StringFormatFlags.MeasureTrailingSpaces };
            var contentWidth = layout.Bounds.Width / (dpi / 96f) - 38;
            Check(graphics.MeasureString(gap.Fact, font, int.MaxValue, format).Width <= contentWidth,
                $"{dpi} DPI 接待提醒完整放入一行，差值和单位无需省略");
        }

        var directory = Path.Combine(Path.GetTempPath(), "ugreen-ticket-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(directory);
        try
        {
            await VerifyIdentityMatchingAsync(directory, now, Check);
            await VerifyClientAsync(directory, now, Check);
        }
        finally { Directory.Delete(directory, true); }
    }

    private static async Task VerifyIdentityMatchingAsync(string directory, DateTimeOffset now, Action<bool, string> check)
    {
        var selfOnline = true;
        var colleagueCount = 5;
        var calls = new List<string>();
        Task<HttpResponseMessage> Respond(HttpRequestMessage request)
        {
            var path = request.RequestUri!.AbsolutePath;
            calls.Add(path);
            object body = path switch
            {
                "/api/auth/login" => new { token = "isolated-token", user = new { id = "self", username = "本人账号" } },
                "/api/users" => new[] { new { id = "self", username = "本人账号", name = "测试本人", role = "engineer" },
                    new { id = "other", username = "同事账号", name = "测试同事", role = "engineer" } },
                "/api/statistics/engineer-realtime" => new { success = true, updatedAt = now, engineers = new { rows = new[] {
                    new { name = "本人统计名", realName = "测试本人", recep = 8, online = selfOnline },
                    new { name = "同事统计名", realName = "测试同事", recep = colleagueCount, online = true } } } },
                "/api/shifts/definitions" => new[] { new { shift_code = "B", shift_name = "B班", start_time = "16:00", end_time = "24:00" } },
                _ => new[] { new { engineer_id = "self", schedule_date = now, shift_code = "B" },
                    new { engineer_id = "other", schedule_date = now, shift_code = "B" } }
            };
            return Task.FromResult(Response(body));
        }
        await using var client = new TicketClient(directory, new Handler(Respond), () => now);
        await client.LoginAsync("本人账号", "test-only", false);
        check(client.DutyRoster().People is [{ Name: "本人账号", Count: 8, Online: true, IsSelf: true }, { Name: "同事账号", Count: 5, Online: true }],
            "名称不一致时按唯一真实姓名关联，名单显示接待量、在线状态并正确排序");
        check(client.Display(2).Reception is { Count: 8, SelfOnline: true, OtherOnlineMinimum: 5, Reminder: TicketReminder.Gap } &&
            client.Comparison().Names.SequenceEqual(new[] { "同事账号" }), "本人统计、同事比较和差值提醒共用姓名关联结果");
        var tracker = new TicketNoticeTracker();
        check(tracker.Observe(client.Display(2), now)?.Kind == TicketNoticeKind.Gap && tracker.Observe(client.Display(2), now) == null,
            "姓名兼容匹配不重复发送持续成立的差值提醒");
        selfOnline = false;
        await client.RefreshAsync();
        check(client.Display(2, resumeReminderEnabled: true).Reception is { SelfOffline: true, Count: 8, ResumeMinimum: 5, Reminder: TicketReminder.None },
            "别名本人离线后仍等待比较范围内同事追上");
        colleagueCount = 8;
        await client.RefreshAsync();
        check(client.Display(2, resumeReminderEnabled: true).Reception.Reminder == TicketReminder.Resume,
            "唯一真实姓名关联后的接待量持平触发上线提醒");
        check(calls.Count(x => x == "/api/users") == 1 && calls.Count(x => x.StartsWith("/api/shifts/", StringComparison.Ordinal)) == 2,
            "姓名关联复用会话数据，不新增人员或排班请求");
    }

    private static void VerifyResume(DateTimeOffset now, TicketShiftView shift, Action<bool, string> check)
    {
        TicketReception Reception(int self, int? other = 5, bool enabled = true, bool online = false) => TicketStatus.Reception(
            new(true, now, new(other is { } count ? [new("本人", self, online), new("同事", count, true), new("其他离线", count, false)] : [new("本人", self, online)])),
            "本人", 2, now, enabled);
        var offline = Reception(7, enabled: false);
        var equal = Reception(5);
        var lower = Reception(4);
        check(offline is { SelfOffline: true, SelfOnline: false, Reminder: TicketReminder.None, OtherOnlineMinimum: 5 } &&
            offline.Badge == "在线 1 · 接待 7" && offline.Fact == "当前离线，暂停接待", "关闭上线提醒仍保留明确离线状态与本人接待量");
        check(equal.Reminder == TicketReminder.Resume && equal.Fact == "接待已持平，可上线" && lower.Reminder == TicketReminder.Resume &&
            lower.Fact == "接待低于比较范围最低，可上线", "离线本人接待量等于或低于其他当班最低即提醒上线");
        check(Reception(6).Reminder == TicketReminder.None && Reception(0, other: null).Reminder == TicketReminder.None &&
            !Reception(5, online: true).SelfOffline, "高于最低值、无人在线或本人已在线均不触发上线提醒");
        var missing = TicketStatus.Reception(new(true, now, new([new("同事", 5, true)])), "本人", 2, now, true);
        var stale = TicketStatus.Reception(new(true, now.AddMinutes(-4), new([new("本人", 5, false)])), "本人", 2, now, true);
        check(!missing.SelfOffline && missing.Reminder == TicketReminder.None && !stale.Available && !stale.SelfOffline,
            "未匹配本人或统计过期不能推断离线和上线提醒");
        var display = new TicketDisplay(equal, shift);
        var tracker = new TicketNoticeTracker();
        var notice = tracker.Observe(display, now);
        check(notice?.Kind == TicketNoticeKind.Resume && tracker.Observe(display, now) == null, "首次已离线且持平可提醒，持续条件不重复");
        foreach (var state in new[] { new TicketReception(false), missing, offline, lower }) tracker.Observe(display with { Reception = state }, now);
        check(tracker.Observe(display, now) == null, "断网、未匹配、开关关闭再开启及接待量波动不重置连续离线去重");
        tracker.Observe(display with { Reception = Reception(5, online: true) }, now);
        check(tracker.Observe(display, now)?.Kind == TicketNoticeKind.Resume, "有效确认上线后再次离线可重新提醒");
        var disabledTracker = new TicketNoticeTracker();
        disabledTracker.Observe(display with { Reception = Reception(5, enabled: false) }, now);
        check(disabledTracker.Observe(display, now)?.Kind == TicketNoticeKind.Resume, "离线期间首次开启开关即可判断，无需先出现超量提醒");
        var offDuty = display with { Shift = new("今日休息") };
        var shiftFailed = display with { Shift = new("班次信息暂不可用") };
        check(new TicketNoticeTracker().Observe(offDuty, now) == null && new TicketNoticeTracker().Observe(shiftFailed, now) == null,
            "非值班和班次读取失败不触发上线提醒");
        var system = new TicketSystemNotice();
        system.Offer(notice!, now);
        check(system.Take(display, now, true) == "" && system.HasPending && system.Take(display, now.AddSeconds(14), false) == equal.NotificationText &&
            equal.NotificationText.Contains("今日接待 5 个，全部在线范围最低 5 个，可上线接待"), "上线系统通知沿用异常暂缓并补齐本人及其他在线最低量");
        system.Offer(notice!, now);
        check(system.Take(display, now.AddSeconds(15), false) == "" && !system.HasPending, "上线通知十五秒到期不补发");
        foreach (var invalid in new TicketDisplay?[] { null, offDuty, shiftFailed, display with { Reception = new(false) },
            display with { Reception = offline }, display with { Reception = Reception(5, enabled: false) }, display with { Reception = Reception(5, online: true) } })
        {
            system.Offer(notice!, now);
            check(system.Take(invalid, now, false) == "" && !system.HasPending, "退出、离岗、数据失效、条件失效、关闭开关及本人上线取消待发上线通知");
        }
        check(display.Tooltip.Split('\n').Length == 3 && display.Tooltip.EndsWith(equal.Fact) && display.Tooltip.Split('\n')[0].EndsWith(" · 离线"), "上线提醒不改变本人离线事实，工单详情保持三行");
        check((display with { Reception = offline }).Tooltip.Split('\n').Length == 2, "离线但没有上线提醒时只显示状态与倒计时，不重复离线说明");
        foreach (var dpi in new[] { 96u, 144u, 192u })
        {
            var size = (int)(64 * dpi / 96);
            using var bitmap = new Bitmap(1, 1); using var g = Graphics.FromImage(bitmap);
            using var font = new Font("Segoe UI", 13, FontStyle.Regular, GraphicsUnit.Pixel);
            using var format = new StringFormat(StringFormat.GenericTypographic) { FormatFlags = StringFormatFlags.NoWrap | StringFormatFlags.MeasureTrailingSpaces };
            foreach (var text in new[] { offline.Fact, equal.Fact, lower.Fact })
            {
                var layout = FloatingBallStatus.Layout(new TicketDisplay(equal with { Fact = text }, shift).Tooltip, new Rectangle(900, 400, size, size), new Rectangle(0, 0, 1920, 1080), dpi);
                check(g.MeasureString(text, font, int.MaxValue, format).Width <= layout.Bounds.Width / (dpi / 96f) - 38, $"{dpi} DPI 离线与上线提示完整单行显示：{text}");
            }
        }
    }

    private static async Task VerifyClientAsync(string directory, DateTimeOffset now, Action<bool, string> check)
    {
        var mode = "normal";
        var calls = new List<string>();
        var delayed = new TaskCompletionSource<HttpResponseMessage>(TaskCreationOptions.RunContinuationsAsynchronously);
        var requested = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        async Task<HttpResponseMessage> Respond(HttpRequestMessage request)
        {
            var path = request.RequestUri!.PathAndQuery;
            calls.Add(path);
            if (path == "/api/auth/login")
            {
                var body = await request.Content!.ReadAsStringAsync();
                check(body.Contains("rememberMe") && body.Contains("password"), "登录使用原有请求字段");
                if (mode == "invalid") return new(HttpStatusCode.Unauthorized);
                if (mode == "late-login") { requested.TrySetResult(); return await delayed.Task; }
                return Response(new { token = "isolated-token", user = new { id = "id", username = "本人" } });
            }
            check(request.Headers.Authorization?.Parameter == "isolated-token", "统计和班次使用本次会话认证");
            if (mode == "expired") return new(HttpStatusCode.Unauthorized);
            if (path.Contains("engineer-realtime"))
            {
                if (mode == "offline") throw new HttpRequestException("测试断网");
                if (mode == "timeout") throw new TaskCanceledException();
                return Response(new { success = true, updatedAt = now, engineers = new { rows = new[] { new { name = "本人", recep = 2, online = true } } }, assistants = new { rows = new[] { new { name = "助理", recep = 0, online = true } } } });
            }
            if (path == "/api/users") return mode == "users-failed" ? new(HttpStatusCode.ServiceUnavailable) : Response(new[] { new { id = "id", username = "本人", role = "engineer" } });
            if (mode == "schedule-failed") return new(HttpStatusCode.ServiceUnavailable);
            if (path.Contains("definitions")) return Response(new[] { new { shift_code = "B", shift_name = "B班", start_time = "16:00", end_time = "24:00" } });
            return Response(new[] { new { engineer_id = "id", schedule_date = TicketStatus.Date(now).ToString("yyyy-MM-dd") + "T00:00:00+08:00", shift_code = "B" } });
        }
        var handler = new Handler(Respond);
        await using var client = new TicketClient(directory, handler, () => now);
        mode = "invalid";
        try { await client.LoginAsync("本人", "test-only", false); throw new Exception("错误密码未拒绝"); }
        catch (IOException) { check(!client.SignedIn, "错误密码不建立会话"); }
        mode = "normal";
        await client.LoginAsync("本人", "test-only", true);
        check(client.Display(2).Reception.OnlineCount == 1 && client.Display(2).Shift.ActiveEnd != null && !client.ComparisonLoading, "真实客户端解析统计和班次，排除助理列表");
        var sessionFile = Path.Combine(directory, "ticket-session.dat");
        check(!Encoding.UTF8.GetString(File.ReadAllBytes(sessionFile)).Contains("isolated-token") && new TicketSessionStore(directory).Read()?.Token == "isolated-token", "DPAPI 文件不含明文令牌且当前用户可恢复");
        await using (var restored = new TicketClient(directory, new Handler(Respond), () => now))
        {
            await restored.StartAsync();
            check(restored.SignedIn && restored.Remembered && restored.Username == "本人", "重启服务从加密文件恢复身份，无需密码");
        }
        var scheduleCalls = calls.Count(x => x.Contains("/shifts/"));
        var userCalls = calls.Count(x => x == "/api/users");
        var beforeRoster = calls.Count;
        check(client.DutyRoster().People is [{ Name: "本人", Count: 2 }] && client.DutyRoster().People.Length == 1 && calls.Count == beforeRoster,
            "展开或重复读取值班名单仅使用缓存，不新增网络请求");
        mode = "offline"; await client.RefreshAsync();
        check(!client.Display(2).Reception.Available && client.Display(2).Shift.ActiveEnd != null && calls.Count(x => x.Contains("/shifts/")) == scheduleCalls, "统计断网不清除有效班次，也不增加排班轮询");
        check(client.DutyRoster().People is [{ Name: "本人", Count: null, Online: null }], "实际客户端统计失败仍可展示当班人员，不沿用旧接待量");
        mode = "timeout"; await client.RefreshAsync();
        check(!client.Display(2).Reception.Available && client.StatisticsError.Length > 0, "统计超时显示不可用");
        mode = "normal"; await client.RefreshAsync();
        check(client.Display(2).Reception.Available, "网络恢复后重新展示有效数据");
        now = now.AddHours(5); await client.RefreshAsync();
        check(calls.Count(x => x.Contains("/shifts/")) == scheduleCalls && calls.Count(x => x == "/api/users") == userCalls, "同日运行数小时仅更新统计，不重复读取月排班与人员映射");
        now = now.AddDays(1); mode = "schedule-failed";
        await client.RefreshAsync();
        check(client.Display(2).Reception.Available && client.Display(2).Shift.Title == "班次信息暂不可用", "日期变化时刷新班次，班次失败不影响有效统计");
        scheduleCalls = calls.Count(x => x.Contains("/shifts/"));
        now = now.AddMinutes(29); await client.RefreshAsync();
        check(calls.Count(x => x.Contains("/shifts/")) == scheduleCalls, "班次失败后半小时内不重复请求");
        now = now.AddMinutes(1); mode = "normal"; await client.RefreshAsync();
        check(calls.Count(x => x.Contains("/shifts/")) > scheduleCalls && client.ScheduleError == "", "半小时后重新读取班次并清除失败状态");
        now = now.AddDays(1); mode = "users-failed"; await client.RefreshAsync();
        check(client.Display(2).Reception.Available && client.Display(2).Shift.ActiveEnd != null && !client.Comparison().Available && client.UsersError.Length > 0 && !client.ComparisonLoading,
            "人员请求失败不清除本人班次与有效统计，比较暂停且报告原因");
        userCalls = calls.Count(x => x == "/api/users");
        now = now.AddMinutes(10); await client.RefreshAsync();
        check(calls.Count(x => x == "/api/users") == userCalls, "人员失败半小时内不重复请求");
        now = now.AddMinutes(20); mode = "normal"; await client.RefreshAsync();
        check(calls.Count(x => x == "/api/users") == userCalls + 1 && client.UsersError == "", "人员失败半小时后重试恢复映射");
        mode = "expired"; await client.RefreshAsync();
        check(!client.SignedIn && !File.Exists(sessionFile), "401 清除会话并停止使用旧数据");
        mode = "normal"; await client.LoginAsync("本人", "test-only", false);
        check(!File.Exists(sessionFile), "未记住登录时不持久化会话");
        await client.LogoutAsync();
        mode = "late-login";
        var login = client.LoginAsync("本人", "test-only", true);
        await requested.Task;
        var logout = client.LogoutAsync();
        delayed.SetResult(Response(new { token = "late-token", user = new { id = "id", username = "本人" } }));
        try { await login; } catch (OperationCanceledException) { }
        await logout;
        check(!client.SignedIn && !File.Exists(sessionFile), "退出期间迟到的登录响应不能写回会话");
    }
    private static HttpResponseMessage Response(object body) => new(HttpStatusCode.OK) { Content = JsonContent.Create(body) };
    private sealed class Handler(Func<HttpRequestMessage, Task<HttpResponseMessage>> respond) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken) => respond(request);
    }
}
