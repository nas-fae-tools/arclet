using System.Diagnostics;
using System.Runtime.InteropServices;

namespace Ugreen.Desktop;

/// <summary>同名前端 EXE 的 CLI 透传到 Go，保留原参数、标准输出、错误输出及退出码。</summary>
internal static class CliRunner
{
    public static async Task<int> RunAsync(string[] arguments, Action<string>? reportError = null)
    {
        if (!ValidHandle(-11) && !ValidHandle(-12)) AttachConsole(uint.MaxValue);
        try
        {
            var start = new ProcessStartInfo(CoreClient.Executable)
            {
                UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true,
                WorkingDirectory = Environment.CurrentDirectory
            };
            foreach (var arg in arguments) start.ArgumentList.Add(arg);
            using var process = Process.Start(start) ?? throw new IOException("无法启动分析核心。");
            using var job = ProcessJob.ForCli(process, arguments);
            await Task.WhenAll(process.StandardOutput.BaseStream.CopyToAsync(Console.OpenStandardOutput()),
                process.StandardError.BaseStream.CopyToAsync(Console.OpenStandardError()), process.WaitForExitAsync());
            return process.ExitCode;
        }
        catch (Exception ex)
        {
            if (reportError != null) reportError($"无法启动日志目录入口，请检查安装文件后重试：{ex.Message}");
            else Console.Error.WriteLine($"启动分析失败：{ex.Message}");
            return 1;
        }
    }
    private static bool ValidHandle(int kind) { var handle = GetStdHandle(kind); return handle != 0 && handle != -1 && GetFileType(handle) != 0; }
    [DllImport("kernel32.dll")] private static extern bool AttachConsole(uint pid);
    [DllImport("kernel32.dll")] private static extern nint GetStdHandle(int kind);
    [DllImport("kernel32.dll")] private static extern uint GetFileType(nint handle);
}
