using System.Diagnostics;
using System.Net;
using System.Security.Cryptography;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Ugreen.Desktop;

/// <summary>发布者提供的更新清单只描述当前 Windows 安装包，不承载登录凭据或可执行命令。</summary>
internal sealed record UpdateManifest(
    [property: JsonPropertyName("version")] string Version,
    [property: JsonPropertyName("package")] string Package,
    [property: JsonPropertyName("size")] long Size,
    [property: JsonPropertyName("sha256")] string Sha256,
    [property: JsonPropertyName("notes")] string Notes);

/// <summary>
/// 匿名 HTTPS 更新客户端。正式地址只有一个发布者常量，构造参数仅用于隔离测试。
/// 不跟随目录之外的重定向，不信任服务器提供的文件名；校验完整下载后才交给安装助手。
/// </summary>
internal sealed class UpdateClient : IDisposable
{
    // 发布者固定的专用公开只读 HTTPS 目录；上传凭据仅保存在发布端，不进入客户端。
    internal const string PublisherBaseUrl = "https://nasdiag.linyue.vip/nasdiag/";
    internal static string CurrentVersion => typeof(UpdateClient).Assembly.GetName().Version is { } v ? $"{v.Major}.{v.Minor}.{v.Build}" : "1.0.0";
    private readonly Uri? _source;
    private readonly HttpClient _http;
    private readonly Version _current;
    private readonly SemaphoreSlim _gate = new(1, 1);
    public UpdateManifest? Available { get; private set; }
    public string Status { get; private set; }
    public bool Busy { get; private set; }
    public double Progress { get; private set; }
    public event Action? Changed;

    public UpdateClient(string source = PublisherBaseUrl, string? current = null, HttpMessageHandler? handler = null)
    {
        if (source.Length > 0)
        {
            _source = new Uri(source, UriKind.Absolute);
            if (_source.Scheme != "https" || _source.UserInfo.Length > 0 || _source.Query.Length > 0 || _source.Fragment.Length > 0 || !_source.AbsolutePath.EndsWith('/'))
                throw new IOException("更新地址必须是没有凭据的公开 HTTPS 目录，并以斜杠结尾。");
        }
        _current = ParseVersion(current ?? CurrentVersion);
        _http = new HttpClient(handler ?? new HttpClientHandler { AllowAutoRedirect = false }) { Timeout = Timeout.InfiniteTimeSpan };
        _http.DefaultRequestHeaders.UserAgent.ParseAdd("UGREEN-NasDiag/" + CurrentVersion);
        Status = _source == null ? "发布者尚未配置更新服务" : "尚未检查更新";
    }

