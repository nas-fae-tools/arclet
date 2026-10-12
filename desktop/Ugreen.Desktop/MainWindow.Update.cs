using System.Diagnostics;
using Microsoft.UI.Xaml;

namespace Ugreen.Desktop;

/// <summary>
/// 更新检查独立于分析服务，下载不会中断任务；安装准备使用核心实际空闲状态，保留用户监控偏好。
/// 只有安装助手发起的匹配版本启动才补扫，普通启动仍不补分析已有包。
/// </summary>
public sealed partial class MainWindow
{
    private UpdateClient? _updates;
    internal UpdateClient Updates => _updates ??= CreateUpdates();

    /// <summary>
    /// 局域网更新源（配置文件 lan_update_source 预置，界面不提供输入项）排在云端之前：
    /// 同版本时优先局域网，省公网流量；地址无效时只忽略该源，绝不阻断启动或云端更新。
    /// </summary>
    private UpdateClient CreateUpdates()
    {
        var sources = new List<UpdateSource>();
        var lan = Settings.LANUpdateSource?.Trim() ?? "";
        if (lan.Length > 0)
        {
            try { sources.Add(new UpdateSource(lan, "局域网")); }
            catch (Exception ex) { AppendLog($"局域网更新源地址无效，已忽略该来源：{ex.Message}"); }
        }
        sources.Add(new UpdateSource(UpdateClient.PublisherBaseUrl, "云端"));
        try { return new UpdateClient(sources); }
        catch (Exception ex)
        {
            AppendLog($"更新源配置无效，仅使用云端来源：{ex.Message}");
            return new UpdateClient(UpdateClient.PublisherBaseUrl);
        }
    }
    private readonly DispatcherTimer _updateTimer = new() { Interval = TimeSpan.FromHours(24) };
    private CancellationTokenSource? _updateCancellation;
    private bool _updatesInitialized, _updateWaiting, _updateScanStarted;
    private string? _installationStatus;
    public bool FileOperationsReady => RuntimeReady && !_updateWaiting;
    internal bool UpdateInProgress => _updateCancellation != null;
    internal string UpdateStatusText => _installationStatus ?? Updates.Status;

