param(
    [string]$AssetDirectory = "$PSScriptRoot/../internal/desktop/assets",
    [string]$PreviewDirectory = "$PSScriptRoot/../dev-data/branding"
)

# 图形源使用 Windows 自带 GDI+，无需额外绘图工具；资源生成是独立维护操作，普通构建直接使用已保存的资源。
# 用法：powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/generate_brand_icons.ps1
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.IO;

/// <summary>
/// NAS 品牌图形的唯一绘制源：圆角机身、顶部凸起、中央盘位和底部横条。
/// 每个尺寸直接绘制并对齐像素，避免缩小大图导致盘位或告警感叹号消失。
/// 普通态蓝色、告警态橙色；红色感叹号同时提供形状提示，透明外边缘不依赖桌面主题。
/// </summary>
public static class NasDiagBrandIcons
{
    // 旧版 Go 加载器读取 ICO 首帧并以 32 像素创建 HICON，因此必须保持 32 在第一项。
    private static readonly int[] Sizes = {32, 16, 20, 24, 40, 48, 64, 128, 256};
    private static float Pixel(int size, float value) { return (float)Math.Round(size * value / 32f); }

    private static GraphicsPath Rounded(float x, float y, float width, float height, float radius)
    {
        var path = new GraphicsPath();
        float diameter = radius * 2;
        path.AddArc(x, y, diameter, diameter, 180, 90);
        path.AddArc(x + width - diameter, y, diameter, diameter, 270, 90);
        path.AddArc(x + width - diameter, y + height - diameter, diameter, diameter, 0, 90);
        path.AddArc(x, y + height - diameter, diameter, diameter, 90, 90);
        path.CloseFigure();
        return path;
    }

    public static Bitmap Draw(int size, bool alert)
    {
        // 超采样仅用于平滑轮廓；盘位、横条和感叹号仍按最终尺寸计算整像素宽度。
        const int sample = 4;
        using (var large = new Bitmap(size * sample, size * sample, PixelFormat.Format32bppArgb))
        {
            using (var graphics = Graphics.FromImage(large))
            using (var body = new SolidBrush(ColorTranslator.FromHtml(alert ? "#F28C18" : "#2489E8")))
            using (var badge = new SolidBrush(ColorTranslator.FromHtml("#D83B32")))
            {
                graphics.SmoothingMode = SmoothingMode.AntiAlias;
                graphics.ScaleTransform(sample, sample);
                float left = Pixel(size, 4), top = Pixel(size, 8), right = Pixel(size, 28), bottom = Pixel(size, 29);
                using (var shape = Rounded(left, top, right - left, bottom - top, Math.Max(2, Pixel(size, 4))))
                    graphics.FillPath(body, shape);
                graphics.FillPolygon(body, new[] {
                    new PointF(Pixel(size, 11), top + 1), new PointF(size / 2f, Pixel(size, 3)),
                    new PointF(Pixel(size, 21), top + 1)
                });
                float slotWidth = Math.Max(2, Pixel(size, 4));
                float slotLeft = (float)Math.Floor((size - slotWidth) / 2f);
                graphics.FillRectangle(Brushes.White, slotLeft, Pixel(size, 12), slotWidth, Pixel(size, 9));
                graphics.FillRectangle(Brushes.White, Pixel(size, 10), Pixel(size, 24), Pixel(size, 12), Math.Max(1, Pixel(size, 2)));
                if (alert)
                {
                    float radius = Math.Max(3, Pixel(size, 5)), rim = Math.Max(1, Pixel(size, 1));
                    float cx = size - radius - rim, cy = radius + rim;
                    graphics.FillEllipse(Brushes.White, cx - radius - rim, cy - radius - rim, 2 * (radius + rim), 2 * (radius + rim));
                    graphics.FillEllipse(badge, cx - radius, cy - radius, radius * 2, radius * 2);
                    float stroke = Math.Max(1, Pixel(size, 1.5f));
                    float markLeft = (float)Math.Floor(cx - stroke / 2);
                    float markTop = (float)Math.Round(cy - radius * 0.6f);
                    float barHeight = Math.Max(2, Pixel(size, 4));
                    graphics.FillRectangle(Brushes.White, markLeft, markTop, stroke, barHeight);
                    graphics.FillRectangle(Brushes.White, markLeft, markTop + barHeight + Math.Max(1, Pixel(size, 1)), stroke, stroke);
                }
            }
            var result = new Bitmap(size, size, PixelFormat.Format32bppArgb);
            using (var graphics = Graphics.FromImage(result))
            using (var attributes = new ImageAttributes())
            {
                graphics.InterpolationMode = InterpolationMode.HighQualityBicubic;
                graphics.CompositingMode = CompositingMode.SourceCopy;
                graphics.PixelOffsetMode = PixelOffsetMode.HighQuality;
                attributes.SetWrapMode(WrapMode.TileFlipXY);
                graphics.DrawImage(large, new Rectangle(0, 0, size, size), 0, 0, large.Width, large.Height, GraphicsUnit.Pixel, attributes);
            }
            return result;
        }
    }

