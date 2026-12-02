using System.Text.Json;

namespace Ugreen.Desktop;

internal sealed record ProAdminDownloadedLog(string Id, string Serial, string LocalPath, DateTimeOffset DownloadedAt,
    ProAdminLog? Log = null, string DecodeId = "", string DecodedArchive = "", string DecodedDirectory = "",
    CloudTransferStage Stage = CloudTransferStage.Done, string Status = "已下载", bool Hidden = false, string Error = "", string Directory = "");

/// <summary>
/// 去重只认完整落地文件；处理记录也保留未下载完成的操作，以便重启后重试。写入失败仍保留本次内存记录，
/// 并向调用者报错；不保存平台令牌、响应或临时签名地址。
/// </summary>
internal sealed class ProAdminDownloadHistory
{
    private readonly string _path;
    private readonly Dictionary<string, ProAdminDownloadedLog> _entries = new(StringComparer.Ordinal);
    internal string ReadError { get; } = "";
    private static string Key(string id, string serial) => serial.Trim().ToUpperInvariant() + "\n" + id;

    internal ProAdminDownloadHistory(string dataDirectory)
    {
        _path = Path.Combine(dataDirectory, "proadmin-downloads.json");
        try
        {
            if (!File.Exists(_path)) return;
            var entries = JsonSerializer.Deserialize<ProAdminDownloadedLog[]>(File.ReadAllText(_path)) ?? throw new JsonException();
            foreach (var entry in entries)
            {
                if (entry == null || string.IsNullOrEmpty(entry.Id) || string.IsNullOrEmpty(entry.Serial) ||
                    entry.LocalPath == null || (entry.LocalPath.Length > 0 ? !Path.IsPathFullyQualified(entry.LocalPath) :
                        string.IsNullOrEmpty(entry.Directory) || !Path.IsPathFullyQualified(entry.Directory))) throw new JsonException();
                _entries[Key(entry.Id, entry.Serial)] = entry;
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException or ArgumentException)
        {
            _entries.Clear();
            ReadError = "下载记录无法读取，本次无法确认以前是否下载过，请检查数据目录权限。";
        }
    }

    internal string? ExistingPath(ProAdminLog log) =>
        _entries.TryGetValue(Key(log.Id, log.Sn), out var entry) && File.Exists(entry.LocalPath) ? entry.LocalPath : null;

    internal void Remember(ProAdminLog log, string localPath)
    {
        if (!File.Exists(localPath)) throw new IOException("完整日志文件不存在，未记录为已下载。");
        var key = Key(log.Id, log.Sn);
        _entries[key] = _entries.TryGetValue(key, out var known) && string.Equals(known.LocalPath, Path.GetFullPath(localPath), StringComparison.OrdinalIgnoreCase)
            ? known with { Log = log, Hidden = false }
            : new(log.Id, log.Sn, Path.GetFullPath(localPath), DateTimeOffset.UtcNow, Log: log);
        Save();
    }
    internal ProAdminDownloadedLog? Find(ProAdminLog log) => _entries.GetValueOrDefault(Key(log.Id, log.Sn));
    internal string TypeForPath(string path) => _entries.Values.FirstOrDefault(e =>
        string.Equals(e.LocalPath, path, StringComparison.OrdinalIgnoreCase))?.Log?.TypeLabel ?? "";
    internal IEnumerable<ProAdminDownloadedLog> All => _entries.Values;
    internal IEnumerable<ProAdminDownloadedLog> Visible => _entries.Values.Where(e => !e.Hidden);
    internal void Remember(CloudTransfer job, bool hidden = false)
    {
        if (job.Log is not { } log) return;
        _entries[Key(log.Id, log.Sn)] = new(log.Id, log.Sn, job.LocalPath.Length > 0 ? Path.GetFullPath(job.LocalPath) : "", job.Time,
            log, job.DecodeId, job.DecodedArchive, job.DecodedDirectory, job.Stage, job.Status, hidden, job.Error, Path.GetFullPath(job.Directory));
        Save();
    }
    private void Save()
    {
        Directory.CreateDirectory(Path.GetDirectoryName(_path)!);
        var temporary = _path + ".tmp";
        try
        {
            File.WriteAllText(temporary, JsonSerializer.Serialize(_entries.Values.ToArray()));
            File.Move(temporary, _path, true);
        }
        finally { if (File.Exists(temporary)) File.Delete(temporary); }
    }
}