    private void InitializeUpdates()
    {
        if (_updatesInitialized || IsPreview || !RuntimeReady) return;
        // 设置窗口可能在核心配置到达前读取过状态；配置就绪后重新构造，不能固化成云端单源。
        _updates?.Dispose();
        _updates = CreateUpdates();
        _updatesInitialized = true;
        Updates.Changed += () => DispatcherQueue.TryEnqueue(() => _settingsWindow?.RefreshUpdateState());
        _updateTimer.Tick += (_, _) => { if (Settings.UpdateCheck) _ = CheckUpdatesAsync(false); };
        _updateTimer.Start();
        if (Settings.UpdateCheck) _ = CheckUpdatesAsync(false);
    }
    private void ResumeAfterUpdate()
    {
        if (_updateScanStarted || !RuntimeReady || Argument("after-update") != UpdateClient.CurrentVersion || !Settings.MonitorEnabled) return;
        _updateScanStarted = true;
        _ = ScanAfterUpdateAsync();
    }
    private async Task ScanAfterUpdateAsync()
    {
        foreach (var root in WatchFolders.ToArray())
        {
            try { AppendLog("更新后补扫：" + await ScanWatchFolderAsync(root)); }
            catch (Exception ex) { AppendLog($"更新后补扫失败：{root}；{ex.Message}。可在设置中手动扫描。"); }
        }
    }
    internal async Task CheckUpdatesAsync(bool manual)
    {
        if (UpdateInProgress) return;
        // 核心配置加载前不发起请求，避免初始化释放仍被手动检查使用的默认单源客户端。
        if (!RuntimeReady && !IsPreview)
        {
            if (manual) Feedback("分析服务尚未就绪，请稍后检查更新。");
            return;
        }
        _installationStatus = null;
        if (IsPreview) { _installationStatus = "界面预览不会连接更新服务"; _settingsWindow?.RefreshUpdateState(); return; }
        try
        {
            await Updates.CheckAsync();
            if (Updates.Available != null)
            {
                Feedback($"发现新版本 {Updates.Available.Version}，可在设置 → 关于与更新中安装。");
                AppendLog($"发现新版本：{Updates.Available.Version}。");
            }
        }
        catch (Exception ex) { AppendLog(ex.Message); if (manual) Feedback(ex.Message); }
    }
    internal void CancelUpdate() => _updateCancellation?.Cancel();
    internal async Task InstallUpdateAsync()
    {
        if (IsPreview || UpdateInProgress || Updates.Busy || Updates.Available is not { } manifest) return;
        using var cancellation = new CancellationTokenSource();
        _updateCancellation = cancellation;
        var preparing = false;
        try
        {
            _installationStatus = null;
            _settingsWindow?.RefreshUpdateState();
            var cache = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "NasDiag", "Updates", manifest.Version);
            var installer = await Updates.DownloadAsync(cache, cancellation.Token);
            if (!UpdateInstallation.IsInstalled(Environment.ProcessPath!))
            {
                Process.Start(new ProcessStartInfo(installer) { UseShellExecute = true });
                _installationStatus = "当前目录未登记为安装版，已打开安装向导；请先从托盘退出软件再安装。";
                return;
            }
            if (!RuntimeReady) throw new IOException("分析服务状态无法确认，请先恢复服务再自动更新。安装包已保留。");
            _updateWaiting = true;
            UpdateFloatingBall();
            _settingsWindow?.RefreshRuntimeState();
            AnalyzeButton.IsEnabled = EmptyAnalyzeButton.IsEnabled = false;
            preparing = true;
            var status = await CoreRequestAsync("prepare_update");
            while (!status.GetProperty("ready").GetBoolean())
            {
                _installationStatus = $"等待 {status.GetProperty("pending").GetInt32()} 个任务及清理结束，新任务暂缓接收。";
                _settingsWindow?.RefreshUpdateState();
                await Task.Delay(1000, cancellation.Token);
                status = await CoreRequestAsync("update_status");
            }
            cancellation.Token.ThrowIfCancellationRequested();
            _installationStatus = "正在退出并安装更新…";
            _settingsWindow?.RefreshUpdateState();
            await UpdateInstallation.StartHelperAsync(installer, manifest, _core!.ProcessId, Argument("data-dir"), cancellation.Token);
            // 助手已经持有父进程句柄。空闲确认后复用正常退出路径，不强制中断分析。
            await ExitRuntimeAsync();
        }
        catch (OperationCanceledException) { _installationStatus = "更新已取消，任务继续运行"; }
        catch (Exception ex) { _installationStatus = "更新失败：" + ex.Message; AppendLog(_installationStatus); Feedback(_installationStatus); }
        finally
        {
            if (preparing && !_exiting)
            {
                try { await CoreRequestAsync("cancel_update"); }
                catch (Exception ex) { AppendLog("恢复更新前运行状态失败：" + ex.Message); }
            }
            _updateWaiting = false; _updateCancellation = null;
            UpdateFloatingBall();
            if (!_exiting) { AnalyzeButton.IsEnabled = EmptyAnalyzeButton.IsEnabled = RuntimeReady; _settingsWindow?.RefreshRuntimeState(); }
        }
    }

    public async Task<string> ScanWatchFolderAsync(string root, string[]? paths = null)
    {
        var result = paths == null ? await CoreRequestAsync("scan_folder", new { root }) :
            await CoreRequestAsync("scan_folder", new { root, mode = "selected", paths });
        return $"扫描完成：发现 {result.GetProperty("found").GetInt32()} 个包，加入 {result.GetProperty("queued").GetInt32()} 个任务，跳过 {result.GetProperty("skipped").GetInt32()} 个包";
    }
    public string WatchFolderStatus(string path)
    {
        if (IsPreview) return Settings.MonitorEnabled ? "监控中" : "已暂停";
        if (_serviceInterrupted) return "服务已停止";
        if (!RuntimeReady) return "正在初始化";
        if (!_monitorEnabled) return "已暂停";
        var folder = _monitorFolders.FirstOrDefault(f => f.Path.Equals(path, StringComparison.OrdinalIgnoreCase));
        return folder?.State switch { "ready" => folder.Mode == "polling" ? "监控中 · 兼容轮询" : "监控中", "partial" => "部分目录不可用", "unavailable" => "目录暂不可用", _ => "正在初始化" };
    }
    public string WatchFolderDescription(string path)
    {
        var folder = _monitorFolders.FirstOrDefault(f => f.Path.Equals(path, StringComparison.OrdinalIgnoreCase));
        return path + "\n" + WatchFolderStatus(path) + (string.IsNullOrWhiteSpace(folder?.Error) ? "" : "\n" + folder.Error);
    }
}
