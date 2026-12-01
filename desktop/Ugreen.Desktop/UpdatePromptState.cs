namespace Ugreen.Desktop;

/// <summary>仅记录本次进程的启动检查与已展示版本；稍后不会变成定时重复提醒。</summary>
internal sealed class UpdatePromptState
{
    private bool _started;
    private readonly HashSet<string> _shown = [];
    public UpdateManifest? Pending { get; private set; }
    public bool Start(bool enabled)
    {
        if (_started) return false;
        _started = true;
        return enabled;
    }
    public void Offer(UpdateManifest manifest, bool manual)
    {
        if (manual || !_shown.Contains(manifest.Version)) Pending = manifest;
    }
    public UpdateManifest? Take(bool idle)
    {
        if (!idle || Pending == null) return null;
        var value = Pending; Pending = null; _shown.Add(value.Version);
        return value;
    }
    public void Clear() => Pending = null;
}
