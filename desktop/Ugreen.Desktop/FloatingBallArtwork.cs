using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

namespace Ugreen.Desktop;

internal enum FloatingBallState { Idle, Busy, Paused, Warning, Drop, Initializing, Waiting, Reception, Information, Offline }

/// <summary>
/// 原创机械形态共用正面机位和透明画布；每条序列的首帧都是机器人，后续帧是真实 3D 素材。
/// 首次加载缩为 256 像素并关闭文件句柄。插值直接混合预乘透明像素，避免普通半透明叠画
/// 造成中心变淡或出现暗边；高对比度用系统颜色和不同轮廓表达同样的业务状态。
/// </summary>
internal static class FloatingBallArtwork
{
    public const int LogicalSize = 64;
    private static readonly Lazy<Bitmap> Idle = new(() => Load("idle"));
    private static readonly Lazy<Bitmap> Blink = new(() => Load("blink"));
    private static readonly Lazy<Bitmap> Wink = new(() => Load("wink"));
    private static readonly Lazy<Bitmap[]>[] Sequences =
    [
        new(() => [Idle.Value]), new(() => Sequence("working", 7)), new(() => Sequence("sleeping", 4)),
        new(() => Sequence("warning", 5)), new(() => Sequence("receiving", 3)),
        new(() => Sequence("reception", 4)), new(() => Sequence("information", 4)), new(() => Sequence("offline", 4))
    ];

    public static void EnsureAssets() { foreach (var sequence in Sequences) _ = sequence.Value; _ = Blink.Value; _ = Wink.Value; }
    private static Bitmap[] Sequence(string prefix, int count) => [Idle.Value, .. Enumerable.Range(1, count).Select(i => Load($"{prefix}-{i:00}"))];
    internal static int FrameCount(FloatingBallForm form) => Sequences[(int)form].Value.Length;
    internal static Bitmap[] DefaultSequence(FloatingBallForm form) => Sequences[(int)form].Value;
    internal static Bitmap Frame(FloatingBallForm form, float cursor, ThemeBallArtwork? theme = null)
    {
        var frames = theme?.Sequence(form) ?? Sequences[(int)form].Value;
        var index = Math.Clamp(cursor, 0, 1) * (frames.Length - 1);
        var first = (int)index; var second = Math.Min(first + 1, frames.Length - 1);
        return first == second ? (Bitmap)frames[first].Clone() : Mix(frames[first], frames[second], index - first);
    }
    internal static Bitmap Mix(Bitmap first, Bitmap second, float weight)
    {
        var result = new Bitmap(first.Width, first.Height, PixelFormat.Format32bppPArgb);
        var rectangle = new Rectangle(0, 0, first.Width, first.Height);
        BitmapData? a = null, b = null, output = null;
        var complete = false;
        try
        {
            a = first.LockBits(rectangle, ImageLockMode.ReadOnly, PixelFormat.Format32bppPArgb);
            b = second.LockBits(rectangle, ImageLockMode.ReadOnly, PixelFormat.Format32bppPArgb);
            output = result.LockBits(rectangle, ImageLockMode.WriteOnly, PixelFormat.Format32bppPArgb);
            var length = first.Width * first.Height * 4;
            var source = new byte[length]; var target = new byte[length];
            Marshal.Copy(a.Scan0, source, 0, length); Marshal.Copy(b.Scan0, target, 0, length);
            var amount = (int)Math.Round(Math.Clamp(weight, 0, 1) * 256);
            for (var i = 0; i < length; i++) source[i] = (byte)((source[i] * (256 - amount) + target[i] * amount + 128) >> 8);
            Marshal.Copy(source, 0, output.Scan0, length);
            complete = true;
        }
        finally
        {
            if (a != null) first.UnlockBits(a); if (b != null) second.UnlockBits(b); if (output != null) result.UnlockBits(output);
            if (!complete) result.Dispose();
        }
        return result;
    }

