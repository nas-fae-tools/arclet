using System.Collections.ObjectModel;

namespace Ugreen.Desktop;

public enum TaskState { Waiting, Running, Succeeded, Failed, Interrupted }

/// <summary>
/// 仅管理任务列表的展示归属，不合并核心任务、日志或操作资格。
/// 同一输出目录只投影当前一项；顺序保存在窗口会话内，避免处理时间更新或旧快照抢回展示。
/// 自动重试重新进入等待/运行时推进顺序，历史恢复与重复快照不推进；核心恢复沿用本会话顺序。
/// </summary>
internal sealed class TaskPresentation
{
    internal readonly record struct Entry(string Id, string Output, TaskState State, bool Historical, DateTime Time, long Order, string Serial = "");
    private readonly Dictionary<string, (TaskState State, long Order)> _observed = [];
    private long _sequence;

    public long Observe(string id, TaskState state, bool historical, bool activityEvent = true)
    {
        var known = _observed.TryGetValue(id, out var previous);
        if (known && (previous.Order < 0 || !activityEvent)) return previous.Order;
        var order = previous.Order;
        if (!historical && (!known || previous.State != state && state is TaskState.Waiting or TaskState.Running))
            order = ++_sequence;
        _observed[id] = (state, order);
        return order;
    }

    // 核心移除是该 ID 的最终决定；删除前采集的快照即使迟到也不能重新添加它。
    // 标记仅留在窗口会话内，新的手动分析使用新 ID，因此不会被旧结果的移除阻止。
    public void Remove(string id) => _observed[id] = (default, -1);
    public bool IsRemoved(string id) => _observed.TryGetValue(id, out var observed) && observed.Order < 0;

    // 手动重新分析使用新 ID；同 ID 的成功/中断不会重新运行，自动重试的处理次数只能增加。
    // 已知任务的状态转换由有序事件驱动，快照只补充同状态信息，避免重新入队后又显示旧运行/失败。
    // 利用已有状态和 attempt 拒绝回退生命周期，不增加管道字段或持久化版本。
    public static bool CanApply(TaskState previous, int previousAttempt, TaskState state, int? attempt, bool activityEvent = true) =>
        (!attempt.HasValue || attempt.Value >= previousAttempt) &&
        (activityEvent || state == previous) &&
        (previous != TaskState.Succeeded || state == TaskState.Succeeded) &&
        (previous != TaskState.Interrupted || state is not (TaskState.Waiting or TaskState.Running)) &&
        (previous != TaskState.Failed || state != TaskState.Running || !attempt.HasValue || attempt.Value > previousAttempt);

    public static string OutputKey(string output, string id) => string.IsNullOrEmpty(output)
        ? id : Path.TrimEndingDirectorySeparator(Path.GetFullPath(output));

    public static string ResolveSerial(params string[] sources)
    {
        var known = sources.Select(s => s.Trim()).Where(s => s.Length > 0).Distinct(StringComparer.OrdinalIgnoreCase).Take(2).ToArray();
        return known.Length == 1 ? known[0] : "";
    }

    // 先按输出目录核定代表行，再做设备筛选；设备不会替代核心任务或去重主键。
    public static Entry[] Visible(IEnumerable<Entry> entries, string serial, int recentCount, bool showAll, bool oldestFirst)
    {
        var rows = entries.ToArray();
        serial = serial.Trim();
        if (serial.Length > 0) rows = rows.Where(e => e.Serial.Trim().Equals(serial, StringComparison.OrdinalIgnoreCase)).ToArray();
        else if (!showAll)
        {
            var recent = rows.Where(Result).OrderByDescending(e => e.Time).ThenBy(e => e.Output, StringComparer.OrdinalIgnoreCase)
                .Take(recentCount).Select(e => e.Id).ToHashSet(StringComparer.OrdinalIgnoreCase);
            rows = rows.Where(e => !Result(e) || recent.Contains(e.Id)).ToArray();
        }
        return rows.OrderBy(e => e.State == TaskState.Running ? 0 : e.State == TaskState.Waiting ? 1 : 2)
            .ThenBy(e => oldestFirst ? e.Time.Ticks : -e.Time.Ticks).ThenBy(e => e.Output, StringComparer.OrdinalIgnoreCase).ToArray();
        static bool Result(Entry e) => e.Historical || e.State == TaskState.Succeeded;
    }

    // 核心事件可能先于下载绑定到达，两行此时已同时存在。不能直接 SetItem 替换下载行：
    // 那会把同一核心对象放入两次，WinUI 的自动化兄弟节点遍历可能因此循环并卡住 UI。
    // 先移除失效行，再移动或插入目标项；包括 CollectionChanged 回调期间也不能出现重复对象。
    public static bool UpdateVisible<T>(ObservableCollection<T> visible, T[] ordered, Func<T, string> key) where T : class
    {
        var byOutput = ordered.ToDictionary(key, StringComparer.OrdinalIgnoreCase);
        var replaced = visible.Any(item => byOutput.TryGetValue(key(item), out var replacement) && item != replacement);
        var desired = ordered.ToHashSet();
        var seen = new HashSet<T>();
        for (var i = 0; i < visible.Count; i++)
            if (!desired.Contains(visible[i]) || !seen.Add(visible[i])) visible.RemoveAt(i--);
        for (var i = 0; i < ordered.Length; i++)
        {
            var existing = visible.IndexOf(ordered[i]);
            if (existing < 0) visible.Insert(i, ordered[i]);
            else if (existing != i) visible.Move(existing, i);
        }
        return replaced;
    }

    public static Entry[] Select(IEnumerable<Entry> entries) => entries
        .GroupBy(entry => OutputKey(entry.Output, entry.Id), StringComparer.OrdinalIgnoreCase)
        .Select(group => group.OrderBy(entry => entry.State == TaskState.Running ? 0 : entry.State == TaskState.Waiting ? 1 : entry.Historical ? 3 : 2)
            .ThenByDescending(entry => entry.Order).ThenByDescending(entry => entry.Time)
            .ThenBy(entry => entry.Id, StringComparer.Ordinal).First()).ToArray();
}
