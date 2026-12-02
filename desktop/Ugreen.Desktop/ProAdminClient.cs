using System.Globalization;
using System.Net;
using System.Net.Http.Headers;
using System.Text.Json;

namespace Ugreen.Desktop;

internal sealed record ProAdminSession(string Token, string Username, string[] Permissions);

internal sealed record ProAdminLog(string Id, string Sn, string FilePath, string LogType, string ClientType, string FileType, string CreatedAt)
{
    public string Name => FilePath.Replace('\\', '/').Split('/').Last();
    // 平台的 clientType 是自由文本而非数值枚举；只识别明确平台名，不能把 PC、TV 猜成移动端。
    public string TypeLabel => LogType.ToLowerInvariant() switch {
        "firmware" => "固件", "player" => "播放器", "client" => FileType.ToUpperInvariant() switch {
            "WINDOW_CLIENT_LOG" => "Windows", "MACOS_CLIENT_LOG" => "macOS", "LINUX_CLIENT_LOG" => "Linux", "ANDROID_CLIENT_LOG" => "安卓", "HARMONY_CLIENT_LOG" => "鸿蒙", "IOS_CLIENT_LOG" => "iOS", _ => PlatformLabel(ClientType)
        }, _ => ""
    };
    internal static string PlatformLabel(string type) => type.Trim().ToLowerInvariant() switch {
        "android" or "安卓" => "安卓", "harmony" or "harmonyos" or "鸿蒙" => "鸿蒙",
        "ios" or "iphone" or "ipad" => "iOS", "windows" or "win" or "win32" or "win64" => "Windows",
        "macos" or "mac" or "osx" => "macOS", "linux" => "Linux", "pc" => "PC", "web" => "Web",
        "apple tv" or "appletv" or "tvos" => "Apple TV", _ => ""
    };
    public int? DecodeType => LogType.Equals("client", StringComparison.OrdinalIgnoreCase) ? TypeLabel switch {
        "安卓" or "鸿蒙" => 0, "iOS" => 1, _ => null
    } : null;
    public bool CanAnalyze => LogType.Equals("firmware", StringComparison.OrdinalIgnoreCase) && IsArchive(Name);
    public bool CanExtract => LogType.Equals("client", StringComparison.OrdinalIgnoreCase) &&
        TypeLabel is ("Windows" or "macOS" or "Linux" or "PC") && Name.EndsWith(".zip", StringComparison.OrdinalIgnoreCase);
    public string Summary => string.Join(" · ", new[] { TypeLabel, CreatedAt }.Where(s => s.Length > 0));
    internal static ProAdminLog? LatestFirmware(IEnumerable<ProAdminLog> logs) => logs.Where(l => l.CanAnalyze)
        .OrderByDescending(l => l.CreatedAt, StringComparer.Ordinal).ThenBy(l => l.Id, StringComparer.Ordinal).FirstOrDefault();
    internal static bool IsArchive(string name) => name.EndsWith(".tgz", StringComparison.OrdinalIgnoreCase) ||
        name.EndsWith(".tar.gz", StringComparison.OrdinalIgnoreCase) ||
        (name.Contains(".tgz", StringComparison.OrdinalIgnoreCase) && name.EndsWith(".temp", StringComparison.OrdinalIgnoreCase));
}

/// <summary>
/// 平台凭据只用于固定 HTTPS 来源，外部文件下载使用另一个无凭据客户端。
/// 每次请求捕获会话；退出/换账号后的迟到响应不能恢复或覆盖当前登录状态。
/// </summary>
internal sealed class ProAdminClient : IDisposable
{
    internal static readonly Uri Origin = new("https://proadmin.ugnas.com/");
    private readonly HttpClient _http;
    private long _generation;
    public ProAdminSession? Session { get; private set; }
    public bool SignedIn => Session != null;

    public ProAdminClient(HttpMessageHandler? handler = null)
    {
        _http = new(handler ?? new HttpClientHandler { AllowAutoRedirect = false, UseCookies = false })
        { BaseAddress = Origin, Timeout = TimeSpan.FromSeconds(30) };
    }

    public async Task SignInAsync(string token, CancellationToken cancellation)
    {
        var generation = ++_generation;
        if (string.IsNullOrWhiteSpace(token) || token.Any(char.IsControl)) throw new IOException("平台登录信息无效，请重新登录。");
        using var json = await GetAsync("prod-api/getInfo", token, cancellation);
        var root = json.RootElement;
        if (!root.TryGetProperty("user", out var user)) throw new IOException("平台未返回有效账号，请重新登录。");
        var username = Text(user, "userName");
        if (username.Length == 0) throw new IOException("平台未返回账号名称，请重新登录。");
        var permissions = root.TryGetProperty("permissions", out var list) && list.ValueKind == JsonValueKind.Array
            ? list.EnumerateArray().Select(p => p.GetString() ?? "").ToArray() : [];
        cancellation.ThrowIfCancellationRequested();
        if (generation != _generation) throw new OperationCanceledException("平台登录已取消。", cancellation);
        Session = new(token, username, permissions);
    }

    public void SignOut() { _generation++; Session = null; }

