using System.Diagnostics;
using Microsoft.UI.Xaml;

namespace Ugreen.Desktop;

/// <summary>
/// 更新检查独立于分析服务，下载不会中断任务；安装准备使用核心实际空闲状态，保留用户监控偏好。
/// 更新与普通启动都由核心建立已有文件清单，不因版本变化重新补分析旧包。
/// </summary>
public sealed partial class MainWindow
{
    private UpdateClient? _updates;
    internal UpdateClient Updates => _updates ??= CreateUpdates();

    /// <summary>
    /// 仅使用已保存的 tool_store_url；旧 LAN 字段不转换、不回退。
    /// 未配置或地址无效时停用更新来源，不能因更新配置影响分析服务启动。
    /// </summary>
    private UpdateClient CreateUpdates()
    {
        var store = Settings.ToolStoreURL?.Trim() ?? "";
        try { return UpdateClient.FromStore(store); }
        catch (Exception ex)
        {
            AppendLog($"工具商店地址无效，已停用更新；请在设置 → 关于与更新中修改商店地址：{ex.Message}");
            return UpdateClient.FromStore("");
        }
    }
    private readonly DispatcherTimer _updatePromptTimer = new() { Interval = TimeSpan.FromSeconds(1) };
    private readonly UpdatePromptState _updatePrompts = new();
    private UpdateWindow? _updateWindow;
    private bool _previewUpdateAvailable;
    private static UpdateManifest PreviewUpdateManifest => new("1.0.25", "", 66830818, "", "新增班次比较范围与自定义排除。\n启动时检查更新，空闲时显示更新提示。");
    internal UpdateManifest? AvailableUpdate => IsPreview
        ? _previewUpdateAvailable || Argument("preview-update") == "available" ? PreviewUpdateManifest : null
        : _updates?.Available;
    private bool _probingUpdateIdle;
    internal bool UpdateHandingOff { get; private set; }
    private CancellationTokenSource? _updateCancellation;
    private bool _updatesInitialized, _updateWaiting, _savingUpdateSource;
    private string? _installationStatus;
    public bool FileOperationsReady => RuntimeReady && !_updateWaiting;
    internal bool UpdateInProgress => _updateCancellation != null;
    internal bool UpdateSourceBusy => _savingUpdateSource || Updates.Busy || UpdateInProgress;
    internal string UpdateStatusText => _installationStatus ?? Updates.Status;

