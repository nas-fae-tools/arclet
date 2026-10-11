using Microsoft.UI.Xaml;
using Windows.Storage.Pickers;

namespace Ugreen.Desktop;

public sealed partial class SettingsWindow
{
    // 显式等待核心保存成功，归档入口不能使用尚未落盘的目录候选；失败沿用原设置。
    internal async Task<bool> SelectArchiveDirectoryAsync()
    {
        try
        {
            var picker = new FolderPicker();
            WinRT.Interop.InitializeWithWindow.Initialize(picker, WinRT.Interop.WindowNative.GetWindowHandle(this));
            picker.FileTypeFilter.Add("*");
            if (await picker.PickSingleFolderAsync() is not { } folder) return false;
            await _owner.SetArchiveDirectoryAsync(folder.Path);
            Feedback(_owner.IsPreview ? "归档目录仅用于预览" : "归档文件夹已保存");
            return true;
        }
        catch (Exception ex) { Feedback($"归档文件夹未保存：{ex.Message}"); return false; }
    }
    private async void ChooseArchiveDirectory_Click(object sender, RoutedEventArgs e) => await SelectArchiveDirectoryAsync();
    private async void ClearArchiveDirectory_Click(object sender, RoutedEventArgs e)
    {
        try { await _owner.SetArchiveDirectoryAsync(""); Feedback("已移除归档文件夹，文件保留"); }
        catch (Exception ex) { Feedback($"移除归档设置失败：{ex.Message}"); }
    }
    private void OpenArchiveDirectory_Click(object sender, RoutedEventArgs e)
    {
        if (_owner.IsPreview) { Feedback($"示例归档文件夹：{Settings.ArchiveDirectory}"); return; }
        try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(Settings.ArchiveDirectory) { UseShellExecute = true }); }
        catch (Exception ex) { Feedback($"打开归档文件夹失败：{ex.Message}"); }
    }
}
