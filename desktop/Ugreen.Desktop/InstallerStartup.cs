using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.Win32;

namespace Ugreen.Desktop;

/// <summary>
/// 安装器迁移当前用户自启与旧 EXE 旁规则，注册报告协议，并按安装选项注册右键菜单。
/// 卸载只移除指向本安装目录的入口，保留用户数据及已改指向其它版本的入口。
/// </summary>
internal static class InstallerStartup
{
    internal static int Run(string[] arguments)
    {
        var data = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "ugreen-tgz-monitor");
        var key = @"Software\Microsoft\Windows\CurrentVersion\Run";
        var name = "ugreen-TGZ-Monitor";
        var link = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Startup), name + ".lnk");
        var programs = Environment.GetFolderPath(Environment.SpecialFolder.Programs);
        var desktop = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory);
        var classes = @"Software\Classes";
        var logAllowed = !arguments.Contains("--installer-test-root");
        try
        {
            if (arguments.Length == 3 && arguments[1] == "--installer-test-root")
            {
                // 测试安装包只允许新建的 TEMP 子目录及独立 HKCU 测试键，不能指向正式入口。
                var root = ValidateTestRoot(arguments[2]);
                var folder = Path.GetFileName(root);
                data = Path.Combine(root, "data"); key = @"Software\UGREEN-Diagnostic-Installer-Tests\" + folder;
                name = "test"; link = Path.Combine(root, "startup.lnk");
                programs = Path.Combine(root, "programs"); desktop = Path.Combine(root, "desktop");
                classes = key + @"\Classes";
                logAllowed = true;
            }
            else if (arguments.Length != 1) throw new IOException("安装器参数无效。");
            var executable = Environment.ProcessPath!;
            var message = arguments[0] switch {
                "--installer-migrate" => Migrate(executable, data, key, name, link),
                "--installer-remove-startup" => Remove(executable, key, name, link),
                "--installer-add-context-menu" => ExplorerContextMenu.Set(true, executable, classes),
                "--installer-remove-context-menu" => ExplorerContextMenu.Set(false, executable, classes),
                "--installer-add-report-protocol" => ReportFolderProtocol.Set(true, executable, classes),
                "--installer-remove-report-protocol" => ReportFolderProtocol.Set(false, executable, classes),
                _ => throw new IOException("安装器操作无效。")
            };
            if (arguments[0] == "--installer-migrate") MigrateProductNames(executable, programs, desktop);
            Directory.CreateDirectory(data);
            File.AppendAllText(Path.Combine(data, "installer.log"), $"{DateTime.Now:O} {message}\n");
            return 0;
        }
        catch (Exception ex)
        {
            try { if (logAllowed) { Directory.CreateDirectory(data); File.AppendAllText(Path.Combine(data, "installer.log"), $"{DateTime.Now:O} 安装入口处理失败，请检查路径及权限后重试：{ex.Message}\n"); } }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException) { }
            return 1;
        }
    }

    // 安装维护入口和真实窗口验收共用目录约束，测试参数无效时不能回落到正式用户数据。
    internal static string ValidateTestRoot(string path)
    {
        var root = Path.GetFullPath(path);
        var folder = Path.GetFileName(root);
        if (!string.Equals(Path.GetDirectoryName(root), Path.GetTempPath().TrimEnd('\\'), StringComparison.OrdinalIgnoreCase) ||
            !folder.StartsWith("ugreen-installer-", StringComparison.Ordinal) || !Guid.TryParseExact(folder[17..], "N", out _) ||
            !Directory.Exists(root) || (File.GetAttributes(root) & FileAttributes.ReparsePoint) != 0)
            throw new IOException("安装验证目录无效，正式用户数据未更改。");
        return root;
    }

    internal static string Migrate(string executable, string data, string registryPath, string name, string link)
    {
        using var registry = Registry.CurrentUser.OpenSubKey(registryPath);
        var command = registry?.GetValue(name) as string;
        var old = ExecutablePath(command);
        var shortcut = File.Exists(link) ? ReadLink(link) : null;
        var configPath = Path.Combine(data, "config.json");
        JsonObject config;
        bool? configured;
        try
        {
            config = File.Exists(configPath) ? JsonNode.Parse(File.ReadAllText(configPath))?.AsObject() ?? throw new IOException("配置为空，请检查 config.json。") : new JsonObject();
            configured = config["autostart"]?.GetValue<bool>();
        }
        catch (Exception ex) when (ex is JsonException or InvalidOperationException)
        { throw new IOException("config.json 格式无效，请修复配置后重新安装；原文件已保留。", ex); }
        var enabled = configured ?? (!string.IsNullOrEmpty(command) || shortcut != null);

        foreach (var source in new[] { old, shortcut })
        {
            if (source == null || !(Path.GetFileName(source).StartsWith("ugreen-", StringComparison.OrdinalIgnoreCase) ||
                Path.GetFileName(source).Equals("NasDiag.exe", StringComparison.OrdinalIgnoreCase))) continue;
            var rule = Path.Combine(Path.GetDirectoryName(source)!, "rules.json");
            var destination = Path.Combine(Path.GetDirectoryName(executable)!, "rules.json");
            if (File.Exists(rule) && !File.Exists(destination)) File.Copy(rule, destination, false);
        }
        // 没有旧配置字段但实际入口已启用时，只补入这个偏好；有效配置保持原始文件不动。
        if (configured == null && enabled)
        {
            config["autostart"] = true;
            Directory.CreateDirectory(data);
            var temporary = configPath + ".installer.tmp";
            File.WriteAllText(temporary, config.ToJsonString());
            File.Move(temporary, configPath, true);
        }
        if (enabled || command != null || shortcut != null) StartupEntry.Set(enabled, executable, registryPath, name, link);
        return enabled ? "开机启动已迁移到安装目录，重复入口已移除。" : "开机启动保持关闭；已有设置及用户数据已保留。";
    }

    internal static string Remove(string executable, string registryPath, string name, string link)
    {
        using (var registry = Registry.CurrentUser.OpenSubKey(registryPath, true))
            if (SamePath(ExecutablePath(registry?.GetValue(name) as string), executable)) registry!.DeleteValue(name, false);
        if (File.Exists(link) && SamePath(ReadLink(link), executable)) File.Delete(link);
        return "本安装的自启入口已移除；设置、规则、处理记录及诊断文件已保留。";
    }

    /// <summary>
    /// 改名升级只处理本安装目录的五个旧前端组件，以及确实指向旧前端的快捷方式。
    /// 自启与规则迁移成功后才清理；不递归删除目录，不处理其它程序或旧便携版的位置。
    /// programs/desktop 在安装验证中指向 TEMP，避免测试修改用户真实快捷方式。
    /// </summary>
    internal static void MigrateProductNames(string executable, string programs, string desktop)
    {
        var folder = Path.GetDirectoryName(executable)!;
        var oldExecutable = Path.Combine(folder, "ugreen-NAS-Diag-Tools.exe");
        var oldGroup = Path.Combine(programs, "UGREEN NAS 诊断助手");
        foreach (var pair in new[] {
            (Old: Path.Combine(oldGroup, "UGREEN NAS 诊断助手.lnk"), New: Path.Combine(programs, "NAS诊断助手", "NAS诊断助手.lnk")),
            (Old: Path.Combine(desktop, "UGREEN NAS 诊断助手.lnk"), New: Path.Combine(desktop, "NAS诊断助手.lnk"))
        })
        {
            if (!File.Exists(pair.Old) || !SamePath(ReadLink(pair.Old), oldExecutable)) continue;
            if (!File.Exists(pair.New))
            {
                Directory.CreateDirectory(Path.GetDirectoryName(pair.New)!);
                object shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell") ?? throw new IOException("无法迁移程序快捷方式。"))!;
                object? previous = null, replacement = null;
                try
                {
                    previous = ((dynamic)shell).CreateShortcut(pair.Old);
                    replacement = ((dynamic)shell).CreateShortcut(pair.New);
                    ((dynamic)replacement).TargetPath = executable;
                    ((dynamic)replacement).Arguments = ((dynamic)previous).Arguments;
                    ((dynamic)replacement).WorkingDirectory = folder;
                    ((dynamic)replacement).Save();
                }
                finally
                {
                    if (replacement != null) Marshal.FinalReleaseComObject(replacement);
                    if (previous != null) Marshal.FinalReleaseComObject(previous);
                    Marshal.FinalReleaseComObject(shell);
                }
            }
            File.Delete(pair.Old);
        }
        if (Directory.Exists(oldGroup) && !Directory.EnumerateFileSystemEntries(oldGroup).Any()) Directory.Delete(oldGroup);
        foreach (var suffix in new[] { ".exe", ".dll", ".deps.json", ".runtimeconfig.json", ".pdb" })
            File.Delete(Path.Combine(folder, "ugreen-NAS-Diag-Tools" + suffix));
    }

    private static bool SamePath(string? first, string second) => first != null &&
        string.Equals(Path.GetFullPath(first), Path.GetFullPath(second), StringComparison.OrdinalIgnoreCase);
    private static string? ExecutablePath(string? command)
    {
        if (string.IsNullOrWhiteSpace(command)) return null;
        command = Environment.ExpandEnvironmentVariables(command.Trim());
        if (command[0] == '"') { var end = command.IndexOf('"', 1); return end > 1 ? command[1..end] : null; }
        var extension = command.IndexOf(".exe", StringComparison.OrdinalIgnoreCase);
        return extension >= 0 ? command[..(extension + 4)] : null;
    }
    private static string ReadLink(string link)
    {
        object shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell") ?? throw new IOException("无法读取启动快捷方式。"))!;
        object? shortcut = null;
        try { shortcut = ((dynamic)shell).CreateShortcut(link); return ((dynamic)shortcut).TargetPath; }
        finally { if (shortcut != null) Marshal.FinalReleaseComObject(shortcut); Marshal.FinalReleaseComObject(shell); }
    }
}