    private void InitializeUpdates()
    {
        if (_updatesInitialized || IsPreview || !RuntimeReady) return;
        // 设置窗口可能在核心配置到达前读取过状态；配置就绪后重建，确保使用实际 NAS 配置。
        ReplaceUpdates(CreateUpdates());
        _updatesInitialized = true;
        _updatePromptTimer.Tick += async (_, _) => await TryShowUpdateAsync();
        if (_updatePrompts.Start(Settings.UpdateCheck)) _ = CheckUpdatesAsync(false);
    }
    private void ReplaceUpdates(UpdateClient client)
    {
        _updatePrompts.Clear(); _updatePromptTimer.Stop();
        _updateWindow?.Close(); _updateWindow = null;
        _updates?.Dispose();
        _updates = client;
        _installationStatus = null;
        client.Changed += () => DispatcherQueue.TryEnqueue(() => { if (ReferenceEquals(_updates, client)) RefreshUpdateWindows(); });
    }
    private void RefreshUpdateWindows()
    {
        _settingsWindow?.RefreshUpdateState();
        _updateWindow?.Refresh();
        UpdateFloatingBall();
    }
    private async Task TryShowUpdateAsync()
    {
        if (_updatePrompts.Pending == null || _exiting || UpdateInProgress) { _updatePromptTimer.Stop(); return; }
        if (_probingUpdateIdle || !RuntimeReady || _archiveBusy || CloudBusy || UpdateSourceBusy || _updateWindow != null ||
            Tasks.Any(t => t.State is TaskState.Running or TaskState.Waiting) || HasBusinessPopup()) return;
        _probingUpdateIdle = true;
        try
        {
            // 只查询实际清理/归档状态，不调用 prepare_update，避免等待弹窗时冻结新任务。
            var status = await CoreRequestAsync("update_status");
            if (_exiting || UpdateSourceBusy || _archiveBusy || CloudBusy || HasBusinessPopup() ||
                status.GetProperty("pending").GetInt32() != 0 || status.GetProperty("cleaning").GetBoolean() ||
                Tasks.Any(t => t.State is TaskState.Running or TaskState.Waiting)) return;
            if (_updatePrompts.Take(true) is not { } manifest) return;
            _updatePromptTimer.Stop();
            ShowUpdateWindow(manifest);
        }
        catch (Exception ex) { _updatePrompts.Clear(); _updatePromptTimer.Stop(); AppendLog("暂时无法显示更新提示，可在设置中手动检查：" + ex.Message); }
        finally { _probingUpdateIdle = false; }
    }
    private bool HasBusinessPopup() =>
        ShellRoot.XamlRoot == null || Microsoft.UI.Xaml.Media.VisualTreeHelper.GetOpenPopupsForXamlRoot(ShellRoot.XamlRoot).Count > 0 ||
        _settingsWindow?.HasBusinessPopup == true;
    private void ShowUpdateWindow(UpdateManifest manifest)
    {
        if (_updateWindow != null) { _updateWindow.Activate(); return; }
        var window = new UpdateWindow(this, manifest);
        _updateWindow = window;
        window.Closed += (_, _) => { if (ReferenceEquals(_updateWindow, window)) _updateWindow = null; };
        window.Activate();
    }
    private async Task StartFloatingUpdateAsync()
    {
        // 点击只使用当前来源已经验签的候选；下载和安装仍走同一套取消、校验及核心空闲交接。
        if (UpdateSourceBusy || AvailableUpdate is not { } manifest || _exiting) return;
        _updatePrompts.Clear(); _updatePromptTimer.Stop();
        ShowUpdateWindow(manifest);
        await _updateWindow!.BeginUpdateAsync();
    }
    internal async Task SaveUpdateSourceAsync(string draft)
    {
        if (UpdateSourceBusy) throw new IOException("正在检查或安装更新，请稍后修改更新地址。");
        // 构造候选客户端复用生产地址校验；配置持久化成功前不替换正在使用的来源。
        var source = draft.Trim();
        UpdateClient? candidate = UpdateClient.FromStore(source);
        _savingUpdateSource = true;
        _settingsWindow?.RefreshUpdateState();
        try
        {
            if (IsPreview) Settings.ToolStoreURL = source;
            else await SaveSettingsAsync(updateSource: source);
            ReplaceUpdates(candidate);
            candidate = null;
        }
        finally
        {
            candidate?.Dispose();
            _savingUpdateSource = false;
            _settingsWindow?.RefreshUpdateState();
        }
    }
    internal async Task CheckUpdatesAsync(bool manual)
    {
        if (_updateWindow != null) { if (manual) _updateWindow.Activate(); return; }
        if (_savingUpdateSource || UpdateInProgress) return;
        // 核心配置加载前不发起请求，避免初始化释放仍被手动检查使用的客户端。
        if (!RuntimeReady && !IsPreview)
        {
            if (manual) Feedback("分析服务尚未就绪，请稍后检查更新。");
            return;
        }
        _installationStatus = null;
        if (IsPreview)
        {
            _installationStatus = "界面预览不会连接更新服务"; RefreshUpdateWindows();
            if (manual) { _previewUpdateAvailable = true; ShowUpdateWindow(PreviewUpdateManifest); UpdateFloatingBall(); }
            return;
        }
        try
        {
            await Updates.CheckAsync();
            if (_exiting) return;
            if (Updates.Available != null)
            {
                _updatePrompts.Offer(Updates.Available, manual);
                if (_updatePrompts.Pending != null) { _updatePromptTimer.Start(); await TryShowUpdateAsync(); }
                AppendLog($"发现新版本：{Updates.Available.Version}。");
            }
        }
        catch (Exception ex) { AppendLog(ex.Message); if (manual) Feedback(ex.Message, error: true); }
    }
    internal void CancelUpdate() => _updateCancellation?.Cancel();
    internal async Task InstallUpdateAsync()
    {
        if (IsPreview || UpdateSourceBusy || Updates.Available is not { } manifest) return;
        using var cancellation = new CancellationTokenSource();
        _updateCancellation = cancellation;
        _updatePrompts.Clear(); _updatePromptTimer.Stop();
        var preparing = false;
        try
        {
            _installationStatus = null;
            RefreshUpdateWindows();
            var cache = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "NasDiag", "Updates", manifest.Version);
            var installer = await Updates.DownloadAsync(cache, cancellation.Token);
            if (CloudBusy) throw new IOException("云端日志正在登录、查询或下载，请完成或取消后重试更新。安装包已保留。");
            if (!UpdateInstallation.IsInstalled(Environment.ProcessPath!))
            {
                Process.Start(new ProcessStartInfo(installer) { UseShellExecute = true });
                _installationStatus = "当前目录未登记为安装版，已打开安装向导；可在向导中选择自动关闭程序后继续安装。";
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
                RefreshUpdateWindows();
                await Task.Delay(1000, cancellation.Token);
                status = await CoreRequestAsync("update_status");
            }
            cancellation.Token.ThrowIfCancellationRequested();
            _installationStatus = "正在退出并安装更新…";
            UpdateHandingOff = true;
            RefreshUpdateWindows();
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
            _updateWaiting = false; _updateCancellation = null; UpdateHandingOff = false;
            RefreshUpdateWindows();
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
