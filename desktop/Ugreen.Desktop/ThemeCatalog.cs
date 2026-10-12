using System.IO.Compression;
using System.Text.Json;
using System.Text.Json.Serialization;
using Windows.Graphics.Imaging;

namespace Ugreen.Desktop;

/// <summary>
/// 离线包只声明颜色和位图，不执行包内代码。清单 ID 用于识别重复导入，
/// 配置 ID 和目录由程序生成，二者独立，避免作者提供的名称成为磁盘路径。
/// </summary>
internal sealed class ThemeManifest
{
    [JsonPropertyName("schema_version")] public int SchemaVersion { get; set; }
    [JsonPropertyName("id")] public string Id { get; set; } = "";
    [JsonPropertyName("name")] public string Name { get; set; } = "";
    [JsonPropertyName("mode")] public string Mode { get; set; } = "";
    [JsonPropertyName("colors")] public ThemeColors Colors { get; set; } = new();
    [JsonPropertyName("background")] public string? Background { get; set; }
    [JsonPropertyName("illustrations")] public Dictionary<string, string> Illustrations { get; set; } = [];
    [JsonPropertyName("icons")] public Dictionary<string, string> Icons { get; set; } = [];
    [JsonPropertyName("floating_ball")] public string? FloatingBall { get; set; }
}

internal sealed class ThemeColors
{
    [JsonPropertyName("accent")] public string Accent { get; set; } = "";
    [JsonPropertyName("background")] public string Background { get; set; } = "";
}

/// <summary>一个主题的只读资源描述；每次读取重新核对路径和链接，磁盘素材失效可回退。</summary>
internal sealed record ThemeDefinition(string Id, string Directory, ThemeManifest Manifest)
{
    public string Name => Manifest.Name;
    public string Asset(string relative) => ThemeCatalog.ResolveAsset(Directory, relative);
}

/// <summary>
/// 主窗口和设置共享主题目录。后台准备只写本次暂存目录；确认后才交换目录并通知 UI。
/// 失败恢复旧目录，退出等待导入或删除结束；原始 ZIP 和其它用户文件不属于清理范围。
/// </summary>
internal sealed class ThemeCatalog
{
    internal const long MaxArchiveBytes = 128L * 1024 * 1024, MaxExpandedBytes = 256L * 1024 * 1024;
    internal const int MaxFiles = 256, MaxManifestBytes = 64 * 1024;
    internal static readonly string[] IconKeys = ["window-logo", "settings", "analyze", "select", "archive", "archived", "open-report", "retry", "delete", "remove", "folder", "open-folder", "add-folder", "change-folder", "scan-folder", "info", "close"];
    internal static readonly string[] BallNames = ["idle", "blink", "wink", .. Enumerable.Range(1, 7).Select(i => $"working-{i:00}"), .. Enumerable.Range(1, 4).Select(i => $"sleeping-{i:00}"), .. Enumerable.Range(1, 5).Select(i => $"warning-{i:00}"), .. Enumerable.Range(1, 3).Select(i => $"receiving-{i:00}")];
    private readonly string _root;
    private readonly Action<string>? _report;
    public IReadOnlyList<ThemeDefinition> Imported { get; private set; } = [];
    public event Action? Changed;

    public ThemeCatalog(string dataDirectory, Action<string>? report = null)
    {
        _root = Path.Combine(Path.GetFullPath(dataDirectory), "themes"); _report = report;
        Reload();
    }

    public static string Normalize(string? id) => id is "obsidian" or "softlight" or "starry" ||
        id is { Length: 40 } && id.StartsWith("package:", StringComparison.Ordinal) &&
        Guid.TryParseExact(id[8..], "N", out _) && id == id.ToLowerInvariant() ? id : "system";

