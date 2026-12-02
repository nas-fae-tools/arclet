using System.Drawing;
using System.Drawing.Imaging;
using Ugreen.Desktop;

/// <summary>验证不同工作区和缩放下的位置恢复；形象导出须通过显式参数触发，不混入普通测试。</summary>
internal static class FloatingBallTests
{
    public static void Run(Action<bool, string> check)
    {
        var work = new Rectangle(-1920, -200, 1920, 1040);
        check(FloatingBallPosition.Restore(work, 64, 16, null) == new Point(-80, 288), "首次位置在工作区右侧中央，并避开任务栏");
        var ball = new Rectangle(-1100, 200, 64, 64);
        var saved = FloatingBallPosition.Capture("secondary", work, ball);
        check(FloatingBallPosition.Restore(work, 64, 16, saved) == ball.Location, "负坐标显示器的位置可精确恢复");
        var smaller = new Rectangle(0, 0, 1280, 680);
        var resized = FloatingBallPosition.Restore(smaller, 128, 32, saved);
        check(resized.X == 509 && resized.Y == 226 && smaller.Contains(new Rectangle(resized, new Size(128, 128))), "200% 缩放和分辨率变化后仍按比例留在可见工作区");
        check(FloatingBallPosition.Restore(smaller, 96, 24, new("screen", 1, 1)) == new Point(1184, 584), "150% 缩放边缘位置完整露出球体");
        check(FloatingBallPosition.Restore(new Rectangle(0, 0, 64, 64), 64, 16, saved) == Point.Empty, "工作区没有可移动空间时使用可见原点");
        using var image = FloatingBallArtwork.Render(64, FloatingBallState.Idle);
        check(image.GetPixel(0, 0).A == 0 && image.GetPixel(63, 0).A == 0 && image.GetPixel(32, 24).A >= 250, "形象角落完全透明，面罩保持实色");
        var motion = new FloatingBallMotion(new Random(37));
        var first = motion.Step(1000, FloatingBallState.Idle, true, false, false, false, 0, 0);
        check(first.Tilt == 0 && first.OffsetY == 0 && motion.FrameDelay >= 5000, "空闲仅预约随机动作，不持续刷新桌面");
        var blink = false; var wink = false; var floatSeen = false; var tiltSeen = false;
        for (var now = 1000L; now <= 180000; now += 33)
        {
            var pose = motion.Step(now, FloatingBallState.Idle, true, false, false, false, 0, 0);
            blink |= pose.Expression == FloatingBallExpression.Blink;
            wink |= pose.Expression == FloatingBallExpression.Wink;
            floatSeen |= pose.OffsetY < -.5f;
            tiltSeen |= Math.Abs(pose.Tilt) > 1;
        }
        check(blink && wink && floatSeen && tiltSeen, "随机空闲动作包含眨眼、招呼、漂浮和歪头");
        var hover = motion.Step(181000, FloatingBallState.Idle, true, true, false, false, 1, -1);
        check(hover.Expression == FloatingBallExpression.Wink && hover.Highlight, "移入时立即切换招呼表情并亮起轮廓");
        for (var now = 181033L; now <= 181800; now += 33) hover = motion.Step(now, FloatingBallState.Idle, true, true, false, false, 1, -1);
        check(hover.Tilt > 3 && hover.OffsetY < -1 && hover.Scale > 1, "悬停姿态跟随鼠标方向并轻微抬起");
        var press = motion.Step(181900, FloatingBallState.Idle, true, true, true, false, 1, -1);
        check(press.Scale == .96f && press.Tilt == 0 && motion.FrameDelay == 0, "按下立即反馈并暂停动作，拖动不会与随机动作竞争");
        var reduced = motion.Step(182000, FloatingBallState.Idle, false, true, false, false, 1, -1);
        check(reduced.Tilt == 0 && reduced.OffsetY == 0 && reduced.Scale == 1 && reduced.Highlight && motion.FrameDelay == 0, "关闭系统动画后停止移动及计时，保留静态悬停反馈");
        var warning = motion.Step(183000, FloatingBallState.Warning, true, false, false, false, 0, 0);
        check(warning.Expression == FloatingBallExpression.Normal && motion.FrameDelay == 33, "异常形态立即开始轻微呼吸，不随机眨眼或漂浮");
        for (var now = 183033L; now <= 187000; now += 33) motion.Step(now, FloatingBallState.Warning, true, false, false, false, 0, 0);
        check(motion.FrameDelay == 0, "警戒核心呼吸两次后停止动画，保持告警");
        VerifyTransformation(check);
        VerifyOffline(check);
        VerifyUpdateReady(check);
        VerifyReceivingFlow(check);
        FloatingBallStatusTests.Run(check);
        FloatingBallDropTests.Run(check);
    }

