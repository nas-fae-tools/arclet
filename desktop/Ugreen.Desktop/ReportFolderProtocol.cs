using Microsoft.Win32;

namespace Ugreen.Desktop;

/// <summary>当前用户的报告协议入口。卸载按实际命令核对归属，以免移除其它安装的入口。</summary>
internal static class ReportFolderProtocol
{
    internal const string Scheme = "ugreen-nasdiag-report";
    internal const string Option = "--open-report-folder";
    internal const string Error = "报告链接无效，请从本机的分析报告中重试。";

    // Windows 将外部 URI 放进启动参数。先核对参数数量，避免把额外参数交给其它启动入口。
    internal static bool HasSingleUri(string[] arguments) =>
        arguments.Length == 2 && (arguments[1].StartsWith(Scheme + "://open-folder/", StringComparison.Ordinal) ||
                                  arguments[1].StartsWith(Scheme + "://locate-source/", StringComparison.Ordinal));

    internal static string Set(bool enabled, string executable, string classesRoot)
    {
        var path = $@"{classesRoot}\{Scheme}";
        var command = $"\"{Path.GetFullPath(executable)}\" {Option} \"%1\"";
        if (enabled)
        {
            using var key = Registry.CurrentUser.CreateSubKey(path, true);
            key.SetValue("", "URL:NAS诊断助手日志目录");
            key.SetValue("URL Protocol", "");
            using var action = key.CreateSubKey(@"shell\open\command", true);
            action.SetValue("", command);
            return "报告日志目录协议已注册。";
        }

        using (var action = Registry.CurrentUser.OpenSubKey(path + @"\shell\open\command"))
            if (!string.Equals(action?.GetValue("") as string, command, StringComparison.OrdinalIgnoreCase))
                return "当前安装无需移除报告日志目录协议。";
        Registry.CurrentUser.DeleteSubKeyTree(path, false);
        return "本安装的报告日志目录协议已移除。";
    }
}
