using System.IO.Compression;
using System.Text;
using System.Text.Json;
using Ugreen.Desktop;
using Windows.Graphics.Imaging;

/// <summary>主题包验收使用真实 ZIP 和图片，替换失败以 Windows 文件锁复现，不触碰正式主题目录。</summary>
internal static class ThemeTests
{
    public static async Task RunAsync(string directory, Action<bool, string> check)
    {
        var root = Path.Combine(directory, "主题包测试"); Directory.CreateDirectory(root);
        var catalog = new ThemeCatalog(Path.Combine(root, "data"));
        var full = Path.Combine(AppContext.BaseDirectory, "Assets", "ThemeKit", "full-example.ugtheme");
        using (var prepared = await catalog.PrepareAsync(full)) catalog.Install(prepared, null);
        var installed = catalog.Imported.Single();
        check(installed.Manifest.Icons.Count == ThemeCatalog.IconKeys.Length && installed.Manifest.Illustrations.Count == 2, "完整示例包通过全部素材解码与槽位检查");
        using (var ball = new ThemeBallArtwork(installed))
        using (var body = FloatingBallArtwork.Frame(FloatingBallForm.Receiving, .5f, ball))
        using (var rendered = FloatingBallArtwork.Render(64, FloatingBallState.Drop, body: body, theme: ball))
        {
            check(rendered.GetPixel(32, 32).A >= 250 && ball.Sequence(FloatingBallForm.Working).Length == 8, "主题22帧加载并沿用变形与拖放实色中心");
            check(ball.Sequence(FloatingBallForm.Reception).Length == 5 && ball.Sequence(FloatingBallForm.Information).Length == 5 && ball.Sequence(FloatingBallForm.Offline).Length == 5 && ball.Sequence(FloatingBallForm.UpdateReady).Length == 2,
                "旧主题缺少工单或更新形态时复用内置序列，不增加必需素材");
        }
        var original = File.ReadAllText(installed.Asset("theme.json"));
        using (var cancelled = await catalog.PrepareAsync(full))
            check(catalog.FindPackage(cancelled.Manifest.Id)?.Id == installed.Id && catalog.Imported.Count == 1, "重复作者ID识别，取消不改写旧主题");
        check(!Directory.EnumerateDirectories(Path.Combine(root, "data", "themes"), ".import-*").Any(), "取消导入释放暂存目录");

        using (var replacement = await catalog.PrepareAsync(full))
        {
            var path = Path.Combine(replacement.Directory, "theme.json");
            using (var locked = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read))
            {
                try { catalog.Install(replacement, installed); throw new Exception("文件锁未阻止主题交换"); }
                catch (IOException) { }
                check(File.ReadAllText(installed.Asset("theme.json")) == original, "替换交换失败恢复旧主题目录");
            }
            var manifest = replacement.Manifest; manifest.Name = "更新后的示例";
            File.WriteAllText(path, JsonSerializer.Serialize(manifest));
            catalog.Install(replacement, installed);
        }
        check(catalog.Imported.Single().Id == installed.Id && catalog.Imported.Single().Name == "更新后的示例", "成功替换保留程序ID并刷新清单");

        using (var template = await catalog.PrepareAsync(Path.Combine(AppContext.BaseDirectory, "Assets", "ThemeKit", "template.zip")))
            check(template.Manifest.Background != null && template.Manifest.FloatingBall == null && template.Manifest.Icons.Count == 0, "最小模板仅含背景与配色，其它素材可省略");
        // 按离线总提示词生成配色主题；没有图片生成能力时省略背景，仍能制作有效 ZIP。
        var minimal = Manifest("ai-mint", "AI 雨后薄荷");
        minimal.Colors = new ThemeColors { Accent = "#167D74", Background = "#F2F8F5" };
        var aiZip = Package(root, "ai-minimal.zip", [("theme.json", Json(minimal), 0)]);
        using (var prepared = await catalog.PrepareAsync(aiZip)) catalog.Install(prepared, null);
        check(catalog.FindPackage("ai-mint")?.Name == "AI 雨后薄荷", "按AI提示词生成的最小配色主题实际导入");
        check(new ThemeCatalog(Path.Combine(root, "data")).Imported.Count == 2, "重启目录加载恢复导入主题");
        check(ThemeCatalog.Normalize(installed.Id) == installed.Id && ThemeCatalog.Normalize("package:../invalid") == "system", "程序主题ID与内置主题共享规范化");

