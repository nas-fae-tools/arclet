namespace Ugreen.Desktop;

/// <summary>
/// 外观沿用核心的配置保存与回退，不另建配置文件。导入期间禁止重复操作，
/// 新图片副本验证后才更新共享模型，配置成功后才回收上一张程序副本。
/// 预览使用程序输出目录内的独立数据，不读取或改写正式用户的图片与配置。
/// </summary>
public sealed partial class MainWindow
{
    internal BackgroundFile Backgrounds { get; }
    private readonly WindowAppearance _appearance;
    public bool AppearanceBusy { get; private set; }

    public async Task ChangeBackgroundAsync(string? source)
    {
        if (AppearanceBusy || !RuntimeReady) return;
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
