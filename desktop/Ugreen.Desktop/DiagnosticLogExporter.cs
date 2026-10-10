using System.Diagnostics;
using System.Diagnostics.Eventing.Reader;
using System.IO.Compression;
using System.Runtime.InteropServices;
using System.Text;

namespace Ugreen.Desktop;

/// <summary>
/// 诊断包只收集程序自身的日志、配置、版本和相关 Windows 错误，不遍历监控目录或读取 NAS 日志包。
/// 正在写入的日志按打开时的长度读取，允许核心继续追加及轮转；单个文件不可读时在包内说明。
/// 先在目标目录完成临时 ZIP，再替换用户选择的文件，失败时保留已有文件和全部原始日志。
/// </summary>
internal static class DiagnosticLogExporter
{
    internal static int Export(string destination, string dataDirectory, string appDirectory)
    {
        if (!destination.EndsWith(".zip", StringComparison.OrdinalIgnoreCase)) throw new IOException("请将诊断日志保存为 ZIP 文件。");
        var temporary = destination + $".{Guid.NewGuid():N}.tmp";
        var notes = new List<string>();
        try
        {
            using (var output = new FileStream(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            using (var archive = new ZipArchive(output, ZipArchiveMode.Create))
            {
                foreach (var name in new[] { "config.json", "monitor.log", "monitor.log.1", "monitor.log.2", "monitor.log.3", "installer.log", "desktop.log", "desktop.log.1" })
                    CopyLog(archive, Path.Combine(dataDirectory, name), "logs/" + name, notes);
                CopyLog(archive, Path.Combine(appDirectory, "app-error.log"), "logs/app-error.log", notes);
                WriteText(archive, "system.txt", SystemInfo(dataDirectory, appDirectory));
                WriteWindowsEvents(archive, notes);
                WriteText(archive, "反馈说明.txt", "请补充闪退时间、点击的窗口和按钮、升级前版本及重现步骤。\n" +
                    "本包包含程序配置、运行日志、本机目录路径和最近 48 小时的相关 Windows 错误记录。\n" +
                    "不包含 NAS 诊断包、报告、背景图片或监控目录中的文件，请检查内容后手动提供给开发者。\n" +
                    "desktop.log 的首次抛出记录可能已被正常处理，请结合未处理异常、退出记录和 Windows 错误判断。\n\n" +
                    (notes.Count == 0 ? "现有日志已收集。" : "未能完整收集的信息：\n" + string.Join("\n", notes)));
            }
            File.Move(temporary, destination, true);
            return notes.Count;
        }
        finally { if (File.Exists(temporary)) File.Delete(temporary); }
    }

    private static void CopyLog(ZipArchive archive, string source, string name, List<string> notes)
    {
        if (!File.Exists(source)) return;
        try
        {
            using var input = new FileStream(source, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            using var output = archive.CreateEntry(name, CompressionLevel.Fastest).Open();
            var buffer = new byte[81920];
            var remaining = input.Length;
            while (remaining > 0)
            {
                var count = input.Read(buffer, 0, (int)Math.Min(buffer.Length, remaining));
                if (count == 0) break;
                output.Write(buffer, 0, count);
                remaining -= count;
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        { notes.Add($"无法完整读取 {Path.GetFileName(source)}：{ex.Message}"); }
    }

    private static string SystemInfo(string dataDirectory, string appDirectory)
    {
        var text = new StringBuilder()
            .AppendLine($"导出时间：{DateTimeOffset.Now:O}")
            .AppendLine($"系统：{RuntimeInformation.OSDescription}")
            .AppendLine($"架构：{RuntimeInformation.OSArchitecture}")
            .AppendLine($"运行时：{RuntimeInformation.FrameworkDescription}")
            .AppendLine($"时区：{TimeZoneInfo.Local.Id}")
            .AppendLine($"程序目录：{appDirectory}")
            .AppendLine($"数据目录：{dataDirectory}");
        foreach (var name in new[] { "UGREEN-NasDiag.exe", "ugreen-diag-core.exe", "Microsoft.UI.Xaml.dll", "CoreMessagingXP.dll", "coreclr.dll" })
        {
            var path = Path.Combine(appDirectory, name);
            if (File.Exists(path)) text.AppendLine($"{name}：{FileVersionInfo.GetVersionInfo(path).FileVersion}");
        }
        return text.ToString();
    }

    private static void WriteWindowsEvents(ZipArchive archive, List<string> notes)
    {
        using var writer = new StreamWriter(archive.CreateEntry("windows-errors.txt", CompressionLevel.Fastest).Open(), Encoding.UTF8);
        try
        {
            var query = new EventLogQuery("Application", PathType.LogName,
                "*[System[(EventID=1000 or EventID=1001 or EventID=1026) and TimeCreated[timediff(@SystemTime) <= 172800000]]]") { ReverseDirection = true };
            using var reader = new EventLogReader(query);
            var matched = 0;
            for (var read = 0; read < 5000; read++)
            {
                using var entry = reader.ReadEvent();
                if (entry == null) break;
                var xml = entry.ToXml();
                if (!xml.Contains("ugreen", StringComparison.OrdinalIgnoreCase) && !xml.Contains("NasDiag", StringComparison.OrdinalIgnoreCase)) continue;
                writer.WriteLine($"{entry.TimeCreated:O} 事件 {entry.Id} · {entry.ProviderName}");
                // XML 不依赖本机语言资源；即使无法格式化错误说明，也保留模块、代码和程序路径。
                writer.WriteLine(xml);
                writer.WriteLine();
                matched++;
            }
            writer.WriteLine(matched == 0 ? "最近 48 小时未找到相关 Windows 错误记录。" : $"已收集 {matched} 条相关 Windows 错误记录。");
        }
        catch (Exception ex) when (ex is EventLogException or UnauthorizedAccessException)
        {
            var message = $"无法读取 Windows 错误记录，请从事件查看器补充闪退时间对应的应用程序事件：{ex.Message}";
            notes.Add(message); writer.WriteLine(message);
        }
    }

    private static void WriteText(ZipArchive archive, string name, string content)
    {
        using var writer = new StreamWriter(archive.CreateEntry(name, CompressionLevel.Fastest).Open(), Encoding.UTF8);
        writer.Write(content);
    }
}
