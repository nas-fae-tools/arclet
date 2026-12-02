using System.Collections.ObjectModel;
using Ugreen.Desktop;

internal static class TaskPresentationTests
{
    public static void Run(Action<bool, string> check)
    {
        CheckCloudHandoff(check);
        var presentation = new TaskPresentation();
        var now = DateTime.Now;
        const string output = @"C:\日志A\diag_same";
        TaskPresentation.Entry Entry(string id, TaskState state, bool historical = false, string path = output) =>
            new(id, path, state, historical, now, presentation.Observe(id, state, historical));
        string[] Selected(params TaskPresentation.Entry[] entries) => TaskPresentation.Select(entries).Select(entry => entry.Id).ToArray();

        var history = Entry("history", TaskState.Succeeded, true);
        var waiting = Entry("first", TaskState.Waiting, path: @"c:/日志a/DIAG_SAME/.");
        check(Selected(history, waiting).SequenceEqual(["first"]), "重新分析获准等待后，同目录只展示当前任务，兼容大小写与分隔符");
        var running = Entry("first", TaskState.Running);
        var next = Entry("second", TaskState.Waiting);
        check(Selected(history, running, next).SequenceEqual(["first"]), "同目录有后续排队项时，仍展示正在执行的任务");
        var succeeded = Entry("first", TaskState.Succeeded);
        check(Selected(history, succeeded, next).SequenceEqual(["second"]), "执行完成后，同目录切换到尚在等待的当前任务");
        var failed = Entry("second", TaskState.Failed);
        check(Selected(history, succeeded, failed).SequenceEqual(["second"]), "重新分析失败仅显示本次失败，旧成功不恢复为代表项");

        var beforeSnapshot = presentation.Observe("first", TaskState.Succeeded, false);
        check(beforeSnapshot == succeeded.Order && Selected(succeeded with { Time = now.AddDays(1), Order = beforeSnapshot }, failed)
            .SequenceEqual(["second"]), "旧任务快照及处理时间变化不会抢回最新失败的展示");
        var retry = Entry("second", TaskState.Waiting);
        check(retry.Order > failed.Order && Selected(succeeded, retry).SequenceEqual(["second"]), "自动重试保留任务 ID，并重新进入当前等待状态");
        var retryRunning = Entry("second", TaskState.Running);
        var interrupted = Entry("second", TaskState.Interrupted);
        check(interrupted.Order == retryRunning.Order && Selected(succeeded, interrupted).SequenceEqual(["second"]), "核心中断仅显示本次中断，保留会话顺序");
        check(presentation.Observe("second", TaskState.Interrupted, false) == interrupted.Order &&
            Selected(Entry("restored-history", TaskState.Succeeded, true), interrupted).SequenceEqual(["second"]), "核心恢复的历史与重复快照不覆盖保留的本次任务");

        var final = Entry("third", TaskState.Running);
        final = Entry("third", TaskState.Succeeded);
        check(Selected(history, failed, interrupted, final).SequenceEqual(["third"]), "连续重新分析成功后只保留最新成功的展示");
        var old = succeeded with { Order = presentation.Observe("first", TaskState.Succeeded, false) };
        check(Selected(old, final).SequenceEqual(["third"]), "旧任务的迟到快照不会得到新的会话顺序");
        var other = Entry("other-directory", TaskState.Succeeded, path: @"C:\日志B\diag_same");
        check(Selected(final, other).Length == 2, "不同目录里的同名日志包独立展示");

        var earlierRetry = Entry("retry-earlier", TaskState.Failed);
        var laterFailure = Entry("fourth", TaskState.Failed);
        earlierRetry = Entry("retry-earlier", TaskState.Running);
        earlierRetry = Entry("retry-earlier", TaskState.Succeeded);
        check(Selected(laterFailure, earlierRetry).SequenceEqual(["retry-earlier"]), "旧失败任务真正自动重试后，新生成的结果能够成为当前代表项");
        check(presentation.Observe("fourth", TaskState.Waiting, false, false) == laterFailure.Order &&
            presentation.Observe("fourth", TaskState.Waiting, false) > laterFailure.Order, "快照不推进顺序，随后真实入队事件仍能推进顺序");
        check(!TaskPresentation.CanApply(TaskState.Succeeded, 1, TaskState.Running, 1) &&
            !TaskPresentation.CanApply(TaskState.Interrupted, 1, TaskState.Waiting, 1), "迟到快照不能把成功或中断任务恢复为活动状态");
        check(!TaskPresentation.CanApply(TaskState.Running, 2, TaskState.Failed, 1) &&
            !TaskPresentation.CanApply(TaskState.Failed, 2, TaskState.Running, 2), "旧处理次数及同次运行快照不能回退当前失败状态");
        check(TaskPresentation.CanApply(TaskState.Failed, 2, TaskState.Waiting, 2) &&
            TaskPresentation.CanApply(TaskState.Waiting, 2, TaskState.Running, 3), "自动重试仍可在同 ID 下入队并开始下一次处理");
        check(!TaskPresentation.CanApply(TaskState.Failed, 2, TaskState.Waiting, 2, false) &&
            !TaskPresentation.CanApply(TaskState.Running, 2, TaskState.Waiting, 2, false), "迟到等待快照不能回退失败或正在执行的任务");
        check(!TaskPresentation.CanApply(TaskState.Waiting, 2, TaskState.Running, 2, false) &&
            !TaskPresentation.CanApply(TaskState.Waiting, 2, TaskState.Failed, 2, false), "重新入队后，旧运行或失败快照不能覆盖当前等待状态");
        presentation.Remove("fourth");
        presentation.Observe("fourth", TaskState.Failed, false, false);
        presentation.Remove("not-yet-seen");
        presentation.Observe("not-yet-seen", TaskState.Succeeded, true);
        check(presentation.IsRemoved("fourth") && presentation.IsRemoved("not-yet-seen"), "移除标记拦截迟到快照，包括移除事件先于首次任务快照的情况");
        var newAnalysis = Entry("new-analysis", TaskState.Waiting);
        check(!presentation.IsRemoved(newAnalysis.Id) && Selected(history, newAnalysis).SequenceEqual(["new-analysis"]), "移除旧 ID 后仍能使用新 ID 重新分析同一目录");
        check(TaskPresentation.OutputKey(@"c:\日志A\DIAG_SAME\", "source-archive") ==
            TaskPresentation.OutputKey(@"c:\日志A\DIAG_SAME", "source-directory"), "归档或改为目录分析沿用完整输出目录归属");
    }

    private sealed class Row(string key) { public string Key { get; set; } = key; }
    private static void CheckCloudHandoff(Action<bool, string> check)
    {
        var download = new Row("cloud:download");
        var core = new Row("output:core");
        var other = new Row("output:other");
        var visible = new ObservableCollection<Row> { download, other };
        var uniqueDuringChange = true;
        visible.CollectionChanged += (_, _) => uniqueDuringChange &= visible.Distinct().Count() == visible.Count;
        // 核心 task 事件可以先于下载 enqueue 的响应到达，此时下载行尚未取得核心归属。
        TaskPresentation.UpdateVisible(visible, [core, download, other], r => r.Key);
        download.Key = core.Key;
        TaskPresentation.UpdateVisible(visible, [core, other], r => r.Key);
        check(uniqueDuringChange && visible.SequenceEqual(new[] { core, other }),
            "核心事件先于下载绑定时，同一任务始终只出现一次，避免 WinUI 自动化兄弟节点形成循环");
        var changes = 0;
        visible.CollectionChanged += (_, _) => changes++;
        TaskPresentation.UpdateVisible(visible, [core, other], r => r.Key);
        check(changes == 0 && visible.SequenceEqual(new[] { core, other }), "重复快照不再次替换或复制已接续的核心行");
        var next = new Row(core.Key);
        check(TaskPresentation.UpdateVisible(visible, [next, other], r => r.Key) && visible.SequenceEqual(new[] { next, other }),
            "同输出目录的新代表项仍能接替原行，保留无关任务及目标顺序");
        TaskPresentation.UpdateVisible(visible, [other, next], r => r.Key);
        check(uniqueDuringChange && visible.SequenceEqual(new[] { other, next }), "任务重排只移动已有对象，变更期间也不产生重复项");
    }
}
