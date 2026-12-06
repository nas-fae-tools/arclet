namespace Ugreen.Desktop;

internal enum CloudTransferStage { Querying, Waiting, Downloading, Submitting, Submitted, Done, Failed, Cancelled,
    WaitingDecode, Uploading, Decrypting, FetchingResult, Extracting, PendingResume, Missing, Registering, WaitingDecodeLogin }

internal sealed record ClientArtifactBegin(bool ResetDecode, string ResultArchive, string Output);

// 这是本次会话的下载状态，不是 Go 任务；只有核心确认的任务才能提供报告与文件操作。
internal sealed class CloudTransfer
{
    public string ViewId { get; } = Guid.NewGuid().ToString("N");
    public required string Serial { get; init; }
    // 新下载取交接时的位置，已有完整文件取历史位置；开始本地工作后不再跟随默认设置变化。
    public required string Directory { get; set; }
    public int QueryDays { get; init; } = 1;
    public ProAdminLog? Log { get; set; }
    public string LocalPath { get; set; } = "";
    public string CoreTaskId { get; set; } = "";
    public bool CorePersisted { get; set; }
    public bool RegistrationPending { get; set; }
    internal bool ArtifactsReady { get; set; }
    internal int Attempt { get; set; }
    public string DecodeId { get; set; } = "";
    public string DecodedArchive { get; set; } = "";
    public string DecodedDirectory { get; set; } = "";
    public DateTimeOffset Time { get; init; } = DateTimeOffset.Now;
    public bool NeedsCore => Log?.CanAnalyze == true || Log?.CanExtract == true;
    public bool NeedsExtract => Log?.CanExtract == true;
    public bool NeedsDecode => Log?.DecodeType != null;
    public CloudTransferStage Stage { get; set; }
    public string Status { get; set; } = "等待下载";
    public string Error { get; set; } = "";
    public string Warning { get; set; } = "";
    public bool CancelRequested { get; set; }
    public long Received { get; private set; }
    public long? Total { get; private set; }
    public double? DownloadProgress => Stage is (CloudTransferStage.Downloading or CloudTransferStage.Uploading or CloudTransferStage.FetchingResult) && Total is > 0 ? Math.Clamp((double)Received / Total.Value, 0, 1) : null;
    public void ReportProgress(ProAdminProgress progress)
    {
        Received = progress.Received; Total = progress.Total;
        Status = Total is > 0 ? $"下载中 {100d * DownloadProgress:F0}% · {Received / 1048576d:F1}/{Total / 1048576d:F1} MiB"
            : $"下载中 · {Received / 1048576d:F1} MiB";
    }
    public void ResetProgress() { Received = 0; Total = null; }
    public void ReportDecodeProgress(MobileDecodeProgress progress)
    {
        // Progress 回调可能排队至下一阶段之后；迟到的上传进度不能把获取结果回退为上传中。
        if (!Active || progress.Stage != Stage && !(Stage == CloudTransferStage.Uploading && progress.Stage == CloudTransferStage.Decrypting)) return;
        Stage = progress.Stage; Received = progress.Received; Total = progress.Total;
        var label = Stage switch { CloudTransferStage.Uploading => "上传中", CloudTransferStage.Decrypting => "解密中", CloudTransferStage.Extracting => "解压中", _ => "获取结果" };
        Status = Total is > 0 ? $"{label} {100d * DownloadProgress:F0}% · {Received / 1048576d:F1}/{Total / 1048576d:F1} MiB" : label;
    }
    public bool Active => Stage is CloudTransferStage.Querying or CloudTransferStage.Waiting or CloudTransferStage.Downloading or CloudTransferStage.Submitting
        or CloudTransferStage.WaitingDecode or CloudTransferStage.Uploading or CloudTransferStage.Decrypting or CloudTransferStage.FetchingResult or CloudTransferStage.Extracting or CloudTransferStage.Registering or CloudTransferStage.WaitingDecodeLogin;
    public bool CanCancel => Active && Stage is not (CloudTransferStage.Submitting or CloudTransferStage.Registering);
    public bool CanRetry => Stage is CloudTransferStage.Failed or CloudTransferStage.Cancelled or CloudTransferStage.PendingResume or CloudTransferStage.Missing;
    public string Name => Log?.Name ?? Serial;
    public string Action => CanRetry && RegistrationPending ? "重试登记" : CanRetry && NeedsExtract && File.Exists(LocalPath) ? "解压" : CanCancel ? "取消" : CanRetry ? NeedsDecode && File.Exists(DecodedArchive) ? "重试解压" : File.Exists(LocalPath) ? NeedsDecode ? "重试解密" : Log?.CanAnalyze == true ? "重试分析" : "继续处理" : Log == null ? "重试查询" : "重试下载"
        : Stage == CloudTransferStage.Done && (NeedsDecode ? System.IO.Directory.Exists(DecodedDirectory) : File.Exists(LocalPath)) ? "打开目录" : "";
    public string OpenDirectory => NeedsDecode && System.IO.Directory.Exists(DecodedDirectory) ? DecodedDirectory : Path.GetDirectoryName(LocalPath) ?? "";
    public bool MatchesCore(string source) => (NeedsCore || Log is { LogType.Length: 0, ClientType.Length: 0 }) && (Stage is (CloudTransferStage.Submitted or CloudTransferStage.Done) || NeedsExtract && Stage == CloudTransferStage.PendingResume) && LocalPath.Length > 0 && !string.IsNullOrWhiteSpace(source) &&
        string.Equals(Path.GetFullPath(source), Path.GetFullPath(LocalPath), StringComparison.OrdinalIgnoreCase);
    public void BindCore(IEnumerable<(string Id, string Source)> tasks)
    {
        if (CoreTaskId.Length > 0) return; // 已接续的核心任务被移除后，不重新冒出下载行。
        CoreTaskId = tasks.FirstOrDefault(t => MatchesCore(t.Source)).Id ?? "";
    }
}

