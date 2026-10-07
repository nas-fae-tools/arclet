using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;

namespace Ugreen.Desktop;

/// <summary>
/// 从 Windows Shell 读取系统压缩包与文件夹图标，直接用于原生列表。
/// 使用 stock icon，TGZ、TAR.GZ 等输入均呈现系统压缩包样式，不受第三方关联影响。
/// 位图在 UI 线程首次使用时加载并共用；HICON 转换后立即释放，避免重复列表绘制泄漏句柄。
/// </summary>
internal static class ShellIcons
{
    private static ImageSource? _archive, _folder;
    public static ImageSource Archive => _archive ??= Load(105); // SIID_ZIPFILE
    public static ImageSource Folder => _folder ??= Load(3); // SIID_FOLDER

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
