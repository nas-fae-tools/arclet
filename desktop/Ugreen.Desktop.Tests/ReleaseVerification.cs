using System.Net;
using System.Security.Cryptography;
using System.Text.Json;
using Ugreen.Desktop;

/// <summary>
/// 发布验收复用生产更新客户端，不启动安装器或读取用户配置。
/// 候选模式只用 Release 清单替代 latest 响应，安装包仍从目标源匿名下载；
/// 清单切换后的模式完全使用真实网络，分别报告两个阶段，避免把候选验收当作发布完成。
/// </summary>
internal static class ReleaseVerification
{
    private static UpdateManifest ReadManifest(string path)
    {
        if (new FileInfo(path).Length > 256 * 1024) throw new IOException("发布清单超过客户端长度限制。");
        return JsonSerializer.Deserialize<UpdateManifest>(File.ReadAllBytes(path)) ?? throw new IOException("发布清单为空。");
    }

    internal static void VerifyInstaller(string manifestPath, string packagePath)
    {
        var manifest = ReadManifest(manifestPath);
        if (string.IsNullOrWhiteSpace(manifest.Sig) && string.IsNullOrWhiteSpace(manifest.SigV2))
            throw new IOException("Release 清单必须先由集中发布工作流签名。");
        using var client = new UpdateClient();
        // 此占位目录仅复用路径约束与强制验签；本地安装包验收不会发起网络请求。
        var source = new UpdateSource("http://localhost/nasdiag/", "本地验收");
        _ = client.PackageUri(manifest, source);
        client.VerifyManifestSignature(manifest, source);
        using var package = File.OpenRead(packagePath);
        if (package.Length != manifest.Size || !Convert.ToHexString(SHA256.HashData(package)).Equals(manifest.Sha256, StringComparison.OrdinalIgnoreCase))
            throw new IOException("Release 安装包长度或 SHA-256 与清单不一致。");
        UpdateClient.VerifyInstaller(packagePath, manifest.Version);
        Console.WriteLine($"Release 清单签名、安装包长度、SHA-256 与 PE 版本通过：{manifest.Version}");
    }

    internal static async Task VerifyAsync(UpdateClient client, UpdateManifest expected, string directory)
    {
        await client.CheckAsync();
        if (client.Available != expected) throw new IOException("实际更新清单与待验收清单不一致，已停止验收。");
        await client.DownloadAsync(directory, CancellationToken.None);
    }

    internal static async Task RunAsync(string source, string manifestPath, bool candidate, bool store = false)
    {
        var expected = ReadManifest(manifestPath);
        var manifestBytes = File.ReadAllBytes(manifestPath);
        using var client = store ? UpdateClient.FromStore(source, "0.0.0") : new UpdateClient(source, "0.0.0", candidate ? new CandidateManifestHandler(source, manifestBytes) : null);
        if (store) source = new Uri(new Uri(source.TrimEnd('/') + "/"), "api/updates/v1/nasdiag/").AbsoluteUri;
        var package = client.PackageUri(expected, new UpdateSource(source, "发布验收"));
        client.VerifyManifestSignature(expected, new UpdateSource(source, "发布验收"));
        using var http = new HttpClient(new HttpClientHandler { AllowAutoRedirect = false }) { Timeout = TimeSpan.FromSeconds(15) };
        foreach (var uri in candidate ? new[] { package } : new[] { new Uri(new Uri(source), store ? expected.Version + "/latest.json" : "latest.json"), package })
        {
            using var request = new HttpRequestMessage(HttpMethod.Head, uri);
            using var response = await http.SendAsync(request);
            if (response.StatusCode != HttpStatusCode.OK) throw new IOException($"匿名 HEAD 返回 HTTP {(int)response.StatusCode}。");
            if (uri == package && response.Content.Headers.ContentLength != expected.Size) throw new IOException("匿名 HEAD 安装包长度不一致。");
        }
        var temporaryRoot = Path.GetFullPath(Path.GetTempPath()).TrimEnd(Path.DirectorySeparatorChar);
        var directory = Path.Combine(temporaryRoot, "ugreen-release-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(directory);
        try
        {
            await VerifyAsync(client, expected, directory);
            Console.WriteLine(candidate
                ? $"候选安装包实际下载、验签、长度、SHA-256 与 PE 校验通过：{expected.Version}，来源 {source}（候选清单取自文件，本阶段不验收线上 latest）"
                : $"真实更新源清单与生产客户端下载校验通过：{expected.Version}，来源 {source}，SHA-256 {expected.Sha256}");
        }
        finally
        {
            if (Path.GetDirectoryName(Path.GetFullPath(directory)) != temporaryRoot || (File.GetAttributes(directory) & FileAttributes.ReparsePoint) != 0)
                throw new IOException("验收临时目录不在预期位置，已停止清理。");
            Directory.Delete(directory, true);
        }
    }

    /// <summary>只替代候选清单；下载及重定向仍由生产客户端与真实网络处理器负责。</summary>
    private sealed class CandidateManifestHandler(string source, byte[] manifest) : DelegatingHandler(new HttpClientHandler { AllowAutoRedirect = false })
    {
        private readonly Uri _manifest = new(new Uri(source), "latest.json");
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken) =>
            request.RequestUri == _manifest
                ? Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK) { Content = new ByteArrayContent(manifest) })
                : base.SendAsync(request, cancellationToken);
    }
}