internal static class CloudLogDefaults
{
    public static bool ValidDays(int days) => days is 1 or 3 or 7;
    public static bool ValidType(string type) => type is "firmware" or "" or "client" or "player";
    // WinUI 对空 Tag 的解析不能作为“全部类型”的可靠身份；统一按已有选项顺序取值。
    public static string TypeForIndex(int index) => index switch { 1 => "", 2 => "client", 3 => "player", _ => "firmware" };
    public static (DateOnly From, DateOnly To) Dates(int days, DateTimeOffset now)
    {
        var today = DateOnly.FromDateTime(TimeZoneInfo.ConvertTimeBySystemTimeZoneId(now, "China Standard Time").Date);
        return (today.AddDays(1 - (ValidDays(days) ? days : 1)), today);
    }
    // 用于小窗的有限列表视口，结果为空时只留一行反馈，不预留整页空间。
    public static double ListHeight(int count) => Math.Min(Math.Max(count, 0), 6) * 56;
}

/// <summary>
/// 主窗口持有下载生命周期；选择窗口只交接不可变参数，关闭它不影响传输。
/// 同一批次串行，取消和退出等待所有流关闭；完整文件先登记，再提交核心去重队列。
/// </summary>
internal sealed class CloudTransferQueue : IAsyncDisposable
{
    private readonly ProAdminClient _client;
    private readonly ProAdminDownload _downloads;
    private readonly ProAdminDownloadHistory _history;
    private readonly MobileLogDecoder _decoder;
    private readonly Func<string, bool> _validRoot;
    private readonly Func<string, bool, Task> _enqueue;
    private readonly Func<string, bool, Task>? _activity;
    private readonly Func<CloudTransfer, Task>? _register;
    private readonly Func<CloudTransfer, Task<ClientArtifactBegin>>? _prepare;
    private readonly Func<CancellationToken, Task<string?>>? _decodeLogin;
    private bool _decodeLoginDismissed;
    internal bool DecodeSignedIn => _decoder.HasAuthorizedSession;
    internal event Action? DecodeSessionChanged;
    internal event Action? CloudSessionExpired;
    private CancellationTokenSource? _batch, _current;
    private CloudTransfer? _active;
    public List<CloudTransfer> Jobs { get; } = [];
    public bool Busy => _batch != null;
    public Task Completion { get; private set; } = Task.CompletedTask;
    public event Action? Changed;