    private static void WriteIcon(string path, bool alert)
    {
        var frames = new byte[Sizes.Length][];
        for (int i = 0; i < Sizes.Length; i++)
            using (var bitmap = Draw(Sizes[i], alert))
            using (var stream = new MemoryStream())
            {
                bitmap.Save(stream, ImageFormat.Png);
                frames[i] = stream.ToArray();
            }
        using (var writer = new BinaryWriter(File.Create(path)))
        {
            writer.Write((ushort)0); writer.Write((ushort)1); writer.Write((ushort)Sizes.Length);
            uint offset = (uint)(6 + Sizes.Length * 16);
            for (int i = 0; i < Sizes.Length; i++)
            {
                // ICO 用 0 表示 256 像素；PNG 帧保留完整的 32 位透明通道。
                writer.Write((byte)(Sizes[i] == 256 ? 0 : Sizes[i]));
                writer.Write((byte)(Sizes[i] == 256 ? 0 : Sizes[i]));
                writer.Write((byte)0); writer.Write((byte)0);
                writer.Write((ushort)1); writer.Write((ushort)32);
                writer.Write((uint)frames[i].Length); writer.Write(offset);
                offset += (uint)frames[i].Length;
            }
            foreach (var frame in frames) writer.Write(frame);
        }
    }

    public static void Generate(string assets, string previews)
    {
        Directory.CreateDirectory(assets);
        Directory.CreateDirectory(previews);
        WriteIcon(Path.Combine(assets, "normal.ico"), false);
        WriteIcon(Path.Combine(assets, "alert.ico"), true);
        using (var bitmap = Draw(256, false)) bitmap.Save(Path.Combine(assets, "normal.png"), ImageFormat.Png);
        using (var bitmap = Draw(256, true)) bitmap.Save(Path.Combine(previews, "alert.png"), ImageFormat.Png);

        // 以实际像素大小展示所有帧；浅色/深色背景都来自同一透明资源，不生成主题专用图形。
        int[] ordered = {16, 20, 24, 32, 40, 48, 64, 128, 256};
        using (var sheet = new Bitmap(1100, 1210))
        using (var graphics = Graphics.FromImage(sheet))
        using (var font = new Font("Segoe UI", 11))
        {
            for (int row = 0; row < 4; row++)
            {
                bool dark = row >= 2, alert = row % 2 == 1;
                int top = row * 300;
                using (var background = new SolidBrush(dark ? Color.FromArgb(28, 31, 36) : Color.FromArgb(244, 246, 249)))
                    graphics.FillRectangle(background, 0, top, sheet.Width, 310);
                Brush text = dark ? Brushes.White : Brushes.Black;
                graphics.DrawString((alert ? "Alert" : "Normal") + (dark ? " / dark" : " / light"), font, text, 16, top + 12);
                int x = 100;
                foreach (int size in ordered)
                {
                    graphics.DrawString(size.ToString(), font, text, x, top + 38);
                    using (var bitmap = Draw(size, alert)) graphics.DrawImageUnscaled(bitmap, x, top + 66);
                    x += size + 24;
                }
            }
            sheet.Save(Path.Combine(previews, "icon-sizes.png"), ImageFormat.Png);
        }
    }
}
'@

[NasDiagBrandIcons]::Generate([IO.Path]::GetFullPath($AssetDirectory), [IO.Path]::GetFullPath($PreviewDirectory))
Write-Output "已生成普通态/告警态多尺寸 ICO 和标题栏 PNG：$AssetDirectory"
Write-Output "浅色/深色及各尺寸预览：$PreviewDirectory/icon-sizes.png"
