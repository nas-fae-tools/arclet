using System.Diagnostics;
using System.Net;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Ugreen.Desktop;

/// <summary>发布者提供的更新清单只描述当前 Windows 安装包，不承载登录凭据或可执行命令。
/// Sig 保留旧身份，SigV2 使用集中保管的新身份；两者均签署相同内容，局域网源必须验签。
/// 旧客户端忽略 sig_v2，迁移到新身份可使用已验签安装包手工升级。</summary>
internal sealed record UpdateManifest(
    [property: JsonPropertyName("version")] string Version,
    [property: JsonPropertyName("package")] string Package,
    [property: JsonPropertyName("size")] long Size,
    [property: JsonPropertyName("sha256")] string Sha256,
    [property: JsonPropertyName("notes")] string Notes,
    [property: JsonPropertyName("sig")] string? Sig = null,
    [property: JsonPropertyName("sig_v2")] string? SigV2 = null);

/// <summary>一个更新来源。局域网源允许 http，但此时签名是唯一的信任锚，必须提供并通过校验。</summary>
internal sealed record UpdateSource(string BaseUrl, string Label)
{
    internal bool IsHttps { get; } = BaseUrl.StartsWith("https://", StringComparison.OrdinalIgnoreCase);
    /// <summary>非 HTTPS 传输没有发布者身份保证，清单必须带签名。</summary>
    internal bool RequireSignature => !IsHttps;
}

/// <summary>
/// 桌面通过 FromStore 只访问配置的工具商店；原始目录构造器保留供历史发布材料验收。
/// 不跟随目录之外的重定向，不信任服务器提供的文件名；校验完整下载与签名后才交给安装助手。
/// </summary>
internal sealed class UpdateClient : IDisposable
{
    // 清单签名公钥（ECDSA P-256，SubjectPublicKeyInfo，Base64）。私钥只在发布端保存，
    // 用 scripts/sign_manifest.py 签发；换密钥需要发布带新公钥的客户端版本。
    internal const string ManifestPublicKey = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEMEyhL2ngTDXmQ8OX8mteNOHgGb1DmntZMgd155YFhbHPortFXTirpTrjDXnE8dXF741+oJ5+Bbyt0Jz7RoKG/Q==";
    // 2026-10 集中签名身份；旧公钥仍只验证 sig，不能把新签名放入旧字段阻断旧客户端更新。
    internal const string ManifestPublicKeyV2 = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE5br2SGI7l4/NtePFdAzzwopv96VxMuM2o89X7eO+wEB6H++mc7RdcEF9Gnac6sSwFrkfgluT9tJlKsuvYd5Cvw==";
    internal static string CurrentVersion => typeof(UpdateClient).Assembly.GetName().Version is { } v ? $"{v.Major}.{v.Minor}.{v.Build}" : "1.0.0";
    private readonly List<UpdateSource> _sources = [];
    private readonly HttpClient _http;
    private readonly Version _current;
    private readonly string _publicKey;
    private readonly string _publicKeyV2;
    private readonly SemaphoreSlim _gate = new(1, 1);
    private int _availableSource = -1;
    private bool _storeMode;
    // 每个显式来源单独限时，避免失联时一直占用更新操作；测试可缩短以验证超时处理。
    internal TimeSpan SourceCheckTimeout { get; init; } = TimeSpan.FromSeconds(5);
    internal TimeSpan SourceDownloadTimeout { get; init; } = TimeSpan.FromMinutes(5);
    public UpdateManifest? Available { get; private set; }
    /// <summary>发现新版本时实际命中的来源标签，供状态文案使用。</summary>
    public string AvailableSourceLabel { get; private set; } = "";
    public string Status { get; private set; }
    public bool Busy { get; private set; }
    public double Progress { get; private set; }
    public event Action? Changed;

    public UpdateClient(string source = "", string? current = null, HttpMessageHandler? handler = null, string? publicKey = null, string? publicKeyV2 = null)
        : this(string.IsNullOrWhiteSpace(source) ? [] : [new UpdateSource(source.Trim(), "局域网")], current, handler, publicKey, publicKeyV2) { }

    /// <summary>运行中的桌面更新只使用商店；保留原始目录构造器供历史发布材料验收。</summary>
    internal static UpdateClient FromStore(string storeRoot, string? current = null, HttpMessageHandler? handler = null, string? publicKey = null, string? publicKeyV2 = null)
    {
        var source = storeRoot.Trim();
        var root = ValidateSource(source.Length == 0 ? "" : source.TrimEnd('/') + "/");
        var client = new UpdateClient(root == null ? [] : new[] { new UpdateSource(new Uri(root, "api/updates/v1/nasdiag/").AbsoluteUri, "工具商店") }, current, handler, publicKey, publicKeyV2);
        client._storeMode = true;
        if (root == null) client.Status = "尚未配置工具商店";
        return client;
    }

