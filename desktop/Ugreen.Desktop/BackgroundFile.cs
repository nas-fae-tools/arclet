using Windows.Graphics.Imaging;

namespace Ugreen.Desktop;

/// <summary>
/// 背景图片使用独立副本，原图移动或删除不会影响外观。先复制并实际解码，
/// 验证成功后才交给配置保存；失败只清理本次副本，绝不删除用户原图。
/// 配置仅允许 backgrounds 下的单个图片文件，避免路径越界及 NTFS 替代数据流。
/// </summary>
internal sealed class BackgroundFile(string dataDirectory)
{
    public string DataDirectory { get; } = Path.GetFullPath(dataDirectory);

    public string Resolve(string relative)
    {
        if (!relative.StartsWith("backgrounds/", StringComparison.Ordinal) ||
            relative[12..].IndexOfAny(['/', '\\', ':']) >= 0 ||
            !Supported(relative))
            throw new IOException("背景图片路径无效，请重新选择图片。");
        return Path.Combine(DataDirectory, relative.Replace('/', Path.DirectorySeparatorChar));
    }

    private static bool Supported(string path) => Path.GetExtension(path).ToLowerInvariant() is ".png" or ".jpg" or ".jpeg";

    public async Task<string> ImportAsync(string source)
    {
        if (!Supported(source)) throw new IOException("请选择 PNG 或 JPG 图片。");
        var relative = $"backgrounds/background-{Guid.NewGuid():N}{Path.GetExtension(source).ToLowerInvariant()}";
        var destination = Resolve(relative);
        Directory.CreateDirectory(Path.GetDirectoryName(destination)!);
        try
        {
            await using var input = File.OpenRead(source);
            await using var output = new FileStream(destination, FileMode.CreateNew, FileAccess.ReadWrite, FileShare.None, 81920, true);
            await input.CopyToAsync(output);
            await output.FlushAsync();
            output.Position = 0;
            using var stream = output.AsRandomAccessStream();
            var decoder = await BitmapDecoder.CreateAsync(stream);
            if (decoder.DecoderInformation.CodecId != BitmapDecoder.PngDecoderId &&
                decoder.DecoderInformation.CodecId != BitmapDecoder.JpegDecoderId)
                throw new IOException("请选择 PNG 或 JPG 图片。");
            // 只解码缩小后的像素验证完整内容，避免大图以原始分辨率占用内存。
            var scale = Math.Min(1, 1600.0 / Math.Max(decoder.PixelWidth, decoder.PixelHeight));
            var transform = new BitmapTransform {
                ScaledWidth = Math.Max(1, (uint)Math.Round(decoder.PixelWidth * scale)),
                ScaledHeight = Math.Max(1, (uint)Math.Round(decoder.PixelHeight * scale))
            };
            using var bitmap = await decoder.GetSoftwareBitmapAsync(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Premultiplied,
                transform, ExifOrientationMode.RespectExifOrientation, ColorManagementMode.ColorManageToSRgb);
            return relative;
        }
        catch (Exception ex)
        {
            Remove(relative);
            throw new IOException($"无法导入背景图片，请检查图片内容和用户数据文件夹权限：{ex.Message}", ex);
        }
    }

    // 只回收程序生成的副本；配置里的其它文件名及用户原图都不属于删除范围。
    public void Remove(string relative)
    {
        var name = Path.GetFileNameWithoutExtension(relative);
        if (!name.StartsWith("background-", StringComparison.Ordinal) || !Guid.TryParseExact(name[11..], "N", out _)) return;
        File.Delete(Resolve(relative));
    }
}
