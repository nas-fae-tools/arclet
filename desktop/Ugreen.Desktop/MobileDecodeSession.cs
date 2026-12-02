using System.Buffers.Binary;
using System.Text;
using System.Text.Json;

namespace Ugreen.Desktop;

/// <summary>
/// 网页直接进入 main 仍会使用 Edge 已有的同源 userInfo。WebView2 的独立 profile 不共享它。
/// 只读当前 Edge profile 中固定解密来源的这一条记录；不读密码、其他站点或其他 profile，
/// 不复制浏览器数据库、不持久化令牌。按 LevelDB 序号和删除记录取现值，不能搜索旧字节复活已退出的会话。
/// </summary>
internal static class MobileDecodeSession
{
    private static readonly byte[] Key = Encoding.UTF8.GetBytes("_" + MobileLogDecoder.Origin.GetLeftPart(UriPartial.Authority) + "\0\u0001userInfo");
    private const int MaxFileBytes = 64 * 1024 * 1024;

    public static Task<string?> ReadAsync(CancellationToken cancellation) => Task.Run(() => Read(
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Microsoft", "Edge", "User Data"), cancellation), cancellation);

    internal static string? Read(string userData, CancellationToken cancellation)
    {
        if (!Directory.Exists(userData)) return null;
        try
        {
            var profile = "Default";
            var statePath = Path.Combine(userData, "Local State");
            if (File.Exists(statePath))
            {
                using var state = JsonDocument.Parse(ReadShared(statePath, cancellation));
                if (state.RootElement.TryGetProperty("profile", out var profiles) && profiles.TryGetProperty("last_used", out var last))
                {
                    var value = last.GetString() ?? "";
                    if (value == "Default" || value.StartsWith("Profile ", StringComparison.Ordinal) && value[8..].Length > 0 && value[8..].All(char.IsAsciiDigit))
                        profile = value;
                }
            }
            var root = Path.Combine(userData, profile, "Local Storage", "leveldb");
            if (!Directory.Exists(root)) return null;
            return ReadDatabase(root, cancellation);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or JsonException or OverflowException or ArgumentException)
        { throw new IOException("无法读取 Edge 中解密网页的现有会话，请确认网页可以正常解密后重试；原包已保留。"); }
    }

    private static string? ReadDatabase(string root, CancellationToken cancellation)
    {
        var current = Encoding.ASCII.GetString(ReadShared(Path.Combine(root, "CURRENT"), cancellation)).Trim();
        if (!current.StartsWith("MANIFEST-", StringComparison.Ordinal) || current.Length <= 9 || !current[9..].All(char.IsAsciiDigit))
            throw new InvalidDataException();
        var tables = new HashSet<(ulong Level, ulong File)>();
        ulong log = 0, previous = 0;
        // CURRENT 指向的 manifest 才定义有效文件；忽略压实后遗留的旧表，避免使用已删除的凭据。
        foreach (var edit in Records(ReadShared(Path.Combine(root, current), cancellation), cancellation))
        {
            var pos = 0;
            while (pos < edit.Length)
            {
                switch (Number(edit, ref pos))
                {
                    case 1: _ = Slice(edit, ref pos); break;
                    case 2: log = Number(edit, ref pos); break;
                    case 3: case 4: _ = Number(edit, ref pos); break;
                    case 5: _ = Number(edit, ref pos); _ = Slice(edit, ref pos); break;
                    case 6: tables.Remove((Number(edit, ref pos), Number(edit, ref pos))); break;
                    case 7:
                        var level = Number(edit, ref pos); var file = Number(edit, ref pos);
                        _ = Number(edit, ref pos); _ = Slice(edit, ref pos); _ = Slice(edit, ref pos);
                        tables.Add((level, file)); break;
                    case 9: previous = Number(edit, ref pos); break;
                    default: throw new InvalidDataException();
                }
            }
        }
        ulong sequence = 0; byte[]? found = null;
        void Accept(byte[] key, byte[]? value, ulong version)
        { if (key.AsSpan().SequenceEqual(Key) && version >= sequence) { sequence = version; found = value; } }

        foreach (var (_, file) in tables)
        {
            cancellation.ThrowIfCancellationRequested();
            var path = Path.Combine(root, $"{file:D6}.ldb");
            if (!File.Exists(path)) path = Path.Combine(root, $"{file:D6}.sst");
            var table = ReadShared(path, cancellation);
            if (table.Length < 48 || BinaryPrimitives.ReadUInt64LittleEndian(table.AsSpan(table.Length - 8)) != 0xdb4775248b80fb57UL)
                throw new InvalidDataException();
            var footer = table.Length - 48;
            _ = Number(table, ref footer); _ = Number(table, ref footer); // metaindex handle
            foreach (var (_, handle) in Entries(Block(table, table[footer..]), cancellation))
                foreach (var (internalKey, value) in Entries(Block(table, handle), cancellation))
                {
                    if (internalKey.Length < 8) throw new InvalidDataException();
                    var version = BinaryPrimitives.ReadUInt64LittleEndian(internalKey.AsSpan(internalKey.Length - 8));
                    Accept(internalKey[..^8], (version & 255) == 1 ? value : null, version >> 8);
                }
        }
        foreach (var file in new[] { previous, log }.Where(n => n > 0).Distinct())
            foreach (var batch in Records(ReadShared(Path.Combine(root, $"{file:D6}.log"), cancellation), cancellation))
            {
                if (batch.Length < 12) throw new InvalidDataException();
                var version = BinaryPrimitives.ReadUInt64LittleEndian(batch);
                var count = BinaryPrimitives.ReadUInt32LittleEndian(batch.AsSpan(8)); var pos = 12;
                for (uint index = 0; index < count; index++)
                {
                    if (pos >= batch.Length) throw new InvalidDataException();
                    var kind = batch[pos++]; if (kind > 1) throw new InvalidDataException();
                    var key = Slice(batch, ref pos); var value = kind == 1 ? Slice(batch, ref pos) : null;
                    Accept(key, value, checked(version + index));
                }
            }
        if (found is not { Length: > 1 }) return null;
        var text = found[0] switch { 0 => Encoding.Unicode.GetString(found, 1, found.Length - 1), 1 => Encoding.Latin1.GetString(found, 1, found.Length - 1), _ => throw new InvalidDataException() };
        using var user = JsonDocument.Parse(text);
        if (user.RootElement.ValueKind != JsonValueKind.Object || !user.RootElement.TryGetProperty("userToken", out var token) || token.ValueKind != JsonValueKind.String) return null;
        var result = token.GetString()?.Trim();
        return result is { Length: > 0 and <= 8192 } && !result.Any(char.IsControl) ? result : null;
    }

    private static byte[] ReadShared(string path, CancellationToken cancellation)
    {
        cancellation.ThrowIfCancellationRequested(); ProAdminDownload.RejectLinks(path);
        using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        if (stream.Length > MaxFileBytes) throw new InvalidDataException();
        var bytes = new byte[checked((int)stream.Length)]; stream.ReadExactly(bytes); return bytes;
    }
    // WAL 和 manifest 都是 32 KiB 分块的 LevelDB log。尾部写到一半的记录不能当作已提交值。
    private static IEnumerable<byte[]> Records(byte[] data, CancellationToken cancellation)
    {
        using var partial = new MemoryStream(); var fragmented = false;
        for (var block = 0; block < data.Length; block += 32768)
        {
            cancellation.ThrowIfCancellationRequested();
            var end = Math.Min(block + 32768, data.Length); var pos = block;
            while (pos + 7 <= end)
            {
                var length = BinaryPrimitives.ReadUInt16LittleEndian(data.AsSpan(pos + 4)); var kind = data[pos + 6]; pos += 7;
                if (pos + length > end) { fragmented = false; break; }
                if (kind == 0) break;
                if (kind == 1) { fragmented = false; yield return data[pos..(pos + length)]; }
                else if (kind == 2) { partial.SetLength(0); partial.Write(data, pos, length); fragmented = true; }
                else if (kind is 3 or 4 && fragmented)
                {
                    if (partial.Length + length > MaxFileBytes) throw new InvalidDataException();
                    partial.Write(data, pos, length);
                    if (kind == 4) { fragmented = false; yield return partial.ToArray(); }
                }
                pos += length;
            }
        }
    }
    private static IEnumerable<(byte[] Key, byte[] Value)> Entries(byte[] block, CancellationToken cancellation)
    {
        if (block.Length < 4) throw new InvalidDataException();
        var restarts = BinaryPrimitives.ReadUInt32LittleEndian(block.AsSpan(block.Length - 4));
        var end = checked(block.Length - 4 - (int)restarts * 4); var pos = 0; byte[] key = [];
        if (end < 0) throw new InvalidDataException();
        while (pos < end)
        {
            cancellation.ThrowIfCancellationRequested();
            var shared = checked((int)Number(block, ref pos)); var size = checked((int)Number(block, ref pos)); var length = checked((int)Number(block, ref pos));
            if (shared > key.Length || size > end - pos || length > end - pos - size) throw new InvalidDataException();
            key = [.. key.AsSpan(0, shared), .. block.AsSpan(pos, size)]; pos += size;
            var value = block[pos..(pos + length)]; pos += length; yield return (key, value);
        }
    }
    private static byte[] Block(byte[] table, byte[] handle)
    {
        var pos = 0; var offset = checked((int)Number(handle, ref pos)); var length = checked((int)Number(handle, ref pos));
        if (offset < 0 || length < 0 || offset > table.Length - length - 5) throw new InvalidDataException();
        var raw = table[offset..(offset + length)];
        return table[offset + length] switch { 0 => raw, 1 => Snappy(raw), _ => throw new InvalidDataException() };
    }
    private static byte[] Snappy(byte[] input)
    {
        var pos = 0; var length = checked((int)Number(input, ref pos));
        if (length > MaxFileBytes) throw new InvalidDataException();
        var output = new byte[length]; var written = 0;
        while (pos < input.Length)
        {
            var tag = input[pos++]; var kind = tag & 3; var size = (int)tag >> 2;
            if (kind == 0)
            {
                size = size < 60 ? size + 1 : checked((int)Fixed(input, ref pos, size - 59) + 1);
                if (size > input.Length - pos || size > output.Length - written) throw new InvalidDataException();
                input.AsSpan(pos, size).CopyTo(output.AsSpan(written)); pos += size; written += size;
            }
            else
            {
                var offset = kind == 1 ? ((tag & 224) << 3) | checked((int)Fixed(input, ref pos, 1)) : checked((int)Fixed(input, ref pos, kind == 2 ? 2 : 4));
                size = kind == 1 ? 4 + ((tag >> 2) & 7) : size + 1;
                if (offset <= 0 || offset > written || size > output.Length - written) throw new InvalidDataException();
                // Snappy 的回引用可以与输出重叠；逐字节扩展才能保留重复段。
                for (var index = 0; index < size; index++) { output[written] = output[written - offset]; written++; }
            }
        }
        if (written != length) throw new InvalidDataException(); return output;
    }
    private static ulong Number(byte[] data, ref int pos)
    {
        ulong value = 0;
        for (var shift = 0; shift < 64 && pos < data.Length; shift += 7)
        { var next = data[pos++]; if (shift == 63 && next > 1) throw new InvalidDataException(); value |= (ulong)(next & 127) << shift; if (next < 128) return value; }
        throw new InvalidDataException();
    }
    private static uint Fixed(byte[] data, ref int pos, int count)
    {
        if (count is < 1 or > 4 || count > data.Length - pos) throw new InvalidDataException();
        uint value = 0; for (var index = 0; index < count; index++) value |= (uint)data[pos++] << (8 * index); return value;
    }
    private static byte[] Slice(byte[] data, ref int pos)
    {
        var size = checked((int)Number(data, ref pos)); if (size > data.Length - pos) throw new InvalidDataException();
        var value = data[pos..(pos + size)]; pos += size; return value;
    }
}
