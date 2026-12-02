using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;

namespace Ugreen.Desktop;

/// <summary>
/// 已知日志类型使用内置 SVG；未知输入从 Windows Shell 读取系统压缩包与文件夹图标。
/// 回退使用 stock icon，不受 TGZ、TAR.GZ 等扩展名的第三方关联影响。
/// 位图在 UI 线程首次使用时加载并共用；HICON 转换后立即释放，避免重复列表绘制泄漏句柄。
/// </summary>
internal static class ShellIcons
{
    private static ImageSource? _archive, _folder;
    private static readonly Dictionary<string, ImageSource> LogTypes = [];
    public static ImageSource Archive => _archive ??= Load(105); // SIID_ZIPFILE
    public static ImageSource Folder => _folder ??= Load(3); // SIID_FOLDER

    public static ImageSource ForLogType(string type, bool directory)
    {
        var asset = LogTypeArtwork.FileName(type);
        if (asset == null) return directory ? Folder : Archive;
        if (!LogTypes.TryGetValue(asset, out var image))
        {
            // 共用 SVG 的四倍显示分辨率，100%–200% DPI 均保持清晰，避免每行重新解码。
            image = new SvgImageSource(new Uri($"ms-appx:///Assets/Icons/LogTypes/{asset}.svg"))
                { RasterizePixelWidth = 96, RasterizePixelHeight = 96 };
            LogTypes[asset] = image;
        }
        return image;
    }

    private static ImageSource Load(uint stockId)
    {
        var info = new StockIconInfo { Size = (uint)Marshal.SizeOf<StockIconInfo>() };
        var result = SHGetStockIconInfo(stockId, 0x100, ref info); // SHGSI_ICON，使用系统大图标缩放显示
        if (result < 0 || info.Icon == IntPtr.Zero)
            throw new IOException($"无法读取 Windows 系统文件图标（错误码 0x{result:X8}），请重新打开应用。");
        try
        {
            using var icon = Icon.FromHandle(info.Icon);
            using var bitmap = icon.ToBitmap();
            using var stream = new MemoryStream();
            bitmap.Save(stream, ImageFormat.Png);
            stream.Position = 0;
            var source = new BitmapImage();
            using var input = stream.AsRandomAccessStream();
            source.SetSource(input);
            return source;
        }
        finally { DestroyIcon(info.Icon); }
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct StockIconInfo
    {
        public uint Size;
        public IntPtr Icon;
        public int SystemImageIndex, IconIndex;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string? Path;
    }
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern int SHGetStockIconInfo(uint stockId, uint flags, ref StockIconInfo info);
    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool DestroyIcon(IntPtr icon);
}
