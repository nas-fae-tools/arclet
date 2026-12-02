using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;

namespace Ugreen.Desktop;

/// <summary>标记与名单使用同一窗口；将布局和绘制与 HWND 分离，以便在不同 DPI、工作区下验证边界。</summary>
internal readonly record struct TicketBadgeLayout(Rectangle Bounds, Rectangle Header, int ListTop, int RowHeight, int VisibleRows)
{
    public static TicketBadgeLayout Create(Rectangle ball, Rectangle work, Size header, int people, bool expanded, uint dpi)
    {
        var scale = dpi / 96.0;
        var rowHeight = (int)Math.Ceiling(26 * scale);
        var padding = (int)Math.Ceiling(12 * scale);
        var width = Math.Max(1, Math.Min(work.Width, expanded ? Math.Max(header.Width, (int)Math.Ceiling(220 * scale)) : header.Width));
        var belowRows = Math.Max(0, (work.Bottom - ball.Bottom - header.Height - padding) / rowHeight);
        var above = expanded ? belowRows == 0 : work.Bottom - ball.Bottom < header.Height;
        var space = above ? ball.Top - work.Top : work.Bottom - ball.Bottom;
        var rows = expanded ? Math.Min(Math.Min(6, Math.Max(1, people)), Math.Max(0, (space - header.Height - padding) / rowHeight)) : 0;
        var height = Math.Max(1, Math.Min(work.Height, header.Height + (rows > 0 ? padding + rows * rowHeight : 0)));
        var x = Math.Clamp(ball.Left + (ball.Width - width) / 2, work.Left, Math.Max(work.Left, work.Right - width));
        var y = Math.Clamp(above ? ball.Top - height : ball.Bottom, work.Top, Math.Max(work.Top, work.Bottom - height));
        var headerRect = new Rectangle(0, above ? Math.Max(0, height - header.Height) : 0, width, Math.Min(header.Height, height));
        return new(new(x, y, width, height), headerRect, above ? padding / 2 : header.Height + padding / 2, rowHeight, rows);
    }
}

internal static class TicketBadgeArtwork
{
    public static Size MeasureHeader(string text, uint dpi)
    {
        var scale = dpi / 96f;
        using var font = new Font("Segoe UI", 12 * scale, FontStyle.Regular, GraphicsUnit.Pixel);
        using var bitmap = new Bitmap(1, 1);
        using var graphics = Graphics.FromImage(bitmap);
        return new((int)Math.Ceiling(graphics.MeasureString(text, font).Width + 30 * scale), (int)Math.Ceiling(23 * scale));
    }

    public static Bitmap Render(TicketBadgeLayout layout, string text, TicketDutyRoster roster, int offset, uint dpi, bool dark, bool expanded)
    {
        var scale = dpi / 96f;
        var width = layout.Bounds.Width; var height = layout.Bounds.Height;
        var image = new Bitmap(width, height, PixelFormat.Format32bppPArgb);
        using var graphics = Graphics.FromImage(image);
        graphics.SmoothingMode = SmoothingMode.AntiAlias;
        graphics.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
        using var font = new Font("Segoe UI", 12 * scale, FontStyle.Regular, GraphicsUnit.Pixel);
        using var bold = new Font(font, FontStyle.Bold);
        using var background = new SolidBrush(dark ? Color.FromArgb(26, 39, 51) : Color.FromArgb(249, 252, 255));
        using var foreground = new SolidBrush(dark ? Color.FromArgb(231, 240, 246) : Color.FromArgb(31, 50, 65));
        using var secondary = new SolidBrush(dark ? Color.FromArgb(173, 190, 203) : Color.FromArgb(88, 109, 125));
        using var border = new Pen(Color.FromArgb(140, 110, 160, 170));
        using var path = new GraphicsPath();
        var radius = Math.Min(10 * scale, Math.Max(1, Math.Min(width, height) - 2));
        path.AddArc(1, 1, radius, radius, 180, 90); path.AddArc(width - radius - 1, 1, radius, radius, 270, 90);
        path.AddArc(width - radius - 1, height - radius - 1, radius, radius, 0, 90); path.AddArc(1, height - radius - 1, radius, radius, 90, 90); path.CloseFigure();
        graphics.FillPath(background, path); graphics.DrawPath(border, path);
        using var left = new StringFormat { LineAlignment = StringAlignment.Center, Trimming = StringTrimming.EllipsisCharacter, FormatFlags = StringFormatFlags.NoWrap };
        using var right = new StringFormat(left) { Alignment = StringAlignment.Far };
        var header = layout.Header;
        graphics.DrawString(text, font, foreground, new RectangleF(8 * scale, header.Top, Math.Max(0, width - 30 * scale), header.Height), left);
        using var arrow = new Pen(foreground.Color, scale) { StartCap = LineCap.Round, EndCap = LineCap.Round };
        var ax = width - 13 * scale; var ay = header.Top + header.Height / 2f;
        var direction = expanded ? -1 : 1;
        graphics.DrawLines(arrow, new PointF[] { new(ax - 3 * scale, ay - direction * scale), new(ax, ay + direction * 2 * scale), new(ax + 3 * scale, ay - direction * scale) });
        if (layout.VisibleRows == 0) return image;

        var separator = header.Top > 0 ? header.Top : header.Bottom;
        graphics.DrawLine(border, 8 * scale, separator, width - 8 * scale, separator);
        if (roster.People.Length == 0)
            graphics.DrawString(roster.Error.Length > 0 ? roster.Error : "当前无值班人员", font, secondary,
                new RectangleF(8 * scale, layout.ListTop, Math.Max(0, width - 16 * scale), layout.RowHeight), left);
        else
        {
            var scroll = roster.People.Length > layout.VisibleRows;
            var edge = (scroll ? 14 : 8) * scale;
            var countWidth = 64 * scale;
            for (var row = 0; row < layout.VisibleRows && offset + row < roster.People.Length; row++)
            {
                var person = roster.People[offset + row];
                var y = layout.ListTop + row * layout.RowHeight;
                var nameWidth = Math.Max(0, width - edge - countWidth - 16 * scale);
                var offlineWidth = person.Online == false ? graphics.MeasureString(" · 离线", font).Width : 0;
                // 长姓名可以省略，但明确的离线状态不能跟着被截掉，也不能挤占接待人数列。
                graphics.DrawString(person.Name, person.IsSelf ? bold : font, person.Online == false ? secondary : foreground,
                    new RectangleF(8 * scale, y, Math.Max(0, nameWidth - offlineWidth), layout.RowHeight), left);
                if (person.Online == false)
                    graphics.DrawString(" · 离线", font, secondary,
                        new RectangleF(8 * scale + nameWidth - offlineWidth, y, offlineWidth, layout.RowHeight), left);
                graphics.DrawString(person.Count?.ToString() ?? "—", font, foreground,
                    new RectangleF(width - edge - countWidth, y, countWidth, layout.RowHeight), right);
            }
            if (scroll)
            {
                var track = layout.VisibleRows * layout.RowHeight;
                var thumb = Math.Max(8 * scale, track * layout.VisibleRows / (float)roster.People.Length);
                var y = layout.ListTop + (track - thumb) * offset / Math.Max(1, roster.People.Length - layout.VisibleRows);
                graphics.FillRectangle(secondary, width - 5 * scale, y, 2 * scale, thumb);
            }
        }
        return image;
    }
}
