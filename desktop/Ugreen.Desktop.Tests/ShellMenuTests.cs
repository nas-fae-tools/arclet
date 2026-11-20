using System.Runtime.InteropServices;
using System.Text;
using System.Formats.Tar;
using System.IO.Compression;
using Microsoft.Win32;
using Ugreen.Desktop;

/// <summary>
/// 用 Windows Shell 的真实 IContextMenu 枚举验证过滤与单选，而非只检查注册表字符串。
/// 临时动词使用随机名称；只删除本次创建且仍指向测试 EXE 的键，不修改正式安装菜单。
/// </summary>
internal static class ShellMenuTests
{
    internal static void Run(string directory, string executable, Action<bool, string> check)
    {
        var verb = "NasDiag.Test." + Guid.NewGuid().ToString("N");
        var label = ExplorerContextMenu.Text + "（隔离验收）";
        var archiveLabel = ExplorerContextMenu.ArchiveText + "（隔离验收）";
        try
        {
            ExplorerContextMenu.Set(true, executable, verb: verb);
            foreach (var entry in ExplorerContextMenu.Entries)
            {
                using var key = Registry.CurrentUser.OpenSubKey($@"Software\Classes\{entry.Class}\shell\{verb}", true);
                key!.SetValue("", label);
                using var archiveKey = Registry.CurrentUser.OpenSubKey($@"Software\Classes\{entry.Class}\shell\{verb}.Archive", true);
                archiveKey!.SetValue("", archiveLabel);
            }
            foreach (var name in new[] { "日志 空格.tgz", "日志.TGZ", "日志.tar.gz", "日志.TAR.GZ", "日志.tgz.download.temp", "日志.TGZ.TEMP" })
            {
                var path = Path.Combine(directory, name);
                using (var file = File.Create(path))
                using (var gzip = new GZipStream(file, CompressionLevel.Fastest))
                using (var tar = new TarWriter(gzip))
                using (var content = new MemoryStream(Encoding.UTF8.GetBytes("ordinary diagnostic log\n")))
                    tar.WriteEntry(new PaxTarEntry(TarEntryType.RegularFile, "logs/messages") { DataStream = content });
                var menu = ReadMenu([path]);
                check(menu.Any(text => text.Contains(label)) && menu.Any(text => text.Contains(archiveLabel)),
                    "真实 Shell 菜单显示日志分析和原包归档入口：" + name);
            }
            foreach (var name in new[] { "普通.gz", "普通.temp", "普通.txt", "日志.tar.gz.bak", "日志.tgz.temp.bak" })
            {
                var path = Path.Combine(directory, name); File.WriteAllText(path, "fixture");
                var menu = ReadMenu([path]);
                check(!menu.Any(text => text.Contains(label) || text.Contains(archiveLabel)),
                    "真实 Shell 菜单隐藏不支持格式的分析和归档入口：" + name);
            }
            var folderMenu = ReadMenu([directory]);
            check(folderMenu.Any(text => text.Contains(label)) && folderMenu.Any(text => text.Contains(archiveLabel)),
                "真实 Shell 菜单显示单个文件夹分析和结果目录归档入口");
            var multipleMenu = ReadMenu([Path.Combine(directory, "日志 空格.tgz"), Path.Combine(directory, "日志.TGZ")]);
            check(!multipleMenu.Any(text => text.Contains(label) || text.Contains(archiveLabel)), "真实 Shell 菜单隐藏多选日志包的分析和归档入口");
            var folder = Path.Combine(directory, "日志 文件夹"); Directory.CreateDirectory(folder);
            var mixedMenu = ReadMenu([Path.Combine(directory, "日志.tar.gz"), folder]);
            check(!mixedMenu.Any(text => text.Contains(label) || text.Contains(archiveLabel)), "真实 Shell 菜单隐藏日志包与文件夹混选入口");
            var archiveNamedFolder = Path.Combine(directory, "目录.tgz"); Directory.CreateDirectory(archiveNamedFolder);
            var namedFolderMenu = ReadMenu([archiveNamedFolder]);
            check(namedFolderMenu.Count(text => text.Contains(label)) == 1 && namedFolderMenu.Count(text => text.Contains(archiveLabel)) == 1,
                "目录名称带日志包后缀时不重复显示分析或归档菜单");
        }
        finally { ExplorerContextMenu.Set(false, executable, verb: verb); }
    }

    // 同一选择只枚举一次真实 COM 菜单，同时检查分析与归档动词，避免重复调用 Shell 扩展。
    private static List<string> ReadMenu(string[] paths)
    {
        var pidls = paths.Select(ILCreateFromPathW).ToArray();
        IShellItemArray? items = null; IContextMenu? context = null;
        var menu = CreatePopupMenu();
        try
        {
            Marshal.ThrowExceptionForHR(SHCreateShellItemArrayFromIDLists((uint)pidls.Length, pidls, out items));
            var handler = new Guid("3981E225-F559-11D3-8E3A-00C04F6837D5"); // BHID_SFUIObject
            var iid = typeof(IContextMenu).GUID;
            items.BindToHandler(0, ref handler, ref iid, out context);
            Marshal.ThrowExceptionForHR(context.QueryContextMenu(menu, 0, 1, 0x7FFF, 0));
            var entries = new List<string>();
            for (var i = 0; i < GetMenuItemCount(menu); i++)
            {
                var text = new StringBuilder(512); GetMenuStringW(menu, (uint)i, text, text.Capacity, 0x400);
                entries.Add(text.ToString().Replace("&", ""));
            }
            return entries;
        }
        finally
        {
            DestroyMenu(menu);
            if (context != null) Marshal.FinalReleaseComObject(context);
            if (items != null) Marshal.FinalReleaseComObject(items);
            foreach (var pidl in pidls) ILFree(pidl);
        }
    }

    [ComImport, Guid("B63EA76D-1F85-456F-A19C-48159EFA858B"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IShellItemArray
    {
        void BindToHandler(nint bindContext, ref Guid handler, ref Guid iid, [MarshalAs(UnmanagedType.Interface)] out IContextMenu context);
    }
    [ComImport, Guid("000214E4-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IContextMenu
    {
        [PreserveSig] int QueryContextMenu(nint menu, uint index, uint first, uint last, uint flags);
    }
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] private static extern nint ILCreateFromPathW(string path);
    [DllImport("shell32.dll")] private static extern void ILFree(nint pidl);
    [DllImport("shell32.dll")] private static extern int SHCreateShellItemArrayFromIDLists(uint count, nint[] pidls, out IShellItemArray items);
    [DllImport("user32.dll")] private static extern nint CreatePopupMenu();
    [DllImport("user32.dll")] private static extern bool DestroyMenu(nint menu);
    [DllImport("user32.dll")] private static extern int GetMenuItemCount(nint menu);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetMenuStringW(nint menu, uint item, StringBuilder text, int length, uint flags);
}
