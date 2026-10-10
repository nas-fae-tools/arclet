using Microsoft.UI.Xaml;
using Windows.Storage.Pickers;

namespace Ugreen.Desktop;

/// <summary>日志导出独立于分析服务，服务中断时仍可使用；预览模式不读取正式用户日志。</summary>
public sealed partial class SettingsWindow
{
    private bool _exportingDiagnostics;

    private async void ExportDiagnostics_Click(object sender, RoutedEventArgs e)
    {
        if (_exportingDiagnostics) return;
        if (_owner.IsPreview) { Feedback("预览模式无法导出日志。"); return; }
        _exportingDiagnostics = true;
        ExportDiagnostics.IsEnabled = false;
        var closed = false;
        void WindowClosed(object _, WindowEventArgs args) => closed = true;
        Closed += WindowClosed;
        try
        {
            var picker = new FileSavePicker { SuggestedStartLocation = PickerLocationId.Desktop,
                SuggestedFileName = $"NAS诊断助手-反馈日志-{DateTime.Now:yyyyMMdd-HHmmss}" };
            picker.FileTypeChoices.Add("ZIP 压缩包", new List<string> { ".zip" });
            WinRT.Interop.InitializeWithWindow.Initialize(picker, WinRT.Interop.WindowNative.GetWindowHandle(this));
            var file = await picker.PickSaveFileAsync();
            if (file == null) return;
            App.Diagnostics?.Write("开始导出诊断日志");
            if (!closed) Feedback("正在导出…");
            var warnings = await Task.Run(() => DiagnosticLogExporter.Export(file.Path, _owner.Backgrounds.DataDirectory, AppContext.BaseDirectory));
            App.Diagnostics?.Write($"诊断日志导出完成 · 缺失记录 {warnings} 项");
            if (!closed) Feedback((warnings == 0 ? "已导出：" : "已导出，部分记录缺失，详见包内说明：") + file.Path);
        }
        catch (Exception ex) { App.Diagnostics?.Write("诊断日志导出失败", ex); if (!closed) Feedback($"导出失败：{ex.Message}"); }
        finally
        {
            Closed -= WindowClosed;
            _exportingDiagnostics = false;
            if (!closed) ExportDiagnostics.IsEnabled = true;
        }
    }
}