    private static void VerifyOffline(Action<bool, string> check)
    {
        check(FloatingBallTransformation.FormFor(FloatingBallState.Offline) == FloatingBallForm.Offline &&
            FloatingBallTransformation.FormFor(FloatingBallState.Offline, true) == FloatingBallForm.Receiving,
            "工单离线使用独立形态，有效拖入仍优先接收舱");
        using var transition = new FloatingBallTransformation();
        transition.Snap(FloatingBallForm.Robot);
        transition.Step(FloatingBallForm.Offline, 1000, true, false);
        transition.Step(FloatingBallForm.Offline, 1200, true, false);
        using var halfway = (Bitmap)transition.Image.Clone();
        transition.Step(FloatingBallForm.Robot, 1200, true, false);
        check(SamePixels(halfway, transition.Image), "离线序列反向收拢从当前画面继续");
        transition.Step(FloatingBallForm.Warning, 1210, true, false);
        check(SamePixels(halfway, transition.Image), "离线变形中告警打断不闪回机器人");
        transition.Step(FloatingBallForm.Offline, 1500, false, false);
        check(!transition.Animating && transition.Target == FloatingBallForm.Offline, "减少动画直接使用完整离线形态");

    }

    private static void VerifyUpdateReady(Action<bool, string> check)
    {
        check(FloatingBallTransformation.FormFor(FloatingBallState.UpdateReady) == FloatingBallForm.UpdateReady &&
            FloatingBallTransformation.FormFor(FloatingBallState.UpdateReady, true) == FloatingBallForm.Receiving,
            "新版使用独立更新形态，有效拖入仍优先接收舱");
        using var image = FloatingBallArtwork.Render(64, FloatingBallState.UpdateReady);
        check(image.GetPixel(32, 32).A >= 250 && image.GetPixel(0, 0).A == 0, "更新形态在64px保留实色中心与透明外缘");
        using var transition = new FloatingBallTransformation();
        transition.Snap(FloatingBallForm.Robot);
        transition.Step(FloatingBallForm.UpdateReady, 1000, true, false);
        transition.Step(FloatingBallForm.UpdateReady, 1200, true, false);
        using var halfway = (Bitmap)transition.Image.Clone();
        transition.Step(FloatingBallForm.Robot, 1200, true, false);
        check(SamePixels(halfway, transition.Image), "更新提示消失时沿当前画面反向收拢");
        transition.Step(FloatingBallForm.Working, 1201, true, false);
        check(SamePixels(halfway, transition.Image), "任务到来可以打断更新形态，画面连续");
        transition.Step(FloatingBallForm.UpdateReady, 1400, false, false);
        check(!transition.Animating, "减少动画时直接显示更新形态");
    }

