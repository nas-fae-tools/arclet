using System.IO.Compression;
using System.Text;
using System.Text.RegularExpressions;

namespace Ugreen.Desktop;

/// <summary>
/// iOS 原包还包含播放器和通道的明文日志。服务对这种混合整包会长时间不返回，
/// 因此只提交实际带有“时间戳 + Base64 AES 块”记录的 TXT；其他原始文件在本地合入结果。
/// 依据内容识别，不把 UgLogs 目录名、TXT 扩展名或普通 Base64 业务字段当作加密证据。
/// </summary>
internal static class IosLogArchive
{
    private static readonly Regex CipherLine = new(@"(?m)^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}\.\d{3}[ \t]+([A-Za-z0-9+/]{22,}={0,2})\r?$",
        RegexOptions.CultureInvariant, TimeSpan.FromSeconds(1));

    // iOS 通道日志用冒号表示时间；Windows 落地前替换为下划线，绝不把它解释为 ADS。
    // 调用方先校验原始路径及归一化后的重复路径；原 ZIP 中的名称和内容始终保留。
    internal static string PortableName(string name) => name.Replace(':', '_');

    internal static List<ZipArchiveEntry> EncryptedEntries(ZipArchive archive, CancellationToken cancellation)
    {
        var result = new List<ZipArchiveEntry>();
        var sample = new char[128 * 1024];
        foreach (var entry in archive.Entries)
        {
            cancellation.ThrowIfCancellationRequested();
            if (!entry.FullName.EndsWith(".txt", StringComparison.OrdinalIgnoreCase) || entry.Length == 0) continue;
            try
            {
                using var reader = new StreamReader(entry.Open(), new UTF8Encoding(false, true));
                // 加密记录可能在数百 KiB 的明文头之后；扫描全文件，但不为超长行无限分配内存。
                var tail = ""; var skipLongLine = false; var matched = false; int length;
                while (!matched && (length = reader.Read(sample, 0, sample.Length)) > 0)
                {
                    cancellation.ThrowIfCancellationRequested();
                    var text = tail + new string(sample, 0, length);
                    var end = text.LastIndexOf('\n');
                    if (end < 0)
                    {
                        skipLongLine |= text.Length > sample.Length;
                        tail = skipLongLine ? "" : text; continue;
                    }
                    var start = skipLongLine ? text.IndexOf('\n') + 1 : 0;
                    matched = ContainsCipher(text[start..(end + 1)]);
                    tail = text[(end + 1)..]; skipLongLine = false;
                }
                if (matched || !skipLongLine && ContainsCipher(tail)) result.Add(entry);
            }
            catch (DecoderFallbackException) { } // 二进制/其他编码内容不能冒充已确认的 iOS 加密文本。
        }
        return result;
    }

    private static bool ContainsCipher(string text)
    {
        foreach (Match match in CipherLine.Matches(text))
        {
            var encoded = match.Groups[1].Value; var bytes = new byte[encoded.Length];
            if (Convert.TryFromBase64String(encoded, bytes, out var count) && count >= 16 && count % 16 == 0) return true;
        }
        return false;
    }

    internal static Task<string> PrepareAsync(string source, CancellationToken cancellation) => Task.Run(() => {
        ProAdminDownload.RejectLinks(source);
        using var archive = ZipFile.OpenRead(source);
        MobileLogDecoder.ValidateEntries(archive, cancellation, iosOriginal: true);
        var entries = EncryptedEntries(archive, cancellation);
        if (entries.Count == 0) throw new IOException("未识别到支持解密的 iOS 加密日志，原包已保留；请确认选择的是原始 iOS 日志包。");
        var root = Path.GetDirectoryName(Path.GetFullPath(source))!;
        var temporary = Path.Combine(root, $".ugreen-ios-{Guid.NewGuid():N}.part");
        try
        {
            using var file = new FileStream(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None);
            using var output = new ZipArchive(file, ZipArchiveMode.Create);
            var buffer = new byte[81920];
            foreach (var entry in entries)
            {
                cancellation.ThrowIfCancellationRequested();
                using var input = entry.Open();
                using var target = output.CreateEntry(PortableName(entry.FullName), CompressionLevel.Fastest).Open();
                int count;
                while ((count = input.Read(buffer)) > 0) { cancellation.ThrowIfCancellationRequested(); target.Write(buffer, 0, count); }
            }
            cancellation.ThrowIfCancellationRequested();
            return temporary;
        }
        catch { if (File.Exists(temporary)) File.Delete(temporary); throw; }
    }, cancellation);

    internal static List<(ZipArchiveEntry Entry, string Name)> ResultEntries(ZipArchive result, ZipArchive original, CancellationToken cancellation)
    {
        MobileLogDecoder.ValidateEntries(original, cancellation, iosOriginal: true);
        var encrypted = EncryptedEntries(original, cancellation);
        if (encrypted.Count == 0) throw new IOException("原包中没有可核对的 iOS 加密日志，请重新下载原包。");
        var expected = Path.ChangeExtension(PortableName(encrypted[0].FullName), ".log");
        var prefixes = result.Entries.Where(e => e.FullName.EndsWith(expected, StringComparison.Ordinal))
            .Select(e => e.FullName[..^expected.Length]).Distinct().ToArray();
        if (prefixes.Length != 1) throw new IOException("解密结果缺少预期日志或目录结构异常，请重新获取结果。");
        var prefix = prefixes[0];
        if (prefix.Length > 0 && !prefix.EndsWith('/')) throw new IOException("解密结果目录结构异常，请重新获取结果。");
        foreach (var entry in encrypted)
            if (result.GetEntry(prefix + Path.ChangeExtension(PortableName(entry.FullName), ".log")) is not { Length: > 0 })
                throw new IOException("解密结果缺少完整日志，请重新获取结果；原包已保留。");
        var combined = result.Entries.Select(e => (Entry: e, Name: e.FullName)).ToList();
        var names = new HashSet<string>(combined.Select(e => e.Name), StringComparer.OrdinalIgnoreCase);
        foreach (var entry in original.Entries.Where(e => !e.FullName.EndsWith('/')))
            if (names.Add(prefix + PortableName(entry.FullName))) combined.Add((entry, prefix + PortableName(entry.FullName)));
        return combined;
    }
}