    internal static Version ParseVersion(string value)
    {
        if (!Version.TryParse(value, out var version) || version.Build < 0 || version.Revision >= 0 || value != $"{version.Major}.{version.Minor}.{version.Build}")
            throw new IOException("更新版本格式无效，需要 X.Y.Z 正式版本。");
        return version;
    }
    private void Notify(string status) { Status = status; Changed?.Invoke(); }
    internal Uri PackageUri(UpdateManifest manifest)
    {
        if (_source == null) throw new IOException("发布者尚未配置更新服务。");
        _ = ParseVersion(manifest.Version);
        if (manifest.Size <= 0 || manifest.Sha256 == null || manifest.Sha256.Length != 64 || !manifest.Sha256.All(Uri.IsHexDigit) || manifest.Notes == null)
            throw new IOException("更新清单缺少有效的安装包大小、校验值或更新说明。");
        var path = manifest.Package;
        if (string.IsNullOrWhiteSpace(path) || path.StartsWith('/') || path.Split('/').Any(p => p is ".." or "." or "") ||
            path.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not ('/' or '-' or '_' or '.')) ||
            Path.GetFileName(path) != $"UGREEN-NasDiag-{manifest.Version}-Setup.exe")
            throw new IOException("更新安装包路径无效，必须位于发布者更新目录内。");
        var uri = new Uri(_source, path);
        RequireSource(uri);
        return uri;
    }
    private void RequireSource(Uri uri)
    {
        if (_source == null || uri.Scheme != "https" || uri.UserInfo.Length > 0 || uri.Query.Length > 0 || uri.Fragment.Length > 0 || !_source.IsBaseOf(uri))
            throw new IOException("更新服务尝试访问更新目录之外的地址，已停止下载。");
    }
    private async Task<HttpResponseMessage> ReadAsync(Uri uri, CancellationToken cancellation)
    {
        for (var redirects = 0; redirects < 5; redirects++)
        {
            RequireSource(uri);
            var response = await _http.GetAsync(uri, HttpCompletionOption.ResponseHeadersRead, cancellation);
            if ((int)response.StatusCode is >= 300 and < 400)
            {
                var next = response.Headers.Location;
                response.Dispose();
                if (next == null) throw new IOException("更新服务返回无效的重定向。");
                uri = next.IsAbsoluteUri ? next : new Uri(uri, next);
                continue;
            }
            if (response.StatusCode != HttpStatusCode.OK)
            {
                var code = (int)response.StatusCode;
                response.Dispose();
                throw new IOException($"更新服务返回 HTTP {code}，请检查公开只读目录是否可访问。");
            }
            return response;
        }
        throw new IOException("更新服务重定向次数过多。");
    }
    public async Task CheckAsync(CancellationToken cancellation = default)
    {
        if (!await _gate.WaitAsync(0, cancellation)) return;
        Busy = true;
        try
        {
            Available = null;
            if (_source == null) { Notify("发布者尚未配置更新服务"); return; }
            Notify("正在检查更新…");
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellation);
            timeout.CancelAfter(TimeSpan.FromSeconds(15));
            using var response = await ReadAsync(new Uri(_source, "latest.json"), timeout.Token);
            if (response.Content.Headers.ContentLength > 256 * 1024) throw new IOException("更新清单过大，请检查服务地址。");
            await using var stream = await response.Content.ReadAsStreamAsync(timeout.Token);
            using var buffer = new MemoryStream();
            var bytes = new byte[8192];
            int read;
            while ((read = await stream.ReadAsync(bytes, timeout.Token)) > 0)
            {
                if (buffer.Length + read > 256 * 1024) throw new IOException("更新清单过大，请检查服务地址。");
                buffer.Write(bytes, 0, read);
            }
            var manifest = JsonSerializer.Deserialize<UpdateManifest>(buffer.ToArray()) ?? throw new IOException("更新清单为空。");
            _ = PackageUri(manifest);
            if (ParseVersion(manifest.Version) > _current)
            {
                Available = manifest;
                Notify($"发现新版本 {manifest.Version} · {manifest.Size / 1048576d:F1} MiB");
            }
            else Notify("当前已是最新版本");
        }
        catch (Exception ex)
        {
            Notify(ex is OperationCanceledException ? "检查更新已取消或超时" : $"检查更新失败：{ex.Message}");
            throw new IOException(Status, ex);
        }
        finally { Busy = false; _gate.Release(); Changed?.Invoke(); }
    }

    public async Task<string> DownloadAsync(string directory, CancellationToken cancellation)
    {
        if (!await _gate.WaitAsync(0, cancellation)) throw new IOException("更新操作正在进行。");
        var temporary = "";
        Busy = true; Progress = 0;
        try
        {
            var manifest = Available ?? throw new IOException("请先检查可用的新版本。");
            Directory.CreateDirectory(directory);
            var target = Path.Combine(directory, $"UGREEN-NasDiag-{manifest.Version}-Setup.exe");
            temporary = target + ".part";
            Notify("正在下载安装包…");
            using var response = await ReadAsync(PackageUri(manifest), cancellation);
            if (response.Content.Headers.ContentLength is { } size && size != manifest.Size) throw new IOException("安装包长度与更新清单不一致。");
            using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
            await using (var input = await response.Content.ReadAsStreamAsync(cancellation))
            await using (var output = new FileStream(temporary, FileMode.Create, FileAccess.Write, FileShare.None, 65536, true))
            {
                var bytes = new byte[65536]; long total = 0; int count;
                while ((count = await input.ReadAsync(bytes, cancellation)) > 0)
                {
                    total += count;
                    if (total > manifest.Size) throw new IOException("安装包长度超出更新清单。");
                    hash.AppendData(bytes, 0, count);
                    await output.WriteAsync(bytes.AsMemory(0, count), cancellation);
                    var previousProgress = (int)Progress;
                    Progress = 100d * total / manifest.Size;
                    if ((int)Progress != previousProgress) Changed?.Invoke();
                }
                if (total != manifest.Size || !Convert.ToHexString(hash.GetHashAndReset()).Equals(manifest.Sha256, StringComparison.OrdinalIgnoreCase))
                    throw new IOException("安装包下载不完整或校验失败，请重试。");
            }
            VerifyInstaller(temporary, manifest.Version);
            cancellation.ThrowIfCancellationRequested();
            File.Move(temporary, target, true);
            temporary = "";
            Notify("安装包下载并校验完成");
            return target;
        }
        catch (Exception ex)
        {
            Notify(ex is OperationCanceledException ? "更新已取消" : $"下载安装包失败：{ex.Message}");
            throw;
        }
        finally
        {
            try
            {
                if (temporary.Length > 0 && File.Exists(temporary)) File.Delete(temporary);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            { Notify(Status + "；临时文件暂无法删除：" + ex.Message); }
            finally { Busy = false; _gate.Release(); Changed?.Invoke(); }
        }
    }
    internal static void VerifyInstaller(string path, string expected)
    {
        var info = FileVersionInfo.GetVersionInfo(path);
        var version = ParseVersion(expected);
        if (info.FileMajorPart != version.Major || info.FileMinorPart != version.Minor || info.FileBuildPart != version.Build ||
            info.FileDescription?.Trim() != "NAS诊断助手安装包")
            throw new IOException("下载文件不是对应版本的 NAS诊断助手安装包。");
    }
    public void Dispose() { _http.Dispose(); _gate.Dispose(); }
}