    private static void VerifyReceivingFlow(Action<bool, string> check)
    {
        var motion = new FloatingBallMotion();
        var entering = motion.Step(1000, FloatingBallState.Idle, true, false, false, true, 0, 0);
        var flowing = motion.Step(1400, FloatingBallState.Idle, true, false, false, true, 0, 0);
        check(flowing.Cycle != entering.Cycle && flowing.ReceivingFlow && motion.FrameDelay == 33,
            "有效拖入后接收箭头持续流动，并以约30帧每秒刷新");
        var wrapped = motion.Step(2200, FloatingBallState.Idle, true, false, false, true, 0, 0);
        check(Math.Min(wrapped.Cycle, 1 - wrapped.Cycle) < .001f, "接收箭头1.2秒完成一轮，不随任务光轨速度变化");
        var beforeFreeze = motion.Step(2600, FloatingBallState.Idle, true, false, false, true, 0, 0);
        motion.Step(2700, FloatingBallState.Idle, true, false, true, true, 0, 0);
        var frozen = motion.Step(8000, FloatingBallState.Idle, true, false, true, true, 0, 0);
        var released = motion.Step(8100, FloatingBallState.Idle, true, false, false, true, 0, 0);
        var resumed = motion.Step(8250, FloatingBallState.Idle, true, false, false, true, 0, 0);
        check(frozen.ReceivingFlow && frozen.Cycle == beforeFreeze.Cycle && released.Cycle == frozen.Cycle &&
            resumed.Cycle != released.Cycle, "拖动冻结接收箭头，松开继续且不补入冻结时间");
        var sleeping = motion.Step(8300, FloatingBallState.Paused, true, false, false, false, 0, 0);
        check(!sleeping.ReceivingFlow && motion.FrameDelay == 0, "移出接收舱后停止箭头循环，暂停形态恢复静态");
        var reduced = motion.Step(8400, FloatingBallState.Idle, false, false, false, true, 0, 0);
        check(!reduced.ReceivingFlow && motion.FrameDelay == 0, "减少动画使用静态接收箭头，不持续唤醒窗口");
        var working = new FloatingBallMotion();
        working.Step(1000, FloatingBallState.Waiting, true, false, false, false, 0, 0);
        var queued = working.Step(2100, FloatingBallState.Waiting, true, false, false, false, 0, 0);
        working.Step(2200, FloatingBallState.Waiting, true, false, false, true, 0, 0);
        working.Step(2600, FloatingBallState.Waiting, true, false, false, true, 0, 0);
        var returned = working.Step(2700, FloatingBallState.Busy, true, false, false, false, 0, 0);
        check(!returned.ReceivingFlow && returned.Cycle == queued.Cycle, "退出接收舱保留此前工作光轨相位，两个循环互不干扰");
        using var first = FloatingBallArtwork.Render(64, FloatingBallState.Drop, phase: flowing.Cycle, pose: flowing, warning: true);
        using var second = FloatingBallArtwork.Render(64, FloatingBallState.Drop, phase: wrapped.Cycle, pose: wrapped, warning: true);
        check(!SamePixels(first, second) && first.GetPixel(32, 32).A >= 250 && second.GetPixel(32, 32).A >= 250,
            "实际箭头画面随相位变化，接收口中心始终保持实色命中");
        // 遮住箭头区域再比较，确认循环不会使舱体、透明边缘或橙色告警标记抖动。
        foreach (var image in new[] { first, second })
        {
            using var graphics = Graphics.FromImage(image);
            graphics.CompositingMode = System.Drawing.Drawing2D.CompositingMode.SourceCopy;
            graphics.FillRectangle(Brushes.Transparent, 23, 20, 18, 25);
        }
        check(SamePixels(first, second), "只有接收箭头改变，舱体轮廓、透明边缘及告警标记保持稳定");

    }

