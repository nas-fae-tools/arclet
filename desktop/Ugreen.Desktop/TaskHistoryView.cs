namespace Ugreen.Desktop;

/// <summary>
/// 窗口内的两层历史投影：首批加载最新代表行，展开后按输出身份加载其余历史。
/// 这里只折叠展示，不合并核心任务或文件操作资格；追加不访问核心或文件系统。
/// </summary>
internal sealed class TaskHistoryView
{
    private const int BatchSize = 50;
    internal readonly record struct Decoration(int Count, bool CanExpand, bool Expanded, string GroupKey, bool GroupExpanded);
    private sealed record Row(TaskPresentation.Entry Entry, string Key);
    private sealed record Related(string Key, Row Anchor, Row[] Members, Row[] Children);
    private sealed class Fold
    {
        public bool Expanded;
        public readonly HashSet<string> Loaded = new(StringComparer.OrdinalIgnoreCase);
    }
    private sealed class Scope
    {
        public readonly HashSet<string> Loaded = new(StringComparer.OrdinalIgnoreCase);
        public readonly Dictionary<string, Fold> Folds = new(StringComparer.OrdinalIgnoreCase);
    }
    private readonly Dictionary<string, Scope> _scopes = new(StringComparer.OrdinalIgnoreCase);
    private Dictionary<string, Related> _byId = new(StringComparer.OrdinalIgnoreCase);
    private Dictionary<string, string> _previousFamilies = new(StringComparer.OrdinalIgnoreCase);
    private Dictionary<string, string> _previousAnchors = new(StringComparer.OrdinalIgnoreCase);
    private Dictionary<string, Decoration> _decorations = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, Related> _tails = new(StringComparer.OrdinalIgnoreCase);
    private HashSet<string> _successIds = [];
    private bool? _oldestFirst;
    private string _currentFilter = "";
    private Scope? _scope;
    private Related[] _ordered = [];
    private Row[] _pinned = [];
    private int _totalCount;
    public TaskPresentation.Entry[] Visible { get; private set; } = [];
    public int TotalCount => _totalCount;
    public bool HasMoreTop { get; private set; }
    public bool HasMore => HasMoreTop || _tails.Count > 0;
    public Decoration Details(string id) => _decorations.GetValueOrDefault(id);
    public bool IsExpandableTail(string id) => _tails.ContainsKey(id);

