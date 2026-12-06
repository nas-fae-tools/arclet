using System.IO.Compression;
using System.Net;
using System.Net.Http.Headers;
using System.Text.Json;

namespace Ugreen.Desktop;

internal sealed record MobileDecodeProgress(CloudTransferStage Stage, long Received = 0, long? Total = null);
internal sealed class MobileDecodeExpiredException() : IOException("服务端解密结果已过期，需要重新上传原包。");
internal sealed class MobileDecodeAccessException(string message) : IOException(message);

/// <summary>
/// 解密只使用内嵌网页本次登录的会话，与云端平台凭据隔离。只请求固定来源，不跟随重定向。
/// 结果先完整落地再解压；原包始终保留，取消必须等待流和解压工作结束。
/// </summary>
internal sealed class MobileLogDecoder : IDisposable
{
    internal static readonly Uri Origin = new("http://192.168.74.30:8900/");
    internal static readonly Uri Page = new(Origin, "decode/index.html");
    private const long MaxResultBytes = 4L * 1024 * 1024 * 1024;
    private const long MaxExtractedBytes = 8L * 1024 * 1024 * 1024;
    private readonly HttpClient _http;
    private readonly CookieContainer _cookies = new();
    private string? _authorizedSession;
    public MobileLogDecoder(HttpMessageHandler? handler = null)
    {
        _http = new(handler ?? new HttpClientHandler { AllowAutoRedirect = false, CookieContainer = _cookies }) {
            BaseAddress = Origin, Timeout = TimeSpan.FromMinutes(30)
        };
        _http.DefaultRequestHeaders.Referrer = Page;
    }

    internal bool HasAuthorizedSession => _authorizedSession != null;

    internal void SetAuthorizedSession(string? token)
    {
        _authorizedSession = token;
        if (token == null)
            foreach (Cookie cookie in _cookies.GetAllCookies()) cookie.Expired = true;
    }