    public static Bitmap Render(int size, FloatingBallState state, bool highContrast = false, float phase = 0,
        FloatingBallPose? pose = null, Image? body = null, bool transforming = false, bool warning = false, ThemeBallArtwork? theme = null)
    {
        var bitmap = new Bitmap(size, size, PixelFormat.Format32bppPArgb);
        using var g = Graphics.FromImage(bitmap);
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.InterpolationMode = InterpolationMode.HighQualityBicubic;
        g.PixelOffsetMode = PixelOffsetMode.HighQuality;
        g.ScaleTransform(size / 64f, size / 64f);
        var accent = highContrast ? SystemColors.Highlight : state == FloatingBallState.Warning ? Color.FromArgb(246, 158, 48) : Color.FromArgb(33, 211, 195);
        var visual = pose ?? new FloatingBallPose(Scale: 1);
        if (visual.Highlight)
        {
            using var halo = new Pen(highContrast ? SystemColors.Highlight : Color.FromArgb(160, accent), 1.4f);
            g.DrawEllipse(halo, 4, 5, 56, 54);
        }
        var transform = g.Save();
        g.TranslateTransform(32, 32 + visual.OffsetY);
        g.RotateTransform(visual.Tilt);
        g.ScaleTransform(visual.Scale, visual.Scale);
        g.TranslateTransform(-32, -32);
        var form = FloatingBallTransformation.FormFor(state, state == FloatingBallState.Drop);
        if (highContrast) DrawContrast(g, form);
        else
        {
            if (form == FloatingBallForm.Working) DrawOrbit(g, phase + .5f, Color.FromArgb(75, accent));
            var expression = state == FloatingBallState.Idle && !transforming ? visual.Expression : FloatingBallExpression.Normal;
            using var fallback = body == null ? Frame(form, 1, theme) : null;
            var image = expression == FloatingBallExpression.Blink ? theme?.Image("blink") ?? Blink.Value : expression == FloatingBallExpression.Wink ? theme?.Image("wink") ?? Wink.Value : body ?? fallback!;
            g.DrawImage(image, new Rectangle(3, 3, 58, 58));
            if (form == FloatingBallForm.Working) DrawOrbit(g, phase, accent);
        }
        g.Restore(transform);
        if (state == FloatingBallState.Information)
        {
            using var info = new Pen(highContrast ? SystemColors.Window : Color.FromArgb(78, 46, 6), 2.4f) { StartCap = LineCap.Round, EndCap = LineCap.Round };
            g.DrawLine(info, 32, 28, 32, 28.2f);
            g.DrawLine(info, 32, 34, 32, 41);
        }
        if (state == FloatingBallState.Offline)
        {
            // 断开的链节加斜杠，保持 64px 可辨识度，不仅以灰蓝灯光表达离线。
            using var link = new Pen(highContrast ? SystemColors.Window : Color.FromArgb(177, 198, 222), 1.8f) { StartCap = LineCap.Round, EndCap = LineCap.Round };
            g.DrawArc(link, 23, 37, 10, 7, 80, 230);
            g.DrawArc(link, 31, 37, 10, 7, 260, 230);
            g.DrawLine(link, 28, 45, 36, 36);
        }
        if (state is FloatingBallState.Paused or FloatingBallState.Warning or FloatingBallState.Drop)
        {
            // 状态符号位于形态中心，不仅依赖灯光颜色区分；接收口的实色中心保持命中稳定。
            var symbol = highContrast ? SystemColors.Window : state == FloatingBallState.Paused ? Color.FromArgb(65, 86, 104) :
                state == FloatingBallState.Warning ? Color.FromArgb(87, 49, 4) : Color.White;
            using var mark = new Pen(symbol, 2.2f) { StartCap = LineCap.Round, EndCap = LineCap.Round };
            if (state == FloatingBallState.Warning)
            { g.DrawLine(mark, 32, 25, 32, 33); g.DrawLine(mark, 32, 38, 32, 38.3f); }
            else if (state == FloatingBallState.Paused)
            { g.DrawLine(mark, 29, 29, 29, 36); g.DrawLine(mark, 35, 29, 35, 36); }
            else
            {
                var offset = 0f;
                if (visual.ReceivingFlow && !highContrast)
                {
                    // 只在实色舱口上移动箭头，缓入下行并淡出复位；不改变球体的透明命中区域。
                    var progress = phase % 1;
                    offset = -2.5f + 2.5f * (1 - MathF.Cos(progress * MathF.PI));
                    mark.Color = Color.FromArgb((int)(255 * MathF.Sin(progress * MathF.PI)), symbol);
                }
                g.DrawLine(mark, 32, 25 + offset, 32, 38 + offset);
                g.DrawLine(mark, 26, 32 + offset, 32, 38 + offset);
                g.DrawLine(mark, 38, 32 + offset, 32, 38 + offset);
            }
        }
        if (warning && state != FloatingBallState.Warning)
        {
            using var badge = new SolidBrush(highContrast ? SystemColors.Highlight : Color.FromArgb(246, 158, 48));
            g.FillEllipse(badge, 45, 43, 15, 15);
            using var border = new Pen(highContrast ? SystemColors.Window : Color.White, 1.3f);
            g.DrawEllipse(border, 45, 43, 15, 15);
            using var mark = new Pen(highContrast ? SystemColors.HighlightText : Color.FromArgb(87, 49, 4), 1.7f) { StartCap = LineCap.Round, EndCap = LineCap.Round };
            g.DrawLine(mark, 52.5f, 46.5f, 52.5f, 51); g.DrawLine(mark, 52.5f, 54, 52.5f, 54.2f);
        }
        return bitmap;
    }

