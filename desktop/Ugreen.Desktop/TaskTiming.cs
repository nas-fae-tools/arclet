using System.Globalization;

namespace Ugreen.Desktop;

/// <summary>
/// 核心快照是累计耗时的依据，界面只用单调时钟补齐快照后的运行时间。
/// 停止后不再增长，重试从累计值继续；TimeProvider 用于验证系统时间变化不会影响计时。
/// </summary>
internal sealed class TaskTiming(TimeProvider? clock = null)
{
    private readonly TimeProvider _clock = clock ?? TimeProvider.System;
    private long _elapsed, _anchor;
    public int Attempt { get; private set; }
    public bool Running { get; private set; }
    public long ElapsedMilliseconds => _elapsed + (Running ? (long)_clock.GetElapsedTime(_anchor).TotalMilliseconds : 0);

    public void Sync(long elapsed, int attempt, bool running)
    {
        _elapsed = Math.Max(0, elapsed);
        Attempt = Math.Max(0, attempt);
        Running = running && Attempt > 0;
        _anchor = _clock.GetTimestamp();
    }

    public void Stop() => Sync(ElapsedMilliseconds, Attempt, false);
    public string Text => Format(ElapsedMilliseconds, Running);
    public string Hint => $"实际处理耗时：{(ElapsedMilliseconds / 1000d).ToString("F3", CultureInfo.InvariantCulture)} 秒\n处理次数：{Attempt}";

    public static string Format(long milliseconds, bool running)
    {
        var seconds = Math.Max(0, milliseconds) / 1000d;
        var prefix = running ? "已用 " : "耗时 ";
        if (seconds < 60)
            return prefix + (running ? seconds < 1 ? "<1" : ((long)seconds).ToString(CultureInfo.InvariantCulture)
                : seconds < 0.1 ? "<0.1" : seconds.ToString("F1", CultureInfo.InvariantCulture)) + " 秒";
        var whole = (long)seconds;
        return prefix + (whole < 3600 ? $"{whole / 60}分{whole % 60:00}秒"
            : $"{whole / 3600}小时{whole / 60 % 60:00}分{whole % 60:00}秒");
    }
}
