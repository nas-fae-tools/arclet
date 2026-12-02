namespace Ugreen.Desktop;

/// <summary>标记的会话交互与原生消息解耦，延迟收起只在展开期间运行，不依赖系统时钟。</summary>
internal sealed class TicketBadgeInteraction
{
    public bool Expanded { get; private set; }
    public int Offset { get; private set; }
    private int _wheel;
    private long? _leftAt;

    public bool Toggle()
    {
        Expanded = !Expanded;
        Offset = _wheel = 0; _leftAt = null;
        return Expanded;
    }

    public bool Close()
    {
        var changed = Expanded;
        Expanded = false; Offset = _wheel = 0; _leftAt = null;
        return changed;
    }

    public void Scroll(int delta, int count, int viewport)
    {
        if (!Expanded) return;
        _wheel += delta;
        Offset -= _wheel / 120; _wheel %= 120;
        LimitOffset(count, viewport);
    }

    public void LimitOffset(int count, int viewport) => Offset = Math.Clamp(Offset, 0, Math.Max(0, count - viewport));

    public bool ShouldClose(bool pointerInside, long now)
    {
        if (!Expanded || pointerInside) { _leftAt = null; return false; }
        _leftAt ??= now;
        return now - _leftAt >= 250;
    }
}
