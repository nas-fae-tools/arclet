using System.Runtime.CompilerServices;
using Ugreen.Desktop;

namespace Ugreen.Desktop;

/// <summary>验证首次抛出现场、轮转和写入失败；全部日志使用临时目录。</summary>
internal static class DesktopDiagnosticsTests
{
    internal static void Run(string directory, Action<bool, string> check)
    {
        var root = Path.Combine(directory, "desktop-diagnostics");
        var path = Path.Combine(root, "desktop.log");
        using (var diagnostics = new DesktopDiagnostics(root))
        {
            try { ThrowTitleBarException(); } catch (ArgumentException) { }
            var text = File.ReadAllText(path);
            check(text.Contains("模拟标题栏负边距") && text.Contains(nameof(ThrowTitleBarException)) && text.Contains("可能已被处理"),
                "已捕获的 UI 异常仍保留首次抛出的堆栈，并明确不代表崩溃");
            check(text.Contains("前端") && text.Contains("线程") && text.Contains("错误码：0x"),
                "前端日志包含版本、进程、线程、时间和异常错误码");
            Task.Run(() => { try { ThrowBackgroundException(); } catch (IOException) { } }).GetAwaiter().GetResult();
            text = File.ReadAllText(path);
            check(text.Contains("后台应用异常") && text.Contains(nameof(ThrowBackgroundException)) && text.Contains("记录现场调用栈"),
                "后台应用代码已捕获的异常仍能通过现场调用栈记录");
            diagnostics.Write("模拟未处理异常", new InvalidOperationException("外层异常", new IOException("内层原因")));
            text = File.ReadAllText(path);
            check(text.Contains("模拟未处理异常") && text.Contains("外层异常") && text.Contains("内层原因"),
                "未处理异常记录保留内层错误原因");
            File.WriteAllText(path, new string('x', 2 * 1024 * 1024));
            diagnostics.Write("轮转后的新现场");
            check(File.ReadAllText(path).Contains("轮转后的新现场") && new FileInfo(path + ".1").Length == 2 * 1024 * 1024,
                "前端日志达到大小限制后轮转，保留上一份现场");
        }
        var retained = File.ReadAllText(path);
        try { ThrowTitleBarException(); } catch (ArgumentException) { }
        check(File.ReadAllText(path) == retained, "关闭诊断监听后不继续记录异常");
        var blocked = Path.Combine(directory, "log-directory-is-a-file");
        File.WriteAllText(blocked, "不可作为日志目录");
        using var unavailable = new DesktopDiagnostics(blocked);
        unavailable.Write("无法写入时不影响应用", new IOException("测试写入失败"));
        check(File.ReadAllText(blocked) == "不可作为日志目录", "日志无法写入时不递归崩溃，也不破坏原有文件");
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private static void ThrowTitleBarException() => throw new ArgumentException("模拟标题栏负边距", "value");

    [MethodImpl(MethodImplOptions.NoInlining)]
    private static void ThrowBackgroundException() => throw new IOException("后台应用异常");
}
