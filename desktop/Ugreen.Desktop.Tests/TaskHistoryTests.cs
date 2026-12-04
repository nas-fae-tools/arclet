using System.Diagnostics;
using System.Collections.ObjectModel;
using Ugreen.Desktop;

internal static class TaskHistoryTests
{
    private sealed class Row(TaskPresentation.Entry entry) { public string Id => entry.Id; }
    private static TaskPresentation.Entry[] History(int count) => Enumerable.Range(0, count).Select(i =>
        new TaskPresentation.Entry("history-" + i, Path.Combine(Path.GetTempPath(), "history-" + i),
            TaskState.Succeeded, true, new DateTime(2026, 12, 4).AddSeconds(i), 0, i % 2 == 0 ? "A" : "B")).ToArray();

    public static void Run(Action<bool, string> check)
    {
        TaskRelatedHistoryTests.Run(check);
        foreach (var count in new[] { 0, 49, 50, 51, 100, 101 })
        foreach (var oldest in new[] { false, true })
        {
            var view = new TaskHistoryView();
            var records = History(count);
            var rows = view.Update(records, "", oldest);
            check(rows.Length == Math.Min(50, count), $"{count}条历史、正序={oldest}：首批最多50条");
            var loaded = rows.Length;
            while (view.Append())
            {
                var next = Math.Min(loaded + 50, count);
                check(view.Visible.Length == next, "每次追加50条，末批仅追加剩余记录");
                loaded = next;
            }
            check(loaded == count && !view.Append() && view.Visible.Select(e => e.Id).Distinct().Count() == count,
                "连续追加到末尾无遗漏、重复及额外加载");
            check(view.Visible.SequenceEqual(oldest ? records : records.Reverse()), "分批沿用完整列表的正反时间顺序");
        }

        var history = History(201).ToList();
        var active = new TaskPresentation.Entry("active", Path.Combine(Path.GetTempPath(), "active"), TaskState.Running,
            false, DateTime.Now, 1, "A");
        history.Add(active);
        history.Add(active with { Id = "waiting", Output = active.Output + "-waiting", State = TaskState.Waiting });
        history.Add(active with { Id = "failed", Output = active.Output + "-failed", State = TaskState.Failed });
        history.Add(active with { Id = "interrupted", Output = active.Output + "-interrupted", State = TaskState.Interrupted });
        var batches = new TaskHistoryView();
        var first = batches.Update(history, "", false);
        check(first.Length == 54 && first[0].Id == "active" && first[1].Id == "waiting", "运行、等待、失败和中断不占历史名额");
        batches.Append();
        var loadedIds = batches.Visible.Select(e => e.Id).ToHashSet();
        check(batches.Update(history, "", false).Length == 104, "普通刷新不重置加载范围");
        history[201] = active with { State = TaskState.Succeeded };
        history.Add(active with { Id = "instant", Output = active.Output + "-instant", State = TaskState.Succeeded });
        var completed = batches.Update(history, "", false);
        check(loadedIds.IsSubsetOf(completed.Select(e => e.Id)) && completed.Length == 105,
            "完成及直接到达的成功事件进入列表，不挤掉已加载历史");
        var retainedRows = completed.ToDictionary(e => e.Id, e => new Row(e));
        var displayed = new ObservableCollection<Row>(completed.Select(e => retainedRows[e.Id]));
        var additionsOnly = true;
        displayed.CollectionChanged += (_, e) => additionsOnly &= e.Action == System.Collections.Specialized.NotifyCollectionChangedAction.Add;
        batches.Append();
        var appendedRows = batches.Visible.Select(e => retainedRows.TryGetValue(e.Id, out var row) ? row : new Row(e)).ToArray();
        TaskPresentation.UpdateVisible(displayed, appendedRows, row => row.Id);
        check(additionsOnly && displayed.Count == completed.Length + 50 && retainedRows.Values.All(displayed.Contains),
            "追加只插入新对象，不重建已有行或发出Reset，为选择和焦点保留原对象");
        var beforeFilter = batches.Visible.Select(e => e.Id).ToArray();
        var filtered = batches.Update(history, " a ", false);
        check(filtered.Count(e => e.Historical || e.State == TaskState.Succeeded) == 50 && batches.TotalCount == history.Count(e => e.Serial == "A"),
            "首次设备筛选独立从50条开始，总数包括尚未加载的匹配记录");
        batches.Append();
        check(batches.Update(history, "", false).Select(e => e.Id).SequenceEqual(beforeFilter), "返回全部恢复原加载范围");
        check(batches.Update(history, "A", false).Count(e => e.Historical || e.State == TaskState.Succeeded) == 100, "再次进入设备恢复该设备加载范围");
        var removed = filtered.First(e => e.Historical);
        history.RemoveAll(e => e.Id == removed.Id);
        check(batches.Update(history, "A", false).All(e => e.Id != removed.Id), "移除、删除或清理后不会恢复旧行");
        var rerun = history.First(e => e.Historical);
        history.Add(rerun with { Id = "rerun", State = TaskState.Waiting, Historical = false, Order = 2 });
        var representatives = TaskPresentation.Select(history);
        check(batches.Update(representatives, "", false).Any(e => e.Id == "rerun") &&
            batches.Visible.All(e => e.Id != rerun.Id), "重新分析复用输出身份，保留当前代表项与任务保护");
        check(batches.Update(representatives, "", true).Count(e => e.Historical || e.State == TaskState.Succeeded) == 50,
            "切换顺序清空批次并按新顺序重新取首批");
        check(batches.Update(representatives, "A", true).Count(e => e.Historical || e.State == TaskState.Succeeded) == 50,
            "切换顺序同时重置未激活设备的旧加载范围");
        var pruned = new TaskHistoryView();
        var oldRows = pruned.Update(History(101), "", false);
        var afterRemoval = History(101).Where(e => oldRows.All(old => old.Id != e.Id)).ToArray();
        check(pruned.Update(afterRemoval, "", false).Length == 50 && pruned.Visible.All(e => !oldRows.Contains(e)),
            "删除整个首批后补入现存记录，保持后续历史可滚动且不复活被删除项");
        var outputIdentity = new TaskHistoryView();
        var identityRows = History(101);
        outputIdentity.Update(identityRows, "", false);
        outputIdentity.Append();
        var restored = identityRows.Select(e => e with { Id = e.Id + "-restored", Output = e.Output.ToUpperInvariant() + Path.DirectorySeparatorChar }).ToArray();
        check(outputIdentity.Update(restored, "", false).Length == 100, "核心恢复更换ID及路径大小写、尾分隔符不丢失已加载输出身份");

        // 后台样本只记录耗时，不用机器相关阈值充当产品性能门槛。
        foreach (var count in new[] { 1000, 10000 })
        {
            var records = History(count);
            var view = new TaskHistoryView();
            var items = records.ToDictionary(e => e.Id, e => new Row(e));
            var visible = new ObservableCollection<Row>();
            var changes = 0;
            visible.CollectionChanged += (_, _) => changes++;
            var timer = Stopwatch.StartNew();
            var rows = view.Update(TaskPresentation.Select(records), "", false);
            TaskPresentation.UpdateVisible(visible, rows.Select(e => items[e.Id]).ToArray(), row => row.Id);
            var initialMs = timer.Elapsed.TotalMilliseconds;
            timer.Restart();
            view.Append();
            TaskPresentation.UpdateVisible(visible, view.Visible.Select(e => items[e.Id]).ToArray(), row => row.Id);
            var appendMs = timer.Elapsed.TotalMilliseconds;
            var beforeRefresh = changes;
            timer.Restart();
            var unchanged = view.Update(TaskPresentation.Select(records), "", false);
            TaskPresentation.UpdateVisible(visible, unchanged.Select(e => items[e.Id]).ToArray(), row => row.Id);
            var refreshMs = timer.Elapsed.TotalMilliseconds;
            check(rows.Length == 50 && unchanged.Length == 100 && visible.Count == 100 && changes == beforeRefresh,
                $"{count}条样本首批50、追加50，无变化刷新无集合事件");
            Console.WriteLine($"历史性能 {count}条：首次投影 {initialMs:F3} ms，追加 {appendMs:F3} ms，无变化刷新 {refreshMs:F3} ms");
        }
    }
}
