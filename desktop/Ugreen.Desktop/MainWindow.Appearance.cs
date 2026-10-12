using Microsoft.UI.Xaml;

namespace Ugreen.Desktop;

/// <summary>
/// 外观沿用核心的配置保存与回退，不另建配置文件。导入和删除期间禁止重复操作，
/// 新图片副本验证后才更新共享模型，配置成功后才回收上一张程序副本。
/// 预览使用程序输出目录内的独立数据，不读取或改写正式用户的图片与配置。
/// </summary>
public sealed partial class MainWindow
{
    internal BackgroundFile Backgrounds { get; }
    internal ThemeCatalog Themes { get; }
    internal ThemeVisuals Visuals { get; }
    private readonly WindowAppearance _appearance;
    private readonly DispatcherTimer _backgroundSaveTimer = new() { Interval = TimeSpan.FromMilliseconds(300) };
    private bool _backgroundDirty;
    private Task? _appearanceWork;
    public bool AppearanceBusy { get; private set; }

    public Task ChangeBackgroundAsync(string? source)
    {
        if (AppearanceBusy || !RuntimeReady) return Task.CompletedTask;
        return _appearanceWork = ChangeBackgroundCoreAsync(source);
    }
    private async Task ChangeBackgroundCoreAsync(string? source)
    {
        AppearanceBusy = true;
        _settingsWindow?.RefreshRuntimeState();
        var oldBackground = Settings.Background;
        var imported = "";
        try
        {
            if (source != null) imported = await Backgrounds.ImportAsync(source);
            if (!IsPreview) await SaveSettingsAsync(background: imported);
            else
            {
                Settings.Background = imported;
                if (oldBackground.Length > 0 && oldBackground != imported) RemoveBackgroundCopy(oldBackground);
                _settingsWindow?.ShowRuntimeFeedback("预览外观已更新，未修改正式配置");
            }
        }
        catch
        {
            // 保存失败只移除本次候选副本，预览模型也恢复原背景。
            if (Settings.Background == imported)
            {
                _syncSettings = true;
                try { Settings.Background = oldBackground; }
                finally { _syncSettings = false; }
            }
            if (imported.Length > 0 && imported != oldBackground) RemoveBackgroundCopy(imported);
            throw;
        }
        finally { AppearanceBusy = false; _settingsWindow?.RefreshRuntimeState(); }
    }

    internal Task ImportThemeAsync(string source, Func<ThemeDefinition, Task<bool>> confirmReplace)
    {
        if (AppearanceBusy || !RuntimeReady) return Task.CompletedTask;
        return _appearanceWork = ImportThemeCoreAsync(source, confirmReplace);
    }
    private async Task ImportThemeCoreAsync(string source, Func<ThemeDefinition, Task<bool>> confirmReplace)
    {
        AppearanceBusy = true; _settingsWindow?.RefreshRuntimeState();
        try
        {
            using var prepared = await Themes.PrepareAsync(source);
            if (_exiting) return;
            var duplicate = Themes.FindPackage(prepared.Manifest.Id);
            if (duplicate != null && !await confirmReplace(duplicate)) return;
            if (_exiting) return;
            // 导入不更改所选主题；替换沿用程序 ID，因此当前选中的旧卡片可即时刷新。
            Themes.Install(prepared, duplicate);
            _settingsWindow?.ShowRuntimeFeedback("已导入，点击主题应用");
        }
        finally { AppearanceBusy = false; _settingsWindow?.RefreshRuntimeState(); }
    }

    internal Task<bool> DeleteThemeAsync(string id, Func<ThemeDefinition, Task<bool>> confirmDelete)
    {
        if (AppearanceBusy || !RuntimeReady) return Task.FromResult(false);
        var work = DeleteThemeCoreAsync(id, confirmDelete);
        _appearanceWork = work;
        return work;
    }
    private async Task<bool> DeleteThemeCoreAsync(string id, Func<ThemeDefinition, Task<bool>> confirmDelete)
    {
        AppearanceBusy = true; _settingsWindow?.RefreshRuntimeState();
        var switched = false;
        try
        {
            var theme = Themes.Imported.FirstOrDefault(t => t.Id == id) ?? throw new IOException("主题已不存在，请重新打开设置。");
            if (!await confirmDelete(theme) || _exiting) return false;
            if (Settings.ThemeId == id)
            {
                if (!IsPreview) await SaveSettingsAsync(theme: "system");
                else Settings.ThemeId = "system";
                switched = true;
            }
            // 保存失败不能移除主题；清理失败由目录服务报告，不能用成功反馈覆盖残留提示。
            if (await Themes.RemoveAsync(id))
            {
                var message = switched ? "主题已删除，当前使用默认主题" : "主题已删除";
                AppendLog(message); _settingsWindow?.ShowRuntimeFeedback(message);
            }
            return true;
        }
        catch (Exception ex)
        {
            ReportAppearanceIssue(switched ? $"主题未删除，当前已使用默认主题：{ex.Message}" : $"删除主题失败：{ex.Message}");
            return false;
        }
        finally { AppearanceBusy = false; _settingsWindow?.RefreshRuntimeState(); }
    }

    private void QueueBackgroundSave()
    {
        _backgroundDirty = true;
        _backgroundSaveTimer.Stop(); _backgroundSaveTimer.Start();
    }
    private async Task FlushBackgroundSaveAsync()
    {
        _backgroundSaveTimer.Stop();
        if (!_backgroundDirty) return;
        _backgroundDirty = false;
        if (await SaveSettingsSafelyAsync()) return;
        // 核心在300ms期间中断时，请求可能在进入事务前失败，同样恢复最后成功的值。
        _backgroundSaveTimer.Stop(); _backgroundDirty = false;
        _syncSettings = true;
        try { Settings.BackgroundTransparency = _savedConfig["ui_background_transparency"]?.GetValue<int>() ?? 80; }
        finally { _syncSettings = false; }
    }
    private void UpdateThemedResources()
    {
        ScanMonitor.Icon = Visuals.Image("scan-folder") is { } scan ? new Microsoft.UI.Xaml.Controls.ImageIcon { Source = scan } : new Microsoft.UI.Xaml.Controls.SymbolIcon(Microsoft.UI.Xaml.Controls.Symbol.Refresh);
        ManageMonitorFolders.Icon = Visuals.Image("folder") is { } folder ? new Microsoft.UI.Xaml.Controls.ImageIcon { Source = folder } : new Microsoft.UI.Xaml.Controls.SymbolIcon(Microsoft.UI.Xaml.Controls.Symbol.Folder);
        MainTitleBar.IconSource = Visuals.Image("window-logo") is { } image ?
            new Microsoft.UI.Xaml.Controls.ImageIconSource { ImageSource = image } :
            new Microsoft.UI.Xaml.Controls.BitmapIconSource { UriSource = new Uri("ms-appx:///Assets/normal.png"), ShowAsMonochrome = false };
        if (_ready) UpdateFloatingBall();
    }

    private void RemoveBackgroundCopy(string relative)
    {
        try { Backgrounds.Remove(relative); }
        catch (Exception ex) { AppendLog($"外观已保存，旧背景副本未能移除：{ex.Message}"); }
    }
    private void ReportAppearanceIssue(string message)
    {
        AppendLog(message);
        _settingsWindow?.ShowRuntimeFeedback(message);
    }
}
