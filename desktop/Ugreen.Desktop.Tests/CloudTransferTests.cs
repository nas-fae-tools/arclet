using System.Net;
using System.Net.Http.Json;
using Ugreen.Desktop;

internal static class CloudTransferTests
{
    private static void Check(bool value, string message) { if (!value) throw new Exception(message); Console.WriteLine(message); }
    private sealed class Handler(Func<HttpRequestMessage, CancellationToken, Task<HttpResponseMessage>> send) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellation) => send(request, cancellation);
    }
    private static HttpResponseMessage Json(object value) => new(HttpStatusCode.OK) { Content = JsonContent.Create(value) };
    private static readonly ProAdminLog Firmware = new("1", "SN001", "logs/diag.tgz", "firmware", "NAS", "tgz", "2026-12-01 10:00:00");

    public static async Task RunAsync()
    {
        CloudPickerTests.Run(Check);
        var progress = new CloudTransfer { Serial = "SN001", Directory = ".", Stage = CloudTransferStage.Downloading };
        progress.ReportProgress(new(1024, 2048));
        Check(progress.DownloadProgress == .5 && progress.Status.Contains("50%"), "悬浮球使用下载字节计算真实进度，与主列表文案一致");
        progress.ReportProgress(new(1024, null));
        Check(progress.DownloadProgress == null && !progress.Status.Contains('%'), "未知总长度不伪造百分比");
        progress.ResetProgress(); progress.Stage = CloudTransferStage.Waiting;
        Check(progress.Received == 0 && progress.Total == null && progress.DownloadProgress == null, "重试和等待阶段清除旧下载进度");
        var today = CloudLogDefaults.Dates(1, DateTimeOffset.Parse("2026-12-01T16:01:00Z"));
        Check(today.From == new DateOnly(2026, 12, 2) && today.From == today.To, "默认 1 天按北京时间当天查询，跨 UTC 日期仍准确");
        Check(CloudLogDefaults.Dates(3, DateTimeOffset.Parse("2026-12-01T08:00:00Z")).From == new DateOnly(2026, 11, 29) &&
            CloudLogDefaults.Dates(7, DateTimeOffset.Parse("2026-12-01T08:00:00Z")).From == new DateOnly(2026, 11, 25), "近 3/7 天包含当天并正确跨月");
        Check(CloudLogDefaults.ListHeight(0) == 0 && CloudLogDefaults.ListHeight(1) == 56 && CloudLogDefaults.ListHeight(6) == 336 && CloudLogDefaults.ListHeight(20) == 336,
            "小窗按 0/1/6 条结果收紧，超过 6 条限制视口高度");
        var root = Path.Combine(Path.GetTempPath(), "ugreen-cloud-transfer-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        // 处理记录会在队列构造时恢复，各场景必须使用独立数据目录。
        string Scenario(string name) { var path = Path.Combine(root, name); Directory.CreateDirectory(path); return path; }
        try { await LifecycleAsync(Scenario("lifecycle")); await CancelAsync(Scenario("cancel")); await LatestAsync(Scenario("latest"));
            await ShutdownAsync(Scenario("shutdown")); await RefreshLatestAsync(Scenario("refresh"));
            await PcHandoffAsync(Scenario("pc")); await DownloadDirectoriesAsync(Scenario("directories")); }
        finally { Directory.Delete(root, true); }
    }
    private static async Task<ProAdminClient> ClientAsync(Func<HttpRequestMessage, CancellationToken, Task<HttpResponseMessage>>? action = null)
    {
        var client = new ProAdminClient(new Handler((request, cancellation) => {
            if (request.RequestUri!.AbsolutePath.EndsWith("getInfo")) return Task.FromResult(Json(new { code = 200, user = new { userName = "tester" }, permissions = new[] { "oss:log:url" } }));
            if (action != null) return action(request, cancellation);
            return Task.FromResult(Json(new { code = 200, data = "https://storage.example/diag.tgz" }));
        }));
        await client.SignInAsync("test-token", CancellationToken.None);
        return client;
    }
    private static ProAdminDownload Downloader(Action? opened = null) => new(new Handler((_, _) => {
        opened?.Invoke(); return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK) { Content = new ByteArrayContent(Enumerable.Repeat((byte)0x1f, 512).ToArray()) });
    }));

    private static async Task LifecycleAsync(string root)
    {
        using var client = await ClientAsync();
        var downloads = 0; var submissions = 0;
        await using var queue = new CloudTransferQueue(client, Downloader(() => downloads++), new(root), _ => true, (path, batch) => {
            submissions++;
            Check(File.Exists(path) && !path.EndsWith(".part"), "主窗口持有的下载在完整文件发布后才提交分析");
            if (submissions == 1) throw new IOException("分析服务暂不可用");
            return Task.CompletedTask;
        });
        queue.Selected([Firmware], root);
        await queue.Completion;
        var job = queue.Jobs.Single();
        Check(job.Stage == CloudTransferStage.Failed && File.Exists(job.LocalPath) && job.Action == "重试分析", "分析提交失败保留完整文件，并明确提供重试分析");
        Check(!job.MatchesCore(job.LocalPath), "提交失败不能用旧分析任务掩盖错误");
        queue.Retry(job); await queue.Completion;
        Check(downloads == 1 && submissions == 2 && job.Stage == CloudTransferStage.Submitted, "重试分析复用完整文件，不重新下载");
        Check(job.MatchesCore(job.LocalPath.ToUpperInvariant()) && !job.MatchesCore(Path.Combine(root, "other.tgz")), "核心接续仅匹配相同完整本地路径，兼容 Windows 大小写");
        Check(job.CoreTaskId.Length == 0 && job.ViewId.Length > 0, "下载条目只有前端展示编号，不伪造核心任务编号");
        job.BindCore([("other", Path.Combine(root, "different.tgz")), ("real-core", job.LocalPath)]);
        Check(job.CoreTaskId == "real-core", "监控先接收或显式提交均按真实路径接续同一核心任务");
        job.BindCore([]);
        Check(job.CoreTaskId == "real-core", "核心任务移除后不重新显示已接续的下载条目");
        job.Stage = CloudTransferStage.Submitting;
        Check(!job.CanCancel && job.Action.Length == 0, "核心接收期间不展示无法保证生效的下载取消操作");
        job.Stage = CloudTransferStage.Done;
        Check(job.Action == "打开目录", "仅下载完成的文件可在主列表打开目录");
    }
    private static async Task CancelAsync(string root)
    {
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var client = await ClientAsync(async (_, cancellation) => {
            started.TrySetResult(); await Task.Delay(Timeout.Infinite, cancellation); return Json(new { code = 200 });
        });
        await using var queue = new CloudTransferQueue(client, Downloader(), new(root), _ => true, (_, _) => Task.CompletedTask);
        queue.Selected([Firmware with { Id = "cancel-1" }, Firmware with { Id = "cancel-2" }], root);
        await started.Task.WaitAsync(TimeSpan.FromSeconds(5));
        try { queue.Selected([Firmware], root); throw new Exception("重复批次未被拒绝"); }
        catch (IOException) { Check(queue.Jobs.Count == 2, "下载期间拒绝新批次，已有条目不重复创建"); }
        queue.Cancel(queue.Jobs[1]); queue.Cancel(queue.Jobs[0]); await queue.Completion;
        Check(queue.Jobs.All(j => j.Stage == CloudTransferStage.Cancelled) && !queue.Busy, "可取消当前及等待下载项，返回后批次和网络请求均已结束");
        Check(!Directory.GetFiles(root, "*.part").Any(), "取消不留下未完成临时包");
    }
    private static async Task PcHandoffAsync(string root)
    {
        using var client = await ClientAsync();
        var history = new ProAdminDownloadHistory(root);
        var log = new ProAdminLog("pc", "SN001", "logs/mac.zip", "client", "PC", "MACOS_CLIENT_LOG", "2026-12-02 09:07:18");
        var source = Path.Combine(root, "mac.zip"); File.WriteAllText(source, "isolated complete package");
        history.Remember(log, source);
        var steps = new List<string>(); var submitted = 0;
        await using var queue = new CloudTransferQueue(client, Downloader(() => throw new Exception("不应重复下载")), history, _ => true,
            (path, _) => { Check(path == source, "旧 PC 记录按真实源路径交接核心"); submitted++; steps.Add("enqueue"); return Task.CompletedTask; },
            activity: (_, enabled) => { steps.Add(enabled ? "protect" : "release"); return Task.CompletedTask; });
        var job = queue.Jobs.Single();
        Check(submitted == 0 && job.Status == "待解压" && job.Action == "解压" && job.CanRetry, "旧版已下载 PC 记录只提供解压入口，启动不自动处理");
        queue.Retry(job); await queue.Completion;
        Check(submitted == 1 && job.Stage == CloudTransferStage.Submitted && job.Status == "等待解压" && steps.SequenceEqual(new[] { "protect", "enqueue", "release" }),
            "PC 复用完整原包，活动保护覆盖核心交接，完整结束后释放");
        job.BindCore([("real-pc-core", source)]);
        Check(job.CoreTaskId == "real-pc-core" && job.Log!.TypeLabel == "macOS", "PC 按真实核心任务接续同一行并保留 macOS 类型");
        var done = new CloudTransfer { Serial = "SN001", Directory = root, Log = log, LocalPath = source, Stage = CloudTransferStage.Submitted };
        history.Remember(done);
        await using var restarted = new CloudTransferQueue(client, Downloader(), new(root), _ => true, (_, _) => Task.CompletedTask);
        Check(restarted.Jobs.Single().Action == "解压", "已交接但核心尚未持久确认的 PC 重启保留本地解压入口");
        var pending = restarted.Jobs.Single(); pending.BindCore([("restored-core", source)]);
        Check(pending.CoreTaskId == "restored-core", "重启待继续行仍可被真实核心历史接续");
        done.CorePersisted = true; history.Remember(done, hidden: true);
        await using var confirmed = new CloudTransferQueue(client, Downloader(), new(root), _ => true, (_, _) => Task.CompletedTask);
        Check(confirmed.Jobs.Count == 0, "核心确认持久化后下载行隐藏，重启由核心历史唯一恢复");
    }
    private static async Task LatestAsync(string root)
    {
        string? query = null;
        using var client = await ClientAsync((request, _) => {
            query = Uri.UnescapeDataString(request.RequestUri!.Query);
            return Task.FromResult(Json(new { code = 200, data = new { data = Array.Empty<object>() } }));
        });
        await using var queue = new CloudTransferQueue(client, Downloader(), new(root), _ => true, (_, _) => throw new Exception("无日志不应分析"));
        queue.Latest("SN001", 1, root);
        Check(queue.Jobs.Single().Stage == CloudTransferStage.Querying, "交接后立即在主列表显示查询状态，无需选择窗口继续存活");
        await queue.Completion;
        Check(query!.Contains("logType=firmware") && query.Contains("sn=SN001") && queue.Jobs.Single().Status == "近 1 天无固件日志", "一键下载始终查询固件，无结果在主列表保留明确状态");
    }
    private static async Task ShutdownAsync(string root)
    {
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var stopped = false;
        using var client = await ClientAsync(async (_, cancellation) => {
            started.TrySetResult();
            try { await Task.Delay(Timeout.Infinite, cancellation); return Json(new { code = 200 }); }
            finally { stopped = true; }
        });
        var queue = new CloudTransferQueue(client, Downloader(), new(root), _ => true, (_, _) => Task.CompletedTask);
        queue.Selected([Firmware with { Id = "shutdown" }, Firmware with { Id = "waiting" }], root);
        await started.Task.WaitAsync(TimeSpan.FromSeconds(5));
        await queue.DisposeAsync();
        Check(stopped && !queue.Busy && queue.Jobs.All(j => j.Stage == CloudTransferStage.Cancelled), "退出等待活动网络请求结束，并取消后续等待项，不遗留继续写文件的任务");
    }
    private static async Task RefreshLatestAsync(string root)
    {
        var log = Firmware with { Id = "already", FilePath = "logs/already.tgz" };
        var existing = Path.Combine(root, "already.tgz"); File.WriteAllText(existing, "complete");
        var history = new ProAdminDownloadHistory(root); history.Remember(log, existing);
        var requests = 0; var downloads = 0; var enqueued = 0;
        using var client = await ClientAsync((request, _) => {
            if (request.RequestUri!.AbsolutePath.EndsWith("/url")) return Task.FromResult(Json(new { code = 200, data = "https://storage.example/later.tgz" }));
            requests++;
            var id = requests == 1 ? "already" : "later";
            return Task.FromResult(Json(new { code = 200, data = new { data = new[] { new { id, sn = "SN001", filePath = "logs/already.tgz", logType = "firmware", createTime = "2026-12-01 11:00:00" } } } }));
        });
        var selectedRoot = Path.Combine(root, "new-default"); Directory.CreateDirectory(selectedRoot);
        var protection = new List<(string Root, bool Enabled)>();
        await using var queue = new CloudTransferQueue(client, Downloader(() => downloads++), history, _ => true, (_, _) => { enqueued++; return Task.CompletedTask; },
            activity: (path, enabled) => { protection.Add((path, enabled)); return Task.CompletedTask; });
        queue.Latest("SN001", 1, selectedRoot); await queue.Completion;
        Check(queue.Jobs[0].Status == "暂无新固件日志" && downloads == 0 && enqueued == 0, "最新已下载时在主列表反馈，无重复传输或分析");
        Check(history.Find(log)!.Directory == root && protection.SequenceEqual(new[] { (selectedRoot, true), (selectedRoot, false) }),
            "修改默认位置后查询已下载日志仍记录原目录，并准确释放查询时登记的活动保护");
        Check(new ProAdminDownloadHistory(root).ExistingPath(log) == existing, "暂无新日志反馈落盘后仍保留原包路径，重启不会丢失下载去重");
        queue.Latest("SN001", 1, root); await queue.Completion;
        Check(requests == 2 && downloads == 1 && enqueued == 1 && queue.Jobs[1].Stage == CloudTransferStage.Submitted, "再次下载实时查询，后来上传的新记录可正常下载并提交分析");
    }

    private static async Task DownloadDirectoriesAsync(string root)
    {
        var first = Path.Combine(root, "first"); var second = Path.Combine(root, "second");
        Directory.CreateDirectory(first); Directory.CreateDirectory(second);
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var resume = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var requests = 0; var downloads = 0; var retrySubmissions = 0;
        using var client = await ClientAsync(async (_, cancellation) => {
            if (++requests == 1) { started.TrySetResult(); await resume.Task.WaitAsync(cancellation); }
            return Json(new { code = 200, data = "https://storage.example/diag.tgz" });
        });
        var protection = new List<string>();
        var history = new ProAdminDownloadHistory(root);
        await using var queue = new CloudTransferQueue(client, Downloader(() => downloads++), history,
            path => path == first || path == second, (path, _) => {
                if (Path.GetFileName(path) == "retry.tgz" && retrySubmissions++ == 0) throw new IOException("隔离分析提交失败");
                return Task.CompletedTask;
            }, activity: (path, enabled) => { if (enabled) protection.Add(path); return Task.CompletedTask; });
        var one = Firmware with { Id = "dir-one", FilePath = "one.tgz" };
        var two = Firmware with { Id = "dir-two", FilePath = "two.tgz" };
        var selectedRoot = first;
        queue.Selected([one, two], selectedRoot);
        await started.Task.WaitAsync(TimeSpan.FromSeconds(5));
        selectedRoot = second;
        resume.TrySetResult(); await queue.Completion;
        Check(queue.Jobs.All(job => job.Directory == first && Path.GetDirectoryName(job.LocalPath) == first),
            "批次交接后固定下载目录，默认位置改变不拆散当前及等待项");
        var third = Firmware with { Id = "dir-three", FilePath = "three.tgz" };
        queue.Selected([third], selectedRoot); await queue.Completion;
        Check(queue.Jobs.Last().Directory == second && Path.GetDirectoryName(queue.Jobs.Last().LocalPath) == second,
            "后续新下载使用更改后的默认位置");
        var before = downloads;
        queue.Selected([one], selectedRoot); await queue.Completion;
        Check(downloads == before && queue.Jobs.Single(job => job.Log?.Id == one.Id).Directory == first && protection.Last() == first,
            "再次选择已下载日志复用原文件，活动保护仍覆盖原目录");
        var retry = Firmware with { Id = "dir-retry", FilePath = "retry.tgz" };
        queue.Selected([retry], first); await queue.Completion;
        var failed = queue.Jobs.Last(); before = downloads;
        Check(failed.Stage == CloudTransferStage.Failed && File.Exists(failed.LocalPath), "分析交接失败保留原目录中的完整日志");
        queue.Retry(failed); await queue.Completion;
        Check(downloads == before && failed.Directory == first && failed.Stage == CloudTransferStage.Submitted,
            "历史任务重试继续使用原目录和完整文件，不跟随默认位置变化");
        File.Delete(failed.LocalPath);
        queue.Selected([retry], second); await queue.Completion;
        Check(queue.Jobs.Single(job => job.Log?.Id == retry.Id).Directory == second && Path.GetDirectoryName(history.Find(retry)!.LocalPath) == second,
            "原包已缺失时明确发起新下载使用当前位置，不被旧任务的目录锁住");
    }
}
