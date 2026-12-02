namespace Ugreen.Desktop;

internal enum FloatingBallExpression { Normal, Blink, Wink }

/// <summary>统一绘图姿态；Cycle 表示当前形态相位，ReceivingFlow 区分循环箭头与无障碍静态符号。</summary>
internal readonly record struct FloatingBallPose(FloatingBallExpression Expression = FloatingBallExpression.Normal,
    float Tilt = 0, float OffsetY = 0, float Scale = 1, bool Highlight = false, float Cycle = 0, bool ReceivingFlow = false);

/// <summary>
/// 只改变角色在透明窗口内的姿态，不移动窗口或写入位置配置。
/// 空闲动作随机间隔 5～12 秒，悬停、按下、拖入和业务状态可立即打断；
/// 悬停姿态用临界阻尼弹簧从当前值追随鼠标，移出后平滑归位。
/// 工作光轨与接收箭头独立累计相位，拖动暂停后从原进度继续。
/// 非动作时仅预约下一次唤醒；关闭系统动画后返回静态反馈并停止计时。
/// </summary>
internal sealed class FloatingBallMotion
{
    private readonly Random _random;
    private long _lastFrame, _nextAction, _actionStart, _hoverStart;
    private int _action = -1;
    private float _direction, _tilt, _y, _scale = 1, _tiltVelocity, _yVelocity, _scaleVelocity;
    private bool _hovered;
    private bool _wasPressed;
    private FloatingBallForm _lastForm;
    private float _workPhase, _receivingPhase, _warningAge;
    public uint FrameDelay { get; private set; }

    internal FloatingBallMotion(Random? random = null) => _random = random ?? Random.Shared;

    public FloatingBallPose Step(long now, FloatingBallState state, bool animate, bool hovered,
        bool pressed, bool dropping, float pointerX, float pointerY)
    {
        var elapsed = _lastFrame == 0 || pressed || _wasPressed ? 0 : Math.Max(0, (now - _lastFrame) / 1000f);
        var delta = Math.Clamp(elapsed, 0, .05f);
        _lastFrame = now;
        _wasPressed = pressed;
        var form = FloatingBallTransformation.FormFor(state, dropping);
        if (form != _lastForm) { _receivingPhase = _warningAge = 0; _lastForm = form; elapsed = 0; }
        if (hovered && !_hovered) _hoverStart = now;
        _hovered = hovered;
        FrameDelay = 0;
        var idle = state == FloatingBallState.Idle && !dropping;
        if (!animate)
        {
            ResetPose(); _action = -1; _nextAction = 0; _workPhase = _receivingPhase = _warningAge = 0;
            return new(hovered && idle ? FloatingBallExpression.Wink : FloatingBallExpression.Normal, Highlight: hovered || dropping);
        }
        if (pressed)
        {
            ResetPose(); _action = -1; _nextAction = 0;
            return new(Scale: .96f, Highlight: true, Cycle: form is FloatingBallForm.Receiving or FloatingBallForm.Downloading ? _receivingPhase : _workPhase,
                ReceivingFlow: form is FloatingBallForm.Receiving or FloatingBallForm.Downloading);
        }
        var expression = FloatingBallExpression.Normal;
        float tilt = 0, y = 0, scale = 1;
        // 光轨相位连续累计，排队转运行只改变速度；按住拖动时不累计播放时间。
        if (form == FloatingBallForm.Working)
        {
            _workPhase = (_workPhase + elapsed / (state == FloatingBallState.Waiting ? 4.4f : 2.2f)) % 1;
            scale += .008f * MathF.Sin(_workPhase * MathF.Tau);
            FrameDelay = 33;
        }
        else if (form == FloatingBallForm.Warning)
        {
            _warningAge += elapsed;
            if (_warningAge < 2.4f)
            { scale += .018f * MathF.Pow(MathF.Sin(_warningAge / 1.2f * MathF.PI), 2); FrameDelay = 33; }
        }
        else if (form is FloatingBallForm.Receiving or FloatingBallForm.Downloading)
        {
            // 接收箭头独立累计1.2秒循环，不改变工作光轨；拖动冻结，松开从原相位继续。
            _receivingPhase = (_receivingPhase + elapsed / 1.2f) % 1;
            FrameDelay = 33;
        }
        if (!idle || hovered)
        {
            _action = -1; _nextAction = 0;
            if (hovered && !dropping)
            {
                tilt = Math.Clamp(pointerX, -1, 1) * 4;
                y = -1.2f + Math.Clamp(pointerY, -1, 1) * .6f;
                scale += .025f;
                if (idle && now - _hoverStart < 800) expression = FloatingBallExpression.Wink;
                if (idle && now - _hoverStart < 800) FrameDelay = 33;
            }
        }
        else
        {
            if (_nextAction == 0) Schedule(now);
            if (_action < 0 && now >= _nextAction)
            { _action = _random.Next(4); _actionStart = now; _direction = _random.Next(2) == 0 ? -1 : 1; }
            if (_action >= 0)
            {
                var duration = _action == 0 ? 180 : _action == 3 ? 750 : 1600;
                var progress = (now - _actionStart) / (float)duration;
                if (progress >= 1) { _action = -1; Schedule(now); }
                else
                {
                    if (_action == 0) expression = FloatingBallExpression.Blink;
                    if (_action == 3) expression = FloatingBallExpression.Wink;
                    if (_action == 1) y = -1.8f * MathF.Pow(MathF.Sin(progress * MathF.PI), 2);
                    if (_action == 2) tilt = _direction * 4.5f * MathF.Sin(progress * MathF.PI * 2);
                    FrameDelay = 33;
                }
            }
            if (_action < 0) FrameDelay = (uint)Math.Clamp(_nextAction - now, 33, 12000);
        }
        Spring(ref _tilt, ref _tiltVelocity, tilt, delta);
        Spring(ref _y, ref _yVelocity, y, delta);
        Spring(ref _scale, ref _scaleVelocity, scale, delta);
        if (Math.Abs(_tilt - tilt) > .01f || Math.Abs(_y - y) > .01f || Math.Abs(_scale - scale) > .001f)
            FrameDelay = 33;
        return new(expression, _tilt, _y, _scale, hovered || dropping,
            form is FloatingBallForm.Receiving or FloatingBallForm.Downloading ? _receivingPhase : _workPhase,
            form is FloatingBallForm.Receiving or FloatingBallForm.Downloading);
    }

    private void Schedule(long now) => _nextAction = now + _random.Next(5000, 12001);
    private void ResetPose()
    { _tilt = _y = _tiltVelocity = _yVelocity = _scaleVelocity = 0; _scale = 1; }
    private static void Spring(ref float value, ref float velocity, float target, float seconds)
    {
        const float response = 18;
        var offset = value - target;
        var carry = velocity + response * offset;
        var decay = MathF.Exp(-response * seconds);
        value = target + (offset + carry * seconds) * decay;
        velocity = (velocity - response * carry * seconds) * decay;
    }
}