    public ThemeDefinition? Find(string id) => Imported.FirstOrDefault(t => t.Id == id && File.Exists(Path.Combine(t.Directory, "theme.json")));
    public ThemeDefinition? FindPackage(string id) => Imported.FirstOrDefault(t => t.Manifest.Id == id);

    /// <summary>
    /// 仅移除已登记的程序目录，拒绝目录及其内部链接。先改名再通知，避免清理失败留下可选的残缺主题；
    /// 磁盘工作放到后台，列表与反馈回到调用线程。返回 false 表示已移除卡片但仍有文件残留。
    /// </summary>
    public async Task<bool> RemoveAsync(string id)
    {
        var theme = Imported.FirstOrDefault(t => t.Id == id);
        if (theme == null || !id.StartsWith("package:", StringComparison.Ordinal) || Normalize(id) != id)
            throw new IOException("主题未登记，请重新打开设置后重试。");
        var directory = Path.Combine(_root, id[8..]);
        if (!string.Equals(directory, theme.Directory, StringComparison.OrdinalIgnoreCase))
            throw new IOException("主题目录无效，不能删除。");
        var backup = Path.Combine(_root, ".previous-" + Guid.NewGuid().ToString("N"));
        await Task.Run(() => {
            RejectLink(_root); RejectTreeLinks(directory);
            System.IO.Directory.Move(directory, backup);
        });
        Imported = Imported.Where(t => t.Id != id).ToArray(); Changed?.Invoke();
        try
        {
            await Task.Run(() => {
                RejectLink(_root); RejectTreeLinks(backup);
                System.IO.Directory.Delete(backup, true);
            });
            return true;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            _report?.Invoke($"主题已移除，但文件未完全清理：{ex.Message}；残留位置：{backup}。请解除文件占用或检查目录权限后清理。");
            return false;
        }
    }

    // 不使用递归枚举选项：每个目录在进入之前检查，避免先遍历链接目标再发现越界。
    private static void RejectTreeLinks(string directory)
    {
        RejectLink(directory);
        foreach (var path in System.IO.Directory.EnumerateFileSystemEntries(directory))
        {
            RejectLink(path);
            if ((File.GetAttributes(path) & FileAttributes.Directory) != 0) RejectTreeLinks(path);
        }
    }

    private void Reload()
    {
        var themes = new List<ThemeDefinition>();
        try
        {
            if (System.IO.Directory.Exists(_root))
            {
                RejectLink(_root);
                foreach (var directory in System.IO.Directory.EnumerateDirectories(_root))
                {
                    var id = Path.GetFileName(directory);
                    if (!Guid.TryParseExact(id, "N", out _) || id != id.ToLowerInvariant()) continue;
                    try
                    {
                        RejectLink(directory);
                        var manifest = ReadManifest(ResolveAsset(directory, "theme.json"));
                        themes.Add(new("package:" + id, directory, manifest));
                    }
                    catch (Exception ex) { _report?.Invoke($"主题无法读取，请重新导入：{ex.Message}"); }
                }
            }
        }
        catch (Exception ex) { _report?.Invoke($"主题目录无法读取：{ex.Message}"); }
        Imported = themes.OrderBy(t => t.Name, StringComparer.CurrentCulture).ToArray();
    }

    internal static ThemeManifest ReadManifest(string path)
    {
        if (new FileInfo(path).Length > MaxManifestBytes) throw new IOException("theme.json 过大，请精简清单。");
        using var json = JsonDocument.Parse(File.ReadAllText(path));
        RejectDuplicateProperties(json.RootElement);
        var manifest = json.RootElement.Deserialize<ThemeManifest>() ?? throw new IOException("theme.json 为空。");
        ValidateManifest(manifest);
        return manifest;
    }

    // 同一字段重复会让不同工具采用不同值，导入时直接拒绝，避免主题作者误用清单。
    private static void RejectDuplicateProperties(JsonElement node)
    {
        if (node.ValueKind != JsonValueKind.Object) return;
        var names = new HashSet<string>(StringComparer.Ordinal);
        foreach (var property in node.EnumerateObject())
        {
            if (!names.Add(property.Name)) throw new IOException($"清单有重复字段：{property.Name}");
            RejectDuplicateProperties(property.Value);
        }
    }

