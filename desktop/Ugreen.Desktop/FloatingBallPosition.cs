using System.Drawing;
using System.Text.Json.Serialization;

namespace Ugreen.Desktop;

/// <summary>
/// 只记住显示器和可移动工作区中的比例，避免分辨率或 DPI 改变后球体跑到屏幕外。
/// 工作区不包含任务栏；显示器已移除时由窗口选择主屏并使用首次位置。
/// </summary>
public sealed record FloatingBallPosition(
    [property: JsonPropertyName("monitor")] string Monitor,
    [property: JsonPropertyName("x")] double X,
    [property: JsonPropertyName("y")] double Y)
{
    public static Point Restore(Rectangle work, int size, int margin, FloatingBallPosition? saved)
    {
        var width = Math.Max(0, work.Width - size);
        var height = Math.Max(0, work.Height - size);
        return saved == null ? new Point(work.Left + Math.Max(0, width - margin), work.Top + height / 2) :
            new Point(work.Left + (int)Math.Round(width * Math.Clamp(saved.X, 0, 1)),
                work.Top + (int)Math.Round(height * Math.Clamp(saved.Y, 0, 1)));
    }

    public static FloatingBallPosition Capture(string monitor, Rectangle work, Rectangle ball) => new(monitor,
        Math.Clamp((ball.Left - work.Left) / (double)Math.Max(1, work.Width - ball.Width), 0, 1),
        Math.Clamp((ball.Top - work.Top) / (double)Math.Max(1, work.Height - ball.Height), 0, 1));
}