    public UpdateClient(IReadOnlyList<UpdateSource> sources, string? current = null, HttpMessageHandler? handler = null, string? publicKey = null, string? publicKeyV2 = null)
    {
        foreach (var source in sources)
        {
            var uri = ValidateSource(source.BaseUrl);
            if (uri != null && !_sources.Any(existing => existing.BaseUrl == source.BaseUrl)) _sources.Add(source with { BaseUrl = uri.AbsoluteUri });
        }
        _current = ParseVersion(current ?? CurrentVersion);
        _publicKey = publicKey ?? ManifestPublicKey;
        _publicKeyV2 = publicKeyV2 ?? ManifestPublicKeyV2;
        _http = new HttpClient(handler ?? new HttpClientHandler { AllowAutoRedirect = false }) { Timeout = Timeout.InfiniteTimeSpan };
        _http.DefaultRequestHeaders.UserAgent.ParseAdd("UGREEN-NasDiag/" + CurrentVersion);
        Status = _sources.Count == 0 ? "尚未配置更新服务" : "尚未检查更新";
    }

    /// <summary>校验单个来源地址：公开只读目录、无凭据/查询/片段、以斜杠结尾；局域网源允许 http。</summary>
    private static Uri? ValidateSource(string source)
    {
        if (string.IsNullOrWhiteSpace(source)) return null;
        if (!Uri.TryCreate(source, UriKind.Absolute, out var uri)) throw new IOException("更新地址不是有效的绝对地址。");
        if (uri.Scheme is not ("https" or "http") || uri.UserInfo.Length > 0 || uri.Query.Length > 0 || uri.Fragment.Length > 0 || !uri.AbsolutePath.EndsWith('/'))
            throw new IOException("更新地址必须是没有凭据的公开 http/https 目录，并以斜杠结尾。");
        return uri;
    }