    private static Bitmap Load(string name)
    {
        var path = Path.Combine(AppContext.BaseDirectory, "Assets", "FloatingBall", name + ".png");
        if (!File.Exists(path)) throw new IOException($"悬浮球 3D 形象文件缺失，请修复安装：{name}.png");
        using var stream = File.OpenRead(path);
        using var source = Image.FromStream(stream);
        var bitmap = new Bitmap(256, 256, PixelFormat.Format32bppPArgb);
        using var g = Graphics.FromImage(bitmap);
        g.InterpolationMode = InterpolationMode.HighQualityBicubic;
        g.PixelOffsetMode = PixelOffsetMode.HighQuality;
        g.DrawImage(source, new Rectangle(0, 0, 256, 256));
        return bitmap;
    }

    private static void DrawOrbit(Graphics g, float phase, Color color)
    {
        var saved = g.Save();
        g.TranslateTransform(32, 32); g.RotateTransform(25);
        using var orbit = new Pen(color, 1.5f) { StartCap = LineCap.Round, EndCap = LineCap.Round };
        g.DrawArc(orbit, -29, -12, 58, 24, phase * 360, 95);
        g.Restore(saved);
    }

    private static void DrawContrast(Graphics g, FloatingBallForm form)
    {
        using var body = new SolidBrush(SystemColors.Window);
        using var dark = new SolidBrush(SystemColors.WindowText);
        using var outline = new Pen(SystemColors.WindowText, 1.6f);
        if (form != FloatingBallForm.Robot)
        {
            if (form == FloatingBallForm.Sleeping)
            { g.FillEllipse(body, 6, 16, 52, 35); g.DrawEllipse(outline, 6, 16, 52, 35); }
            else if (form == FloatingBallForm.Warning)
            {
                PointF[] shield = [new(8, 13), new(32, 7), new(56, 13), new(52, 43), new(32, 57), new(12, 43)];
                g.FillPolygon(body, shield); g.DrawPolygon(outline, shield);
            }
            else if (form == FloatingBallForm.Receiving)
            { g.FillRectangle(body, 10, 23, 44, 29); g.DrawRectangle(outline, 10, 23, 44, 29); g.DrawLines(outline, [new(10, 21), new(15, 9), new(49, 9), new(54, 21)]); }
            else if (form == FloatingBallForm.Information)
            { g.FillRectangle(body, 6, 14, 52, 38); g.DrawRectangle(outline, 6, 14, 52, 38); }
            else if (form == FloatingBallForm.Reception)
            {
                g.FillEllipse(body, 8, 8, 48, 48); g.DrawEllipse(outline, 8, 8, 48, 48);
                g.FillRectangle(body, 3, 23, 7, 20); g.DrawRectangle(outline, 3, 23, 7, 20);
                g.FillRectangle(body, 54, 23, 7, 20); g.DrawRectangle(outline, 54, 23, 7, 20);
                g.DrawLines(outline, [new(57, 41), new(45, 48), new(39, 48)]);
            }
            else if (form == FloatingBallForm.Offline)
            {
                g.FillEllipse(body, 8, 8, 48, 48); g.DrawEllipse(outline, 8, 8, 48, 48);
                g.DrawLine(outline, 5, 27, 5, 37); g.DrawLine(outline, 59, 27, 59, 37);
            }
            else { g.FillEllipse(body, 8, 8, 48, 48); g.DrawEllipse(outline, 8, 8, 48, 48); }
            g.FillEllipse(dark, 20, 20, 24, 24);
            return;
        }
        g.FillEllipse(body, 6, 7, 52, 50); g.DrawEllipse(outline, 6, 7, 52, 50);
        g.FillEllipse(dark, 11, 18, 42, 27);
        using var eye = new Pen(SystemColors.Window, 3) { StartCap = LineCap.Round, EndCap = LineCap.Round };
        g.DrawArc(eye, 20, 27, 8, 7, 190, 160); g.DrawArc(eye, 36, 27, 8, 7, 190, 160);
        g.FillRectangle(dark, 24, 49, 16, 3);
    }
}
