using System.Collections.ObjectModel;
using System.Diagnostics;
using Ugreen.Desktop;

internal static class TaskRelatedHistoryTests
{
    private sealed record DisplayRow(string Id);
    private static TaskPresentation.Entry[] Logs(int count, string serial = "DEVICE-A", string type = "固件", int start = 0) =>
        Enumerable.Range(start, count).Select(i => new TaskPresentation.Entry("related-" + i,
            Path.Combine(Path.GetTempPath(), "related-" + i), TaskState.Succeeded, true,
            new DateTime(2026, 12, 4).AddMinutes(i), 0, serial, type)).ToArray();
    private static string Tail(TaskHistoryView view) => view.Visible.Last(e => view.IsExpandableTail(e.Id)).Id;

    public static void Run(Action<bool, string> check)
    {
        foreach (var oldest in new[] { false, true })
        foreach (var count in new[] { 0, 1, 2, 49, 50, 51, 100, 101 })
        {
            var logs = Logs(count);
            var view = new TaskHistoryView();
            var visible = view.Update(logs, "", oldest);
            check(visible.Length == Math.Min(1, count), $"同设备同类型{count}份：默认只显示最新普通日志行");
            if (count == 0) { check(!view.HasMore && !view.Append(), "空列表没有额外追加"); continue; }
            var anchor = logs[^1];
            check(visible[0] == anchor && view.Details(anchor.Id).Count == count && view.TotalCount == count,
                "双向排序都选时间最大的代表，份数包含未加载历史");
            if (count == 1) { check(!view.Toggle(anchor.Id) && !view.Details(anchor.Id).CanExpand, "单份不显示可展开入口"); continue; }
            check(view.Toggle(anchor.Id) && view.Visible.Length == 1 + Math.Min(50, count - 1), "首次展开最多追加50份旧记录");
            var loaded = view.Visible.Select(e => e.Id).ToArray();
            view.Toggle(anchor.Id);
            check(view.Visible.Length == 1 && !view.HasMore, "收起不会自动加载隐藏历史");
            check(!view.Details(anchor.Id).GroupExpanded, "收起后清除同组展开呼应资格");
            view.Toggle(anchor.Id);
            check(view.Visible.Select(e => e.Id).SequenceEqual(loaded), "再次展开保留已加载范围及顺序");
            while (view.Visible.Any(e => view.IsExpandableTail(e.Id)))
            {
                var before = view.Visible.Length;
                check(view.AppendAt(Tail(view)) && view.Visible.Length == Math.Min(count, before + 50), "区段追加每次最多50份");
            }
            check(view.Visible.Length == count && view.Visible.Select(e => e.Id).Distinct().Count() == count && !view.HasMore,
                "连续追加到末尾无遗漏、重复或额外加载");
            check(view.Visible.Skip(1).SequenceEqual(oldest ? logs[..^1] : logs[..^1].Reverse()), "旧记录遵守当前排序方向");
            check(view.Visible.Skip(1).All(e => view.Details(e.Id).GroupKey == view.Details(anchor.Id).GroupKey && view.Details(e.Id).GroupExpanded && view.Details(e.Id).Count == 0), "仅代表行显示份数，平铺历史保留共同关联和展开状态");
        }

        var two = Logs(2);
        var mixed = two.Concat(Logs(1, "DEVICE-A", "iOS", 10)).Concat(Logs(1, "DEVICE-B", "固件", 20))
            .Concat(Logs(2, "", "固件", 30)).Concat(Logs(2, "DEVICE-A", "", 40)).ToArray();
        var typed = new TaskHistoryView();
        check(typed.Update(mixed, "", false).Length == 7, "不同SN、不同类型、身份或类型未知不折叠混入");
        check(typed.Details(two[1].Id).GroupKey != typed.Details(mixed[2].Id).GroupKey &&
            typed.Details(two[1].Id).GroupKey != typed.Details(mixed[3].Id).GroupKey, "同组呼应不能跨类型或串到其他设备");
        var alias = new TaskHistoryView();
        alias.Update([two[0], two[1] with { Serial = " device-a ", LogType = "固件" }], "", false);
        check(alias.Visible.Length == 1 && alias.Details(two[1].Id).Count == 2, "可靠SN忽略大小写和首尾空白");
        alias.Update([two[0] with { LogType = "ios" }, two[1] with { LogType = "iOS" }], "", false);
        check(alias.Visible.Length == 1, "类型沿用现有明确平台名称规范化");
        var tie = new TaskHistoryView();
        var tied = two.Select(e => e with { Time = two[0].Time }).ToArray();
        var chosen = tie.Update(tied, "", false).Single();
        check(tie.Update(tied.Reverse(), "", false).Single() == chosen && tie.Update(tied, "", true).Single() == chosen,
            "同时间按规范化输出身份稳定选代表，不依赖快照顺序");

        var manyDevices = Enumerable.Range(0, 101).SelectMany(i => Logs(2, "SN-" + i, "固件", i * 2)).ToArray();
        var top = new TaskHistoryView();
        check(top.Update(manyDevices, "", false).Length == 50 && top.TotalCount == 202, "首批是50条最新代表，其他设备不会被同设备旧包挡住");
        top.Append(); check(top.Visible.Length == 100, "主列表追加50条代表");
        top.Append(); check(top.Visible.Length == 101 && !top.Append(), "主列表末批只追加剩余代表");
        var beforeFilter = top.Visible.ToArray();
        var firstDevice = beforeFilter[0];
        top.Toggle(firstDevice.Id);
        var expandedAll = top.Visible.ToArray();
        top.Update(manyDevices, firstDevice.Serial, false);
        check(top.Visible.Length == 1 && top.TotalCount == 2, "同设备筛选独立从收起状态开始，总数覆盖全部类型及历史");
        top.Toggle(firstDevice.Id);
        top.Update(manyDevices, "", false, [firstDevice.Id]);
        check(top.Visible.SequenceEqual(expandedAll), "返回全部恢复原展开范围");
        top.Update(manyDevices, "SN-1", false);
        top.Update(manyDevices, "", false);
        check(top.Visible.SequenceEqual(expandedAll), "无关设备切换不改变原加载范围");

        var lifecycle = new TaskHistoryView();
        var old = Logs(101);
        lifecycle.Update(old, "", false);
        lifecycle.Toggle(old[^1].Id);
        var oldVisible = lifecycle.Visible.Select(e => e.Id).ToHashSet();
        var newer = Logs(1, start: 101)[0] with { Historical = false };
        var temporarilyClosed = new TaskHistoryView();
        temporarilyClosed.Update(old, "", false);
        temporarilyClosed.Toggle(old[^1].Id);
        var previouslySeen = temporarilyClosed.Visible.Select(e => e.Id).ToHashSet();
        temporarilyClosed.Toggle(old[^1].Id);
        temporarilyClosed.Update(old.Append(newer), "", false);
        temporarilyClosed.Toggle(newer.Id);
        check(previouslySeen.IsSubsetOf(temporarilyClosed.Visible.Select(e => e.Id)),
            "收起期间新日志成为代表，再次展开仍保留之前看过的旧代表及历史");
        lifecycle.Update(old.Append(newer), "", false);
        check(oldVisible.IsSubsetOf(lifecycle.Visible.Select(e => e.Id)) && lifecycle.Visible[0] == newer,
            "新完成成为代表，已展开的旧代表和历史不被挤掉");
        lifecycle.Toggle(newer.Id);
        lifecycle.Update(old.Append(newer), "", false, [old[^1].Id]);
        check(lifecycle.Visible.Any(e => e.Id == old[^1].Id) && lifecycle.Details(newer.Id).Expanded,
            "保护原输出选择与焦点，不能转交给新代表");
        lifecycle.Toggle(newer.Id);
        lifecycle.Update(old.Append(newer), "", false, [old[^1].Id.ToUpperInvariant()]);
        check(lifecycle.Visible.Any(e => e.Id == old[^1].Id), "输出身份大小写变化不影响选择保护");
        var removedId = old[^1].Id;
        var remaining = old.Where(e => e.Id != removedId).Append(newer).ToArray();
        lifecycle.Update(remaining, "", false);
        check(lifecycle.Visible.All(e => e.Id != removedId) && lifecycle.Details(newer.Id).Count == 101, "移除或删除立即扣减份数且不恢复旧行");
        var restored = remaining.Select(e => e with { Id = e.Id + "-restored", Output = e.Output.ToUpperInvariant() + Path.DirectorySeparatorChar }).ToArray();
        var restoredCount = lifecycle.Visible.Length;
        lifecycle.Update(restored, "", false);
        check(lifecycle.Visible.Length == restoredCount, "核心恢复更换任务ID不丢失按输出身份保存的展开范围");

        var busy = new TaskHistoryView();
        var states = new[] { TaskState.Running, TaskState.Waiting, TaskState.Failed, TaskState.Interrupted };
        var pinned = states.Select((state, i) => Logs(1, start: 200 + i)[0] with { State = state, Historical = false }).ToArray();
        busy.Update(two.Concat(pinned), "", false);
        var latest = pinned[^1];
        check(busy.Visible.Length == 4 && pinned.All(busy.Visible.Contains) && busy.Details(latest.Id).Count == 6,
            "运行、等待、本次失败中断常驻且计入总份数");
        busy.Toggle(latest.Id);
        check(busy.Visible.Length == 6 && busy.Visible.Select(e => e.Id).Distinct().Count() == 6, "展开不重复常驻任务");
        busy.Update(pinned, "", false);
        check(busy.Visible.Length == 4 && !busy.Details(latest.Id).CanExpand && busy.Details(latest.Id).Count == 4,
            "没有可收起历史时只显示份数，不显示箭头");

        var rerun = two[1] with { Id = "rerun", Historical = false, State = TaskState.Waiting, Order = 1 };
        var representatives = TaskPresentation.Select(two.Append(rerun));
        var merged = new TaskHistoryView();
        merged.Update(representatives, "", false);
        check(merged.TotalCount == 2 && merged.Visible.All(e => e.Id != two[1].Id), "先做输出代表项合并，重新分析不重复计数");
        var cloud = two[0] with { Id = "cloud", Output = "", Historical = false };
        merged.Update([cloud, two[1]], "", false);
        merged.Update(two, "", false);
        check(merged.TotalCount == 2 && merged.Visible.Select(e => e.Id).Distinct().Count() == merged.Visible.Length,
            "下载交接核心后仍是一份，旧云端展示行不残留");
        merged.Update([two[1]], "", false);
        check(merged.Visible.Length == 1 && merged.Details(two[1].Id).Count == 1 && !merged.Details(two[1].Id).CanExpand,
            "只剩一份时恢复普通单行，不残留份数箭头");
        merged.Update([], "", false);
        check(merged.TotalCount == 0 && merged.Visible.Length == 0 && !merged.HasMore, "全部移除后清除折叠与追加入口");

        foreach (var count in new[] { 1000, 10000 })
        {
            var records = Logs(count);
            var watch = Stopwatch.StartNew();
            var view = new TaskHistoryView();
            view.Update(records, "", false);
            var first = watch.Elapsed.TotalMilliseconds;
            watch.Restart(); view.Toggle(records[^1].Id); var expand = watch.Elapsed.TotalMilliseconds;
            watch.Restart(); view.AppendAt(Tail(view)); var append = watch.Elapsed.TotalMilliseconds;
            var objects = view.Visible.ToDictionary(e => e.Id, e => new DisplayRow(e.Id));
            var displayed = new ObservableCollection<DisplayRow>(view.Visible.Select(e => objects[e.Id]));
            var events = 0; displayed.CollectionChanged += (_, _) => events++;
            watch.Restart();
            view.Update(records, "", false);
            TaskPresentation.UpdateVisible(displayed, view.Visible.Select(e => objects[e.Id]).ToArray(), e => e.Id);
            var refresh = watch.Elapsed.TotalMilliseconds;
            check(displayed.Count == 101 && events == 0 && view.Details(records[^1].Id).Count == count,
                $"{count}份同设备历史：首批一行，展开50、追加50，无变化刷新无集合事件");
            Console.WriteLine($"折叠性能样本 {count}：首次 {first:F3} ms，展开 {expand:F3} ms，追加 {append:F3} ms，无变化刷新 {refresh:F3} ms");
        }
    }
}
