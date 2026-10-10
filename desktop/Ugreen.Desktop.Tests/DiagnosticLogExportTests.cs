using System.IO.Compression;
using Ugreen.Desktop;

/// <summary>只使用临时日志验证导出内容及失败保留，不读取正式配置或实际 NAS 诊断包。</summary>
internal static class DiagnosticLogExportTests
{
    internal static void Run(string directory, Action<bool, string> check)
    {
        var root = Path.Combine(directory, "diagnostic-export");
        var data = Path.Combine(root, "data");
        var app = Path.Combine(root, "app");
        Directory.CreateDirectory(data); Directory.CreateDirectory(app);
        const string config = "{\"watch_dirs\":[\"D:\\\\用户资料\"],\"close_to_tray\":true}";
        File.WriteAllText(Path.Combine(data, "config.json"), config);
        File.WriteAllText(Path.Combine(data, "monitor.log"), "中文运行日志\n");
        File.WriteAllText(Path.Combine(data, "monitor.log.1"), "上次运行日志\n");
        File.WriteAllText(Path.Combine(data, "installer.log"), "旧版自启迁移成功\n");
        File.WriteAllText(Path.Combine(app, "app-error.log"), "界面参数异常\n");
        File.WriteAllText(Path.Combine(data, "desktop.log"), "首次抛出异常堆栈\n");
        File.WriteAllText(Path.Combine(data, "desktop.log.1"), "上次运行现场\n");
        File.WriteAllText(Path.Combine(data, "processed.json"), "历史记录无需导出");
        File.WriteAllText(Path.Combine(data, "diag_private.tgz"), "原始诊断包不得导出");
        var destination = Path.Combine(root, "反馈日志.zip");
        DiagnosticLogExporter.Export(destination, data, app);
        using (var zip = ZipFile.OpenRead(destination))
        {
            string Read(string name) { using var reader = new StreamReader(zip.GetEntry(name)!.Open()); return reader.ReadToEnd(); }
            check(Read("logs/config.json") == config && Read("logs/monitor.log") == "中文运行日志\n" &&
                Read("logs/monitor.log.1") == "上次运行日志\n" && Read("logs/installer.log").Contains("迁移成功") &&
                Read("logs/app-error.log").Contains("界面参数异常") && Read("logs/desktop.log").Contains("异常堆栈") &&
                Read("logs/desktop.log.1").Contains("上次运行现场"), "诊断包保留配置、当前及轮转日志、安装和界面错误日志");
            check(zip.GetEntry("system.txt") != null && zip.GetEntry("windows-errors.txt") != null &&
                Read("反馈说明.txt").Contains("闪退时间"), "诊断包包含系统信息、Windows 错误记录及反馈说明");
            check(zip.Entries.All(entry => !entry.Name.EndsWith(".tgz") && entry.Name != "processed.json"),
                "诊断包不包含 NAS 原始日志包和处理记录");
        }
        check(File.ReadAllText(Path.Combine(data, "config.json")) == config &&
            File.ReadAllText(Path.Combine(data, "monitor.log")) == "中文运行日志\n", "导出不改写用户配置和原始运行日志");

        using (var activeLog = new FileStream(Path.Combine(data, "monitor.log"), FileMode.Append, FileAccess.Write, FileShare.ReadWrite | FileShare.Delete))
        {
            activeLog.Write(System.Text.Encoding.UTF8.GetBytes("核心仍在写日志\n")); activeLog.Flush();
            DiagnosticLogExporter.Export(destination, data, app);
            using var zip = ZipFile.OpenRead(destination);
            using var reader = new StreamReader(zip.GetEntry("logs/monitor.log")!.Open());
            check(reader.ReadToEnd().Contains("核心仍在写日志"), "核心保持日志写入句柄时仍能导出当前日志");
        }

        using (var lockedLog = new FileStream(Path.Combine(data, "monitor.log"), FileMode.Open, FileAccess.Read, FileShare.None))
        {
            var warningCount = DiagnosticLogExporter.Export(destination, data, app);
            using var zip = ZipFile.OpenRead(destination);
            using var reader = new StreamReader(zip.GetEntry("反馈说明.txt")!.Open());
            check(warningCount > 0 && reader.ReadToEnd().Contains("monitor.log") && zip.GetEntry("logs/config.json") != null,
                "单个日志被占用时仍导出其它信息并明确说明缺失原因");
        }
        using (var lockedDestination = new FileStream(destination, FileMode.Open, FileAccess.Read, FileShare.Read))
        {
            try { DiagnosticLogExporter.Export(destination, data, app); throw new Exception("接受了被占用的导出目标"); }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { }
            check(Directory.GetFiles(root, "*.tmp").Length == 0, "导出目标被占用时保留已有 ZIP 并清理本次临时文件");
        }
        using (var retained = ZipFile.OpenRead(destination)) check(retained.GetEntry("logs/config.json") != null, "失败后原有诊断包仍可正常打开");
        try { DiagnosticLogExporter.Export(Path.Combine(data, "config.json"), data, app); throw new Exception("导出覆盖了配置文件"); }
        catch (IOException) { }
        check(File.ReadAllText(Path.Combine(data, "config.json")) == config, "拒绝将诊断包写入非 ZIP 文件，保护原有配置");
    }
}
