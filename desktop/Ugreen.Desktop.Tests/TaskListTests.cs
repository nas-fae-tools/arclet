using Ugreen.Desktop;

internal static class TaskListTests
{
    public static void Run(Action<bool, string> check)
    {
        const string sn = "X48002J56V00ED21";
        const string name = sn + "_linyue_iPhone 15 Pro Max_EDE5DB10-97FA-4FE9-9DF8-C940E43B2780_2026-12-02_06_36_20_Logs.zip";
        var compact = TaskName.From(name, " " + sn.ToLowerInvariant() + " ");
        check(compact.Leading == sn + " · linyue_iPhone 15 Pro Max" && compact.Trailing == " · 12-02 06:36:20.zip",
            "已确认 iOS 名称仅去 UUID 和 Logs 标记，保留描述原文、时间及扩展名");
        check(TaskName.From(name.Replace("_Logs.zip", "_Logs (2).zip"), sn).Trailing == " · 12-02 06:36:20 (2).zip",
            "同名避让序号保留，显示缩短不改变实际原名");
        foreach (var original in new[] { "firmware.tgz", "MainProcess_win32.zip", "macOS.zip", "unknown.zip",
            name.Replace("2026-12-02", "2026-02-30"), name.Replace("06_36_20", "25_36_20"),
            name.Replace("EDE5DB10", "ZZZZZZZZ"), name.Replace("_Logs", "_Other"), name.Replace("_06_36_20", "_06_36") })
            check(TaskName.From(original, sn) == new TaskName(original, ""), "未知或不完整格式保持完整原名：" + original);
        check(TaskName.From(name, "") == new TaskName(name, "") && TaskName.From(name, "OTHER") == new TaskName(name, ""),
            "名称不能反过来推断 SN，无可靠身份时保持原名");
        check(TaskPresentation.ResolveSerial("", " aBc ", "ABC") == "aBc" &&
            TaskPresentation.ResolveSerial("ABC", "OTHER") == "" && TaskPresentation.ResolveSerial(" ", "") == "",
            "设备身份忽略首尾空白和大小写，冲突与未知均不关联");
        check(TaskPresentation.ResolveSerial("", sn, "") == sn && TaskPresentation.ResolveSerial("OTHER", sn, "") == "",
            "核心空快照不抹去按需读取证据，后续身份冲突仍拒绝关联");

        var time = new DateTime(2026, 12, 2, 12, 0, 0);
        var records = Enumerable.Range(0, 8).Select(i => new TaskPresentation.Entry("ios-" + i, "ios-" + i,
            TaskState.Succeeded, true, time.AddMinutes(-i), 0, sn)).ToList();
        records.Add(new("pc", "pc", TaskState.Succeeded, false, time.AddMinutes(-20), 1, sn.ToLowerInvariant()));
        records.Add(new("firmware", "firmware", TaskState.Running, false, time, 2, sn));
        records.Add(new("other", "other", TaskState.Running, false, time, 3, "OTHER"));
        records.Add(new("unknown", "unknown", TaskState.Failed, false, time, 4));
        var recent = TaskPresentation.Visible(records, "", 5, false, false);
        check(recent.Length == 8 && recent.Count(e => e.Historical || e.State == TaskState.Succeeded) == 5,
            "普通列表仍限制最近成功结果，所有活动与失败任务可见");
        var filtered = TaskPresentation.Visible(records, " " + sn + " ", 5, false, false);
        check(filtered.Length == 10 && filtered[0].Id == "firmware" && filtered.Any(e => e.Id == "pc") &&
            filtered.All(e => e.Serial.Equals(sn, StringComparison.OrdinalIgnoreCase)),
            "同设备筛选覆盖多类型及超过最近数量的历史，未知与其他设备不混入");
        var next = new TaskPresentation.Entry("new", "new", TaskState.Waiting, false, time.AddMinutes(1), 5, sn);
        records.Add(next);
        check(TaskPresentation.Visible(records, sn, 5, false, false).Any(e => e.Id == "new") && records.Any(e => e.Id == "other"),
            "新匹配任务自动进入筛选，其他设备仍保留在底层集合运行");
        records.RemoveAll(e => e.Id == "pc");
        check(TaskPresentation.Visible(records, sn, 5, true, true).All(e => e.Id != "pc") &&
            TaskPresentation.Visible(records, "absent", 5, true, false).Length == 0,
            "移除或清理的记录不会因筛选复活，空设备返回空集合");
        check(TaskPresentation.Visible(records, "", 5, true, false).Length == records.Count &&
            TaskPresentation.Visible(records, "", 5, false, false).Length == 9,
            "返回全部沿用原先的全部或最近状态，筛选不修改底层记录");
    }
}