    public CloudTransferQueue(ProAdminClient client, ProAdminDownload downloads, ProAdminDownloadHistory history,
        Func<string, bool> validRoot, Func<string, bool, Task> enqueue, MobileLogDecoder? decoder = null, Func<string, bool, Task>? activity = null, Func<CloudTransfer, Task>? register = null,
        Func<CloudTransfer, Task<ClientArtifactBegin>>? prepare = null, Func<CancellationToken, Task<string?>>? decodeLogin = null)
    {
        _client = client; _downloads = downloads; _history = history; _validRoot = validRoot; _enqueue = enqueue; _decoder = decoder ?? new(); _activity = activity; _register = register; _prepare = prepare;
        _decodeLogin = decodeLogin;
        foreach (var entry in history.Visible)
        {
            // 固件仍由核心历史恢复；客户端下载记录只恢复展示，不在启动时重新上传。
            if (entry.Stage == CloudTransferStage.Submitted && entry.Log?.CanAnalyze == true ||
                entry.Stage == CloudTransferStage.Done && entry.Log?.CanAnalyze == true) continue;
            var log = entry.Log ?? new ProAdminLog(entry.Id, entry.Serial, Path.GetFileName(entry.LocalPath), "", "", "", "");
            var job = new CloudTransfer { Serial = entry.Serial, Directory = entry.Directory.Length > 0 ? entry.Directory : Path.GetDirectoryName(entry.LocalPath)!, Log = log,
                LocalPath = entry.LocalPath, DecodeId = entry.DecodeId, DecodedArchive = entry.DecodedArchive, DecodedDirectory = entry.DecodedDirectory,
                Time = entry.DownloadedAt, Stage = entry.Stage, Status = entry.Status, Error = entry.Error, Warning = entry.Warning, RegistrationPending = entry.RegistrationPending };
            if (job.NeedsDecode && entry.Stage == CloudTransferStage.Done ? !System.IO.Directory.Exists(job.DecodedDirectory) : !File.Exists(job.LocalPath))
            { job.Stage = CloudTransferStage.Missing; job.Status = "文件不存在"; }
            else if (job.Active || entry.Stage == CloudTransferStage.Submitted)
            { job.Stage = CloudTransferStage.PendingResume; job.Status = "待继续"; }
            if (job.NeedsExtract && job.Stage is (CloudTransferStage.Done or CloudTransferStage.PendingResume)) { job.Stage = CloudTransferStage.PendingResume; job.Status = "待解压"; }
            Jobs.Add(job);
        }
    }

