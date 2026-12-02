using System.IO.Compression;
using System.Net;
using System.Net.Http.Json;
using Ugreen.Desktop;

internal static class IosLogArchiveTests
{
    private static void Check(bool condition, string message) { if (!condition) throw new Exception(message); Console.WriteLine(message); }
    private const string Encrypted = "2026-12-02 12:00:00.123 AAAAAAAAAAAAAAAAAAAAAA==\n";
    private static void Write(string path, params (string Name, string Text)[] entries)
    {
        using var file = File.Create(path); using var zip = new ZipArchive(file, ZipArchiveMode.Create);
        foreach (var (name, text) in entries) { using var writer = new StreamWriter(zip.CreateEntry(name).Open()); writer.Write(text); }
    }
    private sealed class Handler : HttpMessageHandler
    {
        protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellation)
        {
            var file = ((MultipartFormDataContent)request.Content!).Single(p => p.Headers.ContentDisposition?.Name?.Trim('"') == "file");
            using var stream = new MemoryStream(await file.ReadAsByteArrayAsync(cancellation));
            using var archive = new ZipArchive(stream);
            Check(archive.Entries.Count == 1 && archive.Entries[0].FullName == "arbitrary-folder/encrypted.txt",
                "加密记录在 400 KiB 明文头之后仍可识别，上传排除播放器及普通 Base64 业务文本");
            return new(HttpStatusCode.OK) { Content = JsonContent.Create(new { code = 0, data = "ios-result" }) };
        }
    }
    public static async Task RunAsync(string folder)
    {
        var root = Path.Combine(folder, "ios-archive"); Directory.CreateDirectory(root);
        var source = Path.Combine(root, "original.zip");
        Write(source, ("arbitrary-folder/encrypted.txt", string.Concat(Enumerable.Repeat("plain header line\n", 25000)) + Encrypted), ("Log/PlayerLogs/player.log", "player readable log"),
            ("Log/WLChannel/channel_12:00:00.txt", "2026-12-02 12:00:00.123 INFO business payload AAAAAAAAAAAAAAAAAAAAAA=="));
        var before = File.ReadAllBytes(source);
        using var decoder = new MobileLogDecoder(new Handler(), _ => Task.FromResult<string?>(null));
        var log = new ProAdminLog("ios-mixed", "synthetic-SN", "original.zip", "client", "IOS", "zip", "");
        var id = await decoder.UploadAsync(source, log, new System.Progress<MobileDecodeProgress>(), default);
        Check(id == "ios-result" && before.SequenceEqual(File.ReadAllBytes(source)) && !Directory.EnumerateFiles(root, "*.part").Any(),
            "准备和上传保持原包字节不变，完成后删除本次临时 ZIP");
        var result = Path.Combine(root, "decoded.zip");
        Write(result, ("UGLogs/arbitrary-folder/encrypted.txt", Encrypted), ("UGLogs/arbitrary-folder/encrypted.log", "decoded readable log"));
        var output = await decoder.ExtractAsync(result, root, default, source);
        Check(File.ReadAllText(Path.Combine(output, "UGLogs", "arbitrary-folder", "encrypted.log")) == "decoded readable log" &&
            File.ReadAllText(Path.Combine(output, "UGLogs", "Log", "PlayerLogs", "player.log")) == "player readable log" &&
            File.Exists(Path.Combine(output, "UGLogs", "Log", "WLChannel", "channel_12_00_00.txt")),
            "结果目录保留解密及原有日志，iOS 时间冒号安全转换为下划线，原包不变");
        Write(result, ("UGLogs/unexpected.log", "unexpected"));
        try { await decoder.ExtractAsync(result, root, default, source); throw new Exception("缺少解密日志没有失败"); }
        catch (IOException error) { Check(error.Message.Contains("缺少预期日志"), "服务结果缺少预期解密文件时不显示已解密"); }
        var plain = Path.Combine(root, "plain.zip"); Write(plain, ("Log/UgLogs/not-encrypted.txt", "plain text"));
        try { await decoder.UploadAsync(plain, log, new System.Progress<MobileDecodeProgress>(), default); throw new Exception("仅目录名被误认加密"); }
        catch (IOException error) { Check(error.Message.Contains("未识别"), "目录名称和 TXT 扩展名不能作为 iOS 加密证据"); }
        var unsafeZip = Path.Combine(root, "unsafe.zip"); Write(unsafeZip, ("../encrypted.txt", Encrypted));
        try { await decoder.UploadAsync(unsafeZip, log, new System.Progress<MobileDecodeProgress>(), default); throw new Exception("危险 ZIP 被上传"); }
        catch (IOException error) { Check(error.Message.Contains("不安全"), "准备解密输入前拒绝原包中的越界路径"); }
        Write(unsafeZip, ("logs/a:b.txt", Encrypted), ("logs/a_b.txt", Encrypted));
        try { await decoder.UploadAsync(unsafeZip, log, new System.Progress<MobileDecodeProgress>(), default); throw new Exception("归一化碰撞未拒绝"); }
        catch (IOException error) { Check(error.Message.Contains("不安全"), "冒号转换后的文件名碰撞仍拒绝，不覆盖文件或创建 ADS"); }
        using var cancellation = new CancellationTokenSource(); cancellation.Cancel();
        try { await IosLogArchive.PrepareAsync(source, cancellation.Token); throw new Exception("准备输入未取消"); }
        catch (OperationCanceledException) { Check(!Directory.EnumerateFileSystemEntries(root, "*.part").Any(), "取消后不遗留准备 ZIP 或半成品结果目录"); }
    }
}