    private static void VerifyTransformation(Action<bool, string> check)
    {
        check(FloatingBallTransformation.ResolveState(true, true, true, false, false) == FloatingBallState.Warning,
            "运行和排队期间出现异常时，警戒形态优先于工作和暂停");
        check(FloatingBallTransformation.ResolveState(false, true, true, false, false) == FloatingBallState.Busy &&
            FloatingBallTransformation.ResolveState(false, false, true, false, false) == FloatingBallState.Waiting,
            "异常解除按实时队列恢复；监控暂停仍可运行和排队手动任务");
        check(FloatingBallTransformation.ResolveState(false, false, false, true, false) == FloatingBallState.Initializing &&
            FloatingBallTransformation.ResolveState(false, false, false, false, false) == FloatingBallState.Paused &&
            FloatingBallTransformation.ResolveState(false, false, false, false, true) == FloatingBallState.Idle,
            "初始化保留机器人，队列结束按当前监控开关恢复休眠或就绪");
        check(FloatingBallTransformation.ResolveState(false, true, true, true, false) == FloatingBallState.Initializing &&
            FloatingBallTransformation.ResolveState(false, false, true, true, true) == FloatingBallState.Initializing,
            "核心初始化尚未结束时，提前上报任务仍保留机器人和初始化提示");
        check(FloatingBallTransformation.ResolveState(false, true, true, false, false, true) == FloatingBallState.Downloading &&
            FloatingBallTransformation.ResolveState(true, true, true, false, true, true) == FloatingBallState.Warning &&
            FloatingBallTransformation.ResolveState(false, false, false, true, true, true) == FloatingBallState.Initializing,
            "下载优先于分析和暂停，告警与初始化仍优先；下载结束恢复既有任务形态");
        check(FloatingBallTransformation.FormFor(FloatingBallState.Downloading) == FloatingBallForm.Downloading &&
            FloatingBallTransformation.FormFor(FloatingBallState.Downloading, true) == FloatingBallForm.Receiving,
            "下载为独立形态，拖入仍优先显示原有接收舱");
        var downloadMotion = new FloatingBallMotion();
        downloadMotion.Step(1000, FloatingBallState.Downloading, true, false, false, false, 0, 0);
        var downloadPose = downloadMotion.Step(1300, FloatingBallState.Downloading, true, false, false, false, 0, 0);
        check(downloadPose.ReceivingFlow && downloadPose.Cycle > 0 && downloadMotion.FrameDelay == 33, "下载箭头循环，隐藏窗口沿用既有停止计时逻辑");
        var staticDownload = downloadMotion.Step(1600, FloatingBallState.Downloading, false, false, false, false, 0, 0);
        check(!staticDownload.ReceivingFlow && downloadMotion.FrameDelay == 0, "减少动画时下载箭头和未定进度保持静态");
        using var downloadStart = FloatingBallArtwork.Render(64, FloatingBallState.Downloading, downloadProgress: 0);
        using var downloadHalf = FloatingBallArtwork.Render(64, FloatingBallState.Downloading, downloadProgress: .5);
        using var drop = FloatingBallArtwork.Render(64, FloatingBallState.Drop);
        check(!SamePixels(downloadStart, downloadHalf) && !SamePixels(downloadHalf, drop) && downloadHalf.GetPixel(0, 0).A == 0 &&
            downloadHalf.GetPixel(32, 32).A >= 240, "真实下载进度改变环形显示，区别于拖入形态，保留透明角落和实色命中中心");
        var cloudStatus = FloatingBallStatus.FormatCloud("", "diag.tgz", "下载中 50% · 1/2 MiB", 2, "分析：other.tgz");
        check(cloudStatus.Contains("50%") && cloudStatus.Contains("待下载 2 份") && cloudStatus.Contains("分析：other.tgz") && cloudStatus.Split('\n').Length <= 4,
            "下载气泡保留真实进度、剩余数量与并行分析，最多四行");
        var expected = new[] { 1, 8, 5, 6, 4, 5, 5, 5, 2, 4 };
        foreach (var form in Enum.GetValues<FloatingBallForm>())
        {
            var count = FloatingBallArtwork.FrameCount(form);
            check(count == expected[(int)form], $"{form} 机械序列帧数正确");
            for (var i = 0; i < count; i++)
            {
                using var frame = FloatingBallArtwork.Frame(form, count == 1 ? 0 : i / (float)(count - 1));
                check(frame.GetPixel(0, 0).A == 0 && frame.GetPixel(255, 0).A == 0 && frame.GetPixel(128, 128).A >= 240,
                    $"{form} 第 {i + 1} 帧保持透明角落和实色中心");
            }
        }
        using var transformation = new FloatingBallTransformation();
        transformation.Snap(FloatingBallForm.Robot);
        transformation.Step(FloatingBallForm.Working, 1000, true, false);
        transformation.Step(FloatingBallForm.Working, 1280, true, false);
        check(Math.Abs(transformation.Cursor - .5f) < .001f, "560ms 工作变形在中途保持实际播放进度");
        using var midway = (Bitmap)transformation.Image.Clone();
        transformation.Step(FloatingBallForm.Robot, 1280, true, false);
        check(SamePixels(midway, transformation.Image), "变形反向时从当前画面开始，无首帧跳变");
        transformation.Step(FloatingBallForm.Robot, 1420, true, false);
        check(Math.Abs(transformation.Cursor - .25f) < .001f, "反向收拢沿同一机械序列播放");
        using var interrupted = (Bitmap)transformation.Image.Clone();
        transformation.Step(FloatingBallForm.Warning, 1425, true, false);
        check(SamePixels(interrupted, transformation.Image), "途中告警打断保留当前画面，不闪回完整机器人");
        transformation.Step(FloatingBallForm.Warning, 2000, true, false);
        check(!transformation.Animating && transformation.Target == FloatingBallForm.Warning, "警戒形态完成切换后停止机械变形");
        transformation.Step(FloatingBallForm.Receiving, 2000, true, false);
        transformation.Step(FloatingBallForm.Receiving, 2080, true, false);
        using var beforePress = (Bitmap)transformation.Image.Clone();
        transformation.Step(FloatingBallForm.Receiving, 2080, true, true);
        transformation.Step(FloatingBallForm.Receiving, 5000, true, true);
        transformation.Step(FloatingBallForm.Receiving, 5010, true, false);
        check(SamePixels(beforePress, transformation.Image), "按住拖动及刚松开时变形画面冻结，不跳过剩余动作");
        transformation.Step(FloatingBallForm.Receiving, 5250, true, false);
        check(!transformation.Animating, "松开后继续并完成接收舱展开");
        transformation.Step(FloatingBallForm.Sleeping, 5300, false, false);
        check(!transformation.Animating && transformation.Target == FloatingBallForm.Sleeping, "减少动画直接呈现静态休眠舱");
        check(FloatingBallTransformation.FormFor(FloatingBallState.Warning, true) == FloatingBallForm.Receiving &&
            FloatingBallTransformation.FormFor(FloatingBallState.Warning) == FloatingBallForm.Warning &&
            FloatingBallTransformation.FormFor(FloatingBallState.Waiting) == FloatingBallForm.Working &&
            FloatingBallTransformation.FormFor(FloatingBallState.Initializing) == FloatingBallForm.Robot,
            "有效拖入临时展开接收舱，移出恢复告警；排队工作，初始化保留机器人");
        var loop = new FloatingBallMotion();
        loop.Step(1000, FloatingBallState.Waiting, true, false, false, false, 0, 0);
        var waiting = loop.Step(2100, FloatingBallState.Waiting, true, false, false, false, 0, 0);
        var running = loop.Step(3200, FloatingBallState.Busy, true, false, false, false, 0, 0);
        check(Math.Abs(waiting.Cycle - .25f) < .001f && Math.Abs(running.Cycle - .75f) < .001f,
            "排队光轨4.4秒、运行2.2秒，切换速度时相位连续");
        loop.Step(3300, FloatingBallState.Busy, true, false, true, false, 0, 0);
        var frozen = loop.Step(8300, FloatingBallState.Busy, true, false, true, false, 0, 0);
        var released = loop.Step(8400, FloatingBallState.Busy, true, false, false, false, 0, 0);
        check(frozen.Cycle == running.Cycle && released.Cycle == frozen.Cycle, "拖动冻结工作光轨，松开后不累计冻结时间");
        loop.Step(9000, FloatingBallState.Paused, true, false, false, false, 0, 0);
        check(loop.FrameDelay == 0, "休眠舱没有循环动画计时");

    }

