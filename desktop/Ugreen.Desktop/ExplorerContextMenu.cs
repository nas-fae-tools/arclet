using System.Runtime.InteropServices;
using Microsoft.Win32;

namespace Ugreen.Desktop;

/// <summary>
/// 只添加当前用户的补充 Shell 动词，不接管扩展名的默认关联。文件系统项用规范 AQS
/// 文件名条件区分日志包，兼容 Windows 11 将有效 TGZ/TAR.GZ 当作压缩文件夹的行为。
/// Directory 提供真实目录入口，不包含空白处及虚拟文件夹。
/// 卸载按实际调用命令核对归属，保留已改指向其它版本的同名菜单。
/// classesRoot 和 verb 仅供隔离验收使用，正式安装固定注册到 HKCU Software\Classes。
/// </summary>
internal static class ExplorerContextMenu
{
    internal const string Verb = "NasDiag.Analyze";
    internal const string Text = "用 NAS诊断助手分析";
    internal const string ArchiveVerb = "NasDiag.Archive";
    internal const string ArchiveText = "用 NAS诊断助手归档";
    internal const string ArchiveFilter = "System.FileName:~>\".tgz\" OR System.FileName:~>\".tar.gz\" OR (System.FileName:~=\".tgz\" AND System.FileName:~>\".temp\")";
    internal static readonly (string Class, string? Filter)[] Entries = [
        ("AllFilesystemObjects", ArchiveFilter),
        ("Directory", null)
    ];

    internal static string Command(string executable, bool archive = false) => $"\"{Path.GetFullPath(executable)}\" {(archive ? ShellAnalysisInput.ArchiveOption : ShellAnalysisInput.Option)} \"%1\"";

    internal static string Set(bool enabled, string executable, string classesRoot = @"Software\Classes", string verb = Verb)
    {
        SetVerb(enabled, executable, classesRoot, verb, false);
        SetVerb(enabled, executable, classesRoot, verb == Verb ? ArchiveVerb : verb + ".Archive", true);
        if (classesRoot == @"Software\Classes") SHChangeNotify(0x08000000, 0, 0, 0);
        return enabled ? "资源管理器单选分析与归档菜单已启用。" : "本安装的资源管理器右键菜单已移除，其它版本入口已保留。";
    }

    private static void SetVerb(bool enabled, string executable, string classesRoot, string verb, bool archive)
    {
        var command = Command(executable, archive);
        foreach (var entry in Entries)
        {
            var path = $@"{classesRoot}\{entry.Class}\shell\{verb}";
            if (enabled)
            {
                using var key = Registry.CurrentUser.CreateSubKey(path, true);
                key.SetValue("", archive ? ArchiveText : Text);
                key.SetValue("Icon", $"\"{Path.GetFullPath(executable)}\",0");
                key.SetValue("MultiSelectModel", "Single");
                if (entry.Filter != null) key.SetValue("AppliesTo", entry.Filter);
                using var action = key.CreateSubKey("command", true);
                action.SetValue("", command);
            }
            else
            {
                using var action = Registry.CurrentUser.OpenSubKey(path + @"\command");
                if (!string.Equals(action?.GetValue("") as string, command, StringComparison.OrdinalIgnoreCase)) continue;
                Registry.CurrentUser.DeleteSubKeyTree(path, false);
            }
        }
    }

    [DllImport("shell32.dll")] private static extern void SHChangeNotify(uint eventId, uint flags, nint first, nint second);
}
