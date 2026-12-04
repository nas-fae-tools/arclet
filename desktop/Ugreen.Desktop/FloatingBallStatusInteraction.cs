namespace Ugreen.Desktop;

internal enum FloatingBallStatusSource { None, Business, Ticket }

/// <summary>
/// 只决定气泡的内容来源与悬停等待，不改变真实任务状态。已有画面时直接切换来源，
/// 隐藏后的首次悬停才等待 300ms；后台任务可以在等待期间继续汇报。
/// </summary>
internal sealed class FloatingBallStatusInteraction
{
    private FloatingBallStatusSource _pending;
    private long _pendingSince;
    public FloatingBallStatusSource Source { get; private set; }
    public bool Pending => _pending != FloatingBallStatusSource.None;

    public void Update(FloatingBallStatusSource hovered, bool hasWork, bool automatic, bool displayed, long now)
    {
        if (hovered == FloatingBallStatusSource.None)
        {
            _pending = FloatingBallStatusSource.None;
            Source = hasWork && automatic ? FloatingBallStatusSource.Business : FloatingBallStatusSource.None;
            return;
        }
        // 展开前的实时状态回调可能重入，此时首帧透明度仍为零，已提交的悬停不能重新等待。
        if (displayed || Source == hovered && !Pending)
        {
            _pending = FloatingBallStatusSource.None;
            Source = hovered;
            return;
        }
        if (_pending != hovered) { _pending = hovered; _pendingSince = now; }
        if (now - _pendingSince >= 300)
        {
            Source = hovered;
            _pending = FloatingBallStatusSource.None;
        }
        else Source = hasWork && automatic ? FloatingBallStatusSource.Business : FloatingBallStatusSource.None;
    }

    public uint RemainingDelay(long now) => (uint)Math.Clamp(300 - (now - _pendingSince), 1, 300);

    public void Reset()
    {
        Source = _pending = FloatingBallStatusSource.None;
    }
}
