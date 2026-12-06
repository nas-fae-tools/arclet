using System.IO.Compression;
using System.Net;
using System.Net.Http.Json;
using System.Text;
using System.Text.Json;
using Ugreen.Desktop;

internal static class MobileLogTests
{
    private sealed class Handler(Func<HttpRequestMessage, CancellationToken, Task<HttpResponseMessage>> action) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellation) => action(request, cancellation);
    }
    private sealed class Progress(Action<MobileDecodeProgress> report) : IProgress<MobileDecodeProgress>
    { public void Report(MobileDecodeProgress value) => report(value); }
    private static void Check(bool condition, string message) { if (!condition) throw new Exception(message); Console.WriteLine(message); }
    private static MobileLogDecoder Decoder(HttpMessageHandler handler) => new(handler);
    private static HttpResponseMessage Json(object value) => new(HttpStatusCode.OK) { Content = JsonContent.Create(value) };
    private static byte[] Zip(string name = "logs/test.log", string text = "Synthetic mobile test only.")
    {
        using var stream = new MemoryStream();
        using (var zip = new ZipArchive(stream, ZipArchiveMode.Create, true))
        { using var writer = new StreamWriter(zip.CreateEntry(name).Open()); writer.Write(text); }
        return stream.ToArray();
    }
    internal static byte[] IosZip() => Zip("logs/test.txt", "2026-12-02 10:00:00.000 AAAAAAAAAAAAAAAAAAAAAA==\n");
    private static async Task Fails(Func<Task> action, string text)
    {
        try { await action(); throw new Exception("预期失败未发生：" + text); }
        catch (IOException error) { Check(error.Message.Contains(text), "安全失败：" + text); }
    }
    public static async Task LiveAsync(string serial, string output)
    {
        var root = Path.GetFullPath(output); Directory.CreateDirectory(root);
        var store = new ProAdminSessionStore(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "ugreen-tgz-monitor"));
        var token = store.Read() ?? throw new IOException("没有已保存的云端平台会话，请先在程序设置中登录并记住登录。");
        Console.WriteLine("此命令按匿名方式请求解密。登录验收请使用桌面窗口。");
        using var client = new ProAdminClient();
        await client.SignInAsync(token, CancellationToken.None);
        IReadOnlyList<ProAdminLog> logs = [];
        foreach (var days in new[] { 1, 7 })
        {
            var dates = CloudLogDefaults.Dates(days, DateTimeOffset.UtcNow);
            logs = await client.QueryAsync(serial, dates.From, dates.To, "client", CancellationToken.None);
            Console.WriteLine($"查询近 {days} 天：{logs.Count} 份，平台类型：{string.Join(", ", logs.Select(l => l.ClientType).Distinct())}");
            if (logs.Any(l => l.DecodeType == 1)) break;
        }
        var log = logs.FirstOrDefault(l => l.DecodeType == 1) ?? throw new IOException("指定范围未找到可确认的 iOS 日志。");
        await using var queue = new CloudTransferQueue(client, new(), new(root), p => p == root, (_, _) => throw new Exception("移动端不应提交 NAS 分析"));
        var last = "";
        queue.Changed += () => { var state = queue.Jobs.LastOrDefault()?.Status ?? ""; if (last != state) { last = state; Console.WriteLine(state); } };
        queue.Selected([log], root); await queue.Completion;
        var job = queue.Jobs.Last();
        var record = new { serial, log.LogType, log.ClientType, type = log.TypeLabel, sessionMode = "匿名", stage = job.Stage.ToString(), job.Status,
            job.Error, originalRetained = File.Exists(job.LocalPath), resultRetained = File.Exists(job.DecodedArchive),
            extracted = Directory.Exists(job.DecodedDirectory), resultFiles = Directory.Exists(job.DecodedDirectory) ? Directory.GetFiles(job.DecodedDirectory, "*", SearchOption.AllDirectories).Length : 0 };
        File.WriteAllText(Path.Combine(root, "verification.json"), JsonSerializer.Serialize(record, new JsonSerializerOptions { WriteIndented = true }));
        Console.WriteLine(JsonSerializer.Serialize(record));
        if (job.Stage != CloudTransferStage.Done || job.Status != "已解密") throw new IOException(job.Error.Length > 0 ? job.Error : "真实解密未完成。");
    }
    public static async Task RunAsync()
    {
        var root = Path.Combine(Path.GetTempPath(), "ugreen-mobile-test-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        try
        {
            await MobileDecodePreloginTests.RunAsync(root);
            await IosLogArchiveTests.RunAsync(root);
            var log = new ProAdminLog("mobile", "SN-test", "test.zip", "client", "iOS", "zip", "2026-12-02 10:00:00");
            Check(log.DecodeType == 1 && (log with { ClientType = "HarmonyOS" }).DecodeType == 0 &&
                (log with { ClientType = "Windows" }).DecodeType == null && (log with { ClientType = "Android TV" }).DecodeType == null,
                "仅明确安卓、鸿蒙、iOS 进入移动解密，不猜测 TV 或未知平台");
            var source = Path.Combine(root, "test.zip"); await File.WriteAllBytesAsync(source, IosZip());
            var uploads = 0; var gets = 0;
            using var decoder = Decoder(new Handler(async (request, cancellation) => {
                Check(request.RequestUri!.GetLeftPart(UriPartial.Authority) == MobileLogDecoder.Origin.GetLeftPart(UriPartial.Authority) &&
                    !request.Headers.Contains("token") && !request.Headers.Contains("Cookie") && request.Headers.Authorization == null,
                    "解密上传和结果获取都只请求固定内网来源，不携带登录信息");
                if (request.Method == HttpMethod.Post)
                {
                    uploads++;
                    var form = await request.Content!.ReadAsStringAsync(cancellation);
                    Check(form.Contains("name=type") && form.Contains("name=file") && form.Contains("test.zip"), "上传包含服务需要的 type、file 及原文件名");
                    var type = ((MultipartFormDataContent)request.Content).Single(p => p.Headers.ContentDisposition?.Name?.Trim('"') == "type");
                    Check(await type.ReadAsStringAsync(cancellation) == "1", "真实 IOS 平台记录使用 iOS 上传值 1，与网页 iOS 上传区一致");
                    return Json(new { code = 0, data = new { fileId = "synthetic-result" } });
                }
                gets++; return new(HttpStatusCode.OK) { Content = new ByteArrayContent(Zip()) };
            }));
            var stages = new List<CloudTransferStage>();
            var progress = new Progress(p => stages.Add(p.Stage));
            var id = await decoder.UploadAsync(source, log, progress, CancellationToken.None);
            var archive = await decoder.DownloadAsync(id, root, log.Name, progress, CancellationToken.None);
            var output = await decoder.ExtractAsync(archive, root, CancellationToken.None);
            Check(id == "synthetic-result" && uploads == 1 && gets == 1 && stages.Contains(CloudTransferStage.Decrypting) &&
                File.ReadAllText(Path.Combine(output, "logs", "test.log")) == "Synthetic mobile test only." && File.Exists(source),
                "免登录上传、接收 ZIP、安全解压成功，原包保留且正文一致");
            var another = await decoder.ExtractAsync(archive, root, CancellationToken.None);
            Check(output != another && Directory.Exists(output), "重复解压避让已有目录，不覆盖旧结果");
            var bad = Path.Combine(root, "bad.zip"); await File.WriteAllBytesAsync(bad, Zip("../escape.log"));
            await Fails(() => decoder.ExtractAsync(bad, root, CancellationToken.None), "不安全");
            Check(!File.Exists(Path.Combine(root, "escape.log")) && !Directory.GetDirectories(root, "*.part").Any(), "路径越界失败不写外部文件，清理本次临时解压目录");
            await File.WriteAllBytesAsync(bad, Zip("C:/escape.log"));
            await Fails(() => decoder.ExtractAsync(bad, root, CancellationToken.None), "不安全");
            using (var stream = File.Create(bad))
            using (var symlinkZip = new ZipArchive(stream, ZipArchiveMode.Create))
            { var link = symlinkZip.CreateEntry("link"); link.ExternalAttributes = unchecked((int)0xa1ff0000); using var writer = new StreamWriter(link.Open()); writer.Write("../outside"); }
            await Fails(() => decoder.ExtractAsync(bad, root, CancellationToken.None), "不安全");
            using (var stream = File.Create(bad))
            using (var duplicateZip = new ZipArchive(stream, ZipArchiveMode.Create))
            { duplicateZip.CreateEntry("same.log"); duplicateZip.CreateEntry("SAME.log"); }
            await Fails(() => decoder.ExtractAsync(bad, root, CancellationToken.None), "不安全");
            using (var noAuth = Decoder(new Handler((_, _) => Task.FromResult(Json(new { code = 1001, msg = "未登录" })))))
            {
                await Fails(() => noAuth.UploadAsync(source, log, progress, CancellationToken.None), "解密服务拒绝匿名上传（业务码 1001）");
                await Fails(() => noAuth.DownloadAsync("existing", root, log.Name, progress, CancellationToken.None), "解密服务拒绝匿名获取结果（业务码 1001）");
            }
            using (var rejectedSession = Decoder(new Handler((_, _) => Task.FromResult(Json(new { code = 1001 })))))
            {
                rejectedSession.SetAuthorizedSession("synthetic-session");
                await Fails(() => rejectedSession.UploadAsync(source, log, progress, CancellationToken.None), "解密服务未接受当前会话，无法上传（业务码 1001）");
            }
            using (var expired = Decoder(new Handler((_, _) => Task.FromResult(new HttpResponseMessage(HttpStatusCode.NotFound)))))
                await Fails(() => expired.DownloadAsync("expired", root, log.Name, progress, CancellationToken.None), "过期");
            using (var web = Decoder(new Handler((_, _) => Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent("<html>login</html>") }))))
                await Fails(() => web.DownloadAsync("bad", root, log.Name, progress, CancellationToken.None), "有效 ZIP");
            var history = new ProAdminDownloadHistory(root);
            var job = new CloudTransfer { Serial = log.Sn, Directory = root, Log = log, LocalPath = source, DecodeId = id,
                DecodedArchive = archive, DecodedDirectory = output, Stage = CloudTransferStage.Done, Status = "已解密" };
            history.Remember(job);
            using var client = new ProAdminClient();
            await using (var restored = new CloudTransferQueue(client, new(), new(root), _ => true, (_, _) => Task.CompletedTask))
            {
                var row = restored.Jobs.Single();
                Check(row.Status == "已解密" && row.OpenDirectory == output && row.Log!.TypeLabel == "iOS" && !restored.Busy,
                    "重启恢复已解密行、平台类型和结果目录，不自动发起网络操作");
                restored.Remove(row);
            }
            await using (var hidden = new CloudTransferQueue(client, new(), new(root), _ => true, (_, _) => Task.CompletedTask))
                Check(hidden.Jobs.Count == 0 && new ProAdminDownloadHistory(root).ExistingPath(log) == source && File.Exists(archive),
                    "移除记录重启仍隐藏，同时保留原包、结果及下载去重");
            job.Stage = CloudTransferStage.Uploading; job.Status = "上传中"; history.Remember(job);
            await using (var interrupted = new CloudTransferQueue(client, new(), new(root), _ => true, (_, _) => Task.CompletedTask))
                Check(interrupted.Jobs.Single().Stage == CloudTransferStage.PendingResume && !interrupted.Busy, "重启后未完成解密显示待继续，不自动重新上传");
            var missingLog = log with { Id = "missing", ClientType = "Windows" };
            history.Remember(new CloudTransfer { Serial = log.Sn, Directory = root, Log = missingLog,
                LocalPath = Path.Combine(root, "missing.zip"), Stage = CloudTransferStage.Done, Status = "已下载" });
            await using (var missing = new CloudTransferQueue(client, new(), new(root), _ => true, (_, _) => Task.CompletedTask))
                Check(missing.Jobs.Single(j => j.Log!.Id == "missing") is { Stage: CloudTransferStage.Missing, Action: "重试下载" },
                    "恢复时本地文件不存在，明确显示缺失并允许重新下载");
            var delayed = new CloudTransfer { Serial = log.Sn, Directory = root, Stage = CloudTransferStage.FetchingResult, Status = "获取结果" };
            delayed.ReportDecodeProgress(new(CloudTransferStage.Uploading, 5, 10));
            Check(delayed.Stage == CloudTransferStage.FetchingResult && delayed.Status == "获取结果", "迟到的上传进度不能回退结果获取阶段");
            await QueueRetryAsync(root, log);
            await DecodeFirstLoginAsync(root, log with { ClientType = "Android" });
            await DecodeLoginAsync(root, log);
            await CancelDecodeAsync(root, log);
            await RecoveryAsync(root, log);
            await ExpiredResultAsync(root, log);
            await RegistrationRecoveryAsync(root, log);
        }
        finally { Directory.Delete(root, true); }
    }
    private static async Task RecoveryAsync(string root, ProAdminLog log)
    {
        var folder = Path.Combine(root, "recovery"); Directory.CreateDirectory(folder);
        var history = new ProAdminDownloadHistory(folder);
        history.Remember(new CloudTransfer { Serial = log.Sn, Directory = folder, Log = log,
            Stage = CloudTransferStage.Failed, Status = "云端操作失败", Error = "测试下载中断" });
        using var client = new ProAdminClient();
        await using (var restored = new CloudTransferQueue(client, new(), new(folder), _ => true, (_, _) => Task.CompletedTask))
            Check(restored.Jobs.Single() is { Stage: CloudTransferStage.Missing, Action: "重试下载", Error: "测试下载中断" },
                "原包下载失败也保存记录，重启可见失败原因及重新下载入口");
        var firmware = log with { Id = "firmware", LogType = "firmware", ClientType = "", FilePath = "test.tgz" };
        var source = Path.Combine(folder, "test.tgz"); File.WriteAllText(source, "synthetic firmware");
        history.Remember(new CloudTransfer { Serial = log.Sn, Directory = folder, Log = firmware, LocalPath = source,
            Stage = CloudTransferStage.Failed, Status = "已下载，待分析", Error = "测试核心不可用" });
        await using (var restored = new CloudTransferQueue(client, new(), new(folder), _ => true, (_, _) => Task.CompletedTask))
            Check(restored.Jobs.Single(j => j.Log!.Id == "firmware") is { Action: "重试分析", Error: "测试核心不可用" },
                "固件提交失败重启后保留重试分析，不丢失失败原因");
    }
    private static async Task ExpiredResultAsync(string root, ProAdminLog log)
    {
        var folder = Path.Combine(root, "expired"); Directory.CreateDirectory(folder);
        var source = Path.Combine(folder, "test.zip"); File.WriteAllBytes(source, IosZip());
        var history = new ProAdminDownloadHistory(folder);
        history.Remember(new CloudTransfer { Serial = log.Sn, Directory = folder, Log = log, LocalPath = source,
            DecodeId = "old", Stage = CloudTransferStage.Failed, Status = "解密未完成" });
        var uploads = 0; var gets = 0;
        var decoder = Decoder(new Handler(async (request, cancellation) => {
            if (request.Method == HttpMethod.Post)
            { await request.Content!.CopyToAsync(Stream.Null, cancellation); uploads++; return Json(new { code = 0, data = "new" }); }
            gets++;
            return request.RequestUri!.Query.Contains("old") ? new(HttpStatusCode.Gone) : new(HttpStatusCode.OK) { Content = new ByteArrayContent(Zip()) };
        }));
        using var client = new ProAdminClient();
        await using var queue = new CloudTransferQueue(client, new(), new(folder), _ => true, (_, _) => throw new Exception("移动端不能分析"), decoder);
        var job = queue.Jobs.Single(); queue.Retry(job); await queue.Completion;
        Check(job.Status == "已解密" && uploads == 1 && gets == 2 && job.DecodeId == "new",
            "旧结果过期后仅重新上传一次，自动接收新结果并解压");
    }
    private static async Task QueueRetryAsync(string root, ProAdminLog log)
    {
        var folder = Path.Combine(root, "queue"); Directory.CreateDirectory(folder);
        using var client = new ProAdminClient(new Handler((request, _) => Task.FromResult(request.RequestUri!.AbsolutePath.EndsWith("getInfo")
            ? Json(new { code = 200, user = new { userName = "test" }, permissions = new[] { "oss:log:url" } })
            : Json(new { code = 200, data = "https://synthetic.example/test.zip" }))));
        await client.SignInAsync("synthetic", CancellationToken.None);
        var downloads = 0; var uploads = 0; var gets = 0;
        var protectedWork = false; var registrations = 0;
        var downloader = new ProAdminDownload(new Handler((_, _) => { downloads++; return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK) { Content = new ByteArrayContent(IosZip()) }); }));
        var decoder = Decoder(new Handler(async (request, cancellation) => {
            if (request.Method == HttpMethod.Post)
            {
                await request.Content!.CopyToAsync(Stream.Null, cancellation);
                uploads++;
                return uploads == 1 ? Json(new { code = 1001 }) : Json(new { code = 0, data = 77 });
            }
            gets++;
            return gets == 1 ? throw new HttpRequestException("synthetic interruption") : new(HttpStatusCode.OK) { Content = new ByteArrayContent(Zip()) };
        }));
        await using var queue = new CloudTransferQueue(client, downloader, new(folder), _ => true, (_, _) => throw new Exception("移动日志不能提交 NAS 分析"), decoder,
            activity: (_, enabled) => { protectedWork = enabled; return Task.CompletedTask; },
            register: job => { Check(protectedWork && File.Exists(job.LocalPath), "移动产物登记前仍保持核心活动保护"); registrations++; return Task.CompletedTask; });
        queue.Selected([log], folder); await queue.Completion;
        var job = queue.Jobs.Single();
        Check(job.Stage == CloudTransferStage.Failed && File.Exists(job.LocalPath) && job.DecodeId.Length == 0 && gets == 0 &&
            job.Action == "重试解密" && job.Error.Contains("拒绝匿名上传（业务码 1001）"), "上传被拒绝时保留完整原包，不创建或请求结果编号");
        queue.Retry(job); await queue.Completion;
        Check(job is { Stage: CloudTransferStage.Failed, Status: "获取结果失败", DecodeId: "77", Action: "重试解密" } &&
            job.Error.Contains("获取解密结果时连接中断") && File.Exists(job.LocalPath), "获取结果中断保留原包和服务结果编号，提示实际失败阶段");
        queue.Retry(job); await queue.Completion;
        Check(job.Stage == CloudTransferStage.Done && job.Status == "已解密" && downloads == 1 && uploads == 2 && gets == 2,
            "重试优先接收已有结果，不重复云端下载或上传");
        queue.Selected([log], folder); await queue.Completion;
        Check(queue.Jobs.Count == 1 && downloads == 1 && uploads == 2 && gets == 2, "重新选择已处理日志仍保持一行并复用完整结果");
        Check(!job.MatchesCore(job.LocalPath), "移动端结果不接续 NAS 核心任务");
        Check(!protectedWork && registrations == 8, "移动端成功和失败均登记产物，再释放活动保护");
        Directory.Delete(job.DecodedDirectory, true);
        queue.ArtifactsRemoved([job.DecodedDirectory]);
        Check(queue.Jobs.Count == 0 && new ProAdminDownloadHistory(folder).ExistingPath(log) == job.LocalPath, "实际清理通知移除移动完成行，保留下载去重");
    }
    private static async Task DecodeLoginAsync(string root, ProAdminLog log)
    {
        var folder = Path.Combine(root, "login"); Directory.CreateDirectory(folder);
        var source = Path.Combine(folder, "login.zip"); File.WriteAllBytes(source, IosZip());
        var history = new ProAdminDownloadHistory(folder);
        history.Remember(new CloudTransfer { Serial = log.Sn, Directory = folder, Log = log, LocalPath = source,
            DecodeId = "existing", Stage = CloudTransferStage.Failed });
        var prompts = 0; var requests = 0;
        using var client = new ProAdminClient();
        var decoder = Decoder(new Handler((request, _) => {
            requests++;
            var expectedQuery = requests switch
            {
                3 => "?id=existing&token=expired-session",
                5 => "?id=existing&token=current-session",
                _ => "?id=existing"
            };
            Check(request.Method == HttpMethod.Get && request.RequestUri!.Query == expectedQuery,
                "获取结果时沿用已有编号，只发送当前授权的令牌");
            return Task.FromResult(requests == 5
                ? new HttpResponseMessage(HttpStatusCode.OK) { Content = new ByteArrayContent(Zip()) }
                : Json(new { code = 1001 }));
        }));
        var platformExpired = false;
        await using var queue = new CloudTransferQueue(client, new(), history, _ => true, (_, _) => Task.CompletedTask, decoder,
            decodeLogin: _ => Task.FromResult<string?>(++prompts switch { 1 => null, 2 => "expired-session", _ => "current-session" }));
        queue.CloudSessionExpired += () => platformExpired = true;
        var job = queue.Jobs.Single(); queue.Retry(job); await queue.Completion;
        Check(job is { Stage: CloudTransferStage.Failed, DecodeId: "existing" } && requests == 1 && File.Exists(source),
            "关闭解密登录时保留原包和结果编号，不自动重试");
        queue.Retry(job); await queue.Completion;
        Check(job is { Stage: CloudTransferStage.Failed, DecodeId: "existing" } && requests == 3 && prompts == 2 && File.Exists(source) &&
            !queue.DecodeSignedIn && !platformExpired && job.Error.Contains("业务码 1001") && job.Error.Contains("在日志解密中登录"),
            "解密会话失效时清除解密登录状态，提示重新登录并保留原包和编号");
        queue.Retry(job); await queue.Completion;
        Check(job.Status == "已解密" && requests == 5 && prompts == 3 && queue.DecodeSignedIn && !client.SignedIn && File.Exists(source) &&
            File.ReadAllText(Path.Combine(job.DecodedDirectory, "logs", "test.log")) == "Synthetic mobile test only.",
            "过期令牌已清除，重新授权后直接下载并解压已有结果，无需云端登录");
    }
    private static async Task DecodeFirstLoginAsync(string root, ProAdminLog log)
    {
        var folder = Path.Combine(root, "first-decode-login"); Directory.CreateDirectory(folder);
        var source = Path.Combine(folder, log.Name);
        var original = Zip(); File.WriteAllBytes(source, original);
        var history = new ProAdminDownloadHistory(folder); history.Remember(log, source);
        var prompted = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var login = new TaskCompletionSource<string?>(TaskCreationOptions.RunContinuationsAsynchronously);
        var uploads = 0;
        var decoder = Decoder(new Handler(async (request, cancellation) => {
            if (request.Method != HttpMethod.Post)
            {
                Check(request.RequestUri!.Query == "?id=android-result&token=decode-session", "安卓重试上传后使用同一授权下载结果");
                return new(HttpStatusCode.OK) { Content = new ByteArrayContent(Zip()) };
            }
            var form = (MultipartFormDataContent)request.Content!;
            var file = form.Single(part => part.Headers.ContentDisposition?.Name == "file");
            var type = form.Single(part => part.Headers.ContentDisposition?.Name == "type");
            Check(await type.ReadAsStringAsync(cancellation) == "0" && (await file.ReadAsByteArrayAsync(cancellation)).SequenceEqual(original),
                "首次上传和登录后重试都使用同一安卓原包");
            if (++uploads == 1)
            {
                Check(!request.Headers.Contains("token"), "首次未登录时先匿名上传");
                return Json(new { code = 1001 });
            }
            Check(request.Headers.GetValues("token").Single() == "decode-session", "弹窗授权后携带会话重试上传");
            return Json(new { code = 0, data = "android-result" });
        }));
        using var client = new ProAdminClient();
        await using var queue = new CloudTransferQueue(client, new(), history, _ => true, (_, _) => Task.CompletedTask, decoder,
            decodeLogin: cancellation => { prompted.SetResult(); return login.Task.WaitAsync(cancellation); });
        var job = queue.Jobs.Single(); queue.Retry(job);
        await prompted.Task.WaitAsync(TimeSpan.FromSeconds(5));
        Check(job is { Stage: CloudTransferStage.WaitingDecodeLogin, DecodeId: "" } && !queue.DecodeSignedIn && File.Exists(source),
            "匿名上传遇到 1001 后进入待登录，保留原包");
        login.SetResult("decode-session");
        await queue.Completion;
        Check(job.Stage == CloudTransferStage.Done && uploads == 2 && File.ReadAllBytes(source).SequenceEqual(original) &&
            File.ReadAllText(Path.Combine(job.DecodedDirectory, "logs", "test.log")) == "Synthetic mobile test only.",
            "首次登录后自动解密、下载并解压，原包和可读正文均保留");
    }
    private static async Task CancelDecodeAsync(string root, ProAdminLog log)
    {
        var folder = Path.Combine(root, "cancel"); Directory.CreateDirectory(folder);
        var source = Path.Combine(folder, "test.zip"); File.WriteAllBytes(source, IosZip());
        var history = new ProAdminDownloadHistory(folder); history.Remember(log, source);
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var stopped = false;
        using var client = new ProAdminClient();
        var decoder = Decoder(new Handler(async (_, cancellation) => {
            started.TrySetResult();
            try { await Task.Delay(Timeout.InfiniteTimeSpan, cancellation); return Json(new { code = 0 }); }
            finally { stopped = true; }
        }));
        var queue = new CloudTransferQueue(client, new(), history, _ => true, (_, _) => Task.CompletedTask, decoder);
        queue.Selected([log], folder);
        await started.Task.WaitAsync(TimeSpan.FromSeconds(5));
        await queue.DisposeAsync();
        Check(stopped && !queue.Busy && queue.Jobs.Single() is { Stage: CloudTransferStage.Cancelled, Action: "重试解密" } && File.Exists(source),
            "退出等待解密请求停止，保留完整原包并提供重试，不依赖云端登录");
    }
    private static async Task RegistrationRecoveryAsync(string root, ProAdminLog log)
    {
        var folder = Path.Combine(root, "registration"); Directory.CreateDirectory(folder);
        var source = Path.Combine(folder, "test.zip"); File.WriteAllBytes(source, IosZip());
        var history = new ProAdminDownloadHistory(folder);
        history.Remember(new CloudTransfer { Serial = log.Sn, Directory = folder, Log = log, LocalPath = source,
            DecodeId = "stale-id", Stage = CloudTransferStage.Failed });
        var uploads = 0; var gets = 0; var registers = 0; var prepared = 0; var protectedWork = false;
        using var client = new ProAdminClient();
        MobileLogDecoder NewDecoder() => Decoder(new Handler(async (request, cancellation) => {
            if (request.Method == HttpMethod.Post) { uploads++; await request.Content!.CopyToAsync(Stream.Null, cancellation); return Json(new { code = 0, data = "new-id" }); }
            Check(!request.RequestUri!.Query.Contains("stale-id"), "新原包核验后不复用旧结果编号");
            gets++; return new(HttpStatusCode.OK) { Content = new ByteArrayContent(Zip()) };
        }));
        await using (var rejected = new CloudTransferQueue(client, new(), history, _ => true, (_, _) => Task.CompletedTask, NewDecoder(),
            activity: (_, enabled) => { protectedWork = enabled; return Task.CompletedTask; },
            register: _ => { registers++; return Task.CompletedTask; },
            prepare: _ => throw new IOException("原包已变化，旧产物仍存在")))
        {
            rejected.Retry(rejected.Jobs.Single()); await rejected.Completion;
            Check(rejected.Jobs.Single() is { Status: "登记失败", Warning: "", Error: "原包已变化，旧产物仍存在" } && registers == 0 && uploads == 0 && !protectedWork,
                "初始登记失败不上传、不在 finally 重复登记或伪造服务故障，活动保护正常释放");
        }
        await using (var queue = new CloudTransferQueue(client, new(), new(folder), _ => true, (_, _) => Task.CompletedTask, NewDecoder(),
            activity: (_, enabled) => { protectedWork = enabled; return Task.CompletedTask; },
            register: _ => { registers++; throw new IOException("测试登记存储暂不可写"); },
            prepare: _ => { prepared++; return Task.FromResult(new ClientArtifactBegin(true, "", "")); }))
        {
            var job = queue.Jobs.Single(); queue.Retry(job); await queue.Completion;
            Check(job is { RegistrationPending: true, Status: "已解密 · 待登记", Action: "重试登记" } &&
                Directory.Exists(job.DecodedDirectory) && uploads == 1 && gets == 1 && registers == 1 && !protectedWork,
                "真实处理成功而最终登记失败时保留结果，单独标记待登记并提供重试登记");
        }
        await using (var resumed = new CloudTransferQueue(client, new(), new(folder), _ => true, (_, _) => Task.CompletedTask, NewDecoder(),
            register: _ => { registers++; return Task.CompletedTask; }, prepare: _ => throw new Exception("补登记不得重新核验并清空未登记产物")))
        {
            var job = resumed.Jobs.Single();
            Check(job.RegistrationPending && job.Action == "重试登记" && job.Warning.Contains("测试登记"), "重启保留待登记标记及实际原因，启动不自动处理");
            resumed.Retry(job); await resumed.Completion;
            Check(job is { Stage: CloudTransferStage.Done, RegistrationPending: false, Warning: "" } && registers == 2 && prepared == 1 && uploads == 1 && gets == 1,
                "补登记成功不重复上传、下载或解压，并清除旧警告");
        }
        // 重新下载到同一路径时，历史中的解密编号和产物关联也必须清空。
        var stale = new CloudTransfer { Serial = log.Sn, Directory = folder, Log = log, LocalPath = source, DecodeId = "stale-id", Stage = CloudTransferStage.Failed };
        history.Remember(stale); File.Delete(source);
        using var signedIn = new ProAdminClient(new Handler((request, _) => Task.FromResult(request.RequestUri!.AbsolutePath.EndsWith("getInfo")
            ? Json(new { code = 200, user = new { userName = "test" }, permissions = new[] { "oss:log:url" } })
            : Json(new { code = 200, data = "https://synthetic.example/test.zip" }))));
        await signedIn.SignInAsync("synthetic", CancellationToken.None);
        var downloader = new ProAdminDownload(new Handler((_, _) => Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK) { Content = new ByteArrayContent(IosZip()) })));
        await using var redownload = new CloudTransferQueue(signedIn, downloader, new(folder), _ => true, (_, _) => Task.CompletedTask, NewDecoder());
        redownload.Retry(redownload.Jobs.Single()); await redownload.Completion;
        Check(redownload.Jobs.Single() is { Stage: CloudTransferStage.Done, DecodeId: "new-id" } && uploads == 2, "同名重新下载强制丢弃旧服务编号，正常解密新原包");
    }
}
