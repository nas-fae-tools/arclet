using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;
using System.Globalization;

namespace Ugreen.Desktop;

/// <summary>
/// 悬停汇报只组合已有业务状态，不推算百分比或剩余时间。文字与绘图分离，
/// 便于验证异常与运行任务同时存在、监控暂停期间手动分析等真实组合。
/// 每条信息独占一行；文件名按实际字宽居中省略，保留扩展名和完整无障碍文本。
/// </summary>
internal static class FloatingBallStatus
{
    internal static string ForState(FloatingBallState state, string business, string? duty, bool preparingUpdate = false) =>
        !preparingUpdate && !string.IsNullOrEmpty(duty) && state is (FloatingBallState.Idle or FloatingBallState.Reception or FloatingBallState.Information or FloatingBallState.Offline)
            ? duty : business;

    public static string FormatCloud(string status, string name, string stage, int waiting, string analysis)
    {
        var lines = new List<string>();
        if (!string.IsNullOrWhiteSpace(status)) lines.Add(SingleLine(status));
        lines.Add("云端：" + SingleLine(name));
        lines.Add(SingleLine(stage) + (waiting > 0 ? $" · 待下载 {waiting} 份" : ""));
        if (!string.IsNullOrWhiteSpace(analysis)) lines.Add(SingleLine(analysis));
        return string.Join('\n', lines.Take(4));
    }

    public static string Format(string status, string? name, string stage, string duration, int queued, bool monitorPaused)
    {
        var lines = new List<string>();
        if (!string.IsNullOrWhiteSpace(status)) lines.Add(SingleLine(status));
        var running = !string.IsNullOrEmpty(name);
        if (running)
        {
            var filename = SingleLine(Path.GetFileName(name!.TrimEnd('\\', '/')));
            lines.Add("分析：" + filename);
            var phase = SingleLine(stage);
            // 核心解压阶段含有文件名，首行已经展示，删去重复后缀给耗时和队列留出空间。
            if (phase.EndsWith("：" + filename, StringComparison.OrdinalIgnoreCase)) phase = phase[..^(filename.Length + 1)];
            var details = new List<string> { string.IsNullOrWhiteSpace(phase) ? "处理中" : phase };
            if (!string.IsNullOrEmpty(duration)) details.Add(duration);
            if (queued > 0) details.Add($"排队 {queued}");
            lines.Add(string.Join(" · ", details));
        }
        else if (queued > 0) lines.Add($"等待分析 · {queued} 个任务");
        if (monitorPaused && (running || queued > 0)) lines.Add("监控已暂停");
        return string.Join('\n', lines.Take(4));
    }

    private static string SingleLine(string text) => text.Replace('\r', ' ').Replace('\n', ' ').Replace('\t', ' ').Trim();
    private static string[] Lines(string text) => text.Split('\n', StringSplitOptions.RemoveEmptyEntries).Take(4).ToArray();
    private static Font TextFont() => new("Segoe UI", 13, FontStyle.Regular, GraphicsUnit.Pixel);
    private static StringFormat TextFormat() => new(StringFormat.GenericTypographic) { FormatFlags = StringFormatFlags.NoWrap | StringFormatFlags.MeasureTrailingSpaces };

    /// <summary>所有位置使用当前显示器的物理像素；气泡在球体外侧，负坐标和缩放不会改变命中区。</summary>
    public static FloatingBallStatusLayout Layout(string text, Rectangle ball, Rectangle work, uint dpi, Rectangle roster = default)
    {
        var scale = dpi / 96f;
        using var bitmap = new Bitmap(1, 1);
        using var graphics = Graphics.FromImage(bitmap);
        using var font = TextFont(); using var format = TextFormat();
        var lines = Lines(text);
        var logicalWidth = Math.Clamp(lines.Select(line => graphics.MeasureString(line, font, int.MaxValue, format).Width).DefaultIfEmpty(0).Max() + 38, 160, 288);
        var height = (int)Math.Ceiling((lines.Length * 20 + 32) * scale);
        var margin = (int)Math.Ceiling(8 * scale);
        if (height > work.Height - margin * 2) return default;
        var y = Math.Clamp(ball.Top + (ball.Height - height) / 2, work.Top + margin, work.Bottom - margin - height);
        var leftEdge = ball.Left - margin;
        var rightEdge = ball.Right + margin;
        // 名单可在球体上下两侧展开，气泡优先保持原有垂直对齐，再从横向避开名单。
        if (!roster.IsEmpty && roster.Top < y + height && roster.Bottom > y)
        {
            leftEdge = Math.Min(leftEdge, roster.Left - margin);
            rightEdge = Math.Max(rightEdge, roster.Right + margin);
            if (Math.Max(leftEdge - work.Left - margin, work.Right - margin - rightEdge) < 64 * scale)
            {
                var above = roster.Top - height - margin;
                var below = roster.Bottom + margin;
                var freeY = above >= work.Top + margin ? above : below;
                if (freeY <= work.Bottom - margin - height)
                {
                    y = freeY;
                    leftEdge = ball.Left - margin;
                    rightEdge = ball.Right + margin;
                }
            }
        }
        var leftSpace = leftEdge - work.Left - margin;
        var rightSpace = work.Right - margin - rightEdge;
        var onLeft = leftSpace >= rightSpace;
        var width = Math.Min((int)Math.Ceiling(logicalWidth * scale), onLeft ? leftSpace : rightSpace);
        // 工作区极窄且无法在球体外放下一行时不覆盖球体；正常桌面总能选择空间更大的一侧。
        if (width < 64 * scale) return default;
        var x = onLeft ? leftEdge - width : rightEdge;
        var tail = Math.Clamp((ball.Top + ball.Height / 2f - y) / scale, 22, height / scale - 22);
        return new(new Rectangle(x, y, width, height), onLeft, tail);
    }