    internal static void ValidateManifest(ThemeManifest m)
    {
        if (m.SchemaVersion != 1) throw new IOException("主题格式版本不支持，请使用 schema_version: 1。");
        if (string.IsNullOrWhiteSpace(m.Id) || string.IsNullOrWhiteSpace(m.Name) || m.Id.Length > 128 || m.Name.Length > 128)
            throw new IOException("请填写主题 ID 和名称（最多 128 字符）。");
        if (m.Mode is not ("light" or "dark")) throw new IOException("明暗模式需为 light 或 dark。");
        if (m.Colors == null || !ValidColor(m.Colors.Accent) || !ValidColor(m.Colors.Background))
            throw new IOException("主题颜色需使用 #RRGGBB。");
        if (m.Illustrations == null || m.Icons == null) throw new IOException("素材清单格式无效。");
        foreach (var key in m.Illustrations.Keys)
            if (key is not ("empty-analysis" or "empty-monitor")) throw new IOException($"插画槽位无效：{key}");
        foreach (var key in m.Icons.Keys)
            if (!IconKeys.Contains(key, StringComparer.Ordinal)) throw new IOException($"图标槽位无效：{key}");
        foreach (var (path, png, _) in References(m))
        {
            ValidatePath(path);
            var ext = Path.GetExtension(path).ToLowerInvariant();
            if (png ? ext != ".png" : ext is not (".png" or ".jpg" or ".jpeg")) throw new IOException($"图片格式无效：{path}");
        }
    }

    private static bool ValidColor(string? value) => value is { Length: 7 } && value[0] == '#' &&
        value.Skip(1).All(c => c is >= '0' and <= '9' or >= 'a' and <= 'f' or >= 'A' and <= 'F');

    private static IEnumerable<(string Path, bool Png, bool Ball)> References(ThemeManifest m)
    {
        if (m.Background != null) yield return (m.Background, false, false);
        foreach (var path in m.Illustrations.Values.Concat(m.Icons.Values)) yield return (path, true, false);
        if (m.FloatingBall != null)
        {
            ValidatePath(m.FloatingBall);
            foreach (var name in BallNames) yield return ($"{m.FloatingBall}/{name}.png", true, true);
        }
    }

    internal static void ValidatePath(string path)
    {
        if (string.IsNullOrEmpty(path) || path.Contains('\\') || path.Contains(':') || Path.IsPathRooted(path) ||
            path.Any(c => c < 32 || "<>\"|?*".Contains(c))) throw new IOException($"主题路径无效：{path}");
        foreach (var part in path.Split('/'))
        {
            var stem = part.Split('.')[0].TrimEnd(' ');
            if (part is "" or "." or ".." || part.EndsWith('.') || part.EndsWith(' ') ||
                stem.Equals("CON", StringComparison.OrdinalIgnoreCase) || stem.Equals("PRN", StringComparison.OrdinalIgnoreCase) ||
                stem.Equals("AUX", StringComparison.OrdinalIgnoreCase) || stem.Equals("NUL", StringComparison.OrdinalIgnoreCase) ||
                stem.Length == 4 && (stem.StartsWith("COM", StringComparison.OrdinalIgnoreCase) || stem.StartsWith("LPT", StringComparison.OrdinalIgnoreCase)) && (char.IsDigit(stem[3]) || "¹²³".Contains(stem[3])))
                throw new IOException($"主题路径无效：{path}");
        }
    }

    internal static string ResolveAsset(string directory, string relative)
    {
        ValidatePath(relative);
        RejectLink(directory);
        var path = directory;
        foreach (var part in relative.Split('/')) { path = Path.Combine(path, part); RejectLink(path); }
        return path;
    }

