namespace Ugreen.Desktop;

/// <summary>任务补充提示只属于当前行；按本次尝试记录一次，进度刷新不会重复写日志。</summary>
internal sealed class TaskFeedback
{
    public string Title { get; private set; } = "";
    public string Detail { get; private set; } = "";
    private int _attempt = -1;
    private readonly HashSet<string> _observed = [];
    private readonly HashSet<(string Title, string Detail)> _messages = [];
    public bool Set(string title, string detail)
    {
        Title = title; Detail = detail;
        return _messages.Add((title, detail));
    }
    public void Clear() { Title = Detail = ""; _messages.Clear(); }
    public bool Observe(int attempt, string text)
    {
        if (_attempt != attempt) { _attempt = attempt; _observed.Clear(); }
        return text.Length > 0 && _observed.Add(text);
    }
    public static string Join(params string[] messages) => string.Join('\n', messages
        .SelectMany(s => s.Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)).Distinct(StringComparer.Ordinal));
    public static string Reason(string status, params string[] messages) => string.Join('\n', Join(messages).Split('\n')
        .Where(line => line.TrimEnd('。', '.', ' ') != status.TrimEnd('。', '.', ' ')));
}
