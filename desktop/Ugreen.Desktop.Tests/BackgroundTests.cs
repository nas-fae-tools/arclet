using Ugreen.Desktop;
using Windows.Graphics.Imaging;

/// <summary>在临时目录验证真实 PNG/JPEG 解码、复制和清理；测试从不接触正式用户配置或图片。</summary>
internal static class BackgroundTests
{
    public static async Task RunAsync(string directory)
    {
        var root = Path.Combine(directory, "外观测试");
        Directory.CreateDirectory(root);
        var files = new BackgroundFile(Path.Combine(root, "用户数据"));
        foreach (var extension in new[] { ".png", ".jpg", ".jpeg" })
        {
            var original = Path.Combine(root, "背景 中文" + extension);
            await CreateImageAsync(original, extension == ".png" ? BitmapEncoder.PngEncoderId : BitmapEncoder.JpegEncoderId);
            var bytes = await File.ReadAllBytesAsync(original);
            var relative = await files.ImportAsync(original);
            var copy = files.Resolve(relative);
            Check(File.Exists(original) && (await File.ReadAllBytesAsync(copy)).SequenceEqual(bytes), extension + " 原图保留并完整复制");
            File.Move(original, original + ".moved");
            Check(File.Exists(copy), "移动原图不影响背景副本");
            files.Remove(relative);
            Check(!File.Exists(copy) && File.Exists(original + ".moved"), "恢复背景只清理程序副本");
        }
        var bad = Path.Combine(root, "损坏.png");
        await File.WriteAllTextAsync(bad, "not an image");
        try { await files.ImportAsync(bad); throw new Exception("损坏图片被接受"); }
        catch (IOException) { }
        Check(!Directory.EnumerateFiles(Path.Combine(files.DataDirectory, "backgrounds")).Any(), "损坏图片导入失败不留下副本");
        foreach (var relative in new[] { "../secret.png", "backgrounds/../secret.png", "backgrounds/nested/pic.png", "backgrounds/pic.png:stream", @"C:\outside.png", "backgrounds/pic.gif" })
        {
            try { files.Resolve(relative); throw new Exception("无效路径被接受：" + relative); }
            catch (IOException) { }
        }
        Check(true, "路径不能越界、嵌套或访问 NTFS 替代数据流");
        var protectedFile = files.Resolve("backgrounds/user-original.png");
        await File.WriteAllTextAsync(protectedFile, "preserve");
        files.Remove("backgrounds/user-original.png");
        Check(File.Exists(protectedFile), "不删除非程序生成的文件");
        var blocked = Path.Combine(root, "不可写目录");
        await File.WriteAllTextAsync(blocked, "directory blocked by a file");
        try { await new BackgroundFile(blocked).ImportAsync(bad); throw new Exception("复制失败未抛出错误"); }
        catch (IOException) { }
        Check(File.Exists(bad), "复制失败保留原图");
    }

    private static async Task CreateImageAsync(string path, Guid codec)
    {
        using var file = new FileStream(path, FileMode.Create, FileAccess.ReadWrite);
        using var stream = file.AsRandomAccessStream();
        var encoder = await BitmapEncoder.CreateAsync(codec, stream);
        var pixels = Enumerable.Range(0, 64).Select(i => (byte)(i % 4 == 3 ? 255 : 100)).ToArray();
        encoder.SetPixelData(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Ignore, 4, 4, 96, 96, pixels);
        await encoder.FlushAsync();
    }
    private static void Check(bool condition, string message)
    {
        if (!condition) throw new Exception(message);
        Console.WriteLine(message);
    }
}
