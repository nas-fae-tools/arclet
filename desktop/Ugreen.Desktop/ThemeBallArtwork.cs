using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;

namespace Ugreen.Desktop;

/// <summary>
/// 导入主题的 22 张 PNG 作为一组加载，任何一张失效均回退整组；所有位图脱离文件句柄。
/// 窗口持有并释放本组资源，动画继续借用同一组序列和既有时间参数，不改变拖放命中。
/// </summary>
internal sealed class ThemeBallArtwork : IDisposable
{
    private readonly Dictionary<string, Bitmap> _images = [];
    private readonly Bitmap[][] _sequences;
    public Bitmap Image(string name) => _images[name];
    // 旧主题仍只需原有 22 张素材；新增工单形态使用内置完整序列，不扩大主题包必需字段。
    public Bitmap[] Sequence(FloatingBallForm form) => form == FloatingBallForm.Downloading ? _sequences[(int)FloatingBallForm.Receiving] :
        (int)form < _sequences.Length ? _sequences[(int)form] : FloatingBallArtwork.DefaultSequence(form);

    public ThemeBallArtwork(ThemeDefinition theme)
    {
        var folder = theme.Manifest.FloatingBall ?? throw new IOException("主题未提供悬浮球素材。");
        try
        {
            foreach (var name in ThemeCatalog.BallNames)
            {
                using var stream = File.OpenRead(theme.Asset($"{folder}/{name}.png"));
                using var source = System.Drawing.Image.FromStream(stream);
                if (source.Width != 256 || source.Height != 256 || source.RawFormat.Guid != ImageFormat.Png.Guid)
                    throw new IOException($"悬浮球素材需为 256×256 PNG：{name}");
                var bitmap = new Bitmap(256, 256, PixelFormat.Format32bppPArgb);
                _images.Add(name, bitmap);
                using (var graphics = Graphics.FromImage(bitmap))
                {
                    graphics.InterpolationMode = InterpolationMode.HighQualityBicubic;
                    graphics.DrawImage(source, new Rectangle(0, 0, 256, 256));
                }
                if (bitmap.GetPixel(128, 128).A < 250 || bitmap.GetPixel(0, 0).A != 0 || bitmap.GetPixel(255, 0).A != 0 ||
                    bitmap.GetPixel(0, 255).A != 0 || bitmap.GetPixel(255, 255).A != 0)
                    throw new IOException($"悬浮球素材中心或透明边缘无效：{name}");
            }
            Bitmap[] Frames(string prefix, int count) => [Image("idle"), .. Enumerable.Range(1, count).Select(i => Image($"{prefix}-{i:00}"))];
            _sequences = [[Image("idle")], Frames("working", 7), Frames("sleeping", 4), Frames("warning", 5), Frames("receiving", 3)];
        }
        catch { Dispose(); throw; }
    }
    public void Dispose() { foreach (var image in _images.Values) image.Dispose(); _images.Clear(); }
}