    private static bool SamePixels(Bitmap first, Bitmap second)
    {
        var rectangle = new Rectangle(0, 0, first.Width, first.Height);
        var a = first.LockBits(rectangle, ImageLockMode.ReadOnly, PixelFormat.Format32bppPArgb);
        var b = second.LockBits(rectangle, ImageLockMode.ReadOnly, PixelFormat.Format32bppPArgb);
        try
        {
            var bytes = new byte[first.Width * first.Height * 4]; var other = new byte[bytes.Length];
            System.Runtime.InteropServices.Marshal.Copy(a.Scan0, bytes, 0, bytes.Length);
            System.Runtime.InteropServices.Marshal.Copy(b.Scan0, other, 0, other.Length);
            return bytes.AsSpan().SequenceEqual(other);
        }
        finally { first.UnlockBits(a); second.UnlockBits(b); }
    }

    public static void GenerateArtwork(string directory)
    {
        Directory.CreateDirectory(directory);
        var labels = new[] { "就绪", "处理中", "监控暂停", "异常提醒", "拖入日志包", "耳麦接待", "事实提醒" };
        var states = new[] { FloatingBallState.Idle, FloatingBallState.Busy, FloatingBallState.Paused, FloatingBallState.Warning, FloatingBallState.Drop, FloatingBallState.Reception, FloatingBallState.Information };
        using var sheet = new Bitmap(1540, 810);
        using var g = Graphics.FromImage(sheet);
        g.Clear(Color.FromArgb(245, 248, 253));
        using var heading = new Font("Microsoft YaHei UI", 26, FontStyle.Bold);
        using var body = new Font("Microsoft YaHei UI", 12);
        using var caption = new Font("Microsoft YaHei UI", 14);
        using var ink = new SolidBrush(Color.FromArgb(30, 45, 67));
        using var muted = new SolidBrush(Color.FromArgb(90, 110, 135));
        g.DrawString("诊断小助手 · 独立悬浮球形象", heading, ink, 32, 24);
        g.DrawString("原创 3D 机械形态 / 64 逻辑像素 / 珍珠护甲 · 玻璃核心 · 青蓝灯光", body, muted, 36, 76);
        using (var hero = FloatingBallArtwork.Render(256, FloatingBallState.Idle)) g.DrawImageUnscaled(hero, 44, 116);
        g.DrawString("立体的桌面诊断伙伴", caption, ink, 370, 138);
        g.DrawString("工作展开能量球，暂停收拢休眠舱\n异常展开警戒核心，拖入打开接收舱\n空闲保留随机表情，变形可反向及随时打断\n透明边缘与实色中心，悬停和拖放命中稳定", body, muted, new RectangleF(372, 185, 580, 132));
        var sizes = new[] { 64, 96, 128 };
        for (var i = 0; i < sizes.Length; i++)
        {
            var size = sizes[i];
            using var sample = FloatingBallArtwork.Render(size, FloatingBallState.Idle);
            g.DrawImageUnscaled(sample, 805 + i * 112 - size / 2, 272 - size / 2);
            g.DrawString($"{size}px", body, muted, 780 + i * 112, 350);
        }
        for (var i = 0; i < labels.Length; i++)
        {
            var state = states[i];
            using var image = FloatingBallArtwork.Render(128, state);
            g.DrawImageUnscaled(image, 54 + 214 * i, 402);
            g.DrawString(labels[i], caption, ink, 76 + 214 * i, 546);
            image.Save(Path.Combine(directory, "floating-ball-" + state.ToString().ToLowerInvariant() + ".png"), ImageFormat.Png);
        }
        var expressions = new[] { new FloatingBallPose(FloatingBallExpression.Blink), new FloatingBallPose(FloatingBallExpression.Wink),
            new FloatingBallPose(Tilt: 4, OffsetY: -1.5f, Scale: 1.025f, Highlight: true), new FloatingBallPose(Tilt: -4.5f) };
        var expressionLabels = new[] { "眨眼", "招呼", "悬停回应", "随机歪头" };
        for (var i = 0; i < expressions.Length; i++)
        {
            using var image = FloatingBallArtwork.Render(112, FloatingBallState.Idle, pose: expressions[i]);
            g.DrawImageUnscaled(image, 160 + i * 236, 624);
            g.DrawString(expressionLabels[i], caption, ink, 180 + i * 236, 754);
        }
        sheet.Save(Path.Combine(directory, "floating-ball-design.png"), ImageFormat.Png);
        using var receivingWarning = FloatingBallArtwork.Render(128, FloatingBallState.Drop, warning: true);
        receivingWarning.Save(Path.Combine(directory, "floating-ball-drop-warning.png"), ImageFormat.Png);
        using (var downloading = FloatingBallArtwork.Render(128, FloatingBallState.Downloading, downloadProgress: .5))
            downloading.Save(Path.Combine(directory, "floating-ball-downloading.png"), ImageFormat.Png);
        GenerateSequences(directory);
        Console.WriteLine("悬浮球形象已导出：" + directory);
    }

