using System.Text.Json;

namespace Ugreen.Desktop;

/// <summary>仅保存最近使用的设备 SN；与下载、分析记录分开，不包含令牌，也不进入诊断导出白名单。</summary>
internal sealed class ProAdminRecentSerials
{
    private readonly string? _path;
    private readonly List<string> _serials = [];
    internal string ReadError { get; } = "";
    internal static bool ValidLimit(int limit) => limit is >= 0 and <= 10;
    internal ProAdminRecentSerials(string? dataDirectory)
    {
        if (dataDirectory == null) return;
        _path = Path.Combine(dataDirectory, "proadmin-recent-serials.json");
        try
        {
            if (!File.Exists(_path)) return;
            var values = JsonSerializer.Deserialize<string[]>(File.ReadAllText(_path)) ?? throw new JsonException();
            foreach (var value in values)
                if (!string.IsNullOrWhiteSpace(value) && !value.Any(char.IsControl) && !_serials.Contains(value.Trim(), StringComparer.OrdinalIgnoreCase))
                    _serials.Add(value.Trim());
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException)
        { ReadError = "序列号历史无法读取，请检查数据目录权限。"; }
    }
    internal string[] Match(string text, int limit) => _serials.Take(ValidLimit(limit) ? limit : 5)
        .Where(s => s.Contains(text.Trim(), StringComparison.OrdinalIgnoreCase)).ToArray();

    internal void Remember(string serial, int limit)
    {
        if (limit == 0) return; // 停用后不记录，也不为每次查询写入空历史文件。
        serial = serial.Trim();
        if (serial.Length == 0 || serial.Any(char.IsControl)) return;
        _serials.RemoveAll(s => s.Equals(serial, StringComparison.OrdinalIgnoreCase));
        _serials.Insert(0, serial);
        Trim(limit);
    }
    internal void Trim(int limit)
    {
        limit = ValidLimit(limit) ? limit : 5;
        if (_serials.Count > limit) _serials.RemoveRange(limit, _serials.Count - limit);
        if (_path == null) return;
        Directory.CreateDirectory(Path.GetDirectoryName(_path)!);
        var temporary = _path + ".tmp";
        try
        {
            File.WriteAllText(temporary, JsonSerializer.Serialize(_serials));
            File.Move(temporary, _path, true);
        }
        finally { if (File.Exists(temporary)) File.Delete(temporary); }
    }
}