    public async Task<IReadOnlyList<ProAdminLog>> QueryAsync(string sn, DateOnly from, DateOnly to, string type, CancellationToken cancellation)
    {
        sn = sn.Trim();
        if (sn.Length == 0) throw new IOException("请输入完整设备序列号。");
        if (to < from || to.DayNumber - from.DayNumber > 6) throw new IOException("请选择连续 1 至 7 天的上传日期。");
        var session = Session ?? throw new IOException("请先登录管理平台。");
        var results = new Dictionary<string, ProAdminLog>(StringComparer.Ordinal);
        for (var page = 1; ; page++)
        {
            var args = new Dictionary<string, string> {
                ["sn"] = sn, ["pageNum"] = page.ToString(CultureInfo.InvariantCulture), ["pageSize"] = "30",
                ["params[createBeginTime]"] = from.ToString("yyyy':'MM':'dd", CultureInfo.InvariantCulture) + " 00:00:00",
                ["params[createEndTime]"] = to.ToString("yyyy':'MM':'dd", CultureInfo.InvariantCulture) + " 23:59:59"
            };
            if (type.Length > 0) args["logType"] = type;
            var query = string.Join("&", args.Select(p => Uri.EscapeDataString(p.Key) + "=" + Uri.EscapeDataString(p.Value)));
            using var json = await RequestAsync("prod-api/oss/log/list?" + query, session, cancellation);
            var data = json.RootElement.GetProperty("data");
            if (!data.TryGetProperty("data", out var rows) || rows.ValueKind != JsonValueKind.Array)
                throw new IOException("平台日志列表格式已变化，请联系维护人员适配接口。");
            var added = 0;
            foreach (var row in rows.EnumerateArray())
            {
                var item = new ProAdminLog(Text(row, "id"), Text(row, "sn"), Text(row, "filePath"), Text(row, "logType"),
                    Text(row, "clientType"), Text(row, "fileType"), Text(row, "createTime"));
                if (item.Id.Length == 0 || item.FilePath.Length == 0) throw new IOException("平台日志记录缺少下载信息，请联系维护人员。");
                if (results.TryAdd(item.Id, item)) added++;
            }
            // pageTotal 的公开页面按总条数使用。以短页结束兼容返回总页数的服务，重复整页直接报错而不循环请求。
            if (rows.GetArrayLength() < 30) break;
            if (added == 0) throw new IOException("平台分页未前进，请缩小日期范围后重试。");
        }
        return results.Values.Where(r => r.Sn.Equals(sn, StringComparison.OrdinalIgnoreCase))
            .OrderByDescending(r => r.CreatedAt, StringComparer.Ordinal).ThenBy(r => r.Id, StringComparer.Ordinal).ToArray();
    }

    public async Task<Uri> DownloadUrlAsync(ProAdminLog log, CancellationToken cancellation)
    {
        var session = Session ?? throw new IOException("平台登录已失效，请重新登录。");
        if (!session.Permissions.Contains("oss:log:url") && !session.Permissions.Contains("*:*:*"))
            throw new IOException("当前平台账号没有日志下载权限（oss:log:url），请联系平台管理员授权。");
        using var json = await RequestAsync("prod-api/oss/log/url?id=" + Uri.EscapeDataString(log.Id) + "&filePath=" + Uri.EscapeDataString(log.FilePath), session, cancellation);
        return ProAdminDownload.ValidateUrl(Text(json.RootElement, "data"));
    }

    private async Task<JsonDocument> RequestAsync(string path, ProAdminSession session, CancellationToken cancellation)
    {
        try
        {
            var result = await GetAsync(path, session.Token, cancellation);
            if (!ReferenceEquals(Session, session)) { result.Dispose(); throw new OperationCanceledException("平台账号已变更。", cancellation); }
            return result;
        }
        catch (ProAdminAuthenticationException) { if (ReferenceEquals(Session, session)) Session = null; throw; }
    }

    private async Task<JsonDocument> GetAsync(string path, string token, CancellationToken cancellation)
    {
        using var request = new HttpRequestMessage(HttpMethod.Get, path);
        request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
        HttpResponseMessage response;
        try { response = await _http.SendAsync(request, cancellation); }
        catch (OperationCanceledException) when (!cancellation.IsCancellationRequested) { throw new IOException("连接管理平台超时，请检查网络后重试。"); }
        catch (HttpRequestException) { throw new IOException("无法连接管理平台，请检查网络后重试。"); }
        using (response)
        {
            if (response.StatusCode == HttpStatusCode.Unauthorized) throw new ProAdminAuthenticationException();
            if (response.StatusCode == HttpStatusCode.Forbidden) throw new IOException("当前平台账号没有操作权限（HTTP 403），请联系平台管理员。");
            if (!response.IsSuccessStatusCode) throw new IOException($"平台请求失败（HTTP {(int)response.StatusCode}），请稍后重试。");
            JsonDocument json;
            try { json = JsonDocument.Parse(await response.Content.ReadAsStringAsync(cancellation)); }
            catch (JsonException) { throw new IOException("平台返回内容不是有效接口数据，请重新登录或稍后重试。"); }
            var code = Text(json.RootElement, "code");
            if (code == "401") { json.Dispose(); throw new ProAdminAuthenticationException(); }
            if (code != "200") { json.Dispose(); throw new IOException($"平台请求失败（业务码 {code}），请核对账号权限或稍后重试。"); }
            return json;
        }
    }

    internal static string Text(JsonElement value, string name) => value.TryGetProperty(name, out var property) && property.ValueKind != JsonValueKind.Null ? property.ToString() : "";
    public void Dispose() { SignOut(); _http.Dispose(); }
}

internal sealed class ProAdminAuthenticationException() : IOException("平台登录已失效，请重新登录后重试。");