    internal static Version ParseVersion(string value)
    {
        if (!Version.TryParse(value, out var version) || version.Build < 0 || version.Revision >= 0 || value != $"{version.Major}.{version.Minor}.{version.Build}")
            throw new IOException("更新版本格式无效，需要 X.Y.Z 正式版本。");
        return version;
    }
    private void Notify(string status) { Status = status; Changed?.Invoke(); }
    internal Uri PackageUri(UpdateManifest manifest, UpdateSource source)
    {
        _ = ParseVersion(manifest.Version);
        if (manifest.Size <= 0 || manifest.Sha256 == null || manifest.Sha256.Length != 64 || !manifest.Sha256.All(Uri.IsHexDigit) || manifest.Notes == null)
            throw new IOException("更新清单缺少有效的安装包大小、校验值或更新说明。");
        var path = manifest.Package;
        if (string.IsNullOrWhiteSpace(path) || path.StartsWith('/') || path.Split('/').Any(p => p is ".." or "." or "") ||
            path.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not ('/' or '-' or '_' or '.')) ||
            Path.GetFileName(path) != $"UGREEN-NasDiag-{manifest.Version}-Setup.exe")
            throw new IOException("更新安装包路径无效，必须位于发布者更新目录内。");
        var uri = new Uri(new Uri(source.BaseUrl), path);
        RequireSource(uri, source);
        return uri;
    }
    private void RequireSource(Uri uri, UpdateSource source)
    {
        var root = new Uri(source.BaseUrl);
        var discovery = _storeMode && uri.AbsolutePath == new Uri(root, "latest").AbsolutePath && uri.Query == "?platform=windows&arch=x64";
        if (uri.Scheme is not ("https" or "http") || uri.UserInfo.Length > 0 || (uri.Query.Length > 0 && !discovery) || uri.Fragment.Length > 0 || !root.IsBaseOf(uri))
            throw new IOException("更新服务尝试访问更新目录之外的地址，已停止下载。");
    }
    private async Task<HttpResponseMessage> ReadAsync(Uri uri, UpdateSource source, CancellationToken cancellation)
    {
        for (var redirects = 0; redirects < 5; redirects++)
        {
            RequireSource(uri, source);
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

    /// <summary>签名覆盖清单的规范化文本（固定字段顺序、\n 连接）；notes 用解析后的字符串，两端一致。</summary>
    internal static byte[] CanonicalPayload(UpdateManifest manifest) =>
        Encoding.UTF8.GetBytes($"{manifest.Version}\n{manifest.Package}\n{manifest.Size}\n{manifest.Sha256}\n{manifest.Notes}");

    /// <summary>校验清单签名：非 HTTPS 来源必须带签名；任何来源只要带了签名就必须通过。
    /// 签名格式为 IEEE P1363（P-256 的 r‖s 各 32 字节），与 .NET 默认校验格式一致。</summary>
    internal void VerifyManifestSignature(UpdateManifest manifest, UpdateSource source)
    {
        var hasLegacy = !string.IsNullOrWhiteSpace(manifest.Sig);
        var hasV2 = !string.IsNullOrWhiteSpace(manifest.SigV2);
        if (!hasLegacy && !hasV2)
        {
            if (_storeMode || source.RequireSignature) throw new IOException($"{source.Label}更新清单必须带发布者签名。");
            return;
        }
        // 每个出现的签名都要通过，不能用一个有效签名掩盖另一个被篡改的身份字段。
        if (hasV2) VerifySignature(manifest, manifest.SigV2!, _publicKeyV2);
        if (hasLegacy) VerifySignature(manifest, manifest.Sig!, _publicKey);
    }

    private static void VerifySignature(UpdateManifest manifest, string encodedSignature, string publicKey)
    {
        byte[] signature, key;
        try
        {
            signature = Convert.FromBase64String(encodedSignature);
            key = Convert.FromBase64String(publicKey);
        }
        catch (FormatException) { throw new IOException("更新清单签名或公钥不是有效的 Base64。"); }
        if (signature.Length != 64) throw new IOException("更新清单签名长度不正确。");
        using var ecdsa = ECDsa.Create();
        try { ecdsa.ImportSubjectPublicKeyInfo(key, out _); }
        catch (CryptographicException) { throw new IOException("内置更新公钥无效。"); }
        if (!ecdsa.VerifyData(CanonicalPayload(manifest), signature, HashAlgorithmName.SHA256))
            throw new IOException("更新清单签名校验失败，已停止使用该来源。");
    }

    private async Task<UpdateManifest> ReadManifestAsync(UpdateSource source, CancellationToken cancellation)
    {
        if (_storeMode) return await ReadStoreManifestAsync(source, cancellation);
        return await ReadOriginalManifestAsync(source, "latest.json", cancellation);
    }

    private async Task<UpdateManifest> ReadStoreManifestAsync(UpdateSource source, CancellationToken cancellation)
    {
        var root = new Uri(source.BaseUrl);
        // 普通 JSON 只提供发现线索；固定版本的原始清单通过内置公钥验证后才可安装。
        using var response = await ReadAsync(new Uri(root, "latest?platform=windows&arch=x64"), source, cancellation);
        var data = await BoundedContentAsync(response, cancellation);
        using var document = JsonDocument.Parse(data);
        var metadata = document.RootElement;
        if (metadata.GetProperty("app_id").GetString() != "nasdiag" || metadata.GetProperty("platform").GetString() != "windows" || metadata.GetProperty("arch").GetString() != "x64" || metadata.GetProperty("verification").GetProperty("type").GetString() != "ecdsa-p256-sha256")
            throw new IOException("工具商店返回的软件、平台或签名协议不匹配。");
        var version = metadata.GetProperty("version").GetString() ?? "";
        _ = ParseVersion(version);
        var files = metadata.GetProperty("verification").GetProperty("files").EnumerateArray().Where(file => file.GetProperty("name").GetString() == "latest.json").ToArray();
        if (files.Length != 1 || new Uri(root, files[0].GetProperty("url").GetString()!) != new Uri(root, $"{version}/latest.json"))
            throw new IOException("工具商店未提供固定版本的原始签名清单。");
        var manifest = await ReadOriginalManifestAsync(source, $"{version}/latest.json", cancellation);
        var installer = metadata.GetProperty("installer");
        if (manifest.Version != version || installer.GetProperty("name").GetString() != Path.GetFileName(manifest.Package) || installer.GetProperty("size").GetInt64() != manifest.Size || !string.Equals(installer.GetProperty("sha256").GetString(), manifest.Sha256, StringComparison.OrdinalIgnoreCase) || new Uri(root, installer.GetProperty("url").GetString()!) != PackageUri(manifest, source))
            throw new IOException("工具商店安装包与原始签名清单不一致。");
        return manifest;
    }

    private async Task<UpdateManifest> ReadOriginalManifestAsync(UpdateSource source, string relative, CancellationToken cancellation)
    {
        using var response = await ReadAsync(new Uri(new Uri(source.BaseUrl), relative), source, cancellation);
        var manifest = JsonSerializer.Deserialize<UpdateManifest>(await BoundedContentAsync(response, cancellation)) ?? throw new IOException("更新清单为空。");
        VerifyManifestSignature(manifest, source);
        _ = PackageUri(manifest, source);
        return manifest;
    }

    private static async Task<byte[]> BoundedContentAsync(HttpResponseMessage response, CancellationToken cancellation)
    {
        if (response.Content.Headers.ContentLength > 256 * 1024) throw new IOException("更新清单过大，请检查服务地址。");
        await using var stream = await response.Content.ReadAsStreamAsync(cancellation);
        using var buffer = new MemoryStream();
        var bytes = new byte[8192];
        int read;
        while ((read = await stream.ReadAsync(bytes, cancellation)) > 0)
        {
            if (buffer.Length + read > 256 * 1024) throw new IOException("更新清单过大，请检查服务地址。");
            buffer.Write(bytes, 0, read);
        }
        return buffer.ToArray();
    }

    public async Task CheckAsync(CancellationToken cancellation = default)
    {
        if (!await _gate.WaitAsync(0, cancellation)) return;
        Busy = true;
        try
        {
            Available = null; AvailableSourceLabel = ""; _availableSource = -1;
            if (_sources.Count == 0) { Notify(_storeMode ? "尚未配置工具商店" : "尚未配置更新服务"); return; }
            Notify("正在检查更新…");
            var failures = new List<string>();
            Version? best = null;
            for (var index = 0; index < _sources.Count; index++)
            {
                using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellation);
                timeout.CancelAfter(SourceCheckTimeout);
                try
                {
                    var manifest = await ReadManifestAsync(_sources[index], timeout.Token);
                    var version = ParseVersion(manifest.Version);
                    // 同版本时保留先命中的来源，不隐式添加或切换到其它服务。
                    if (version > _current && (best == null || version > best))
                    {
                        best = version;
                        Available = manifest;
                        _availableSource = index;
                    }
                }
                catch (OperationCanceledException) when (!cancellation.IsCancellationRequested)
                { failures.Add($"{_sources[index].Label}：请求超时，请重试或修改地址"); }
                catch (OperationCanceledException) { throw; }
                catch (Exception ex) { failures.Add($"{_sources[index].Label}：{ex.Message}"); }
            }
            if (Available == null)
            {
                if (failures.Count == _sources.Count) throw new IOException(string.Join("；", failures));
                Notify("当前已是最新版本");
            }
            else
            {
                AvailableSourceLabel = _sources[_availableSource].Label;
                Notify($"发现新版本 {Available.Version} · {Available.Size / 1048576d:F1} MiB（{AvailableSourceLabel}更新源）");
            }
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
            // 命中来源优先，失败再依次尝试其它来源；同一版本必须提供完全相同的安装包。
            var order = Enumerable.Range(0, _sources.Count).OrderBy(index => index == _availableSource ? 0 : 1).ToArray();
            var failures = new List<string>();
            foreach (var index in order)
            {
                var source = _sources[index];
                Directory.CreateDirectory(directory);
                var target = Path.Combine(directory, $"UGREEN-NasDiag-{manifest.Version}-Setup.exe");
                temporary = target + ".part";
                Notify($"正在从{source.Label}更新源下载安装包…");
                using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellation);
                timeout.CancelAfter(SourceDownloadTimeout);
                try
                {
                    // 跨来源下载仍按目标来源的信任策略验签，无签名 HTTPS 清单不能用于明文源。
                    VerifyManifestSignature(manifest, source);
                    Progress = 0;
                    using var response = await ReadAsync(PackageUri(manifest, source), source, timeout.Token);
                    if (response.Content.Headers.ContentLength is { } size && size != manifest.Size) throw new IOException("安装包长度与更新清单不一致。");
                    using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
                    await using (var input = await response.Content.ReadAsStreamAsync(timeout.Token))
                    await using (var output = new FileStream(temporary, FileMode.Create, FileAccess.Write, FileShare.None, 65536, true))
                    {
                        var bytes = new byte[65536]; long total = 0; int count;
                        while ((count = await input.ReadAsync(bytes, timeout.Token)) > 0)
                        {
                            total += count;
                            if (total > manifest.Size) throw new IOException("安装包长度超出更新清单。");
                            hash.AppendData(bytes, 0, count);
                            await output.WriteAsync(bytes.AsMemory(0, count), timeout.Token);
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
                    Notify($"安装包下载并校验完成（{source.Label}更新源）");
                    return target;
                }
                catch (OperationCanceledException) when (!cancellation.IsCancellationRequested)
                {
                    failures.Add($"{source.Label}：下载超时，尝试其它来源");
                    if (File.Exists(temporary)) File.Delete(temporary);
                    temporary = "";
                }
                catch (OperationCanceledException) { throw; }
                catch (Exception ex)
                {
                    failures.Add($"{source.Label}：{ex.Message}");
                    try { if (temporary.Length > 0 && File.Exists(temporary)) File.Delete(temporary); } catch (IOException) { }
                    temporary = "";
                }
            }
            throw new IOException("所有更新源都无法提供安装包：" + string.Join("；", failures));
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