    public TaskPresentation.Entry[] Update(IEnumerable<TaskPresentation.Entry> entries, string serial, bool oldestFirst,
        IEnumerable<string>? protectedIds = null)
    {
        var sameScope = _oldestFirst == oldestFirst && _currentFilter.Equals(serial.Trim(), StringComparison.OrdinalIgnoreCase);
        var rows = entries.Select(e => new Row(e, TaskPresentation.OutputKey(e.Output, e.Id))).ToArray();
        if (_oldestFirst != oldestFirst) _scopes.Clear();
        _oldestFirst = oldestFirst;
        var related = rows.GroupBy(Family, StringComparer.OrdinalIgnoreCase).Select(group =>
        {
            // 代表始终为最新记录，正反排序只改变代表行之间和旧记录内部的排列。
            var members = group.ToArray();
            var anchor = members.OrderByDescending(r => r.Entry.Time).ThenBy(r => r.Key, StringComparer.OrdinalIgnoreCase).First();
            return new Related(group.Key, anchor, members, Sort(members.Where(r => Result(r.Entry) && r != anchor)).ToArray());
        }).ToArray();
        _byId = related.SelectMany(g => g.Members.Select(r => (r.Entry.Id, Group: g)))
            .ToDictionary(pair => pair.Id, pair => pair.Group, StringComparer.OrdinalIgnoreCase);
        var groups = related.ToDictionary(g => g.Key, StringComparer.OrdinalIgnoreCase);
        var completed = rows.Where(r => !r.Entry.Historical && r.Entry.State == TaskState.Succeeded && !_successIds.Contains(r.Entry.Id))
            .Select(r => _byId[r.Entry.Id]).Distinct().ToArray();
        _successIds = rows.Where(r => r.Entry.State == TaskState.Succeeded).Select(r => r.Entry.Id).ToHashSet();
        foreach (var (filter, scope) in _scopes)
        {
            // 旧行补齐可靠身份或最新代表被替换时，加载范围仍跟随原来可见的输出身份。
            var retained = rows.Where(r => _previousFamilies.TryGetValue(r.Key, out var old) && scope.Loaded.Contains(old))
                .Select(Family).ToArray();
            scope.Loaded.IntersectWith(groups.Keys);
            scope.Loaded.UnionWith(retained);
            foreach (var group in completed.Where(g => Matches(g.Anchor.Entry, filter))) scope.Loaded.Add(group.Key);
            foreach (var key in scope.Folds.Keys.Where(k => !groups.ContainsKey(k)).ToArray()) scope.Folds.Remove(key);
            foreach (var (key, fold) in scope.Folds)
            {
                var group = groups[key];
                // 临时收起期间换了最新代表，也保留此前看过的旧代表，避免再次展开时漏掉它。
                if (_previousAnchors.TryGetValue(key, out var previous)) fold.Loaded.Add(previous);
                fold.Loaded.IntersectWith(group.Children.Select(r => r.Key));
            }
        }
        _previousFamilies = rows.ToDictionary(r => r.Key, Family, StringComparer.OrdinalIgnoreCase);
        _previousAnchors = related.ToDictionary(g => g.Key, g => g.Anchor.Key, StringComparer.OrdinalIgnoreCase);
        serial = serial.Trim();
        _currentFilter = serial;
        if (!_scopes.TryGetValue(serial, out _scope)) _scopes[serial] = _scope = new();
        _ordered = related.Where(g => Matches(g.Anchor.Entry, serial))
            .OrderBy(g => Priority(g.Anchor.Entry)).ThenBy(g => oldestFirst ? g.Anchor.Entry.Time.Ticks : -g.Anchor.Entry.Time.Ticks)
            .ThenBy(g => g.Anchor.Key, StringComparer.OrdinalIgnoreCase).ToArray();
        _pinned = Sort(rows.Where(r => !Result(r.Entry) && Matches(r.Entry, serial))).ToArray();
        _totalCount = rows.Count(r => Matches(r.Entry, serial));
        foreach (var group in _ordered.Where(g => !Result(g.Anchor.Entry))) _scope.Loaded.Add(group.Key);
        var missing = BatchSize - _ordered.Count(g => Result(g.Anchor.Entry) && _scope.Loaded.Contains(g.Key));
        foreach (var group in _ordered.Where(g => Result(g.Anchor.Entry) && !_scope.Loaded.Contains(g.Key)).Take(Math.Max(0, missing)))
            _scope.Loaded.Add(group.Key);
        foreach (var id in sameScope ? protectedIds ?? [] : [])
        {
            if (!_byId.TryGetValue(id, out var group) || !Matches(group.Anchor.Entry, serial) || !group.Children.Any(r => r.Entry.Id.Equals(id, StringComparison.OrdinalIgnoreCase))) continue;
            _scope.Loaded.Add(group.Key);
            var fold = GetFold(group);
            fold.Expanded = true;
            fold.Loaded.Add(group.Children.First(r => r.Entry.Id.Equals(id, StringComparison.OrdinalIgnoreCase)).Key);
        }
        foreach (var group in _ordered)
            if (_scope.Folds.TryGetValue(group.Key, out var fold) && fold.Expanded) Fill(group, fold, BatchSize - fold.Loaded.Count);
        Project();
        return Visible;
    }

    public bool Toggle(string id)
    {
        if (_scope == null || !_byId.TryGetValue(id, out var group) || !group.Anchor.Entry.Id.Equals(id, StringComparison.OrdinalIgnoreCase) || group.Children.Length == 0) return false;
        var fold = GetFold(group);
        fold.Expanded = !fold.Expanded;
        if (fold.Expanded) Fill(group, fold, BatchSize - fold.Loaded.Count);
        Project();
        return true;
    }

