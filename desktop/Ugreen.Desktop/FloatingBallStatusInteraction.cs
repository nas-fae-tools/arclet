namespace Ugreen.Desktop;

/// <summary>
/// 悬停等待独立于内容刷新。隐藏后的首次悬停等待 300ms，淡出途中可直接恢复。
/// </summary>
internal sealed class FloatingBallStatusInteraction
{
    private long _pendingSince;
    public bool Showing { get; private set; }
    public bool Pending { get; private set; }

    public void Update(bool overBall, bool displayed, long now)
    {
        if (!overBall)
        {
            Reset();
            return;
        }
        // 展开前的实时状态回调可能重入，此时首帧透明度仍为零，已提交的悬停不能重新等待。
        if (displayed || Showing)
        {
            Pending = false;
            Showing = true;
            return;
        }
        if (!Pending) { Pending = true; _pendingSince = now; }
        if (now - _pendingSince >= 300)
        {
            Showing = true;
            Pending = false;
        }
    }

    public uint RemainingDelay(long now) => (uint)Math.Clamp(300 - (now - _pendingSince), 1, 300);

    public void Reset()
    {
        Showing = Pending = false;
    }
}
