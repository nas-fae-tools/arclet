using System.Runtime.ExceptionServices;
using System.Runtime.InteropServices;
using System.Text;

namespace Ugreen.Desktop;

/// <summary>
/// 前端异常写入用户数据目录，避免安装目录不可写时丢失现场。
/// WinUI 原生回调中的异常可能直接终止进程，绕过 Application.UnhandledException；
/// 因此同步记录 UI 线程及本程序代码首次抛出的异常，明确区分已捕获异常与未处理异常。
/// 两份轮转日志限制磁盘占用；线程内重入保护避免日志写入失败触发递归异常。
/// 日志只记录证据，不吞掉应用异常，也不改变后台任务和进程的退出行为。
/// </summary>
internal sealed class DesktopDiagnostics : IDisposable
{
    private const long MaximumBytes = 2 * 1024 * 1024;
    private readonly string _path;
    private readonly int _uiThread = Environment.CurrentManagedThreadId;
    private readonly object _gate = new();
    [ThreadStatic] private static bool _writing;

    internal DesktopDiagnostics(string dataDirectory)
    {
        _path = Path.Combine(dataDirectory, "desktop.log");
        AppDomain.CurrentDomain.FirstChanceException += FirstChance;
        AppDomain.CurrentDomain.UnhandledException += Unhandled;
        TaskScheduler.UnobservedTaskException += Unobserved;
        AppDomain.CurrentDomain.ProcessExit += ProcessExit;
        Write($"程序启动 · 前端 {typeof(DesktopDiagnostics).Assembly.GetName().Version} · {RuntimeInformation.OSDescription} · {RuntimeInformation.FrameworkDescription} · {RuntimeInformation.ProcessArchitecture} · 时区 {TimeZoneInfo.Local.Id}");
    }

    private void FirstChance(object? sender, FirstChanceExceptionEventArgs e)
    {
        Write("异常首次抛出（可能已被处理，不代表程序崩溃）", e.Exception, firstChance: true);
    }

    private void Unhandled(object sender, UnhandledExceptionEventArgs e) =>
        Write($"进程未处理异常 · 正在终止：{e.IsTerminating}", e.ExceptionObject as Exception);

    private void Unobserved(object? sender, UnobservedTaskExceptionEventArgs e) =>
        Write("未观察的后台任务异常", e.Exception);

    private void ProcessExit(object? sender, EventArgs e) => Write($"进程退出 · 退出码 {Environment.ExitCode}");

    internal void Write(string message, Exception? exception = null, bool firstChance = false)
    {
        if (_writing) return;
        _writing = true;
        try
        {
            // 首次抛出时 Exception.StackTrace 可能只有构造函数，需同步补充尚未展开的现场调用栈。
            // 跳过日志自身的帧，才能识别后台异常是否来自本程序，避免库内部异常持续刷屏。
            var stack = exception == null ? "" : new System.Diagnostics.StackTrace(firstChance ? 2 : 1, true).ToString();
            if (firstChance && Environment.CurrentManagedThreadId != _uiThread &&
                !(exception!.StackTrace ?? "").Contains("Ugreen.Desktop", StringComparison.Ordinal) &&
                !stack.Contains("Ugreen.Desktop", StringComparison.Ordinal)) return;
            var entry = $"{DateTimeOffset.Now:O} [进程 {Environment.ProcessId} / 线程 {Environment.CurrentManagedThreadId}] {message}\n";
            if (exception != null) entry += $"错误码：0x{exception.HResult:X8}\n{exception}\n记录现场调用栈：\n{stack}\n";
            lock (_gate)
            {
                Directory.CreateDirectory(Path.GetDirectoryName(_path)!);
                if (File.Exists(_path) && new FileInfo(_path).Length >= MaximumBytes)
                    File.Move(_path, _path + ".1", true);
                using var stream = new FileStream(_path, FileMode.Append, FileAccess.Write, FileShare.ReadWrite | FileShare.Delete);
                var bytes = Encoding.UTF8.GetBytes(entry);
                stream.Write(bytes);
            }
        }
        // 诊断代码不能反过来导致窗口退出；无法写入时仍可在导出包中读取 Windows 崩溃事件。
        catch (Exception) { }
        finally { _writing = false; }
    }

    public void Dispose()
    {
        AppDomain.CurrentDomain.FirstChanceException -= FirstChance;
        AppDomain.CurrentDomain.UnhandledException -= Unhandled;
        TaskScheduler.UnobservedTaskException -= Unobserved;
        AppDomain.CurrentDomain.ProcessExit -= ProcessExit;
    }
}
