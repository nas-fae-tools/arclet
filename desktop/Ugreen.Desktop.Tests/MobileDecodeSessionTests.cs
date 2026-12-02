using System.Buffers.Binary;
using System.Net;
using System.Net.Http.Json;
using System.Text;
using Ugreen.Desktop;

internal static class MobileDecodeSessionTests
{
    private static readonly byte[] Key = Encoding.UTF8.GetBytes("_http://192.168.74.30:8900\0\u0001userInfo");
    private static void Check(bool condition, string message) { if (!condition) throw new Exception(message); Console.WriteLine(message); }
    private static byte[] Var(ulong value)
    {
        using var output = new MemoryStream();
        do { output.WriteByte((byte)((value & 127) | (value > 127 ? 128UL : 0))); value >>= 7; } while (value > 0);
        return output.ToArray();
    }
    private static byte[] Field(byte[] value) => [.. Var((ulong)value.Length), .. value];
    private static byte[] Stored(string token, bool unicode = false)
    {
        var json = "{\"userToken\":\"" + token + "\"}";
        return [unicode ? (byte)0 : (byte)1, .. (unicode ? Encoding.Unicode : Encoding.Latin1).GetBytes(json)];
    }
    private static byte[] Record(byte[] value)
    {
        var header = new byte[7]; BinaryPrimitives.WriteUInt16LittleEndian(header.AsSpan(4), checked((ushort)value.Length)); header[6] = 1;
        return [.. header, .. value];
    }
    private static byte[] Batch(ulong sequence, byte[]? value, byte[]? key = null)
    {
        var header = new byte[12]; BinaryPrimitives.WriteUInt64LittleEndian(header, sequence); BinaryPrimitives.WriteUInt32LittleEndian(header.AsSpan(8), 1);
        return Record([.. header, value == null ? (byte)0 : (byte)1, .. Field(key ?? Key), .. (value == null ? [] : Field(value))]);
    }
    private static byte[] Entries(params (byte[] Key, byte[] Value)[] entries)
    {
        using var output = new MemoryStream();
        foreach (var (key, value) in entries) output.Write([0, .. Var((ulong)key.Length), .. Var((ulong)value.Length), .. key, .. value]);
        output.Write([0, 0, 0, 0, 1, 0, 0, 0]); return output.ToArray();
    }
    private static byte[] Compress(byte[] value) => [.. Var((ulong)value.Length), 244, (byte)(value.Length - 1), (byte)((value.Length - 1) >> 8), .. value];
    private static byte[] Table(ulong sequence, byte[] value, bool compressed)
    {
        var version = new byte[8]; BinaryPrimitives.WriteUInt64LittleEndian(version, sequence << 8 | 1);
        byte[] internalKey = [.. Key, .. version]; var block = Entries((internalKey, value));
        if (compressed) block = Compress(block);
        var index = Entries((internalKey, [0, .. Var((ulong)block.Length)]));
        byte[] file = [.. block, compressed ? (byte)1 : (byte)0, 0, 0, 0, 0, .. index, 0, 0, 0, 0, 0];
        var footer = new byte[48]; byte[] handles = [0, 0, .. Var((ulong)block.Length + 5), .. Var((ulong)index.Length)];
        handles.CopyTo(footer, 0); BinaryPrimitives.WriteUInt64LittleEndian(footer.AsSpan(40), 0xdb4775248b80fb57UL);
        return [.. file, .. footer];
    }
    private sealed class Handler(Func<HttpRequestMessage, Task<HttpResponseMessage>> action) : HttpMessageHandler
    { protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellation) => action(request); }

    public static async Task RunAsync(string folder)
    {
        var userData = Path.Combine(folder, "edge-user-data");
        var root = Path.Combine(userData, "Default", "Local Storage", "leveldb"); Directory.CreateDirectory(root);
        File.WriteAllText(Path.Combine(root, "CURRENT"), "MANIFEST-000001\n");
        // 生效表 1 和 WAL 2；表 99 模拟压实后残留文件，不能按文件名/字节搜索读到它。
        File.WriteAllBytes(Path.Combine(root, "MANIFEST-000001"), Record([2, 2, 7, 0, 1, 0, 0, 0]));
        File.WriteAllBytes(Path.Combine(root, "000001.ldb"), Table(10, Stored("table-session"), true));
        File.WriteAllBytes(Path.Combine(root, "000099.ldb"), Table(999, Stored("orphan-session"), false));
        var wal = Path.Combine(root, "000002.log"); File.WriteAllBytes(wal, []);
        Check(MobileDecodeSession.Read(userData, default) == "table-session", "只读取 manifest 生效表，支持浏览器 Snappy 压缩，不复活残留会话");
        File.WriteAllBytes(wal, Batch(20, Stored("current-session", true)));
        Check(MobileDecodeSession.Read(userData, default) == "current-session", "WAL 新值覆盖旧表，会话支持 UTF-16 原生存储");
        File.WriteAllBytes(wal, [.. Batch(20, Stored("current-session")), .. Batch(21, Stored("other-origin"), Encoding.UTF8.GetBytes("_https://other.example\0\u0001userInfo"))]);
        Check(MobileDecodeSession.Read(userData, default) == "current-session", "仅匹配指定来源 userInfo，不借用其他站点令牌");
        File.WriteAllBytes(wal, [.. Batch(20, Stored("current-session")), .. Batch(22, null)]);
        Check(MobileDecodeSession.Read(userData, default) == null, "退出删除记录覆盖旧 Token，不恢复已退出会话");
        var partial = Batch(23, Stored("unfinished-session"));
        File.WriteAllBytes(wal, [.. Batch(20, Stored("current-session")), .. Batch(22, null), .. partial[..^3]]);
        Check(MobileDecodeSession.Read(userData, default) == null, "忽略尚未写完的尾部记录，保留已提交的退出状态");
        File.WriteAllBytes(wal, Batch(24, Stored("default-profile")));
        File.WriteAllText(Path.Combine(userData, "Local State"), "{\"profile\":{\"last_used\":\"Profile 1\"}}");
        Check(MobileDecodeSession.Read(userData, default) == null, "只使用当前 Edge profile，不扫描其他账号配置");
        File.WriteAllText(Path.Combine(userData, "Local State"), "{\"profile\":{\"last_used\":\"../outside\"}}");
        Check(MobileDecodeSession.Read(userData, default) == "default-profile", "profile 元数据不能引入越界路径");
        var cancelled = new CancellationToken(true);
        try { MobileDecodeSession.Read(userData, cancelled); throw new Exception("取消未生效"); }
        catch (OperationCanceledException) { Console.WriteLine("读取浏览器会话响应取消"); }
        await RequestsAsync(folder);
    }

    private static async Task RequestsAsync(string folder)
    {
        const string token = "synthetic+decode/&?"; var reads = 0;
        using var decoder = new MobileLogDecoder(new Handler(async request => {
            Check(request.RequestUri!.GetLeftPart(UriPartial.Authority) == MobileLogDecoder.Origin.GetLeftPart(UriPartial.Authority) &&
                request.Headers.Authorization == null && !request.Headers.Contains("Cookie"), "解密会话只发向固定解密来源，不混入云端平台认证");
            if (request.Method == HttpMethod.Post)
            {
                Check(request.Headers.GetValues("token").Single() == token && request.Headers.Referrer?.AbsolutePath == "/decode/index.html" &&
                    request.Headers.GetValues("Origin").Single() == "http://192.168.74.30:8900", "上传沿用网页 token 头及同源上下文");
                await request.Content!.CopyToAsync(Stream.Null);
                return new(HttpStatusCode.OK) { Content = JsonContent.Create(new { code = 0, data = 123 }) };
            }
            Check(request.RequestUri.Query.Contains("token=" + Uri.EscapeDataString(token)) && !request.Headers.Contains("token"), "结果下载沿用网页 token 参数，特殊字符完整转义");
            using var output = new MemoryStream();
            using (var zip = new System.IO.Compression.ZipArchive(output, System.IO.Compression.ZipArchiveMode.Create, true))
            { using var writer = new StreamWriter(zip.CreateEntry("test.log").Open()); writer.Write("synthetic decoded text"); }
            return new(HttpStatusCode.OK) { Content = new ByteArrayContent(output.ToArray()) };
        }), _ => { reads++; return Task.FromResult<string?>(token); });
        var source = Path.Combine(folder, "session-upload.zip"); File.WriteAllBytes(source, MobileLogTests.IosZip());
        var log = new ProAdminLog("session", "test-SN", "session-upload.zip", "client", "IOS", "zip", "");
        var progress = new System.Progress<MobileDecodeProgress>();
        var id = await decoder.UploadAsync(source, log, progress, default);
        var archive = await decoder.DownloadAsync(id, folder, log.Name, progress, default);
        Check(id == "123" && File.Exists(archive) && reads == 2, "上传和下载均读取现有会话，兼容恢复后直接获取结果");
    }
}
