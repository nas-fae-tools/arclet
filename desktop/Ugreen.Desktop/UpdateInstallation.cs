using System.Diagnostics;
using System.Text;
using System.Text.Json;
using Microsoft.Win32;

namespace Ugreen.Desktop;

/// <summary>
/// 安装登记决定是否允许自动覆盖；开发目录只打开普通安装向导。
/// Go 助手复制到安装目录外，不加入核心的 Job Object，确认父进程句柄已打开后才能退出前端。
/// </summary>
internal static class UpdateInstallation
{
    internal const string UninstallKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\{92F5D547-7D7E-40D1-A724-3FC2D11A97B0}_is1";
    internal static bool IsInstalled(string executable)
    {
        using var key = Registry.CurrentUser.OpenSubKey(UninstallKey);
        return key?.GetValue("InstallLocation") is string directory &&
            Path.GetFullPath(directory).TrimEnd('\\').Equals(Path.GetDirectoryName(Path.GetFullPath(executable)), StringComparison.OrdinalIgnoreCase) &&
            File.Exists(Path.Combine(directory, "unins000.exe"));
    }
    internal static async Task StartHelperAsync(string installer, UpdateManifest manifest, int coreProcessId, string? dataDirectory, CancellationToken cancellation)
    {
        // 下载缓存可能位于用户选择的安装目录内；助手固定复制到单独的临时目录。
        var directory = Path.Combine(Path.GetTempPath(), "NasDiag-Updater");
        Directory.CreateDirectory(directory);
        var helper = Path.Combine(directory, "nasdiag-update-helper.exe");
        File.Copy(CoreClient.Executable, helper, true);
        var start = new ProcessStartInfo(helper)
        {
            UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = directory,
            RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
            StandardInputEncoding = new UTF8Encoding(false), StandardOutputEncoding = Encoding.UTF8
        };
        start.ArgumentList.Add("--apply-update");
        using var process = Process.Start(start) ?? throw new IOException("无法启动更新安装助手。");
        try
        {
            await process.StandardInput.WriteLineAsync(JsonSerializer.Serialize(new {
                parent = Environment.ProcessId, core = coreProcessId, executable = Environment.ProcessPath, installer,
                version = manifest.Version, sha256 = manifest.Sha256, data_dir = dataDirectory ?? ""
            }));
            await process.StandardInput.FlushAsync(); process.StandardInput.Close();
            if (await process.StandardOutput.ReadLineAsync(cancellation).AsTask().WaitAsync(TimeSpan.FromSeconds(15), cancellation) != "ready")
                throw new IOException("更新助手未就绪：" + await process.StandardError.ReadToEndAsync(cancellation));
            cancellation.ThrowIfCancellationRequested();
        }
        catch
        {
            if (!process.HasExited) process.Kill();
            throw;
        }
    }
}