    public bool Append()
    {
        if (_scope == null || !HasMoreTop) return false;
        foreach (var group in _ordered.Where(g => !_scope.Loaded.Contains(g.Key)).Take(BatchSize)) _scope.Loaded.Add(group.Key);
        Project();
        return true;
    }

    public bool AppendAt(string tailId)
    {
        if (_scope == null || !_tails.TryGetValue(tailId, out var group)) return false;
        Fill(group, GetFold(group), BatchSize);
        Project();
        return true;
    }

    private Fold GetFold(Related group)
    {
        if (!_scope!.Folds.TryGetValue(group.Key, out var fold)) _scope.Folds[group.Key] = fold = new();
        return fold;
    }

    private static void Fill(Related group, Fold fold, int count)
    {
        foreach (var row in group.Children.Where(r => !fold.Loaded.Contains(r.Key)).Take(Math.Max(0, count))) fold.Loaded.Add(row.Key);
    }

    private void Project()
    {
        var visible = new List<TaskPresentation.Entry>();
        _decorations = new(StringComparer.OrdinalIgnoreCase);
        _tails.Clear();
        void Add(Row row, Related group)
        {
            visible.Add(row.Entry);
            var anchor = row == group.Anchor;
            _decorations[row.Entry.Id] = new(anchor ? group.Members.Length : 0, anchor && group.Children.Length > 0,
                anchor && _scope!.Folds.TryGetValue(group.Key, out var fold) && fold.Expanded, group.Key,
                _scope!.Folds.TryGetValue(group.Key, out var expanded) && expanded.Expanded);
        }
        void Children(Related group)
        {
            if (!_scope!.Folds.TryGetValue(group.Key, out var fold) || !fold.Expanded) return;
            var loaded = 0;
            foreach (var row in group.Children)
                if (fold.Loaded.Contains(row.Key)) { Add(row, group); loaded++; }
            if (loaded < group.Children.Length) _tails[visible[^1].Id] = group;
        }
        // 活动及本次异常任务独立常驻；即使不属于最新代表，也不能被历史折叠隐藏。
        foreach (var row in _pinned)
        {
            var group = _byId[row.Entry.Id];
            Add(row, group);
            if (row == group.Anchor) Children(group);
        }
        foreach (var group in _ordered.Where(g => Result(g.Anchor.Entry) && _scope!.Loaded.Contains(g.Key)))
        {
            Add(group.Anchor, group);
            Children(group);
        }
        Visible = visible.ToArray();
        HasMoreTop = _ordered.Any(g => !_scope!.Loaded.Contains(g.Key));
    }

    private IOrderedEnumerable<Row> Sort(IEnumerable<Row> rows) => rows.OrderBy(r => Priority(r.Entry))
        .ThenBy(r => _oldestFirst == true ? r.Entry.Time.Ticks : -r.Entry.Time.Ticks).ThenBy(r => r.Key, StringComparer.OrdinalIgnoreCase);
    private static int Priority(TaskPresentation.Entry entry) => entry.State == TaskState.Running ? 0 : entry.State == TaskState.Waiting ? 1 : 2;
    private static bool Result(TaskPresentation.Entry entry) => entry.Historical || entry.State == TaskState.Succeeded;
    private static bool Matches(TaskPresentation.Entry entry, string serial) => serial.Length == 0 ||
        entry.Serial.Trim().Equals(serial, StringComparison.OrdinalIgnoreCase);
    private static string Family(Row row)
    {
        var serial = row.Entry.Serial.Trim();
        var type = row.Entry.LogType.Trim() is "固件" or "播放器" ? row.Entry.LogType.Trim() : ProAdminLog.PlatformLabel(row.Entry.LogType);
        return serial.Length > 0 && type.Length > 0 ? "device:" + serial + "\0" + type : "row:" + row.Key;
    }
}
