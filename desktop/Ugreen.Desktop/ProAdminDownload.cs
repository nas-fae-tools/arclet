namespace Ugreen.Desktop;

internal sealed record ProAdminProgress(long Received, long? Total);

/// <summary>
/// 下载直接使用现有监控目录，与手动放入文件的流程一致。写入期间只使用 .part 文件，
/// 取消返回前关闭所有流；完整下载后原子改名，再通过既有去重规则入队，不覆盖已有源包。
/// </summary>
internal sealed class ProAdminDownload : IDisposable
{
    private readonly HttpClient _http;
    public ProAdminDownload(HttpMessageHandler? handler = null) => _http = new(handler ?? new HttpClientHandler { AllowAutoRedirect = false, UseCookies = false })
        { Timeout = Timeout.InfiniteTimeSpan };

    internal static Uri ValidateUrl(string value)
    {
        if (!Uri.TryCreate(value, UriKind.Absolute, out var uri) || uri.Scheme != Uri.UriSchemeHttps || uri.UserInfo.Length > 0)
            throw new IOException("平台未返回有效的 HTTPS 下载地址，请刷新日志列表后重试。");
        return uri;
    }

    internal static string RequireDirectory(string selected, IEnumerable<string> monitorRoots, bool checkWrite = false)
    {
        try
        {
            if (selected.Length == 0) throw new IOException("请先在设置 → 日志平台选择默认下载位置。");
            if (!Path.IsPathFullyQualified(selected)) throw new IOException("下载目录无效，请在设置 → 日志平台重新选择。");
            var root = Path.TrimEndingDirectorySeparator(Path.GetFullPath(selected));
            if (!monitorRoots.Any(path => string.Equals(Path.TrimEndingDirectorySeparator(Path.GetFullPath(path)), root, StringComparison.OrdinalIgnoreCase)))
                throw new IOException("下载目录已从监控清单移除，请在设置 → 日志平台重新选择。");
            if (!Directory.Exists(root)) throw new IOException("下载目录不可用，请检查磁盘连接、路径和目录权限，或在设置 → 日志平台重新选择。");
            RejectLinks(root);
            if (checkWrite)
            {
                // 交接前核对真实写入权限，避免隐藏窗口后才发现无法落盘；探测文件不参与监控。
                try
                {
                    using var probe = new FileStream(Path.Combine(root, $".{Guid.NewGuid():N}.part"), FileMode.CreateNew,
                        FileAccess.Write, FileShare.None, 1, FileOptions.DeleteOnClose);
                }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
                { throw new IOException("下载目录无法写入，请检查目录权限和磁盘状态，或在设置 → 日志平台重新选择。", ex); }
            }
            return root;
        }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException or UnauthorizedAccessException)
        { throw new IOException("下载目录无法访问，请检查路径和目录权限，或在设置 → 日志平台重新选择。", ex); }
    }

    public async Task<string> DownloadAsync(Uri url, ProAdminLog log, string monitorRoot, IProgress<ProAdminProgress>? progress, CancellationToken cancellation)
    {
        ValidateUrl(url.AbsoluteUri);
        var root = Path.GetFullPath(monitorRoot);
        if (!Directory.Exists(root)) throw new IOException("监控目录不存在，请在设置中检查目录。");
        RejectLinks(root);
        var filename = SafeName(log.Name);
        var partial = Path.Combine(root, $".{Guid.NewGuid():N}.part");
        var published = false;
        var created = false;
        try
        {
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellation);
            timeout.CancelAfter(TimeSpan.FromMinutes(30));
            var token = timeout.Token;
            using var response = await OpenAsync(url, token);
            var contentType = response.Content.Headers.ContentType?.MediaType ?? "";
            if (contentType.Contains("json", StringComparison.OrdinalIgnoreCase) || contentType.Contains("html", StringComparison.OrdinalIgnoreCase))
                throw new IOException("下载地址返回了登录页面或错误信息，请重新登录并重试。");
            var total = response.Content.Headers.ContentLength;
            long received = 0;
            await using (var input = await response.Content.ReadAsStreamAsync(token))
            await using (var output = new FileStream(partial, FileMode.CreateNew, FileAccess.Write, FileShare.None, 81920, true))
            {
                created = true;
                var buffer = new byte[81920];
                var first = true;
                var lastProgress = Environment.TickCount64;
                int count;
                // 错误响应可能按单字节分段到达，先收齐短前缀再识别，避免把登录页发布成正式日志。
                while ((count = first ? await input.ReadAtLeastAsync(buffer.AsMemory(0, 256), 256, false, token) : await input.ReadAsync(buffer, token)) > 0)
                {
                    if (first)
                    {
                        first = false;
                        var prefix = System.Text.Encoding.UTF8.GetString(buffer, 0, Math.Min(count, 256)).TrimStart('\uFEFF', ' ', '\r', '\n', '\t');
                        if (prefix.StartsWith('<') || prefix.StartsWith('{')) throw new IOException("下载内容是网页或错误信息，请重新获取下载地址。");
                    }
                    await output.WriteAsync(buffer.AsMemory(0, count), token);
                    received += count;
                    if (Environment.TickCount64 - lastProgress >= 150)
                    { progress?.Report(new(received, total)); lastProgress = Environment.TickCount64; }
                }
                if (received == 0 || total.HasValue && total != received) throw new IOException("日志下载不完整，请重试下载。");
                await output.FlushAsync(token);
            }
            cancellation.ThrowIfCancellationRequested();
            RejectLinks(root);
            var final = Publish(partial, root, filename);
            published = true;
            progress?.Report(new(received, total));
            return final;
        }
        catch (OperationCanceledException) when (!cancellation.IsCancellationRequested) { throw new IOException("下载超过 30 分钟，请检查网络后重试。"); }
        catch (HttpRequestException) { throw new IOException("下载连接中断，请检查网络并重试；已完成的文件保留。"); }
        finally
        {
            // 只删除此次 CreateNew 创建的文件，不遍历目录，更不递归删除用户源数据。
            if (created && !published && File.Exists(partial)) File.Delete(partial);
        }
    }

    private static string Publish(string partial, string root, string name)
    {
        var extension = name.EndsWith(".tar.gz", StringComparison.OrdinalIgnoreCase) ? ".tar.gz" : Path.GetExtension(name);
        var stem = name[..^extension.Length];
        for (var index = 0; ; index++)
        {
            var target = Path.Combine(root, index == 0 ? name : $"{stem} ({index}){extension}");
            try { File.Move(partial, target); return target; }
            catch (IOException) when (File.Exists(target) || Directory.Exists(target)) { }
        }
    }

    private async Task<HttpResponseMessage> OpenAsync(Uri url, CancellationToken cancellation)
    {
        for (var redirect = 0; redirect < 6; redirect++)
        {
            using var request = new HttpRequestMessage(HttpMethod.Get, url);
            var response = await _http.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, cancellation);
            if ((int)response.StatusCode is 301 or 302 or 303 or 307 or 308)
            {
                var location = response.Headers.Location;
                response.Dispose();
                url = ValidateUrl(location == null ? "" : new Uri(url, location).AbsoluteUri);
                continue;
            }
            if (response.IsSuccessStatusCode) return response;
            var status = (int)response.StatusCode; response.Dispose();
            throw new IOException($"文件下载失败（HTTP {status}），请重新获取下载地址后重试。");
        }
        throw new IOException("下载地址重定向过多，请刷新日志列表后重试。");
    }

    internal static string SafeName(string name)
    {
        name = Path.GetFileName(name.Replace('\\', '/'));
        name = string.Concat(name.Select(c => Path.GetInvalidFileNameChars().Contains(c) || char.IsControl(c) ? '_' : c)).Trim().TrimEnd('.');
        if (name.Length == 0 || name is "." or "..") throw new IOException("平台文件名无效，请联系维护人员。");
        var stem = name.Split('.')[0];
        if (new[] { "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9" }.Contains(stem, StringComparer.OrdinalIgnoreCase)) name = "_" + name;
        if (name.Length > 200) throw new IOException("平台文件名过长，请联系维护人员。");
        return name;
    }

    internal static void RejectLinks(string path)
    {
        for (var current = new DirectoryInfo(path); current != null; current = current.Parent)
            if ((current.Attributes & FileAttributes.ReparsePoint) != 0) throw new IOException("下载目录包含链接，请选择实际监控目录。");
    }

    public void Dispose() => _http.Dispose();
}
