using System.Drawing;
using System.Drawing.Imaging;
using System.Xml.Linq;
using Ugreen.Desktop;

internal static class DesktopLayoutTests
{
    public static void Run(Action<bool, string> check)
    {
        foreach (var range in new[] { WindowSizeRange.Main, WindowSizeRange.Settings, WindowSizeRange.Login, WindowSizeRange.Update })
        foreach (var scale in new[] { 1d, 1.25, 1.5, 2 })
        {
            var large = range.Pixels(scale, 3840, 2160);
            check(large.MinWidth == Math.Ceiling(range.MinWidth * scale) && large.MinHeight == Math.Ceiling(range.MinHeight * scale) && large.MaxWidth == Math.Floor(range.MaxWidth * scale) && large.MaxHeight == Math.Floor(range.MaxHeight * scale), $"{scale:P0} 外框范围按当前 DPI 换算");
            check(range.Pixels(scale, 320, 200) == new WindowSizeRange(320, 200, 320, 200), "小工作区优先于固定上下限");
        }
        check(WindowSizeRange.Main.Proportional(600, 360, 900, 400) == (900, 540), "斜向拖动保持起始窗口比例");
        check(WindowSizeRange.Cloud.Proportional(480, 120, 900, 100) == (560, 140), "云端等比放大止于客户区上限，保留下载位置底栏");
        check(WindowSizeRange.Main.Proportional(900, 540, 300, 200) == (600, 360), "等比缩小时先碰到的高度下限同时约束宽度");
        var interaction = new TicketBadgeInteraction();
        check(!interaction.Expanded && interaction.Toggle(), "点击展开并保留名单");
        interaction.Scroll(-60, 10, 6);
        check(interaction.Offset == 0, "高精度滚轮不足一格时不跳行");
        interaction.Scroll(-60, 10, 6); interaction.Scroll(-1200, 10, 6);
        check(interaction.Offset == 4, "滚动到最后一屏不越过末尾");
        interaction.LimitOffset(7, 6);
        check(interaction.Offset == 1 && interaction.Close() && !interaction.Close() && interaction.Offset == 0 && !interaction.Expanded,
            "刷新缩短名单后修正位置，退出时清空展开状态");
        check(interaction.Toggle() && interaction.Offset == 0 && !interaction.Toggle(), "重新打开回到首行，再次点击收起");
        foreach (var scale in new[] { 1.0, 1.25, 1.5, 2.0 })
        {
            var layout = new RunLogLayout();
            var initial = (int)(360 * scale);
            for (var i = 0; i < 8; i++)
            {
                var expanded = layout.Toggle(true, 157, initial, scale, 2000, 360);
                check(expanded == initial + (int)Math.Ceiling(157 * scale) && layout.Toggle(false, 157, expanded, scale, 2000, 360) == initial,
                    $"{scale:P0} 连续切换第 {i + 1} 次保持完整高度且不漂移");
            }
            var limited = layout.Toggle(true, 157, initial, scale, 21, 360);
            check(limited == initial + 21 && layout.Toggle(false, 157, limited, scale, 2000, 360) == initial, $"{scale:P0} 工作区不足只扣回实际新增高度");
            var height = layout.Toggle(true, 157, initial, scale, 0, 360);
            check(height == initial && layout.Toggle(false, 157, height, scale, 1000, 360) == initial, $"{scale:P0} 无外框余量不在收起时额外缩窗");
        }
        var resizing = new RunLogLayout();
        resizing.Toggle(true, 157, 360, 1, 2000, 360);
        check(resizing.Toggle(false, 157, 617, 1, 2000, 360) == 460, "展开期间用户增高窗口，收起只扣程序增加量");
        resizing.Toggle(true, 157, 360, 1, 2000, 360);
        check(resizing.Toggle(false, 157, 1034, 2, 2000, 360) == 720, "跨 DPI 收起按逻辑新增量换算");
        resizing.Reset();
        check(resizing.Toggle(false, 157, 800, 1, 2000, 360) == 800, "最大化状态重置后不扣旧新增量");

        foreach (var dpi in new uint[] { 96, 120, 144, 192 })
        {
            var scale = dpi / 96.0;
            var work = new Rectangle(-800, 20, (int)(800 * scale), (int)(600 * scale));
            var header = TicketBadgeArtwork.MeasureHeader("在线 12 · 接待 123", dpi);
            foreach (var count in new[] { 0, 1, 6, 12 })
            foreach (var ballX in new[] { work.Left, work.Right - 64 })
            foreach (var ballY in new[] { work.Top, work.Bottom - 64 })
            {
                var ball = new Rectangle(ballX, ballY, 64, 64);
                var layout = TicketBadgeLayout.Create(ball, work, header, count, true, dpi);
                var compact = TicketBadgeLayout.Create(ball, work, header, count, false, dpi);
                var headerOnScreen = layout.Header;
                headerOnScreen.Offset(layout.Bounds.Location);
                check(headerOnScreen == compact.Bounds && !layout.Bounds.IntersectsWith(ball), $"{dpi} DPI 四角展开保持标题原位并避开球体");
                check(work.Contains(layout.Bounds) && layout.VisibleRows is >= 1 and <= 6 &&
                    layout.Header.Bottom <= layout.Bounds.Height && layout.ListTop + layout.VisibleRows * layout.RowHeight <= layout.Bounds.Height,
                    $"{dpi} DPI / {count} 人在屏幕边缘保持完整，列表视口不超过六行");
                using var bitmap = TicketBadgeArtwork.Render(layout, "在线 12 · 接待 123", SampleRoster(count), 0, dpi, false, true);
                check(bitmap.Size == layout.Bounds.Size && bitmap.GetPixel(bitmap.Width / 2, bitmap.Height / 2).A > 0,
                    $"{dpi} DPI / {count} 人名单位图与实际窗口尺寸一致");
            }
            var shortenedBall = new Rectangle(work.Left + 200, work.Bottom - header.Height - (int)Math.Ceiling(64 * scale) - 64, 64, 64);
            var shortened = TicketBadgeLayout.Create(shortenedBall, work, header, 12, true, dpi);
            check(shortened.VisibleRows == 6 && shortened.Bounds.Bottom <= shortenedBall.Top, $"{dpi} DPI 下方不足优先向上完整展示六行");
            var smallWork = new Rectangle(work.Left, work.Top, work.Width, (int)(220 * scale));
            var middle = new Rectangle(work.Left, smallWork.Top + smallWork.Height / 2 - 32, 64, 64);
            var limited = TicketBadgeLayout.Create(middle, smallWork, header, 12, true, dpi);
            check(limited.VisibleRows is > 0 and < 6 && smallWork.Contains(limited.Bounds), $"{dpi} DPI 上下空间均不足时缩短滚动视口");
            using var full = TicketBadgeArtwork.Render(shortened, "在线 12 · 接待 123", SampleRoster(12), 0, dpi, false, true);
            foreach (var alpha in new byte[] { 0, 64, 128, 192 })
            {
                using var frame = TicketBadgeArtwork.FadePanel(full, shortened, alpha);
                var titlePixel = frame.GetPixel(shortened.Header.Left + header.Width / 2, shortened.Header.Top + 3);
                var panelPixel = frame.GetPixel(shortened.Panel.Left + shortened.Panel.Width / 2, shortened.Panel.Top + 3);
                check(frame.Size == full.Size && titlePixel.A == 255 && Math.Abs(panelPixel.A - alpha) <= 1,
                    $"{dpi} DPI 动画透明度 {alpha} 保持窗口边界和标题，只有名单淡入淡出");
            }
        }
        var icons = new[] { "固件", "Windows", "macOS", "Linux", "安卓", "鸿蒙", "iOS", "PC", "播放器" }.Select(LogTypeArtwork.FileName).ToArray();
        check(icons.Distinct().Count() == 9 && LogTypeArtwork.FileName("zip") == null && LogTypeArtwork.FileName("") == null,
            "所有可靠类型有独立图标，未知与扩展名不猜测平台");
        foreach (var icon in icons)
        {
            var document = XDocument.Load(Path.Combine(AppContext.BaseDirectory, "Assets", "Icons", "LogTypes", icon + ".svg"));
            check(document.Root?.Name.LocalName == "svg" && document.Root.Attribute("viewBox")?.Value == "0 0 24 24", $"{icon} 矢量素材已随程序打包且使用 24×24 画布");
        }
    }

    private static TicketDutyRoster SampleRoster(int count) => new(Enumerable.Range(0, count)
        .Select(i => new TicketDutyPerson(i == 0 ? "示例本人" : i == 2 ? "较长姓名示例，保持人数列对齐" : $"示例同事 {i}", i == 3 ? null : i == 0 ? 8 : (i - 1) * 12, i != 2, i == 0, "A1")).ToArray());

    public static void SaveArtwork(string directory)
    {
        Directory.CreateDirectory(directory);
        foreach (var dark in new[] { false, true })
        foreach (var dpi in new uint[] { 96, 120, 144, 192 })
        {
            var header = TicketBadgeArtwork.MeasureHeader("在线 6 · 接待 8", dpi);
            var layout = TicketBadgeLayout.Create(new(200, 100, 64, 64), new(0, 0, 1200, 1000), header, 9, true, dpi);
            using var image = TicketBadgeArtwork.Render(layout, "在线 6 · 接待 8", SampleRoster(9), 0, dpi, dark, true);
            image.Save(Path.Combine(directory, $"roster-{(dark ? "dark" : "light")}-{dpi}.png"), ImageFormat.Png);
        }
    }
}
