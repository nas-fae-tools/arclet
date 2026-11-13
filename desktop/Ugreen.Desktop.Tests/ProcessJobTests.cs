using System.ComponentModel;
using System.Diagnostics;
using Ugreen.Desktop;

internal static class ProcessJobTests
{
    public static void Run(Action<bool, string> check)
    {
        var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "cmd.exe"))
        {
            UseShellExecute = false, CreateNoWindow = true
        };
        start.ArgumentList.Add("/c");
        start.ArgumentList.Add("exit 7");
        using var exited = Process.Start(start) ?? throw new IOException("无法启动隔离测试进程。");
        exited.WaitForExit();
        foreach (var argument in new[] { "-version", "--version", "-h", "--h", "-help", "--help" })
        {
            using var completed = ProcessJob.ForCli(exited, [argument]);
            check(completed == null && exited.ExitCode == 7, "已退出的信息命令保留原退出码：" + argument);
        }

        foreach (var arguments in new[] { new[] { "-d", "fixture" }, ["-version", "-d", "fixture"], ["--apply-update"] })
        {
            var rejected = false;
            try { using var _ = ProcessJob.ForCli(exited, arguments); }
            catch (Win32Exception error) when (error.NativeErrorCode == 5) { rejected = true; }
            check(rejected, "其他命令不会因进程退出而跳过作业关联错误：" + string.Join(' ', arguments));
        }

        start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "ping.exe"))
        {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true
        };
        start.ArgumentList.Add("-n");
        start.ArgumentList.Add("31");
        start.ArgumentList.Add("127.0.0.1");
        using var running = Process.Start(start) ?? throw new IOException("无法启动隔离等待进程。");
        try
        {
            using (var job = ProcessJob.ForCli(running, ["-d", "fixture"]))
                check(job != null && !running.HasExited, "运行中的分析核心必须纳入作业");
            check(running.WaitForExit(5000), "关闭作业句柄终止运行中的核心");
        }
        finally
        {
            if (!running.HasExited) { running.Kill(true); running.WaitForExit(); }
        }
    }
}