    /// <summary>预乘透明位图只在外缘透明；背景保持实色，灰度抗锯齿避免透明桌面上的彩色字边。</summary>
    public static Bitmap Render(string text, FloatingBallStatusLayout layout, uint dpi, bool dark, bool warning)
    {
        var bitmap = new Bitmap(layout.Bounds.Width, layout.Bounds.Height, PixelFormat.Format32bppPArgb);
        using var graphics = Graphics.FromImage(bitmap);
        graphics.SmoothingMode = SmoothingMode.AntiAlias;
        graphics.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
        var scale = dpi / 96f;
        graphics.ScaleTransform(scale, scale);
        var width = bitmap.Width / scale; var height = bitmap.Height / scale;
        var body = new RectangleF(layout.TailOnRight ? 4 : 10, 4, width - 14, height - 8);
        using var shape = Shape(body, layout.TailOnRight, layout.TailY);
        {
            using var shadow = new Pen(Color.FromArgb(dark ? 36 : 20, 0, 0, 0), 6);
            graphics.TranslateTransform(0, 1); graphics.DrawPath(shadow, shape); graphics.TranslateTransform(0, -1);
        }
        var background = dark ? Color.FromArgb(26, 39, 51) : Color.FromArgb(249, 252, 255);
        using var fill = new SolidBrush(background); graphics.FillPath(fill, shape);
        var borderColor = warning ? Color.FromArgb(190, 205, 128, 62) : dark ? Color.FromArgb(130, 82, 162, 178) : Color.FromArgb(170, 159, 193, 205);
        using var border = new Pen(borderColor, 1); graphics.DrawPath(border, shape);
        using var font = TextFont(); using var format = TextFormat();
        var foreground = dark ? Color.FromArgb(231, 240, 246) : Color.FromArgb(31, 50, 65);
        using var ink = new SolidBrush(foreground);
        var contentWidth = body.Width - 24;
        var lines = Lines(text);
        for (var i = 0; i < lines.Length; i++)
        {
            var line = FitLine(lines[i], value => graphics.MeasureString(value, font, int.MaxValue, format).Width <= contentWidth);
            graphics.DrawString(line, font, ink, new PointF(body.Left + 12, body.Top + 12 + i * 20), format);
        }
        return bitmap;
    }

    /// <summary>以文本元素为单位省略，避免截断中文组合字符或 emoji；多段日志包扩展名保持完整。</summary>
    internal static string FitLine(string text, Func<string, bool> fits)
    {
        if (fits(text)) return text;
        const string prefix = "分析：";
        var filename = text.StartsWith(prefix, StringComparison.Ordinal);
        if (!filename)
        {
            var detail = text.IndexOf(" · 已用 ", StringComparison.Ordinal);
            if (detail < 0) detail = text.IndexOf(" · 排队 ", StringComparison.Ordinal);
            if (detail > 0)
            {
                var stage = text[..detail]; var suffix = text[detail..];
                var fitted = FitLine(stage, value => fits(value + suffix));
                if (fits(fitted + suffix)) return fitted + suffix;
            }
        }
        var name = filename ? text[prefix.Length..] : text;
        var elements = StringInfo.ParseCombiningCharacters(name);
        var extension = filename ? new[] { ".tar.gz", ".tar.bz2", ".tar.xz" }.FirstOrDefault(ext => name.EndsWith(ext, StringComparison.OrdinalIgnoreCase)) ?? Path.GetExtension(name) : "";
        var suffixLength = StringInfo.ParseCombiningCharacters(extension).Length;
        for (var kept = elements.Length - 1; kept >= suffixLength; kept--)
        {
            var head = filename ? (kept - suffixLength + 1) / 2 : kept;
            var tail = filename ? kept - head : 0;
            var first = head == 0 ? "" : name[..elements[head]];
            var last = tail == 0 ? "" : name[elements[elements.Length - tail]..];
            var result = (filename ? prefix : "") + first + "…" + last;
            if (fits(result)) return result;
        }
        return "…";
    }

    private static GraphicsPath Shape(RectangleF body, bool right, float tail)
    {
        const float radius = 12; const float arrow = 6;
        var path = new GraphicsPath();
        path.AddArc(body.Left, body.Top, radius * 2, radius * 2, 180, 90);
        path.AddArc(body.Right - radius * 2, body.Top, radius * 2, radius * 2, 270, 90);
        if (right)
        {
            path.AddLine(body.Right, body.Top + radius, body.Right, tail - arrow);
            path.AddLine(body.Right, tail - arrow, body.Right + arrow, tail);
            path.AddLine(body.Right + arrow, tail, body.Right, tail + arrow);
        }
        path.AddArc(body.Right - radius * 2, body.Bottom - radius * 2, radius * 2, radius * 2, 0, 90);
        path.AddArc(body.Left, body.Bottom - radius * 2, radius * 2, radius * 2, 90, 90);
        if (!right)
        {
            path.AddLine(body.Left, body.Bottom - radius, body.Left, tail + arrow);
            path.AddLine(body.Left, tail + arrow, body.Left - arrow, tail);
            path.AddLine(body.Left - arrow, tail, body.Left, tail - arrow);
        }
        path.CloseFigure();
        return path;
    }
}

internal readonly record struct FloatingBallStatusLayout(Rectangle Bounds, bool TailOnRight, float TailY);
