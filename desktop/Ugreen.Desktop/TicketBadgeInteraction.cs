namespace Ugreen.Desktop;

/// <summary>点击决定展开意图，临时避让拖放或菜单时保留滚动位置。</summary>
internal sealed class TicketBadgeInteraction
{
    public bool Expanded { get; private set; }
    public int Offset { get; private set; }
    private int _wheel;

    public bool Toggle()
    {
        Expanded = !Expanded;
        if (Expanded) Offset = _wheel = 0;
        return Expanded;
    }

    public bool Close()
    {
        var changed = Expanded;
        Expanded = false; Offset = _wheel = 0;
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

}
