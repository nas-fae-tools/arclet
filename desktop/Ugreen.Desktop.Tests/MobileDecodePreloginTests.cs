using System.Net;
using System.Net.Http.Json;
using Ugreen.Desktop;

internal static class MobileDecodePreloginTests
{
    private sealed class Handler(Func<HttpRequestMessage, Task<HttpResponseMessage>> action) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellation) => action(request);
    }

    private static void Check(bool condition, string message)
    {
        if (!condition) throw new Exception(message);
        Console.WriteLine(message);
    }

    public static async Task RunAsync(string folder)
    {
        const string token = "synthetic+decode/&?";
        var root = Path.Combine(folder, "decode-prelogin"); Directory.CreateDirectory(root);
        var source = Path.Combine(root, "session-upload.zip"); File.WriteAllBytes(source, MobileLogTests.IosZip());
        var log = new ProAdminLog("session", "test-SN", "session-upload.zip", "client", "IOS", "zip", "");
        var history = new ProAdminDownloadHistory(root); history.Remember(log, source);
        var requests = 0;
        var decoder = new MobileLogDecoder(new Handler(async request => {
            requests++;
            Check(request.RequestUri!.GetLeftPart(UriPartial.Authority) == MobileLogDecoder.Origin.GetLeftPart(UriPartial.Authority) &&
                request.Headers.Authorization == null && !request.Headers.Contains("Cookie"), "解密会话仅发往固定解密来源，与平台认证隔离");
            if (request.Method == HttpMethod.Post)
            {
                Check(request.Headers.GetValues("token").Single() == token && request.Headers.Referrer?.AbsolutePath == "/decode/index.html" &&
                    request.Headers.GetValues("Origin").Single() == "http://192.168.74.30:8900", "提前登录后直接携带网页会话上传");
                await request.Content!.CopyToAsync(Stream.Null);
                return new(HttpStatusCode.OK) { Content = JsonContent.Create(new { code = 0, data = 123 }) };
            }
            Check(request.RequestUri.Query == "?id=123&token=" + Uri.EscapeDataString(token) && !request.Headers.Contains("token"),
                "结果下载使用网页会话参数，特殊字符完整转义");
            using var output = new MemoryStream();
            using (var zip = new System.IO.Compression.ZipArchive(output, System.IO.Compression.ZipArchiveMode.Create, true))
            { using var writer = new StreamWriter(zip.CreateEntry("logs/test.log").Open()); writer.Write("synthetic decoded text"); }
            return new(HttpStatusCode.OK) { Content = new ByteArrayContent(output.ToArray()) };
        }));
        using var client = new ProAdminClient();
        await using var queue = new CloudTransferQueue(client, new(), history, _ => true, (_, _) => Task.CompletedTask, decoder,
            decodeLogin: _ => throw new Exception("提前登录后不能再次弹窗"));
        var signInChanges = new List<bool>();
        queue.DecodeSessionChanged += () => signInChanges.Add(queue.DecodeSignedIn);
        queue.SetDecodeSession(token);
        var job = queue.Jobs.Single(); queue.Retry(job); await queue.Completion;
        Check(job.Stage == CloudTransferStage.Done && requests == 2 && queue.DecodeSignedIn && File.Exists(source),
            "提前登录后自动解密，原包保留");
        queue.SetDecodeSession(null);
        Check(!queue.DecodeSignedIn && signInChanges.SequenceEqual(new[] { true, false }) && !client.SignedIn &&
            !File.ReadAllText(Path.Combine(root, "proadmin-downloads.json")).Contains(token, StringComparison.Ordinal),
            "登录和退出更新解密状态，处理记录不包含会话令牌");
    }
}