    private static void RejectLink(string path)
    {
        if ((File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0) throw new IOException("主题路径包含链接，请使用普通文件。");
    }

    public Task<PreparedTheme> PrepareAsync(string source) => Task.Run(async () =>
    {
        System.IO.Directory.CreateDirectory(_root); RejectLink(_root);
        using var input = new FileStream(source, FileMode.Open, FileAccess.Read, FileShare.Read);
        if (input.Length > MaxArchiveBytes) throw new IOException("主题包超过 128 MiB，请缩小素材。");
        using var archive = new ZipArchive(input, ZipArchiveMode.Read);
        if (archive.Entries.Count > MaxFiles) throw new IOException("主题包超过 256 个文件，请移除多余文件。");
        var entries = new Dictionary<string, ZipArchiveEntry>(StringComparer.OrdinalIgnoreCase);
        long expanded = 0;
        foreach (var entry in archive.Entries)
        {
            var path = entry.FullName.EndsWith('/') ? entry.FullName[..^1] : entry.FullName; ValidatePath(path);
            if (!entries.TryAdd(path, entry)) throw new IOException($"主题包有重名条目：{path}");
            if (((entry.ExternalAttributes >> 16) & 0xF000) == 0xA000 || (entry.ExternalAttributes & (int)FileAttributes.ReparsePoint) != 0)
                throw new IOException("主题包包含链接，请移除链接。");
            if (entry.Length > MaxExpandedBytes - expanded) throw new IOException("解包内容超过 256 MiB，请缩小素材。");
            expanded += entry.Length;
        }
        foreach (var path in entries.Keys)
        {
            var slash = path.LastIndexOf('/');
            while (slash > 0)
            {
                var parent = path[..slash];
                if (entries.TryGetValue(parent, out var entry) && !entry.FullName.EndsWith('/'))
                    throw new IOException($"文件与目录重名：{parent}");
                slash = parent.LastIndexOf('/');
            }
        }
        if (!entries.TryGetValue("theme.json", out var manifestEntry) || manifestEntry.FullName != "theme.json")
            throw new IOException("缺少根目录 theme.json，请直接压缩清单和素材目录。");
        var staging = Path.Combine(_root, ".import-" + Guid.NewGuid().ToString("N"));
        System.IO.Directory.CreateDirectory(staging);
        var prepared = new PreparedTheme(staging);
        try
        {
            await CopyEntryAsync(manifestEntry, Path.Combine(staging, "theme.json"), MaxManifestBytes);
            prepared.Manifest = ReadManifest(Path.Combine(staging, "theme.json"));
            foreach (var group in References(prepared.Manifest).GroupBy(r => r.Path, StringComparer.OrdinalIgnoreCase))
            {
                var reference = group.First();
                if (!entries.TryGetValue(reference.Path, out var entry) || entry.FullName != reference.Path || entry.FullName.EndsWith('/'))
                    throw new IOException($"主题素材缺失：{reference.Path}");
                var destination = Path.Combine(staging, reference.Path.Replace('/', Path.DirectorySeparatorChar));
                System.IO.Directory.CreateDirectory(Path.GetDirectoryName(destination)!);
                await CopyEntryAsync(entry, destination, MaxExpandedBytes);
                await ValidateImageAsync(destination, group.Any(r => r.Png), group.Any(r => r.Ball));
            }
            return prepared;
        }
        catch { prepared.Dispose(); throw; }
    });

    private static async Task CopyEntryAsync(ZipArchiveEntry entry, string destination, long limit)
    {
        if (entry.Length > limit) throw new IOException($"文件过大：{entry.FullName}");
        using var source = entry.Open();
        await using var output = new FileStream(destination, FileMode.CreateNew, FileAccess.Write, FileShare.None, 81920, true);
        var buffer = new byte[81920]; long total = 0;
        int count;
        while ((count = await source.ReadAsync(buffer)) > 0)
        {
            total += count;
            if (total > entry.Length || total > limit) throw new IOException($"文件长度异常：{entry.FullName}");
            await output.WriteAsync(buffer.AsMemory(0, count));
        }
        if (total != entry.Length) throw new IOException($"文件不完整：{entry.FullName}");
    }

    private static async Task ValidateImageAsync(string path, bool png, bool ball)
    {
        using var file = File.OpenRead(path); using var stream = file.AsRandomAccessStream();
        var decoder = await BitmapDecoder.CreateAsync(stream);
        if (decoder.DecoderInformation.CodecId != BitmapDecoder.PngDecoderId && (png || decoder.DecoderInformation.CodecId != BitmapDecoder.JpegDecoderId))
            throw new IOException($"图片内容不是有效的 {(png ? "PNG" : "PNG/JPG")}：{Path.GetFileName(path)}");
        if (decoder.PixelWidth == 0 || decoder.PixelHeight == 0 || (long)decoder.PixelWidth * decoder.PixelHeight > 64L * 1024 * 1024)
            throw new IOException($"图片尺寸无效或超过 6400 万像素：{Path.GetFileName(path)}");
        if (ball && (decoder.PixelWidth != 256 || decoder.PixelHeight != 256)) throw new IOException("悬浮球图片需为 256×256 PNG。");
        var scale = Math.Min(1, 1600.0 / Math.Max(decoder.PixelWidth, decoder.PixelHeight));
        var transform = new BitmapTransform { ScaledWidth = Math.Max(1, (uint)Math.Round(decoder.PixelWidth * scale)), ScaledHeight = Math.Max(1, (uint)Math.Round(decoder.PixelHeight * scale)) };
        var pixels = (await decoder.GetPixelDataAsync(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Premultiplied, transform,
            ExifOrientationMode.RespectExifOrientation, ColorManagementMode.ColorManageToSRgb)).DetachPixelData();
        // 分层窗口按 alpha 命中；透明中心会让点击或 Explorer 拖放穿过角色。
        if (ball && (pixels[(128 * 256 + 128) * 4 + 3] < 250 || pixels[3] != 0 || pixels[255 * 4 + 3] != 0 ||
            pixels[255 * 256 * 4 + 3] != 0 || pixels[(255 * 256 + 255) * 4 + 3] != 0))
            throw new IOException("悬浮球需保留实色中心和透明角落，请调整素材。");
    }

    public void Install(PreparedTheme prepared, ThemeDefinition? replace)
    {
        RejectLink(_root); RejectLink(prepared.Directory);
        var id = replace?.Id[8..] ?? Guid.NewGuid().ToString("N");
        var destination = Path.Combine(_root, id);
        var backup = Path.Combine(_root, ".previous-" + Guid.NewGuid().ToString("N"));
        if (replace != null) { RejectLink(destination); System.IO.Directory.Move(destination, backup); }
        try { System.IO.Directory.Move(prepared.Directory, destination); }
        catch { if (replace != null) System.IO.Directory.Move(backup, destination); throw; }
        prepared.Installed = true;
        Reload(); Changed?.Invoke();
        if (replace != null)
        {
            try { System.IO.Directory.Delete(backup, true); }
            catch (Exception ex) { _report?.Invoke($"主题已更新，旧副本未能清理：{ex.Message}"); }
        }
    }
}

/// <summary>暂存目录只由一次导入拥有；确认取消或验证失败时释放，安装后不再清理。</summary>
internal sealed class PreparedTheme(string directory) : IDisposable
{
    public string Directory { get; } = directory;
    public ThemeManifest Manifest { get; internal set; } = new();
    internal bool Installed { get; set; }
    public void Dispose()
    {
        if (!Installed && System.IO.Directory.Exists(Directory)) System.IO.Directory.Delete(Directory, true);
    }
}
