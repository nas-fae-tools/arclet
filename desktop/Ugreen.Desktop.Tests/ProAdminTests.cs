using System.Net;
using System.Net.Http.Json;
using System.Text;
using Ugreen.Desktop;

internal static class ProAdminTests
{
    private static void Check(bool condition, string message)
    { if (!condition) throw new Exception(message); Console.WriteLine(message); }
    private static HttpResponseMessage Json(object value) => new(HttpStatusCode.OK) { Content = JsonContent.Create(value) };
    private sealed class Handler(Func<HttpRequestMessage, CancellationToken, Task<HttpResponseMessage>> action) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken) => action(request, cancellationToken);
    }
    private static Handler Sync(Func<HttpRequestMessage, HttpResponseMessage> action) => new((request, _) => Task.FromResult(action(request)));
    private sealed class FragmentedStream(byte[] bytes) : MemoryStream(bytes)
    {
        public override ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancellationToken = default) =>
            base.ReadAsync(buffer[..Math.Min(1, buffer.Length)], cancellationToken);
    }
    private sealed class InterruptedStream(TaskCompletionSource started) : MemoryStream
    {
        private bool _first = true;
        public override async ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancellationToken = default)
        {
            if (_first) { _first = false; buffer.Span[..256].Fill(0x1f); return 256; }
            started.SetResult();
            await Task.Delay(Timeout.Infinite, cancellationToken);
            return 0;
        }
    }
    private static async Task Fails(Func<Task> action, string contains)
    {
        try { await action(); throw new Exception("预期的失败没有发生：" + contains); }
        catch (IOException ex) { Check(ex.Message.Contains(contains, StringComparison.Ordinal), "预期失败：" + contains); }
    }
    private static readonly ProAdminLog Firmware = new("123", "SN001", "logs/diag_SN001.tgz", "firmware", "NAS", "tgz", "2026-12-01 10:00:00");

    public static async Task RunAsync()
    {
        var pc = Firmware with { LogType = "client", ClientType = "PC", FileType = "WINDOW_CLIENT_LOG", FilePath = "1.21.zip" };
        Check(pc.TypeLabel == "Windows" && pc.CanExtract && pc.Summary.StartsWith("Windows · "), "真实 PC 文件类型显示 Windows，云端列表按类型和时间排列");
        Check((pc with { FileType = "" }).TypeLabel == "PC" && (pc with { ClientType = "unknown", FileType = "" }).TypeLabel == "", "泛 PC 不冒充 Windows，未知类型省略");
        Check((pc with { FileType = "MACOS_CLIENT_LOG" }).TypeLabel == "macOS" && (pc with { FileType = "LINUX_CLIENT_LOG" }).TypeLabel == "Linux", "PC 按平台具体文件类型区分 macOS 和 Linux");
        var root = Path.Combine(Path.GetTempPath(), "nasdiag-cloud-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        try
        {
            Check(ProAdminDownload.RequireDirectory(root + Path.DirectorySeparatorChar, [root.ToUpperInvariant()], checkWrite: true) == root && !Directory.GetFiles(root).Any(),
                "交接前核对真实下载目录和写入权限，兼容大小写及末尾分隔符，不残留探测文件");
            foreach (var invalid in new[] { "", "relative", Path.Combine(root, "missing"), root + "\0" })
                await Fails(() => Task.FromResult(ProAdminDownload.RequireDirectory(invalid, [invalid])), invalid.Length == 0 ? "选择默认下载位置" : "下载目录");
            await Fails(() => Task.FromResult(ProAdminDownload.RequireDirectory(root, [])), "已从监控清单移除");
            Check((Firmware with { LogType = "client", ClientType = "android" }).TypeLabel == "安卓" &&
                (Firmware with { LogType = "client", ClientType = "iOS" }).TypeLabel == "iOS",
                "客户端类型使用平台细分，不附带客户端后缀");
            Check(Firmware.CanAnalyze && !(Firmware with { LogType = "client" }).CanAnalyze, "固件诊断包自动提交，客户端不主动提交分析");
            Check(!(Firmware with { FilePath = "logs/test.zip" }).CanAnalyze && (Firmware with { FilePath = "logs/test.tar.gz" }).CanAnalyze,
                "自动分析沿用现有 TGZ/TAR.GZ 格式范围");
            Check(ProAdminDownload.SafeName("../CON.tgz") == "_CON.tgz" && ProAdminDownload.SafeName("log:bad.tgz") == "log_bad.tgz", "文件名去除路径并处理 Windows 保留名称与非法字符");
            await ClientTestsAsync();
            await DownloadTestsAsync(root);
            HistoryAndLatestTests(root);
            var store = new ProAdminSessionStore(root);
            const string token = "private-test-session-value";
            store.Save(token);
            Check(!Encoding.UTF8.GetString(File.ReadAllBytes(Path.Combine(root, "proadmin-session.dat"))).Contains(token) && store.Read() == token,
                "平台令牌由当前 Windows 用户 DPAPI 加密，恢复内容一致");
            store.Clear(); Check(store.Read() == null, "退出清除平台会话");
        }
        finally { Directory.Delete(root, true); }
    }

    private static void HistoryAndLatestTests(string root)
    {
        var older = Firmware with { Id = "older", CreatedAt = "2026-11-30 10:00:00" };
        var latest = Firmware with { Id = "latest" };
        var client = Firmware with { Id = "client", LogType = "client", CreatedAt = "2026-12-01 11:00:00" };
        var unsupported = latest with { Id = "zip", FilePath = "unsupported.zip", CreatedAt = "2026-12-01 12:00:00" };
        Check(ProAdminLog.LatestFirmware([older, client, unsupported, latest]) == latest, "默认仅选择最新可分析固件日志，不误选较新的客户端或不支持格式");
        var data = Path.Combine(root, "history");
        var path = Path.Combine(root, "complete.tgz"); File.WriteAllText(path, "complete");
        var history = new ProAdminDownloadHistory(data);
        history.Remember(latest, path);
        var restored = new ProAdminDownloadHistory(data);
        Check(restored.ExistingPath(latest with { Sn = "sn001" }) == path && restored.ReadError.Length == 0, "重启后按云端 ID 和设备 SN 恢复完整文件下载记录");
        Check(restored.ExistingPath(latest with { Sn = "OTHER" }) == null && restored.ExistingPath(older) == null,
            "不同设备与后来上传的新记录不会被旧下载记录拦截");
        Check(ProAdminLog.LatestFirmware([older, latest]) == latest && restored.ExistingPath(latest) != null,
            "最新已下载时保持最新选择，不退回下载更旧日志");
        Check(restored.SerialsForPath(Path.Combine(root, ".", "complete.tgz")).SequenceEqual(new[] { latest.Sn }),
            "重启后按完整规范化源路径恢复设备关联，兼容点路径");
        Check(restored.SerialsForPath(Path.Combine(root, "other", "complete.tgz")).Length == 0 && restored.SerialsForPath("complete.tgz").Length == 0,
            "同名不同目录与相对路径不关联设备");
        Check(restored.SerialsForPath(path + "\0").Length == 0, "非法路径不提供设备身份，也不会中断列表刷新");
        restored.Remember(latest with { Id = "pc", ClientType = "PC", FileType = "WINDOW_CLIENT_LOG" }, path);
        Check(restored.SerialsForPath(path.ToUpperInvariant()).Length == 1, "PC 接续与大小写不同的完整路径使用同一可靠 SN");
        restored.Remember(latest with { Id = "conflict", Sn = "OTHER" }, path);
        var conflicts = new ProAdminDownloadHistory(data).SerialsForPath(path);
        Check(conflicts.Length == 2 && TaskPresentation.ResolveSerial(conflicts).Length == 0, "路径记录身份冲突在重启后仍拒绝关联，不选第一条冒充设备");
        File.Delete(path);
        Check(restored.ExistingPath(latest) == null, "本地日志缺失时允许重新下载");
        File.WriteAllText(Path.Combine(data, "proadmin-downloads.json"), "broken");
        Check(new ProAdminDownloadHistory(data).ReadError.Length > 0, "下载记录损坏会明确提示，不能冒充从未下载");
        var blocked = Path.Combine(root, "blocked-data"); File.WriteAllText(blocked, "occupied");
        var failedStore = new ProAdminDownloadHistory(blocked);
        File.WriteAllText(path, "complete");
        try { failedStore.Remember(latest, path); throw new Exception("应报告落盘失败"); }
        catch (IOException) { Check(failedStore.ExistingPath(latest) == path && File.Exists(path), "保存记录失败仍保留完整文件和本次下载关联，可继续分析"); }
    }

    private static async Task ClientTestsAsync()
    {
        var pages = 0;
        var expiry = false;
        using var client = new ProAdminClient(Sync(request =>
        {
            Check(request.RequestUri!.GetLeftPart(UriPartial.Authority) == "https://proadmin.ugnas.com" && request.Headers.Authorization?.Scheme == "Bearer", "凭据只发送到固定平台接口");
            if (request.RequestUri.AbsolutePath.EndsWith("getInfo")) return Json(new { code = 200, user = new { userName = "测试账号" }, permissions = new[] { "oss:log:url" } });
            if (expiry) return Json(new { code = 401 });
            if (request.RequestUri.AbsolutePath.EndsWith("/url"))
            {
                Check(request.RequestUri.Query.Contains("filePath=logs%2Fdiag_SN001.tgz", StringComparison.OrdinalIgnoreCase), "下载链接传入记录 ID 与编码后的文件路径");
                return Json(new { code = 200, data = "https://files.example.com/log.tgz?signature=private" });
            }
            pages++;
            var query = Uri.UnescapeDataString(request.RequestUri.Query);
            Check(query.Contains("sn=SN001") && query.Contains("params[createBeginTime]=2026:11:25 00:00:00") && query.Contains("params[createEndTime]=2026:12:01 23:59:59"), "查询使用完整 SN、平台日期编码和包含结束日期的时间范围");
            var rows = pages == 1 ? Enumerable.Range(1, 30).Select(i => new { id = i, sn = i == 1 ? "OTHER" : "SN001", filePath = "diag_" + i + ".tgz", logType = "firmware", clientType = "NAS", fileType = "tgz", createTime = "2026-11-30 10:00:00" }).ToArray() :
                [new { id = 31, sn = "SN001", filePath = "newest.tgz", logType = "firmware", clientType = "NAS", fileType = "tgz", createTime = "2026-12-01 10:00:00" }];
            return Json(new { code = 200, data = new { data = rows, pageTotal = 31 } });
        }));
        await client.SignInAsync("test-token", default);
        var logs = await client.QueryAsync(" SN001 ", new(2026, 11, 25), new(2026, 12, 1), "", default);
        Check(pages == 2 && logs.Count == 30 && logs[0].Id == "31" && logs.All(l => l.Sn == "SN001"), "分页合并后按上传时间倒序，仅保留当前序列号");
        Check((await client.DownloadUrlAsync(Firmware, default)).Host == "files.example.com", "从平台响应获取外部 HTTPS 下载地址");
        await Fails(async () => await client.QueryAsync("", new(2026, 12, 1), new(2026, 12, 1), "", default), "序列号");
        await Fails(async () => await client.QueryAsync("SN001", new(2026, 11, 24), new(2026, 12, 1), "", default), "1 至 7 天");
        expiry = true;
        await Fails(async () => await client.QueryAsync("SN001", new(2026, 12, 1), new(2026, 12, 1), "", default), "登录已失效");
        Check(!client.SignedIn, "业务 401 清除当前会话");

        using var denied = new ProAdminClient(Sync(_ => Json(new { code = 200, user = new { userName = "无权限账号" }, permissions = Array.Empty<string>() })));
        await denied.SignInAsync("test", default);
        await Fails(async () => await denied.DownloadUrlAsync(Firmware, default), "oss:log:url");
        using var forbidden = new ProAdminClient(Sync(_ => new(HttpStatusCode.Forbidden)));
        await Fails(async () => await forbidden.SignInAsync("test", default), "403");

        var entered = new TaskCompletionSource(); var release = new TaskCompletionSource();
        using var delayed = new ProAdminClient(new Handler(async (_, _) => { entered.SetResult(); await release.Task; return Json(new { code = 200, user = new { userName = "迟到账号" } }); }));
        using var cancellation = new CancellationTokenSource();
        var pending = delayed.SignInAsync("test", cancellation.Token);
        await entered.Task; cancellation.Cancel(); release.SetResult();
        try { await pending; throw new Exception("取消登录仍发布会话"); } catch (OperationCanceledException) { }
        Check(!delayed.SignedIn, "登录关闭后迟到的有效响应不能发布会话");
    }

    private static async Task DownloadTestsAsync(string root)
    {
        var bytes = new byte[] { 0x1f, 0x8b, 8, 0, 1, 2, 3, 4 };
        var requests = 0;
        using var downloads = new ProAdminDownload(Sync(request =>
        {
            requests++;
            Check(request.Headers.Authorization == null && !request.Headers.Contains("Cookie"), "文件下载不携带平台令牌或 Cookie");
            return new(HttpStatusCode.OK) { Content = new ByteArrayContent(bytes) };
        }));
        var path = await downloads.DownloadAsync(new("https://files.example.com/log.tgz"), Firmware, root, null, default);
        var second = await downloads.DownloadAsync(new("https://files.example.com/log.tgz"), Firmware, root, null, default);
        Check(Path.GetDirectoryName(path) == root && File.ReadAllBytes(path).SequenceEqual(bytes) && path != second && Directory.GetDirectories(root).Length == 0,
            "文件直接保存到监控目录，同名不覆盖，不创建专用子目录");
        Check(!Directory.GetFiles(root, "*.part").Any(), "成功下载关闭流并发布正式文件，不遗留半包");

        using var html = new ProAdminDownload(Sync(_ => new(HttpStatusCode.OK) { Content = new StringContent("<html>login</html>") }));
        await Fails(async () => await html.DownloadAsync(new("https://files.example.com/log"), Firmware, root, null, default), "网页或错误信息");
        using var fragmented = new ProAdminDownload(Sync(_ => new(HttpStatusCode.OK)
        { Content = new StreamContent(new FragmentedStream(Encoding.UTF8.GetBytes("\uFEFF  <html>login</html>"))) }));
        await Fails(async () => await fragmented.DownloadAsync(new("https://files.example.com/log"), Firmware, root, null, default), "网页或错误信息");
        using var incomplete = new ProAdminDownload(Sync(_ => { var r = new HttpResponseMessage(HttpStatusCode.OK) { Content = new ByteArrayContent(bytes) }; r.Content.Headers.ContentLength = 100; return r; }));
        await Fails(async () => await incomplete.DownloadAsync(new("https://files.example.com/log"), Firmware, root, null, default), "不完整");
        using var redirect = new ProAdminDownload(Sync(_ => { var r = new HttpResponseMessage(HttpStatusCode.Redirect); r.Headers.Location = new("http://files.example.com/log"); return r; }));
        await Fails(async () => await redirect.DownloadAsync(new("https://files.example.com/log"), Firmware, root, null, default), "HTTPS");

        var started = new TaskCompletionSource();
        using var cancel = new CancellationTokenSource();
        using var blocked = new ProAdminDownload(new Handler(async (_, token) => { started.SetResult(); await Task.Delay(Timeout.Infinite, token); return new(HttpStatusCode.OK); }));
        var pending = blocked.DownloadAsync(new("https://files.example.com/log"), Firmware, root, null, cancel.Token);
        await started.Task; cancel.Cancel();
        try { await pending; throw new Exception("下载没有取消"); } catch (OperationCanceledException) { }
        Check(!Directory.GetFiles(root, "*.part").Any() && Directory.GetFiles(root, "*.tgz").Length == 2, "失败和取消不发布文件、不遗留半包，已完成源包保留");
        var writing = new TaskCompletionSource();
        using var bodyCancel = new CancellationTokenSource();
        using var interrupted = new ProAdminDownload(Sync(_ => new(HttpStatusCode.OK) { Content = new StreamContent(new InterruptedStream(writing)) }));
        var bodyPending = interrupted.DownloadAsync(new("https://files.example.com/log"), Firmware, root, null, bodyCancel.Token);
        await writing.Task;
        Check(Directory.GetFiles(root, "*.part").Length == 1, "正文传输期间只存在临时文件");
        bodyCancel.Cancel();
        try { await bodyPending; throw new Exception("正文传输没有取消"); } catch (OperationCanceledException) { }
        Check(!Directory.GetFiles(root, "*.part").Any() && Directory.GetFiles(root, "*.tgz").Length == 2, "正文取消返回前关闭流并清理半包，保留已有日志");
        await Fails(async () => await downloads.DownloadAsync(new("http://files.example.com/log"), Firmware, root, null, default), "HTTPS");
        Check(requests == 2, "不安全地址在发送请求前被拒绝");
    }
}
