using System.Drawing;

namespace Ugreen.Desktop;

internal enum FloatingBallForm { Robot, Working, Sleeping, Warning, Receiving, Reception, Information, Offline, UpdateReady, Downloading }

/// <summary>
/// 机械变形只持有当前画面和一次打断快照，不保留动画历史。机器人与目标形态沿同一序列
/// 正放、倒放；其它形态间从当前画面衔接目标的展开后半段，避免闪回完整机器人。
/// 位图归本对象所有；窗口绘制只借用 Image，销毁时统一释放。拖动冻结播放时间。
/// </summary>
internal sealed class FloatingBallTransformation : IDisposable
{
    private FloatingBallForm _target, _sequence;
    private float _cursor, _mix = 1;
    private Bitmap? _image, _frozen;
    private long _lastFrame;
    private bool _pressed;
    private float _startCursor, _endCursor;
    internal ThemeBallArtwork? Assets { get; set; }

    public Bitmap Image => _image ?? throw new InvalidOperationException("悬浮球变形画面尚未初始化");
    public bool Animating => _cursor != (_target == FloatingBallForm.Robot ? 0 : 1) || _mix < 1;
    internal float Cursor => _cursor;
    internal FloatingBallForm Target => _target;

    // 告警始终优先；初始化完成前保留机器人，避免核心提前上报的任务抢先变形。
    // 就绪后按实时队列恢复工作；没有任务时才按监控设置进入休眠或就绪形态。
    internal static FloatingBallState ResolveState(bool warning, bool running, bool waiting, bool initializing, bool monitorEnabled, bool downloading = false) =>
        warning ? FloatingBallState.Warning : initializing ? FloatingBallState.Initializing : downloading ? FloatingBallState.Downloading : running ? FloatingBallState.Busy :
        waiting ? FloatingBallState.Waiting : monitorEnabled ? FloatingBallState.Idle : FloatingBallState.Paused;

    public static FloatingBallForm FormFor(FloatingBallState state, bool dropping = false) => dropping ? FloatingBallForm.Receiving : state switch
    {
        FloatingBallState.Busy or FloatingBallState.Waiting => FloatingBallForm.Working,
        FloatingBallState.Paused => FloatingBallForm.Sleeping,
        FloatingBallState.Warning => FloatingBallForm.Warning,
        FloatingBallState.Reception => FloatingBallForm.Reception,
        FloatingBallState.Information => FloatingBallForm.Information,
        FloatingBallState.Offline => FloatingBallForm.Offline,
        FloatingBallState.UpdateReady => FloatingBallForm.UpdateReady,
        FloatingBallState.Downloading => FloatingBallForm.Downloading,
        _ => FloatingBallForm.Robot
    };
    internal static int Duration(FloatingBallForm form) => form switch
    {
        FloatingBallForm.Working => 560, FloatingBallForm.Sleeping => 320,
        FloatingBallForm.Warning or FloatingBallForm.Reception or FloatingBallForm.Information or FloatingBallForm.Offline or FloatingBallForm.UpdateReady => 400,
        FloatingBallForm.Receiving or FloatingBallForm.Downloading => 240, _ => 0
    };

    public void Snap(FloatingBallForm target)
    {
        _target = _sequence = target;
        _cursor = target == FloatingBallForm.Robot ? 0 : 1;
        _mix = 1; _lastFrame = 0; _pressed = false;
        _frozen?.Dispose(); _frozen = null;
        ReplaceImage(FloatingBallArtwork.Frame(_sequence, _cursor, Assets));
    }

    public void Step(FloatingBallForm target, long now, bool animate, bool pressed)
    {
        if (_image == null || !animate) { Snap(target); _lastFrame = now; return; }
        var seconds = _lastFrame == 0 || pressed || _pressed ? 0 : Math.Max(0, (now - _lastFrame) / 1000f);
        _lastFrame = now; _pressed = pressed;
        // 更换目标时必须沿用最后已呈现的画面，不能先补播旧目标的剩余时间造成跳帧。
        var changed = target == _target && Advance(seconds);
        if (changed) Rebuild();
        if (target == _target) return;
        // 同一条序列直接反向，从已呈现进度开始，不回到首帧。
        if (_frozen == null && (target == _sequence || target == FloatingBallForm.Robot))
            _target = target;
        else if (_frozen == null && _cursor == 0)
        { _target = _sequence = target; }
        else
        {
            var snapshot = (Bitmap)Image.Clone();
            _frozen?.Dispose(); _frozen = snapshot;
            _startCursor = target == FloatingBallForm.Robot ? _cursor : .5f;
            _endCursor = target == FloatingBallForm.Robot ? 0 : 1;
            if (target != FloatingBallForm.Robot) _sequence = target;
            _target = target; _cursor = _startCursor; _mix = 0;
        }
    }

    private bool Advance(float seconds)
    {
        if (seconds == 0 || !Animating) return false;
        var duration = Duration(_sequence) / 1000f;
        if (_frozen != null)
        {
            _mix = Math.Min(1, _mix + seconds / Math.Min(duration, .32f));
            _cursor = _startCursor + (_endCursor - _startCursor) * _mix;
        }
        else
        {
            var end = _target == FloatingBallForm.Robot ? 0 : 1;
            _cursor = end == 0 ? Math.Max(0, _cursor - seconds / duration) : Math.Min(1, _cursor + seconds / duration);
        }
        return true;
    }
    private void Rebuild()
    {
        var frame = FloatingBallArtwork.Frame(_sequence, _cursor, Assets);
        if (_frozen != null)
        {
            var blend = _mix * _mix * (3 - 2 * _mix);
            var mixed = FloatingBallArtwork.Mix(_frozen, frame, blend);
            frame.Dispose(); frame = mixed;
            if (_mix == 1) { _frozen.Dispose(); _frozen = null; }
        }
        ReplaceImage(frame);
    }
    private void ReplaceImage(Bitmap image) { _image?.Dispose(); _image = image; }
    public void Dispose() { _image?.Dispose(); _image = null; _frozen?.Dispose(); _frozen = null; }
}