    private static void GenerateSequences(string directory)
    {
        var previews = new List<object>();
        object? receivingPreview = null;
        foreach (var form in Enum.GetValues<FloatingBallForm>().Where(f => f != FloatingBallForm.Robot))
        {
            var (state, label) = form switch
            {
                FloatingBallForm.Working => (FloatingBallState.Busy, "工作 · 能量球"),
                FloatingBallForm.Sleeping => (FloatingBallState.Paused, "暂停 · 休眠舱"),
                FloatingBallForm.Warning => (FloatingBallState.Warning, "异常 · 警戒核心"),
                FloatingBallForm.Reception => (FloatingBallState.Reception, "工单 · 耳麦接待"),
                FloatingBallForm.Information => (FloatingBallState.Information, "工单 · 事实提醒"),
                _ => (FloatingBallState.Drop, "拖入 · 接收舱")
            };
            var count = FloatingBallArtwork.FrameCount(form);
            using var strip = new Bitmap(count * 136 + 32, 352);
            using var graphics = Graphics.FromImage(strip);
            graphics.Clear(Color.FromArgb(245, 248, 253));
            using var font = new Font("Microsoft YaHei UI", 11);
            graphics.DrawString($"{label} / {count} 个关键帧 / {FloatingBallTransformation.Duration(form)}ms · 上行展开，下行收拢", font, Brushes.SlateGray, 16, 12);
            for (var i = 0; i < count; i++)
            {
                using var frame = FloatingBallArtwork.Frame(form, i / (float)(count - 1));
                using var sample = FloatingBallArtwork.Render(128, state, body: frame, transforming: i != count - 1);
                graphics.DrawImageUnscaled(sample, 16 + i * 136, 46);
                graphics.DrawImageUnscaled(sample, 16 + (count - 1 - i) * 136, 204);
            }
            strip.Save(Path.Combine(directory, $"mechanical-{form.ToString().ToLowerInvariant()}.png"), ImageFormat.Png);
            var samples = new List<object>();
            var steps = (int)Math.Ceiling(FloatingBallTransformation.Duration(form) / 33.0);
            for (var i = 0; i <= steps; i++)
            {
                using var frame = FloatingBallArtwork.Frame(form, i / (float)steps);
                using var large = FloatingBallArtwork.Render(128, state, body: frame, transforming: i != steps);
                using var small = FloatingBallArtwork.Render(64, state, body: frame, transforming: i != steps);
                samples.Add(new { large = DataImage(large), small = DataImage(small) });
            }
            var flow = new List<object>();
            if (form == FloatingBallForm.Receiving)
            {
                // 动态预览复用应用绘图，完整展开后播放一轮36帧的箭头流动。
                for (var i = 0; i < 36; i++)
                {
                    var pose = new FloatingBallPose(ReceivingFlow: true);
                    using var large = FloatingBallArtwork.Render(128, state, phase: i / 36f, pose: pose);
                    using var small = FloatingBallArtwork.Render(64, state, phase: i / 36f, pose: pose);
                    flow.Add(new { large = DataImage(large), small = DataImage(small) });
                }
            }
            var preview = new { label, duration = FloatingBallTransformation.Duration(form), frames = samples, flow };
            previews.Add(preview);
            if (form == FloatingBallForm.Receiving) receivingPreview = preview;
        }
        const string page = """
            <!doctype html><html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
            <title>悬浮球机械变形预览</title><style>
            *{box-sizing:border-box}body{margin:0;background:#f4f7fc;color:#26364c;font:15px system-ui,'Microsoft YaHei UI',sans-serif}main{max-width:780px;margin:48px auto;padding:24px}h1{font-size:26px}p{color:#617087;line-height:1.7}select,button{font:inherit;padding:9px 14px;border:1px solid #c6d0df;border-radius:10px;background:white;color:#26364c;cursor:pointer}.stages{display:flex;gap:18px;margin:24px 0}.stage{flex:1;text-align:center;background:#fff;border-radius:18px;padding:28px}.dark{background:#1c2635;color:white}img{display:block;margin:18px auto;object-fit:contain}.small{width:64px;height:64px}.large{width:128px;height:128px}label{display:inline-block;margin-right:12px}@media(max-width:500px){main{margin:10px auto;padding:18px}.stages{gap:10px}.stage{padding:16px 4px}}
            </style><main><h1>悬浮球 · 机械展开与收拢</h1><p>使用应用实际绘图代码导出。上方放大观察机械结构，下方为真实64px尺寸。接收舱展开后，箭头按1.2秒一轮向内下行，淡出后重新出现。</p>
            <label>形态 <select id="form"></select></label><button id="play">暂停预览</button><p id="status"></p>
            <div class="stages"><div class="stage">浅色背景<img class="large"><img class="small"></div><div class="stage dark">深色背景<img class="large"><img class="small"></div></div></main>
            <script>const forms=__FRAMES__,select=document.querySelector('#form'),status=document.querySelector('#status'),button=document.querySelector('#play');let start=performance.now(),paused=false,hold=0;
            forms.forEach((f,i)=>select.add(new Option(f.label,i)));select.onchange=()=>{start=performance.now();hold=0};button.onclick=()=>{paused=!paused;button.textContent=paused?'继续预览':'暂停预览';if(!paused)start=performance.now()-hold};
            function draw(now){const f=forms[select.value],keep=f.flow.length?2400:800,cycle=f.duration*2+keep+800;const t=paused?hold:(now-start)%cycle;hold=t;let p=t<f.duration?t/f.duration:t<f.duration+keep?1:t<f.duration*2+keep?1-(t-f.duration-keep)/f.duration:0;p=Math.max(0,Math.min(1,p));const image=p===1&&f.flow.length?f.flow[Math.floor(((t-f.duration)%1200)/1200*f.flow.length)]:f.frames[Math.round(p*(f.frames.length-1))];document.querySelectorAll('.large').forEach(e=>e.src=image.large);document.querySelectorAll('.small').forEach(e=>e.src=image.small);status.textContent=f.label+' · '+f.duration+'ms · '+(t<f.duration?'展开':t<f.duration+keep?(f.flow.length?'箭头向内流动':'保持'):t<f.duration*2+keep?'收拢':'机器人');requestAnimationFrame(draw)}requestAnimationFrame(draw);</script></html>
            """;
        File.WriteAllText(Path.Combine(directory, "mechanical-preview.html"), page.Replace("__FRAMES__", System.Text.Json.JsonSerializer.Serialize(previews)));
        File.WriteAllText(Path.Combine(directory, "receiving-arrow-preview.html"), page.Replace("__FRAMES__", System.Text.Json.JsonSerializer.Serialize(new[] { receivingPreview! })));
    }
    private static string DataImage(Bitmap bitmap)
    {
        using var stream = new MemoryStream(); bitmap.Save(stream, ImageFormat.Png);
        return "data:image/png;base64," + Convert.ToBase64String(stream.ToArray());
    }
}
