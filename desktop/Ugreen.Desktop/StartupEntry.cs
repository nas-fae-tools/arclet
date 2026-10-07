using System.Runtime.InteropServices;
using System.Security;
using Microsoft.Win32;

namespace Ugreen.Desktop;

/// <summary>
/// 沿用旧版的当前用户 Run 项及启动快捷方式。注册表受策略限制时回退到 Shell 快捷方式；
/// 两个入口互斥，避免登录后重复启动。路径参数仅用于系统适配和隔离验收，界面不提供额外配置。
/// </summary>
internal static class StartupEntry
{
    public static void Set(bool enabled, string executable, string registryPath, string name, string link)
    {
        Exception? registryError = null;
        try
        {
            using var key = Registry.CurrentUser.CreateSubKey(registryPath, true);
            if (enabled) key.SetValue(name, $"\"{executable}\" --silent");
            else key.DeleteValue(name, false);
        }
        catch (Exception ex) when (ex is UnauthorizedAccessException or SecurityException or IOException)
        { registryError = ex; }
        if (!enabled)
        {
            if (File.Exists(link)) File.Delete(link);
            if (registryError != null) throw new IOException("无法关闭注册表自启，请检查账户权限。", registryError);
        }
        else if (registryError == null)
        {
            if (File.Exists(link)) File.Delete(link);
        }
        else
        {
            try { CreateLink(link, executable); }
            catch (Exception ex) { throw new IOException($"无法开启自启：注册表写入失败，启动快捷方式也未能创建。{ex.Message}", registryError); }
        }
    }
    internal static void CreateLink(string path, string executable)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        object? shell = null, shortcut = null;
        try
        {
            shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell") ?? throw new IOException("系统未提供启动快捷方式组件。"));
            shortcut = ((dynamic)shell!).CreateShortcut(path);
            ((dynamic)shortcut).TargetPath = executable;
            ((dynamic)shortcut).Arguments = "--silent";
            ((dynamic)shortcut).WorkingDirectory = Path.GetDirectoryName(executable);
            ((dynamic)shortcut).Save();
        }
        finally
        {
            if (shortcut != null) Marshal.FinalReleaseComObject(shortcut);
            if (shell != null) Marshal.FinalReleaseComObject(shell);
        }
    }
}