        var jpeg = Path.Combine(root, "background.jpg");
        await ImageAsync(jpeg, BitmapEncoder.JpegEncoderId);
        var png = File.ReadAllBytes(installed.Asset(installed.Manifest.Icons["settings"]));
        var partial = Manifest("partial"); partial.Background = "assets/bg.jpg"; partial.Icons["settings"] = "assets/settings.png";
        using (var prepared = await catalog.PrepareAsync(Package(root, "partial.zip", [("theme.json", Json(partial), 0), ("assets/bg.jpg", File.ReadAllBytes(jpeg), 0), ("assets/settings.png", png, 0)])))
            check(prepared.Manifest.Icons.Count == 1, "真实JPEG背景与单个PNG图标可独立导入");

        var plain = Json(Manifest("invalid"));
        foreach (var name in new[] { "../escape.png", "/absolute.png", "assets/a.png:stream", @"assets\a.png", "assets/a.png.", "assets/CON.png", "assets/CON .png", "assets/COM¹.png", "assets//a.png" })
            await Rejected(Package(root, Guid.NewGuid() + ".zip", [("theme.json", plain, 0), (name, png, 0)]), "拒绝非法路径 " + name);
        await Rejected(Package(root, "case.zip", [("theme.json", plain, 0), ("a.png", png, 0), ("A.png", png, 0)]), "拒绝Windows大小写重名条目");
        await Rejected(Package(root, "duplicate.zip", [("theme.json", plain, 0), ("theme.json", plain, 0)]), "拒绝完全重名条目");
        await Rejected(Package(root, "parent.zip", [("theme.json", plain, 0), ("assets", png, 0), ("assets/a.png", png, 0)]), "拒绝文件与目录重名");
        await Rejected(Package(root, "link.zip", [("theme.json", plain, 0), ("link", png, unchecked((int)0xA0000000))]), "拒绝ZIP符号链接");
        await Rejected(Package(root, "reparse.zip", [("theme.json", plain, 0), ("link", png, (int)FileAttributes.ReparsePoint)]), "拒绝ZIP链接属性");
        await Rejected(Package(root, "wrapper.zip", [("parent/theme.json", plain, 0)]), "拒绝多一层父目录的主题包");
        foreach (var json in new[] {
            "{}", "{broken", Encoding.UTF8.GetString(plain).Replace("\"schema_version\":1", "\"schema_version\":2"),
            Encoding.UTF8.GetString(plain).Replace("\"colors\":", "\"id\":\"duplicate\",\"colors\":"),
            Encoding.UTF8.GetString(plain).Replace("\"icons\":{}", "\"icons\":null"),
            Encoding.UTF8.GetString(plain).Replace("#167D74", "#12345 "),
            Encoding.UTF8.GetString(plain).Replace("\"icons\":{}", "\"icons\":{\"unknown\":\"a.png\"}")
        }) await Rejected(Package(root, Guid.NewGuid() + ".zip", [("theme.json", Encoding.UTF8.GetBytes(json), 0)]), "拒绝无效或重复清单字段");
        var broken = Manifest("broken"); broken.Background = "bad.png";
        await Rejected(Package(root, "bad-image.zip", [("theme.json", Json(broken), 0), ("bad.png", Encoding.UTF8.GetBytes("not png"), 0)]), "拒绝伪造图片");
        await Rejected(Package(root, "missing.zip", [("theme.json", Json(broken), 0)]), "拒绝缺失素材且保留已安装主题");
        broken.Background = null; broken.FloatingBall = "ball";
        await Rejected(Package(root, "incomplete-ball.zip", [("theme.json", Json(broken), 0), ("ball/idle.png", png, 0)]), "拒绝不完整或尺寸错误的悬浮球整组");
        foreach (var corner in new[] { (255, 0), (0, 255) })
        {
            using var image = new System.Drawing.Bitmap(installed.Asset(installed.Manifest.FloatingBall + "/idle.png"));
            image.SetPixel(corner.Item1, corner.Item2, System.Drawing.Color.Magenta);
            using var bytes = new MemoryStream(); image.Save(bytes, System.Drawing.Imaging.ImageFormat.Png);
            var frames = ThemeCatalog.BallNames.Select(name => ($"ball/{name}.png", bytes.ToArray(), 0));
            await Rejected(Package(root, Guid.NewGuid() + ".zip", [("theme.json", Json(broken), 0), .. frames]), "拒绝悬浮球非透明角落");
        }
        var many = Enumerable.Range(0, 257).Select(i => ($"f{i}", Array.Empty<byte>(), 0)).ToArray();
        await Rejected(Package(root, "many.zip", many), "拒绝超过256条目");
        var large = Path.Combine(root, "large.zip");
        using (var file = File.Create(large)) file.SetLength(ThemeCatalog.MaxArchiveBytes + 1);
        await Rejected(large, "拒绝超过128MiB压缩包"); File.Delete(large);
        var expanded = Path.Combine(root, "expanded.zip");
        using (var file = File.Create(expanded))
        using (var zip = new ZipArchive(file, ZipArchiveMode.Create))
        using (var content = zip.CreateEntry("large.bin").Open())
        {
            var zeros = new byte[1024 * 1024];
            for (var i = 0; i < 256; i++) content.Write(zeros);
            content.WriteByte(0);
        }
        await Rejected(expanded, "拒绝超过256MiB解包内容");
        check(catalog.Imported.Count == 2 && !Directory.EnumerateDirectories(Path.Combine(root, "data", "themes"), ".import-*").Any(), "所有失败保留旧主题且不留下暂存资源");
        await RunDeletionAsync(root, aiZip, check);

