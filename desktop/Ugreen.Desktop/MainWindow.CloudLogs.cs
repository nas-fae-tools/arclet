using Microsoft.UI.Xaml;

namespace Ugreen.Desktop;

public sealed partial class MainWindow
{
    private ProAdminWindow? _cloudWindow;
    private CloudTransferQueue? _cloudTransfers;
    private readonly Dictionary<CloudTransfer, TaskItem> _cloudViews = [];
    private bool _lastCloudBusy;
    internal CloudPickerState CloudPicker { get; private set; } = new();
    internal ProAdminDownloadHistory CloudHistory => _cloudHistory ??= new(Backgrounds.DataDirectory);
    private ProAdminDownloadHistory? _cloudHistory;
    internal ProAdminRecentSerials CloudSerials => _cloudSerials ??= new(IsPreview ? null : Backgrounds.DataDirectory);
    private ProAdminRecentSerials? _cloudSerials;
    internal void RememberCloudSerial(string serial)
    {
        try { CloudSerials.Remember(serial, Settings.CloudSerialHistoryLimit); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        { AppendLog("序列号历史未保存，请检查数据目录权限。"); Feedback("序列号历史未保存，本次操作仍将继续。", error: true); }
    }
    private void TrimCloudSerials(int limit)
    {
        if (IsPreview) return;
        try { CloudSerials.Trim(limit); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        { AppendLog("序列号历史数量已更新，但本地记录未能裁剪，请检查数据目录权限。"); }
    }
    internal bool CloudDownloadBusy => _cloudTransfers?.Busy == true;
    // 会话归主窗口，设置负责账号操作；关闭查询窗口不会退出账号或销毁共享客户端。
    internal ProAdminClient CloudClient { get; } = new();
    private ProAdminSessionStore CloudSessionStore => _cloudSessionStore ??= new(Backgrounds.DataDirectory);
    private ProAdminSessionStore? _cloudSessionStore;
    private readonly CancellationTokenSource _cloudLifetime = new();
    private Task? _cloudRestore, _cloudShutdown;
    private ProAdminLoginWindow? _cloudLogin;
    private ProAdminLoginWindow? _decodeLoginWindow;
    private Task _cloudLoginWork = Task.CompletedTask;
    private bool _cloudRestoring, _cloudRemember;
    internal string CloudAccountStatus { get; private set; } = "";
    internal bool CloudRemember => _cloudRemember;
    internal bool CloudAccountBusy => _cloudRestoring || _cloudLogin != null || !_cloudLoginWork.IsCompleted;
    internal bool DecodeLoginOpen => _decodeLoginWindow != null;
    internal bool DecodeSignedIn => _cloudTransfers?.DecodeSignedIn == true;
    internal bool CloudAccountEditable => !CloudBusy && CloudOperationsReady;
    internal bool CloudOperationsReady => !_exiting && !_updateWaiting && !UpdateHandingOff;
    private bool CloudBusy => _cloudWindow?.Busy == true || CloudDownloadBusy || CloudAccountBusy || DecodeLoginOpen;

    private CloudTransferQueue CloudTransfers
    {
        get
        {
            if (_cloudTransfers != null) return _cloudTransfers;
            _cloudTransfers = new(CloudClient, new(), CloudHistory,
                root => WatchFolders.Contains(root, StringComparer.OrdinalIgnoreCase), EnqueueCloudLogAsync, activity: SetClientActivityAsync, register: RegisterClientArtifactsAsync,
                prepare: PrepareClientArtifactsAsync, decodeLogin: cancellation => OpenDecodeLoginAsync(this, ShellRoot.ActualTheme, cancellation));
            _cloudTransfers.Changed += CloudTransfersChanged;
            _cloudTransfers.DecodeSessionChanged += NotifyCloudAccount;
            _cloudTransfers.CloudSessionExpired += ExpireCloudAccount;
            return _cloudTransfers;
        }
    }
    private async Task SetClientActivityAsync(string root, bool enabled) =>
        _ = await CoreRequestAsync("client_activity", new { root, enabled });
    private async Task RegisterClientArtifactsAsync(CloudTransfer job) =>
        _ = await CoreRequestAsync("client_artifacts", new { source = job.LocalPath, result_archive = job.DecodedArchive,
            output = job.DecodedDirectory, platform = job.Log?.TypeLabel, pending = !job.RegistrationPending && job.Stage != CloudTransferStage.Done });
    private async Task<ClientArtifactBegin> PrepareClientArtifactsAsync(CloudTransfer job)
    {
        var result = await CoreRequestAsync("client_artifacts", new { mode = "begin", source = job.LocalPath, platform = job.Log?.TypeLabel });
        return new(result.GetProperty("reset_decode").GetBoolean(), result.GetProperty("result_archive").GetString() ?? "", result.GetProperty("output").GetString() ?? "");
    }
    private async Task RestoreClientArtifactsAsync()
    {
        // 旧记录仅核验和登记；启动不上传、不解压，隐藏记录仍参与安全清理。
        foreach (var entry in CloudHistory.All.ToArray())
        {
            if (entry.Log?.DecodeType == null && entry.Log?.CanExtract != true || entry.LocalPath.Length == 0) continue;
            try { await CoreRequestAsync("client_artifacts", new { source = entry.LocalPath, result_archive = entry.DecodedArchive,
                output = entry.DecodedDirectory, platform = entry.Log.TypeLabel, pending = entry.RegistrationPending || entry.Stage is not (CloudTransferStage.Done or CloudTransferStage.Submitted) }); }
            catch (Exception ex)
            {
                var job = CloudTransfers.Jobs.FirstOrDefault(j => j.Log?.Id == entry.Id && j.Serial == entry.Serial);
                CloudTransfersChanged();
                if (job != null && _cloudViews.TryGetValue(job, out var view))
                    TaskFeedback(view, job.RegistrationPending ? "已解密 · 待登记" : job.Status + " · 待核验", ex.Message);
                else AppendLog($"客户端产物未登记，文件已保留：{ex.Message}");
            }
        }
    }
    private void CloudTransfersChanged()
    {
        if (!DispatcherQueue.HasThreadAccess) { DispatcherQueue.TryEnqueue(CloudTransfersChanged); return; }
        if (_cloudTransfers == null) return;
        var reproject = false;
        foreach (var removed in _cloudViews.Keys.Where(j => !_cloudTransfers.Jobs.Contains(j)).ToArray())
        { _cloudViews.Remove(removed); reproject = true; }
        foreach (var job in _cloudTransfers.Jobs)
        {
            if (!_cloudViews.TryGetValue(job, out var view))
            { view = new TaskItem { Id = "", Cloud = job, DeviceSerial = job.Serial }; _cloudViews.Add(job, view); reproject = true; }
            var state = job.Stage is CloudTransferStage.Waiting or CloudTransferStage.Submitted ? TaskState.Waiting :
                job.Active ? TaskState.Running : job.Stage == CloudTransferStage.Failed ? TaskState.Failed :
                job.CanRetry ? TaskState.Interrupted : TaskState.Succeeded;
            if (view.State != state || view.Source != job.LocalPath) reproject = true;
            view.State = state; view.Source = job.LocalPath; view.Time = job.Time.LocalDateTime; view.Refresh();
            if (job.Stage == CloudTransferStage.Submitted && job.CoreTaskId.Length == 0) reproject = true;
            var reason = Ugreen.Desktop.TaskFeedback.Join(job.Error, job.Warning);
            foreach (var line in reason.Split('\n', StringSplitOptions.RemoveEmptyEntries))
                if (view.Feedback.Observe(job.Attempt, line)) AppendLog($"{job.Name}：{job.Status}；{line}");
        }
        if (reproject) RequestTaskRefresh();
        if (reproject || _lastCloudBusy != CloudDownloadBusy) NotifyCloudAccount();
        _lastCloudBusy = CloudDownloadBusy;
        UpdateFloatingBall();
    }
    // 仅用核心事件/快照中的真实路径接续任务，不用下载状态推断分析完成或赋予文件操作资格。
    private IEnumerable<TaskItem> CloudTaskViews()
    {
        foreach (var (job, view) in _cloudViews)
        {
            job.BindCore(Tasks.OrderBy(t => t.State is TaskState.Running or TaskState.Waiting ? 0 : 1)
                .ThenByDescending(t => t.Time).Select(t => (t.Id, t.Source)));
            if (job.NeedsExtract && !job.CorePersisted && Tasks.Any(t => t.Id == job.CoreTaskId && t.State != TaskState.Waiting))
            {
                job.CorePersisted = true;
                try { CloudHistory.Remember(job, hidden: true); }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { AppendLog("PC 下载关联未保存，文件已保留。"); }
            }
            if (job.CoreTaskId.Length == 0) yield return view;
        }
    }
    internal string CloudDownloadRoot(bool checkWrite = true)
    {
        if (IsPreview) return Settings.CloudDownloadDirectory;
        return ProAdminDownload.RequireDirectory(Settings.CloudDownloadDirectory, WatchFolders, checkWrite);
    }
    internal async Task SetCloudDownloadDirectoryAsync(string path)
    {
        if (IsPreview)
        {
            if (!WatchFolders.Contains(path, StringComparer.OrdinalIgnoreCase)) WatchFolders.Add(path);
            Settings.CloudDownloadDirectory = path;
            _cloudWindow?.RefreshLocation(recheck: true);
            return;
        }
        path = ProAdminDownload.RequireDirectory(path, [path], checkWrite: true);
        await SaveSettingsAsync(cloudDirectory: path);
        _cloudWindow?.RefreshLocation(recheck: true);
    }
    internal void BeginCloudDownload(string serial, ProAdminLog[]? selected, string root)
    {
        if (DecodeLoginOpen) throw new IOException("请先完成或关闭日志解密登录窗口。");
        if (!CloudOperationsReady || CloudDownloadBusy) throw new IOException("当前无法开始下载，请完成现有操作后重试。");
        if (IsPreview) Feedback("已模拟交接云端日志下载任务");
        else
        {
            if (selected == null) CloudTransfers.Latest(serial, Settings.CloudQueryDays, root);
            else CloudTransfers.Selected(selected, root);
        }
        CloudPicker = new();
        RememberCloudSerial(serial);
        // 下载交接独立于关闭偏好；正式版没有托盘恢复入口时保留主窗口。
        if (AppWindow.IsVisible && (_system != null || IsPreview)) AppWindow.Hide();
    }
    private async void CloudTaskAction(TaskItem task)
    {
        if (task.Cloud is not { } job || _cloudTransfers == null) return;
        if (job.Active) { _cloudTransfers.Cancel(job); return; }
        if (job.Action == "打开目录")
        {
            if (!Directory.Exists(job.OpenDirectory)) { TaskFeedback(task, "目录不存在", "结果目录不存在，请重新获取或解压结果。"); return; }
            OpenRuntimePath(job.OpenDirectory, task); return;
        }
        if (!job.CanRetry) return;
        try
        {
            if (DecodeLoginOpen) throw new IOException("请先完成或关闭日志解密登录窗口。");
            if (!CloudOperationsReady) throw new IOException("正在准备更新或退出，请稍后重试。");
            if (!File.Exists(job.LocalPath) && !File.Exists(job.DecodedArchive) && !CloudClient.SignedIn)
            { OpenCloudAccountSettings(); TaskFeedback(task, "等待平台登录", "请先在设置中登录日志平台，再重试下载。"); return; }
            task.Feedback.Clear();
            _cloudTransfers.Retry(job);
            await _cloudTransfers.Completion;
        }
        catch (IOException ex) { TaskFeedback(task, "重试未开始", ex.Message); }
    }

    internal Task InitializeCloudAccountAsync() => _cloudRestore ??= RestoreCloudAccountAsync();
    private async Task RestoreCloudAccountAsync()
    {
        if (IsPreview) return;
        _cloudRestoring = true; NotifyCloudAccount();
        try
        {
            if (CloudSessionStore.Read() is { Length: > 0 } token)
            {
                _cloudRemember = true;
                CloudAccountStatus = "正在恢复登录…"; NotifyCloudAccount();
                await CloudClient.SignInAsync(token, _cloudLifetime.Token);
                CloudAccountStatus = "";
            }
        }
        catch (OperationCanceledException) { }
        catch (ProAdminAuthenticationException) { ExpireCloudAccount(); }
        catch (Exception) { CloudAccountStatus = "保存的会话暂时无法恢复，请检查网络或重新登录。"; }
        finally { _cloudRestoring = false; NotifyCloudAccount(); }
    }
    internal void NotifyCloudAccount()
    {
        _settingsWindow?.UpdateCloudAccount();
        _cloudWindow?.RefreshAccount();
    }
    internal void OpenCloudAccountSettings() => ShowSettings("cloud");
    internal void LoginCloudAccount(Window owner, ElementTheme theme)
    {
        if (IsPreview) { CloudAccountStatus = "预览模式不执行登录。"; NotifyCloudAccount(); return; }
        if (_cloudLogin != null) { _cloudLogin.Activate(); return; }
        if (CloudBusy || !CloudOperationsReady) return;
        CloudAccountStatus = "";
        var login = new ProAdminLoginWindow(owner, theme, Backgrounds.DataDirectory, AcceptCloudLoginAsync);
        _cloudLogin = login;
        login.Closed += async (_, _) =>
        {
            if (ReferenceEquals(_cloudLogin, login)) _cloudLogin = null;
            _cloudLoginWork = login.Pending;
            NotifyCloudAccount();
            try { await _cloudLoginWork; }
            finally { NotifyCloudAccount(); }
        };
        login.Activate(); NotifyCloudAccount();
    }
    private async Task AcceptCloudLoginAsync(string token, CancellationToken cancellation)
    {
        using var scope = CancellationTokenSource.CreateLinkedTokenSource(cancellation, _cloudLifetime.Token);
        await CloudClient.SignInAsync(token, scope.Token);
        scope.Token.ThrowIfCancellationRequested();
        CloudAccountStatus = "";
        try { if (_cloudRemember) CloudSessionStore.Save(token); else CloudSessionStore.Clear(); }
        catch (Exception) { CloudAccountStatus = "已登录，但无法更新本地加密会话，请检查数据目录权限。"; }
        NotifyCloudAccount();
    }
    internal async Task LoginDecodeAccountAsync(Window owner, ElementTheme theme)
    {
        if (_decodeLoginWindow is { } current) { current.Activate(); return; }
        if (IsPreview || !CloudAccountEditable || DecodeSignedIn) return;
        var cancellation = _cloudLifetime.Token;
        try
        {
            var session = await OpenDecodeLoginAsync(owner, theme, cancellation);
            if (session != null && !cancellation.IsCancellationRequested) CloudTransfers.SetDecodeSession(session);
        }
        catch (OperationCanceledException) when (cancellation.IsCancellationRequested) { }
        catch (Exception) { Feedback("无法打开日志解密登录，请重试。", error: true); }
    }

    internal void LogoutDecodeAccount()
    {
        if (!IsPreview && CloudAccountEditable) _cloudTransfers?.SetDecodeSession(null);
    }

    private async Task<string?> OpenDecodeLoginAsync(Window owner, ElementTheme theme, CancellationToken cancellation)
    {
        cancellation.ThrowIfCancellationRequested();
        var completion = new TaskCompletionSource<string?>(TaskCreationOptions.RunContinuationsAsynchronously);
        string? session = null;
        var login = new ProAdminLoginWindow(owner, theme, Backgrounds.DataDirectory, (token, windowLifetime) =>
        {
            cancellation.ThrowIfCancellationRequested();
            windowLifetime.ThrowIfCancellationRequested();
            session = token;
            return Task.CompletedTask;
        }, mobileDecode: true);
        login.Closed += (_, _) =>
        {
            if (ReferenceEquals(_decodeLoginWindow, login)) _decodeLoginWindow = null;
            completion.TrySetResult(session);
        };
        using var closeOnCancellation = cancellation.Register(() => DispatcherQueue.TryEnqueue(() =>
        {
            if (!completion.Task.IsCompleted) login.Close();
        }));
        // 主动登录与队列共用窗口；队列忙时设置仅可切回已打开的登录窗口。
        _decodeLoginWindow = login;
        try
        {
            login.Activate();
            NotifyCloudAccount();
            return await completion.Task;
        }
        finally
        {
            if (!completion.Task.IsCompleted) login.Close();
            NotifyCloudAccount();
        }
    }
    internal void RememberCloudAccount(bool remember)
    {
        if (CloudBusy || IsPreview) return;
        try
        {
            if (remember && CloudClient.Session is { } session) CloudSessionStore.Save(session.Token);
            else CloudSessionStore.Clear();
            _cloudRemember = remember; CloudAccountStatus = "";
        }
        catch (Exception) { CloudAccountStatus = "无法更新本地加密会话，请检查数据目录权限后重试。"; }
        NotifyCloudAccount();
    }
    internal void LogoutCloudAccount()
    {
        if (CloudBusy || IsPreview) return;
        CloudClient.SignOut(); _cloudRemember = false;
        CloudAccountStatus = "";
        ClearCloudSession(); NotifyCloudAccount();
    }
    internal void ExpireCloudAccount()
    {
        CloudAccountStatus = "平台登录已失效，请在设置中重新登录。";
        _cloudRemember = false; ClearCloudSession(); NotifyCloudAccount();
    }
    private void ClearCloudSession()
    {
        try { CloudSessionStore.Clear(); }
        catch (Exception) { CloudAccountStatus = "无法清除本地加密会话，请检查数据目录权限后再次退出登录。"; }
    }
    internal void CloseCloudLogin(Window owner)
    {
        if (_cloudLogin is { } login && ReferenceEquals(login.Initiator, owner)) login.Close();
        if (_decodeLoginWindow is { } decode && ReferenceEquals(decode.Initiator, owner)) decode.Close();
    }
    private Task ShutdownCloudAsync() => _cloudShutdown ??= ShutdownCloudCoreAsync();
    private async Task ShutdownCloudCoreAsync()
    {
        _cloudLifetime.Cancel(); _cloudLogin?.Close(); _decodeLoginWindow?.Close();
        if (_cloudWindow != null) await _cloudWindow.CloseAsync();
        if (_cloudTransfers != null) await _cloudTransfers.DisposeAsync();
        if (_cloudRestore != null) await _cloudRestore;
        await _cloudLoginWork;
        CloudClient.Dispose(); _cloudLifetime.Dispose();
    }
    private void CloudLogs_Click(object sender, RoutedEventArgs e) => ShowCloudLogs();
    private void ShowCloudLogs(TaskItem? task = null)
    {
        if (_starting)
        {
            const string starting = "分析服务正在启动，请稍后打开云端日志。";
            if (MainWindowForeground || _floatingBall?.ShowNotice(starting) != true) Feedback(starting);
            return;
        }
        if (!CloudOperationsReady)
        {
            const string reason = "正在准备更新或退出，请稍后打开云端日志。";
            if (MainWindowForeground || _floatingBall?.ShowNotice(reason) != true) Feedback(reason);
            return;
        }
        if (_cloudWindow != null) { _cloudWindow.Present(task); return; }
        var window = new ProAdminWindow(this);
        _cloudWindow = window;
        window.Closed += (_, _) => { if (ReferenceEquals(_cloudWindow, window)) _cloudWindow = null; NotifyCloudAccount(); };
        window.Present(task);
    }
    internal void ManageCloudFolders() { ShowSettings("cloud"); _settingsWindow?.FocusCloudDownloadDirectory(); }
    internal async Task EnqueueCloudLogAsync(string path, bool batch)
    {
        if (!FileOperationsReady || _exiting) throw new IOException("下载完成，分析服务暂不可用或正在准备更新；文件已保留，请恢复后重试分析。");
        // 文件刚发布到监控目录，监控可能已先接收。new 同时核对活动项和成功记录，不能使用允许重做的 reanalyze。
        await CoreRequestAsync("enqueue", new { paths = new[] { path }, mode = "new", suppress_auto_open = batch, platform = CloudHistory.TypeForPath(path) });
        // 监控可能已经完成或恢复了此文件；读取真实快照，确保零新增时也能接续已有任务。
        var snapshot = await CoreRequestAsync("snapshot");
        foreach (var task in snapshot.GetProperty("tasks").EnumerateArray()) ApplyCoreTask(task, false);
        if (!Tasks.Any(t => string.Equals(t.Source, path, StringComparison.OrdinalIgnoreCase)) && CloudHistory.TypeForPath(path) is "Windows" or "macOS" or "Linux" or "PC")
        {
            // 清理和隐藏保留去重，用户再次主动选择时才允许重新解压。
            await CoreRequestAsync("enqueue", new { paths = new[] { path }, mode = "reanalyze", suppress_auto_open = batch, platform = CloudHistory.TypeForPath(path) });
            snapshot = await CoreRequestAsync("snapshot");
            foreach (var task in snapshot.GetProperty("tasks").EnumerateArray()) ApplyCoreTask(task, false);
        }
        if (!Tasks.Any(t => string.Equals(t.Source, path, StringComparison.OrdinalIgnoreCase)))
            throw new IOException("完整文件已保留，但分析服务尚未确认接收，请重试分析。");
    }
}
