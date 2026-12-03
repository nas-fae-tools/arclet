using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;

namespace Ugreen.Desktop;

/// <summary>标记与名单使用同一窗口；将布局和绘制与 HWND 分离，以便在不同 DPI、工作区下验证边界。</summary>
internal readonly record struct TicketBadgeLayout(Rectangle Bounds, Rectangle Header, Rectangle Panel, int ListTop, int RowHeight, int VisibleRows, bool Above)
{
    public static TicketBadgeLayout Create(Rectangle ball, Rectangle work, Size header, int people, bool expanded, uint dpi)
    {
        var scale = dpi / 96.0;
        var rowHeight = (int)Math.Ceiling(26 * scale);
        var padding = (int)Math.Ceiling(12 * scale);
        var gap = (int)Math.Ceiling(4 * scale);
        if (work.Width > 2 * gap + header.Width) work.Inflate(-gap, 0);
        if (work.Height > ball.Height + 2 * (header.Height + gap)) work.Inflate(0, -gap);
        // 折叠时也按六行所需空间选边，确保点击与刷新前后标题仍在同一位置。
        var below = work.Bottom - ball.Bottom;
        var above = below < header.Height + gap + padding + 6 * rowHeight && ball.Top - work.Top > below;
        var space = above ? ball.Top - work.Top : work.Bottom - ball.Bottom;
        int CenterX(int width) => Math.Clamp(ball.Left + (ball.Width - width) / 2, work.Left, work.Right - width);
        var headerWidth = Math.Min(header.Width, work.Width);
        var headerHeight = Math.Min(header.Height, work.Height);
        var headerY = Math.Clamp(above ? ball.Top - headerHeight : ball.Bottom, work.Top, work.Bottom - headerHeight);
        var title = new Rectangle(CenterX(headerWidth), headerY, headerWidth, headerHeight);
        var rows = expanded ? Math.Min(Math.Clamp(people, 1, 6), Math.Max(0, (space - headerHeight - gap - padding) / rowHeight)) : 0;
        if (rows == 0) return new(title, new(Point.Empty, title.Size), Rectangle.Empty, 0, rowHeight, 0, above);
        var panelWidth = Math.Min(work.Width, (int)Math.Ceiling(220 * scale));
        var panelHeight = padding + rowHeight * rows;
        var panel = new Rectangle(CenterX(panelWidth), above ? title.Top - gap - panelHeight : title.Bottom + gap, panelWidth, panelHeight);
        var bounds = Rectangle.Union(title, panel);
        title.Offset(-bounds.X, -bounds.Y);
        panel.Offset(-bounds.X, -bounds.Y);
        return new(bounds, title, panel, panel.Top + padding / 2, rowHeight, rows, above);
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
        void DrawCard(Rectangle card)
        {
            var radius = Math.Min(10 * scale, Math.Max(1, Math.Min(card.Width, card.Height) - 2));
            using var path = new GraphicsPath();
            path.AddArc(card.Left + 1, card.Top + 1, radius, radius, 180, 90);
            path.AddArc(card.Right - radius - 1, card.Top + 1, radius, radius, 270, 90);
            path.AddArc(card.Right - radius - 1, card.Bottom - radius - 1, radius, radius, 0, 90);
            path.AddArc(card.Left + 1, card.Bottom - radius - 1, radius, radius, 90, 90);
            path.CloseFigure(); graphics.FillPath(background, path); graphics.DrawPath(border, path);
        }
        using var left = new StringFormat { LineAlignment = StringAlignment.Center, Trimming = StringTrimming.EllipsisCharacter, FormatFlags = StringFormatFlags.NoWrap };
        using var right = new StringFormat(left) { Alignment = StringAlignment.Far };
        var header = layout.Header;
        DrawCard(header);
        graphics.DrawString(text, font, foreground, new RectangleF(header.Left + 8 * scale, header.Top, Math.Max(0, header.Width - 30 * scale), header.Height), left);
        using var arrow = new Pen(foreground.Color, scale) { StartCap = LineCap.Round, EndCap = LineCap.Round };
        var ax = header.Right - 13 * scale; var ay = header.Top + header.Height / 2f;
        var direction = expanded != layout.Above ? -1 : 1;
        graphics.DrawLines(arrow, new PointF[] { new(ax - 3 * scale, ay - direction * scale), new(ax, ay + direction * 2 * scale), new(ax + 3 * scale, ay - direction * scale) });
        if (layout.VisibleRows == 0) return image;

        DrawCard(layout.Panel);
        graphics.TranslateTransform(layout.Panel.Left, 0);
        width = layout.Panel.Width;
        if (roster.People.Length == 0)
            graphics.DrawString(roster.Error.Length > 0 ? roster.Error : "当前无值班人员", font, secondary,
                new RectangleF(8 * scale, layout.ListTop, Math.Max(0, width - 16 * scale), layout.RowHeight), left);
        else
        {
            var scroll = roster.People.Length > layout.VisibleRows;
            var edge = (scroll ? 14 : 8) * scale;
            var countWidth = Math.Min(width / 3f, Math.Max(24 * scale, roster.People.Max(person => graphics.MeasureString(person.Count?.ToString() ?? "—", font).Width)));
            for (var row = 0; row < layout.VisibleRows && offset + row < roster.People.Length; row++)
            {
                var person = roster.People[offset + row];
                var y = layout.ListTop + row * layout.RowHeight;
                var nameWidth = Math.Max(0, width - edge - countWidth - 16 * scale);
                var detail = $" · {person.ShiftCode} 班" + (person.Online == false ? " · 离线" : "");
                var detailWidth = Math.Min(nameWidth, (float)Math.Ceiling(graphics.MeasureString(detail, font).Width));
                var nameFont = person.IsSelf ? bold : font;
                var textWidth = Math.Min(nameWidth - detailWidth, (float)Math.Ceiling(graphics.MeasureString(person.Name, nameFont).Width));
                graphics.DrawString(person.Name, nameFont, person.Online == false ? secondary : foreground,
                    new RectangleF(8 * scale, y, textWidth, layout.RowHeight), left);
                graphics.DrawString(detail, font, secondary, new RectangleF(8 * scale + textWidth, y, detailWidth, layout.RowHeight), left);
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

    public static Bitmap FadePanel(Bitmap image, TicketBadgeLayout layout, byte opacity)
    {
        var frame = new Bitmap(image.Width, image.Height, PixelFormat.Format32bppPArgb);
        using var graphics = Graphics.FromImage(frame);
        graphics.DrawImage(image, layout.Header, layout.Header, GraphicsUnit.Pixel);
        using var attributes = new ImageAttributes();
        attributes.SetColorMatrix(new ColorMatrix { Matrix33 = opacity / 255f });
        var panel = layout.Panel;
        graphics.DrawImage(image, panel, panel.X, panel.Y, panel.Width, panel.Height, GraphicsUnit.Pixel, attributes);
        return frame;
    }
}