        async Task Rejected(string package, string message)
        {
            try { using var accepted = await catalog.PrepareAsync(package); throw new Exception(message + " 未拒绝"); }
            catch (Exception ex) when (ex is IOException or JsonException or ArgumentException or System.Runtime.InteropServices.COMException) { check(true, message); }
        }
    }
    // 删除测试使用另一份目录，文件锁与只读属性分别覆盖移动失败和移动后清理失败。
    private static async Task RunDeletionAsync(string root, string source, Action<bool, string> check)
    {
        var data = Path.Combine(root, "delete-data");
        var reports = new List<string>();
        var catalog = new ThemeCatalog(data, reports.Add);
        using (var prepared = await catalog.PrepareAsync(source)) catalog.Install(prepared, null);
        var theme = catalog.Imported.Single();
        var otherSource = Package(root, "delete-other.zip", [("theme.json", Json(Manifest("other")), 0)]);
        using (var prepared = await catalog.PrepareAsync(otherSource)) catalog.Install(prepared, null);
        var other = catalog.FindPackage("other")!;
        var original = File.ReadAllBytes(source);
        foreach (var id in new[] { "system", "package:../escape", "package:" + Guid.NewGuid().ToString("N") })
        {
            try { await catalog.RemoveAsync(id); throw new Exception("非法删除未被拒绝"); }
            catch (IOException) { check(Directory.Exists(theme.Directory), "拒绝未登记主题ID：" + id); }
        }
        using (var locked = new FileStream(theme.Asset("theme.json"), FileMode.Open, FileAccess.Read, FileShare.Read))
        {
            try { await catalog.RemoveAsync(theme.Id); throw new Exception("文件锁未阻止主题移除"); }
            catch (IOException) { }
            check(catalog.Find(theme.Id) != null && Directory.Exists(theme.Directory), "目录移动失败保留完整主题与卡片数据");
        }

        // Windows 目录联接无需符号链接权限；根目录和包内目录均不得指向其它用户文件。
        var outside = Path.Combine(root, "protected"); Directory.CreateDirectory(outside);
        var sentinel = Path.Combine(outside, "keep.txt"); File.WriteAllText(sentinel, "保留");
        var link = Path.Combine(theme.Directory, "linked");
        Junction(link, outside);
        try
        {
            try { await catalog.RemoveAsync(theme.Id); throw new Exception("包内链接未被拒绝"); }
            catch (IOException) { check(File.ReadAllText(sentinel) == "保留" && catalog.Find(theme.Id) != null, "删除拒绝包内链接并保留链接目标"); }
        }
        finally { Directory.Delete(link); }
        var moved = theme.Directory + "-saved"; Directory.Move(theme.Directory, moved);
        Junction(theme.Directory, outside);
        try
        {
            try { await catalog.RemoveAsync(theme.Id); throw new Exception("主题目录链接未被拒绝"); }
            catch (IOException) { check(File.Exists(sentinel), "删除重新核对主题目录链接"); }
        }
        finally { Directory.Delete(theme.Directory); Directory.Move(moved, theme.Directory); }
        var themesRoot = Path.Combine(data, "themes");
        Directory.Move(themesRoot, themesRoot + "-saved"); Junction(themesRoot, outside);
        try
        {
            try { await catalog.RemoveAsync(theme.Id); throw new Exception("主题根目录链接未被拒绝"); }
            catch (IOException) { check(File.Exists(sentinel), "删除重新核对主题根目录链接"); }
        }
        finally { Directory.Delete(themesRoot); Directory.Move(themesRoot + "-saved", themesRoot); }

        check(await catalog.RemoveAsync(theme.Id), "主题文件完整删除成功");
        check(!Directory.Exists(theme.Directory) && catalog.Find(theme.Id) == null && new ThemeCatalog(data).Imported.Count == 1, "删除后目录、列表和重启一致");
        check(File.ReadAllBytes(source).SequenceEqual(original) && Directory.Exists(other.Directory), "删除保护原始主题包与其它主题");
        using (var prepared = await catalog.PrepareAsync(source)) catalog.Install(prepared, null);
        var deletedId = theme.Id;
        theme = catalog.FindPackage("ai-mint")!;
        check(theme.Id != deletedId && catalog.Imported.Count == 2, "删除后允许重新导入同一作者ID并生成新的程序ID");
        File.SetAttributes(theme.Asset("theme.json"), FileAttributes.ReadOnly);
        check(!await catalog.RemoveAsync(theme.Id), "移动成功后的清理失败不会报告完整删除");
        check(catalog.Find(theme.Id) == null && new ThemeCatalog(data).Imported.Count == 1, "清理失败的残留不会恢复为可选主题");
        var residual = Directory.EnumerateDirectories(Path.Combine(data, "themes"), ".previous-*").Single();
        check(reports.Single().Contains(residual) && reports.Single().Contains("未完全清理"), "清理失败日志包含残留位置与明确原因");
        File.SetAttributes(Path.Combine(residual, "theme.json"), FileAttributes.Normal);
        Directory.Delete(residual, true);
        check(!Directory.EnumerateDirectories(Path.Combine(data, "themes"), ".previous-*").Any(), "正常删除不遗留临时目录");
    }
    private static void Junction(string link, string target)
    {
        var start = new System.Diagnostics.ProcessStartInfo("cmd.exe") { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true };
        foreach (var argument in new[] { "/c", "mklink", "/J", link, target }) start.ArgumentList.Add(argument);
        using var process = System.Diagnostics.Process.Start(start)!;
        var output = process.StandardOutput.ReadToEnd(); process.WaitForExit();
        if (process.ExitCode != 0) throw new IOException("无法创建目录联接测试：" + output);
    }
    private static ThemeManifest Manifest(string id, string name = "测试主题") => new() {
        SchemaVersion = 1, Id = id, Name = name, Mode = "light", Colors = new ThemeColors { Accent = "#167D74", Background = "#F2F8F5" }
    };
    private static byte[] Json(ThemeManifest manifest) => JsonSerializer.SerializeToUtf8Bytes(manifest);
    private static string Package(string root, string name, (string Name, byte[] Bytes, int Attributes)[] entries)
    {
        var path = Path.Combine(root, name);
        using var file = File.Create(path); using var zip = new ZipArchive(file, ZipArchiveMode.Create);
        foreach (var item in entries)
        {
            var entry = zip.CreateEntry(item.Name); entry.ExternalAttributes = item.Attributes;
            using var output = entry.Open(); output.Write(item.Bytes);
        }
        return path;
    }
    private static async Task ImageAsync(string path, Guid codec)
    {
        using var file = new FileStream(path, FileMode.Create, FileAccess.ReadWrite); using var stream = file.AsRandomAccessStream();
        var encoder = await BitmapEncoder.CreateAsync(codec, stream);
        encoder.SetPixelData(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Ignore, 4, 4, 96, 96, Enumerable.Repeat((byte)255, 64).ToArray());
        await encoder.FlushAsync();
    }
}
