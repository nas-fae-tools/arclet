using Microsoft.UI.Xaml;

namespace Ugreen.Desktop;

/// <summary>独立更新窗口可从托盘状态显示；下载与安装仍由主窗口持有，关闭只请求取消。</summary>
internal sealed partial class UpdateWindow : Window
{
    private readonly MainWindow _owner;
    private readonly WindowAppearance _appearance;
    private bool _closed, _attempted, _closingForExit;
    public UpdateWindow(MainWindow owner, UpdateManifest manifest)
    {
        _owner = owner;
        InitializeComponent();
        Title = "软件更新 · NAS诊断助手";
        ExtendsContentIntoTitleBar = true; SetTitleBar(UpdateTitleBar);
        WindowLayout.Initialize(this, 480, 420, UpdateTitleBar, owner, WindowSizeRange.Update);
        WindowLayout.ScaleContent(this, BodyZoom, 480, 420);
        _appearance = new(this, UpdateShell, Wallpaper, WallpaperTint, owner.Settings, owner.Backgrounds, owner.Themes, text => StatusText.Text = text);
        UpdateShell.ActualThemeChanged += (_, _) => WindowLayout.UpdateCaption(this, UpdateShell);
        UpdateShell.Loaded += (_, _) => WindowLayout.UpdateCaption(this, UpdateShell);
        VersionText.Text = $"发现新版本 {manifest.Version}";
        SizeText.Text = $"当前版本 {UpdateClient.CurrentVersion} · {manifest.Size / 1048576d:F1} MiB";
        NotesText.Text = string.IsNullOrWhiteSpace(manifest.Notes) ? "此版本未提供更新说明。" : manifest.Notes;
        AppWindow.Closing += (_, args) => { if (_owner.UpdateHandingOff && !_closingForExit) args.Cancel = true; };
        Closed += (_, _) => { _closed = true; if (!_owner.UpdateHandingOff) _owner.CancelUpdate(); };
        Refresh();
    }
    internal void CloseForExit() { _closingForExit = true; Close(); }
    internal void Refresh()
    {
        if (_closed) return;
        var busy = _owner.UpdateInProgress;
        StatusText.Text = _attempted || busy ? _owner.UpdateStatusText : "";
        StartUpdate.Visibility = busy ? Visibility.Collapsed : Visibility.Visible;
        StartUpdate.Content = _attempted ? "重试更新" : "立即更新";
        StartUpdate.IsEnabled = !_owner.UpdateSourceBusy && _owner.RuntimeReady;
        Later.Content = busy ? "取消更新" : "稍后";
        Later.IsEnabled = !_owner.UpdateHandingOff;
        DownloadProgress.Visibility = busy ? Visibility.Visible : Visibility.Collapsed;
        DownloadProgress.Value = _owner.Updates.Progress;
        DownloadProgress.IsIndeterminate = busy && _owner.Updates.Progress == 0;
    }
    private async void StartUpdate_Click(object sender, RoutedEventArgs e)
        => await BeginUpdateAsync();
    internal async Task BeginUpdateAsync()
    {
        _attempted = true;
        if (_owner.IsPreview) { StatusText.Text = "界面预览不会下载或安装更新。"; return; }
        await _owner.InstallUpdateAsync(); Refresh();
    }
    private void Later_Click(object sender, RoutedEventArgs e)
    {
        if (_owner.UpdateInProgress) _owner.CancelUpdate();
        else Close();
    }
}