    public async Task<string> UploadAsync(string source, ProAdminLog log, IProgress<MobileDecodeProgress> progress, CancellationToken cancellation)
    {
        if (log.DecodeType is not { } type) throw new IOException("未确认移动端日志类型，无法自动解密。");
        var extension = Path.GetExtension(source);
        if (!extension.Equals(".zip", StringComparison.OrdinalIgnoreCase) && !(type == 0 && extension.Equals(".xlog", StringComparison.OrdinalIgnoreCase)))
            throw new IOException(type == 0 ? "安卓／鸿蒙解密支持 ZIP、XLOG，请检查日志格式。" : "iOS 解密支持 ZIP，请检查日志格式。");
        ProAdminDownload.RejectLinks(source);
        string? prepared = null;
        try
        {
            if (type == 1) prepared = await IosLogArchive.PrepareAsync(source, cancellation);
            await using var input = new FileStream(prepared ?? source, FileMode.Open, FileAccess.Read, FileShare.Read, 81920, true);
            if (input.Length == 0) throw new IOException("原始日志为空，请重新下载。");
            using var form = new MultipartFormDataContent();
            form.Add(new StringContent(type.ToString(System.Globalization.CultureInfo.InvariantCulture)), "type");
            var content = new UploadContent(input, progress);
            content.Headers.ContentType = new MediaTypeHeaderValue(type == 1 || extension.Equals(".zip", StringComparison.OrdinalIgnoreCase) ? "application/x-zip-compressed" : "application/octet-stream");
            form.Add(content, "file", ProAdminDownload.SafeName(log.Name));
            using var request = new HttpRequestMessage(HttpMethod.Post, "api/decodeFile") { Content = form };
            var token = _authorizedSession;
            var hasSession = !string.IsNullOrEmpty(token);
            if (hasSession) request.Headers.Add("token", token);
            request.Headers.Add("Origin", Origin.GetLeftPart(UriPartial.Authority));
            using var response = await _http.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, cancellation);
            CheckHttp(response, "上传", hasSession);
            using var json = await ReadJsonAsync(response.Content, cancellation);
            CheckBusiness(json.RootElement, hasSession);
            if (!json.RootElement.TryGetProperty("data", out var data)) throw new IOException("解密服务未返回结果编号，请重试解密。");
            if (data.ValueKind == JsonValueKind.Object)
            {
                if (!data.TryGetProperty("id", out var id) && !data.TryGetProperty("fileId", out id))
                    throw new IOException("解密服务结果编号格式已变化，请联系维护人员。");
                data = id;
            }
            var result = data.ValueKind is JsonValueKind.String or JsonValueKind.Number ? data.ToString().Trim() : "";
            if (result.Length == 0 || result.Length > 200 || result.Any(char.IsControl)) throw new IOException("解密服务返回了无效结果编号。");
            return result;
        }
        catch (InvalidDataException) { throw new IOException("原始 iOS ZIP 损坏或格式不支持，请重新下载日志。"); }
        finally { if (prepared != null && File.Exists(prepared)) File.Delete(prepared); }
    }

    public async Task<string> DownloadAsync(string id, string root, string sourceName, IProgress<MobileDecodeProgress> progress, CancellationToken cancellation)
    {
        ProAdminDownload.RejectLinks(root);
        // 网页下载将 token 放在查询参数；不能只修复上传头，否则仍收不到解密包。
        var token = _authorizedSession;
        var hasSession = !string.IsNullOrEmpty(token);
        using var request = new HttpRequestMessage(HttpMethod.Get, "api/downloadFileById?id=" + Uri.EscapeDataString(id) +
            (hasSession ? "&token=" + Uri.EscapeDataString(token!) : ""));
        using var response = await _http.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, cancellation);
        if (response.StatusCode is HttpStatusCode.NotFound or HttpStatusCode.Gone) throw new MobileDecodeExpiredException();
        CheckHttp(response, "获取结果", hasSession);
        var media = response.Content.Headers.ContentType?.MediaType ?? "";
        if (media.Contains("json", StringComparison.OrdinalIgnoreCase))
        {
            using var json = await ReadJsonAsync(response.Content, cancellation);
            CheckBusiness(json.RootElement, hasSession, resultDownload: true);
            throw new IOException("解密服务没有返回结果文件，请重试获取结果。");
        }
        var total = response.Content.Headers.ContentLength;
        if (total is > MaxResultBytes) throw new IOException("解密结果超过 4 GB，停止接收，请通过解密网页处理。");
        var partial = Path.Combine(root, $".ugreen-decode-{Guid.NewGuid():N}.part");
        var created = false;
        try
        {
            await using var input = await response.Content.ReadAsStreamAsync(cancellation);
            await using (var output = new FileStream(partial, FileMode.CreateNew, FileAccess.Write, FileShare.None, 81920, true))
            {
                created = true;
                var buffer = new byte[81920];
                long received = 0; var lastProgress = Environment.TickCount64;
                int count;
                while ((count = await input.ReadAsync(buffer, cancellation)) > 0)
                {
                    received += count;
                    if (received > MaxResultBytes) throw new IOException("解密结果超过 4 GB，停止接收。");
                    await output.WriteAsync(buffer.AsMemory(0, count), cancellation);
                    if (Environment.TickCount64 - lastProgress >= 150)
                    { progress.Report(new(CloudTransferStage.FetchingResult, received, total)); lastProgress = Environment.TickCount64; }
                }
                if (received == 0 || total.HasValue && received != total) throw new IOException("解密结果下载不完整，请重试获取结果。");
                await output.FlushAsync(cancellation);
            }
            cancellation.ThrowIfCancellationRequested();
            // 不依赖 Content-Type：登录页、JSON 错误及截断文件均不能发布为 ZIP 结果。
            await Task.Run(() => ValidateZip(partial, cancellation), cancellation);
            ProAdminDownload.RejectLinks(root);
            var name = ProAdminDownload.SafeName(Path.GetFileNameWithoutExtension(sourceName) + "-decoded.zip");
            return PublishFile(partial, root, name);
        }
        finally { if (created && File.Exists(partial)) File.Delete(partial); }
    }

    public Task<string> ExtractAsync(string archive, string root, CancellationToken cancellation, string? iosSource = null) => Task.Run(() => {
        ProAdminDownload.RejectLinks(root); ProAdminDownload.RejectLinks(archive);
        var staging = Path.Combine(Path.GetFullPath(root), $".ugreen-decode-{Guid.NewGuid():N}.part");
        Directory.CreateDirectory(staging);
        try
        {
            using var zip = ZipFile.OpenRead(archive);
            ValidateEntries(zip, cancellation);
            if (iosSource != null) ProAdminDownload.RejectLinks(iosSource);
            using var original = iosSource == null ? null : ZipFile.OpenRead(iosSource);
            var entries = original == null ? zip.Entries.Select(e => (Entry: e, Name: e.FullName)).ToList()
                : IosLogArchive.ResultEntries(zip, original, cancellation);
            if (entries.Count > 100000 || entries.Sum(e => e.Entry.Length) > MaxExtractedBytes) throw new IOException("解密结果展开大小异常，已停止解压。");
            long actual = 0;
            foreach (var (entry, entryName) in entries)
            {
                cancellation.ThrowIfCancellationRequested();
                var target = Path.GetFullPath(Path.Combine(staging, entryName.Replace('/', Path.DirectorySeparatorChar)));
                if (!target.StartsWith(staging + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
                    throw new IOException("解密结果包含越界路径，已停止解压。");
                if (entryName.EndsWith('/')) { Directory.CreateDirectory(target); continue; }
                Directory.CreateDirectory(Path.GetDirectoryName(target)!);
                using var input = entry.Open();
                using var output = new FileStream(target, FileMode.CreateNew, FileAccess.Write, FileShare.None);
                var buffer = new byte[81920]; long written = 0; int count;
                while ((count = input.Read(buffer)) > 0)
                {
                    cancellation.ThrowIfCancellationRequested();
                    actual += count; written += count;
                    if (actual > MaxExtractedBytes || written > entry.Length) throw new IOException("解密结果展开大小异常，已停止解压。");
                    output.Write(buffer, 0, count);
                }
                if (written != entry.Length) throw new IOException("解密结果中的文件不完整，请重新获取结果。");
            }
            cancellation.ThrowIfCancellationRequested();
            ProAdminDownload.RejectLinks(root);
            var name = Path.GetFileNameWithoutExtension(archive);
            for (var index = 0; ; index++)
            {
                var final = Path.Combine(root, index == 0 ? name : $"{name} ({index})");
                try { MoveResultDirectory(staging, final, cancellation); return final; }
                catch (IOException) when (Directory.Exists(final) || File.Exists(final)) { }
            }
        }
        catch (InvalidDataException) { throw new IOException("解密结果 ZIP 损坏或格式不支持，请重新获取结果。"); }
        finally { RemoveStaging(staging, Path.GetFullPath(root)); }
    }, cancellation);

    private static void MoveResultDirectory(string source, string target, CancellationToken cancellation)
    {
        // 大批量文件刚关闭时，Windows 实时扫描可能短暂占用目录；仅对锁定/拒绝访问做有限重试。
        // 不更改权限、不覆盖目标，取消仍等待当前本地工作结束。
        for (var retry = 0; ; retry++)
        {
            cancellation.ThrowIfCancellationRequested();
            try { Directory.Move(source, target); return; }
            catch (Exception error) when ((error is IOException or UnauthorizedAccessException) &&
                ((error.HResult & 0xffff) is 5 or 32 or 33) && !File.Exists(target) && !Directory.Exists(target))
            {
                if (retry >= 7) throw new IOException("解密结果目录被占用或无写入权限，请稍后重试解压；完整结果包已保留。", error);
                if (cancellation.WaitHandle.WaitOne(75)) cancellation.ThrowIfCancellationRequested();
            }
        }
    }

    private static void ValidateZip(string path, CancellationToken cancellation)
    {
        try { using var zip = ZipFile.OpenRead(path); ValidateEntries(zip, cancellation); }
        catch (InvalidDataException) { throw new IOException("解密服务未返回有效 ZIP，可能是错误页面或结果已损坏，请重试。"); }
    }
    internal static void ValidateEntries(ZipArchive zip, CancellationToken cancellation, bool iosOriginal = false)
    {
        if (zip.Entries.Count == 0 || zip.Entries.Count > 100000) throw new IOException("解密结果文件数量异常，已停止解压。");
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase); long total = 0;
        foreach (var entry in zip.Entries)
        {
            cancellation.ThrowIfCancellationRequested();
            var name = entry.FullName; var parts = name.TrimEnd('/').Split('/');
            var portable = iosOriginal ? IosLogArchive.PortableName(name.TrimEnd('/')) : name.TrimEnd('/');
            if (Path.IsPathRooted(name) || name.Contains('\\') ||
                parts[0].Length >= 2 && char.IsAsciiLetter(parts[0][0]) && parts[0][1] == ':' ||
                parts.Any(p => p.Length == 0 || p is "." or ".." || p.EndsWith('.') || p.EndsWith(' ') ||
                    (iosOriginal ? p.Replace(':', '_') : p) != ProAdminDownload.SafeName(p)) || !seen.Add(portable) ||
                ((entry.ExternalAttributes >> 16) & 0xf000) == 0xa000 || (entry.ExternalAttributes & 0x400) != 0)
                throw new IOException("解密结果包含不安全或重复的路径，已停止解压。");
            total += entry.Length;
            if (total > MaxExtractedBytes || entry.Length > 64L * 1024 * 1024 && entry.Length / Math.Max(1, entry.CompressedLength) > 1000)
                throw new IOException("解密结果展开大小异常，已停止解压。");
        }
        if (!zip.Entries.Any(e => !e.FullName.EndsWith('/'))) throw new IOException("解密结果没有日志文件。");
    }
    private static string PublishFile(string partial, string root, string name)
    {
        for (var index = 0; ; index++)
        {
            var path = Path.Combine(root, index == 0 ? name : $"{Path.GetFileNameWithoutExtension(name)} ({index}).zip");
            try { File.Move(partial, path); return path; }
            catch (IOException) when (File.Exists(path) || Directory.Exists(path)) { }
        }
    }
    private static void RemoveStaging(string path, string root)
    {
        // 仅遍历本次在已验证根下创建的临时目录，不穿透外部放入的链接。
        if (Path.GetDirectoryName(Path.GetFullPath(path)) != root || !Path.GetFileName(path).StartsWith(".ugreen-decode-", StringComparison.Ordinal)) return;
        try
        {
            if (!Directory.Exists(path) || (File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0) return;
            foreach (var child in Directory.EnumerateFileSystemEntries(path))
            {
                var attributes = File.GetAttributes(child);
                if ((attributes & FileAttributes.ReparsePoint) != 0) continue;
                if ((attributes & FileAttributes.Directory) != 0) RemoveOwnedDirectory(child);
                else File.Delete(child);
            }
            if (!Directory.EnumerateFileSystemEntries(path).Any()) Directory.Delete(path);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException) { }
    }
    private static void RemoveOwnedDirectory(string path)
    {
        foreach (var child in Directory.EnumerateFileSystemEntries(path))
        {
            var attributes = File.GetAttributes(child);
            if ((attributes & FileAttributes.ReparsePoint) != 0) continue;
            if ((attributes & FileAttributes.Directory) != 0) RemoveOwnedDirectory(child); else File.Delete(child);
        }
        if (!Directory.EnumerateFileSystemEntries(path).Any()) Directory.Delete(path);
    }
    private static async Task<JsonDocument> ReadJsonAsync(HttpContent content, CancellationToken cancellation)
    {
        await content.LoadIntoBufferAsync(65536, cancellation);
        try { return JsonDocument.Parse(await content.ReadAsStringAsync(cancellation)); }
        catch (JsonException) { throw new IOException("解密服务响应格式异常，请稍后重试。"); }
    }
    private static void CheckBusiness(JsonElement root, bool hasSession, bool resultDownload = false)
    {
        var code = ProAdminClient.Text(root, "code");
        if (code == "0") return;
        var action = resultDownload ? "获取结果" : "上传";
        if (code is "1001" or "401" or "403") throw AccessRejected(action, hasSession, $"业务码 {code}");
        var message = ProAdminClient.Text(root, "msg");
        if (resultDownload && (code is "404" or "410" || message.Contains("不存在") || message.Contains("过期") || message.Contains("找不到")))
            throw new MobileDecodeExpiredException();
        var advice = resultDownload ? "请稍后重试获取结果" : "请检查日志格式或稍后重试";
        throw new IOException($"解密服务{action}失败（业务码 {code}）。{advice}，原包已保留。");
    }
    private static MobileDecodeAccessException AccessRejected(string action, bool hasSession, string code)
    {
        var reason = hasSession ? $"解密服务未接受当前会话，无法{action}" : $"解密服务拒绝匿名{action}";
        return new MobileDecodeAccessException($"{reason}（{code}）。请在日志解密中登录后重试。原包已保留。");
    }
    private static void CheckHttp(HttpResponseMessage response, string action, bool hasSession)
    {
        if (response.IsSuccessStatusCode) return;
        var status = (int)response.StatusCode;
        if (response.StatusCode is HttpStatusCode.Unauthorized or HttpStatusCode.Forbidden)
            throw AccessRejected(action, hasSession, $"HTTP {status}");
        if (status is >= 300 and < 400)
            throw new IOException($"解密服务{action}时返回了跳转（HTTP {status}）。请在解密网页确认能完成解密和下载。原包已保留。");
        throw new IOException($"解密服务{action}失败（HTTP {status}）。请检查内网连接后重试，原包已保留。");
    }
    public void Dispose() => _http.Dispose();

    private sealed class UploadContent(FileStream input, IProgress<MobileDecodeProgress> progress) : HttpContent
    {
        protected override bool TryComputeLength(out long length) { length = input.Length; return true; }
        protected override Task SerializeToStreamAsync(Stream stream, TransportContext? context) => SerializeToStreamAsync(stream, context, CancellationToken.None);
        protected override async Task SerializeToStreamAsync(Stream stream, TransportContext? context, CancellationToken cancellation)
        {
            var buffer = new byte[81920]; long received = 0; var last = Environment.TickCount64; int count;
            while ((count = await input.ReadAsync(buffer, cancellation)) > 0)
            {
                await stream.WriteAsync(buffer.AsMemory(0, count), cancellation); received += count;
                if (Environment.TickCount64 - last >= 150)
                { progress.Report(new(CloudTransferStage.Uploading, received, input.Length)); last = Environment.TickCount64; }
            }
            progress.Report(new(CloudTransferStage.Decrypting));
        }
    }
}