    public void Latest(string serial, int days, string directory) => Begin([new() {
        Serial = serial.Trim(), Directory = directory, QueryDays = days, Stage = CloudTransferStage.Querying, Status = "查询最新固件日志…"
    }]);
    public void Selected(IEnumerable<ProAdminLog> logs, string directory) => Begin(logs.Select(log => new CloudTransfer {
        Serial = log.Sn, Directory = directory, Log = log, Stage = CloudTransferStage.Waiting
    }).ToArray());
    public void Retry(CloudTransfer job)
    {
        if (!job.CanRetry) return;
        Begin([job]);
    }
    public void Cancel(CloudTransfer job)
    {
        if (!job.CanCancel) return;
        job.CancelRequested = true;
        if (_active == job) _current?.Cancel();
        else { job.Stage = CloudTransferStage.Cancelled; job.Status = "操作已取消"; SaveJob(job); }
        Changed?.Invoke();
    }
    public void ArtifactsRemoved(IEnumerable<string> paths)
    {
        var removed = paths.Select(Path.GetFullPath).ToArray();
        bool Deleted(string path) => path.Length > 0 && removed.Any(p => string.Equals(p, path, StringComparison.OrdinalIgnoreCase) ||
            Path.GetFullPath(path).StartsWith(p.TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase));
        foreach (var job in Jobs.Where(j => !j.Active && (j.NeedsDecode || j.NeedsExtract)).ToArray())
        {
            var resultGone = !System.IO.Directory.Exists(job.DecodedDirectory);
            if (resultGone && (Deleted(job.DecodedDirectory) || !File.Exists(job.LocalPath) && Deleted(job.LocalPath) ||
                !File.Exists(job.DecodedArchive) && Deleted(job.DecodedArchive))) Remove(job);
        }
    }
    public void Remove(CloudTransfer job)
    {
        if (job.Active) return;
        _history.Remember(job, hidden: true); Jobs.Remove(job); Changed?.Invoke();
    }
    private void Begin(CloudTransfer[] jobs)
    {
        if (Busy) throw new IOException("已有云端下载正在处理，请完成后重试。");
        if (jobs.Length == 0) throw new IOException("请先勾选要下载的日志。");
        _batch = new();
        _decodeLoginDismissed = false;
        for (var index = 0; index < jobs.Length; index++)
        {
            var job = jobs[index];
            if (job.Log is { } log && Jobs.FirstOrDefault(j => j != job && j.Log?.Id == log.Id && j.Serial.Equals(log.Sn, StringComparison.OrdinalIgnoreCase)) is { } existing)
            {
                if (File.Exists(existing.LocalPath) || File.Exists(existing.DecodedArchive) || System.IO.Directory.Exists(existing.DecodedDirectory) ||
                    string.Equals(existing.Directory, job.Directory, StringComparison.OrdinalIgnoreCase))
                { jobs[index] = job = existing; job.Log = log; }
                else Jobs.Remove(existing); // 无完整文件的新下载使用当前位置；点击历史任务重试仍直接使用原任务。
            }
            if (job.Log is { } selected && job.LocalPath.Length == 0 && _history.Find(selected) is { } saved)
            {
                job.LocalPath = saved.LocalPath; job.DecodeId = saved.DecodeId;
                job.DecodedArchive = saved.DecodedArchive; job.DecodedDirectory = saved.DecodedDirectory;
                if (File.Exists(saved.LocalPath) || File.Exists(saved.DecodedArchive) || System.IO.Directory.Exists(saved.DecodedDirectory))
                    job.Directory = saved.Directory.Length > 0 ? saved.Directory : Path.GetDirectoryName(saved.LocalPath)!;
            }
            job.CancelRequested = false; job.Error = ""; job.ArtifactsReady = false; job.Attempt++;
            job.ResetProgress();
            job.Warning = _history.ReadError;
            job.Stage = job.Log == null ? CloudTransferStage.Querying : CloudTransferStage.Waiting;
            job.Status = job.RegistrationPending ? "等待登记" : job.Log == null ? "查询最新固件日志…" : File.Exists(job.LocalPath) ? job.NeedsDecode ? "等待解密" : job.NeedsExtract ? "等待解压" : job.Log.CanAnalyze ? "等待分析" : "等待处理" : "等待下载";
            if (!Jobs.Contains(job)) Jobs.Add(job);
            SaveJob(job);
        }
        Completion = RunAsync(jobs, _batch.Token);
        Changed?.Invoke();
    }
    private async Task RunAsync(CloudTransfer[] jobs, CancellationToken cancellation)
    {
        // 确保交接同步完成，调用方可立即关闭选择窗口并展示主窗口。
        await Task.Yield();
        try
        {
            foreach (var job in jobs)
            {
                if (job.CancelRequested) continue;
                _active = job;
                using var current = CancellationTokenSource.CreateLinkedTokenSource(cancellation);
                _current = current;
                string? protectedRoot = null;
                try
                {
                    if (_activity != null) { await _activity(job.Directory, true); protectedRoot = job.Directory; }
                    current.Token.ThrowIfCancellationRequested();
                    if (job.Log == null)
                    {
                        job.Stage = CloudTransferStage.Querying; Changed?.Invoke();
                        var dates = CloudLogDefaults.Dates(job.QueryDays, DateTimeOffset.UtcNow);
                        var logs = await _client.QueryAsync(job.Serial, dates.From, dates.To, "firmware", current.Token);
                        current.Token.ThrowIfCancellationRequested();
                        job.Log = ProAdminLog.LatestFirmware(logs);
                        var existingPath = job.Log == null ? null : _history.ExistingPath(job.Log);
                        if (job.Log == null || existingPath != null)
                        {
                            // 查询反馈也会落盘，必须保留已下载的真实路径，不能用空路径覆盖去重记录。
                            job.LocalPath = existingPath ?? "";
                            if (existingPath != null)
                                job.Directory = _history.Find(job.Log!) is { Directory.Length: > 0 } saved ? saved.Directory : Path.GetDirectoryName(existingPath)!;
                            job.Status = job.Log == null ? $"近 {job.QueryDays} 天无固件日志" : "暂无新固件日志";
                            job.Stage = CloudTransferStage.Done; Changed?.Invoke(); continue;
                        }
                    }
                    await DownloadAsync(job, jobs.Length > 1, current.Token);
                }
                catch (OperationCanceledException)
                {
                    var complete = File.Exists(job.LocalPath);
                    job.Stage = complete && !job.NeedsCore && !job.NeedsDecode ? CloudTransferStage.Done : CloudTransferStage.Cancelled;
                    job.Status = complete && job.NeedsExtract ? "已取消，原包已保留" : complete ? job.NeedsDecode ? "已取消，原包已保留" : job.Log?.CanAnalyze == false ? "已下载" : "已下载，待分析" : "下载已取消";
                }
                catch (Exception ex)
                {
                    var failedStage = job.Stage;
                    job.Stage = CloudTransferStage.Failed;
                    job.Status = failedStage switch {
                        CloudTransferStage.WaitingDecode or CloudTransferStage.Registering => "登记失败",
                        CloudTransferStage.WaitingDecodeLogin => "等待解密登录",
                        CloudTransferStage.Uploading => "上传失败", CloudTransferStage.Decrypting => "解密失败",
                        CloudTransferStage.FetchingResult => "获取结果失败", CloudTransferStage.Extracting => "解压失败",
                        CloudTransferStage.Downloading => "下载失败", CloudTransferStage.Querying => "查询失败",
                        _ => File.Exists(job.LocalPath) && job.Log?.CanAnalyze == true ? "已下载，待分析" : "云端操作失败" };
                    job.Error = ex is IOException ? ex.Message : "操作失败，请检查网络和目录权限后重试。";
                    if (ex is ProAdminAuthenticationException) CloudSessionExpired?.Invoke();
                }
                finally
                {
                    if (protectedRoot != null || job.ArtifactsReady)
                    {
                        try
                        {
                            if (job.NeedsDecode && job.ArtifactsReady && _register != null)
                            {
                                // 处理已经成功时，登记失败只阻止登记完成，不回退解密阶段。
                                job.RegistrationPending = job.Stage == CloudTransferStage.Done;
                                if (job.RegistrationPending) { job.Stage = CloudTransferStage.Registering; job.Status = "登记结果"; Changed?.Invoke(); }
                                await _register(job);
                                if (job.RegistrationPending) { job.RegistrationPending = false; job.Stage = CloudTransferStage.Done; job.Status = "已解密"; }
                            }
                        }
                        catch (Exception ex)
                        {
                            AddWarning(job, "产物登记未完成：" + ex.Message);
                            if (job.RegistrationPending) { job.Stage = CloudTransferStage.PendingResume; job.Status = "已解密 · 待登记"; }
                        }
                        finally
                        {
                            try { if (_activity != null && protectedRoot != null) await _activity(protectedRoot, false); }
                            catch (Exception ex) { AddWarning(job, "活动保护释放未完成：" + ex.Message); }
                        }
                    }
                    SaveJob(job);
                    _current = null; _active = null; Changed?.Invoke();
                }
            }
        }
        finally { _batch?.Dispose(); _batch = null; Changed?.Invoke(); }
    }
    private async Task DownloadAsync(CloudTransfer job, bool batch, CancellationToken cancellation)
    {
        if (!_validRoot(job.Directory) || !System.IO.Directory.Exists(job.Directory))
            throw new IOException("监控目录已移除或不可用，请在设置中检查目录后重试。");
        var log = job.Log!;
        if (job.RegistrationPending && System.IO.Directory.Exists(job.DecodedDirectory))
        {
            job.Stage = CloudTransferStage.Done; job.Status = "已解密"; job.ArtifactsReady = true;
            return; // finally 仅补登记，不清除尚未登记的本次完整产物。
        }
        job.RegistrationPending = false;
        if (!File.Exists(job.LocalPath)) job.LocalPath = _history.ExistingPath(log) ?? "";
        if (!File.Exists(job.LocalPath))
        {
            job.Stage = CloudTransferStage.Downloading; job.Status = "正在获取下载地址…"; Changed?.Invoke();
            var url = await _client.DownloadUrlAsync(log, cancellation);
            var active = true;
            var progress = new Progress<ProAdminProgress>(p => {
                if (!active || cancellation.IsCancellationRequested) return;
                job.ReportProgress(p);
                Changed?.Invoke();
            });
            try { job.LocalPath = await _downloads.DownloadAsync(url, log, job.Directory, progress, cancellation); }
            finally { active = false; }
            // 路径相同也可能是清理后重新下载的新文件，绝不能继承旧服务结果关联。
            job.DecodeId = job.DecodedArchive = job.DecodedDirectory = "";
            try { _history.Remember(log, job.LocalPath); }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            { job.Warning = "下载记录保存失败，完整文件已保留；请检查数据目录权限。"; }
        }
        cancellation.ThrowIfCancellationRequested();
        if (job.NeedsDecode)
        {
            job.Stage = CloudTransferStage.WaitingDecode; job.Status = "核验本地日志"; SaveJob(job); Changed?.Invoke();
            if (_prepare != null)
            {
                var prepared = await _prepare(job);
                if (prepared.ResetDecode) job.DecodeId = "";
                job.DecodedArchive = prepared.ResultArchive; job.DecodedDirectory = prepared.Output;
            }
            else if (_register != null) await _register(job);
            job.ArtifactsReady = true;
            cancellation.ThrowIfCancellationRequested();
            SaveJob(job);
            if (System.IO.Directory.Exists(job.DecodedDirectory)) { job.Stage = CloudTransferStage.Done; job.Status = "已解密"; }
            else await DecodeAsync(job, cancellation);
        }
        else if (job.NeedsCore)
        {
            job.Stage = CloudTransferStage.Submitting; job.Status = job.NeedsExtract ? "等待解压" : "等待分析"; Changed?.Invoke();
            await _enqueue(job.LocalPath, batch);
            job.Stage = CloudTransferStage.Submitted; job.Status = job.NeedsExtract ? "等待解压" : "等待分析";
        }
        else { job.Stage = CloudTransferStage.Done; job.Status = "已下载"; }
        Changed?.Invoke();
    }
    private void SaveJob(CloudTransfer job)
    {
        try { _history.Remember(job, hidden: job.CorePersisted); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        { job.Warning = "处理记录保存失败，完整文件已保留，请检查数据目录权限。"; }
    }
    private static void AddWarning(CloudTransfer job, string message)
    {
        if (job.Error == message || job.Warning.Split('\n').Contains(message)) return;
        job.Warning = job.Warning.Length == 0 ? message : job.Warning + "\n" + message;
    }
    private async Task DecodeAsync(CloudTransfer job, CancellationToken cancellation)
    {
        var active = true;
        var progress = new Progress<MobileDecodeProgress>(p => {
            if (!active || cancellation.IsCancellationRequested) return;
            job.ReportDecodeProgress(p); Changed?.Invoke();
        });
        try
        {
            if (!File.Exists(job.DecodedArchive))
            {
                if (job.DecodeId.Length == 0)
                {
                    job.Stage = CloudTransferStage.Uploading; job.Status = "上传中"; job.ResetProgress(); Changed?.Invoke();
                    job.DecodeId = await UploadAsync(); SaveJob(job);
                }
                job.Stage = CloudTransferStage.FetchingResult; job.Status = "获取结果"; job.ResetProgress(); Changed?.Invoke();
                try { job.DecodedArchive = await FetchAsync(); }
                catch (MobileDecodeExpiredException)
                {
                    job.DecodeId = ""; SaveJob(job);
                    job.Stage = CloudTransferStage.Uploading; job.Status = "结果已过期，重新上传"; Changed?.Invoke();
                    job.DecodeId = await UploadAsync(); SaveJob(job);
                    job.Stage = CloudTransferStage.FetchingResult; job.Status = "获取结果"; Changed?.Invoke();
                    job.DecodedArchive = await FetchAsync();
                }
                SaveJob(job);
            }
            job.Stage = CloudTransferStage.Extracting; job.Status = "解压中"; job.ResetProgress(); Changed?.Invoke();
            if (!System.IO.Directory.Exists(job.DecodedDirectory))
                job.DecodedDirectory = await _decoder.ExtractAsync(job.DecodedArchive, job.Directory, cancellation, job.Log?.DecodeType == 1 ? job.LocalPath : null);
            job.Stage = CloudTransferStage.Done; job.Status = "已解密";
        }
        catch (HttpRequestException)
        {
            var phase = job.Stage == CloudTransferStage.FetchingResult ? "获取解密结果" : "上传解密日志";
            throw new IOException($"{phase}时连接中断或不可用。请检查内网连接后重试，完整文件已保留。");
        }
        catch (OperationCanceledException) when (!cancellation.IsCancellationRequested)
        {
            var phase = job.Stage == CloudTransferStage.FetchingResult ? "获取解密结果" : "上传或等待解密";
            throw new IOException($"{phase}超时。请稍后重试，完整文件已保留。");
        }
        finally { active = false; }
        Changed?.Invoke();

        Task<string> UploadAsync() => WithDecodeLoginAsync(job,
            () => _decoder.UploadAsync(job.LocalPath, job.Log!, progress, cancellation), cancellation);
        Task<string> FetchAsync() => WithDecodeLoginAsync(job,
            () => _decoder.DownloadAsync(job.DecodeId, job.Directory, Path.GetFileName(job.LocalPath), progress, cancellation), cancellation);
    }

    private async Task<string> WithDecodeLoginAsync(CloudTransfer job, Func<Task<string>> request, CancellationToken cancellation)
    {
        var stage = job.Stage;
        var status = job.Status;
        try { return await request(); }
        catch (MobileDecodeAccessException)
        {
            SetDecodeSession(null);
            if (_decodeLogin == null || _decodeLoginDismissed) throw;
            cancellation.ThrowIfCancellationRequested();
            job.Stage = CloudTransferStage.WaitingDecodeLogin;
            job.Status = "请登录解密服务";
            job.ResetProgress(); Changed?.Invoke();
            var token = await _decodeLogin(cancellation);
            if (token == null) _decodeLoginDismissed = true;
            cancellation.ThrowIfCancellationRequested();
            if (token == null) throw new IOException("解密登录窗口已关闭，请重试解密。原包已保留。");
            SetDecodeSession(token);
            job.Stage = stage;
            job.Status = status;
            Changed?.Invoke();
            try { return await request(); }
            catch (MobileDecodeAccessException)
            {
                SetDecodeSession(null);
                _decodeLoginDismissed = true;
                throw;
            }
        }
    }

    internal void SetDecodeSession(string? token)
    {
        var wasSignedIn = DecodeSignedIn;
        _decoder.SetAuthorizedSession(token);
        if (wasSignedIn != DecodeSignedIn) DecodeSessionChanged?.Invoke();
    }

    public async ValueTask DisposeAsync()
    {
        _batch?.Cancel();
        await Completion;
        _downloads.Dispose();
        _decoder.SetAuthorizedSession(null);
        _decoder.Dispose();
    }
}
