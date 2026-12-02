using System.Runtime.InteropServices;

namespace Ugreen.Desktop;

/// <summary>
/// 使用系统文件浏览窗口选择日志包和目录，只保留系统原有的打开、取消控件。
/// 在系统打开命令处理前保存混合清单，避免系统过滤文件夹；取消返回空清单。
/// 此处只选择路径，目录扫描和分析由 Go 核心完成，不引入另一个文件管理界面。
/// </summary>
internal static class AnalysisInputPicker
{
    private const int Cancelled = unchecked((int)0x800704C7);

    internal static string[] Pick(nint owner)
    {
        var type = Type.GetTypeFromCLSID(new Guid("DC1C5A9C-E88A-4DDE-A5A1-60F82A20AEF7"), true)!;
        var dialog = (IFileOpenDialog)Activator.CreateInstance(type)!;
        uint cookie = 0;
        try
        {
            dialog.GetOptions(out var options);
            dialog.SetOptions(options | 0x200 | 0x40 | 0x800 | 0x8 | 0x100000);
            dialog.SetTitle("选择日志包或存放日志包的文件夹");
            dialog.SetFileTypes(1, [new FilterSpec("日志包", "*.tgz;*.tgz*.temp;*.tar.gz;*.zip")]);
            using var events = new DialogEvents(dialog, owner);
            dialog.Advise(events, out cookie);
            var result = dialog.Show(owner);
            GC.KeepAlive(events);
            if (result == Cancelled) return events.Selected;
            Marshal.ThrowExceptionForHR(result);
            return events.Selected;
        }
        finally
        {
            try { if (cookie != 0) dialog.Unadvise(cookie); }
            finally { Marshal.FinalReleaseComObject(dialog); }
        }
    }

    private static string[] ReadSelection(IFileOpenDialog dialog, bool fromView)
    {
        IShellItemArray items;
        if (fromView)
        {
            // GetSelectedItems 会按文件模式过滤目录；混选时直接读取原生 Shell 视图。
            var viewId = typeof(IFolderView).GUID;
            ((IServiceProvider)dialog).QueryService(ref viewId, ref viewId, out var view);
            try
            {
                var arrayId = typeof(IShellItemArray).GUID;
                view.Items(1, ref arrayId, out items);
            }
            catch (COMException ex) when (ex.HResult == unchecked((int)0x80070490))
            {
                // 文件名可直接输入绝对路径；列表未选项时交回系统校验及提交。
                return [];
            }
            finally { Marshal.FinalReleaseComObject(view); }
        }
        else dialog.GetSelectedItems(out items);
        try
        {
            items.GetCount(out var count);
            var paths = new List<string>();
            for (uint i = 0; i < count; i++)
            {
                items.GetItemAt(i, out var item);
                try
                {
                    item.GetDisplayName(0x80058000, out var text);
                    string path;
                    try { path = Marshal.PtrToStringUni(text) ?? throw new IOException("无法读取所选路径。"); }
                    finally { Marshal.FreeCoTaskMem(text); }
                    item.GetAttributes(0x20000000, out var attributes);
                    if ((attributes & 0x20000000) == 0 && !MainWindow.IsArchive(path))
                        throw new IOException($"请选择 TGZ、TGZ.TEMP、TAR.GZ、ZIP 日志包或存放日志包的文件夹：{path}");
                    paths.Add(path);
                }
                finally { Marshal.FinalReleaseComObject(item); }
            }
            return paths.ToArray();
        }
        finally { Marshal.FinalReleaseComObject(items); }
    }

    /// <summary>
    /// 系统默认打开操作会先过滤混选中的文件夹，单选文件夹则会进入目录。
    /// 因此只接管原生打开按钮的确认命令，在系统处理前保存列表选择并关闭窗口。
    /// 双击目录和地址栏导航仍交给系统；文件名输入框的提交仍使用系统校验回调。
    /// </summary>
    [ComVisible(true), ClassInterface(ClassInterfaceType.None)]
    public sealed class DialogEvents(IFileOpenDialog dialog, nint owner) : IFileDialogEvents, IDisposable
    {
        public string[] Selected { get; private set; } = [];
        private nint _window;
        private SubclassProc? _procedure;

        private int Confirm()
        {
            try
            {
                var paths = ReadSelection(dialog, false);
                if (paths.Length == 0) throw new IOException("请先选中日志包或文件夹。");
                Selected = paths;
                return 0;
            }
            catch (Exception ex)
            {
                MessageBoxW(_window != 0 ? _window : owner, $"无法选择分析输入：{ex.Message}", "NAS诊断助手", 0x30);
                return 1;
            }
        }
        public int OnFileOk(nint sender) => Confirm();
        public int OnFolderChanging(nint sender, IShellItem folder) => 0;
        public int OnFolderChange(nint sender)
        {
            if (_window != 0) return 0;
            ((IOleWindow)dialog).GetWindow(out _window);
            _procedure = WindowMessage;
            if (!SetWindowSubclass(_window, _procedure, 1, 0))
                throw new IOException("无法准备系统选择窗口，请关闭后重试。");
            return 0;
        }
        public int OnSelectionChange(nint sender) => 0;
        public int OnShareViolation(nint sender, IShellItem item, out uint response) { response = 0; return 0; }
        public int OnTypeChange(nint sender) => 0;
        public int OnOverwrite(nint sender, IShellItem item, out uint response) { response = 0; return 0; }

        private nint WindowMessage(nint window, uint message, nuint wParam, nint lParam, nuint id, nuint data)
        {
            if (message == 0x0111 && (wParam & 0xffff) == 1)
            {
                var edit = GetDlgItem(window, 1148);
                var focus = GetFocus();
                // 文件名输入框提交可用于导航，不能把尚未提交的文字当作列表选择。
                if (focus != edit && !IsChild(edit, focus))
                {
                    try
                    {
                        var paths = ReadSelection(dialog, true);
                        if (paths.Any(path => Directory.Exists(path) || !MainWindow.IsArchive(path)))
                        {
                            Selected = paths;
                            // 路径已保存，交给系统的取消命令关闭窗口，跳过仅允许文件的最终校验。
                            // 使用异步命令退出当前打开操作；用户实际取消时 Selected 仍为空。
                            if (!PostMessageW(window, 0x0111, 2, GetDlgItem(window, 2)))
                                throw new IOException("无法确认系统选择，请重新选择后重试。");
                            return 0;
                        }
                    }
                    catch (Exception ex)
                    {
                        Selected = [];
                        MessageBoxW(window, $"无法选择分析输入：{ex.Message}", "NAS诊断助手", 0x30);
                        return 0;
                    }
                }
            }
            if (message == 0x0082)
            {
                RemoveWindowSubclass(window, _procedure!, 1);
                _window = 0;
            }
            return DefSubclassProc(window, message, wParam, lParam);
        }

        public void Dispose()
        {
            if (_window != 0 && _procedure != null) RemoveWindowSubclass(_window, _procedure, 1);
            _window = 0;
            GC.KeepAlive(_procedure);
        }

    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int MessageBoxW(nint owner, string text, string title, uint flags);

    private delegate nint SubclassProc(nint window, uint message, nuint wParam, nint lParam, nuint id, nuint data);
    [DllImport("comctl32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetWindowSubclass(nint window, SubclassProc procedure, nuint id, nuint data);
    [DllImport("comctl32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool RemoveWindowSubclass(nint window, SubclassProc procedure, nuint id);
    [DllImport("comctl32.dll")]
    private static extern nint DefSubclassProc(nint window, uint message, nuint wParam, nint lParam);
    [DllImport("user32.dll")]
    private static extern nint GetDlgItem(nint window, int id);
    [DllImport("user32.dll")]
    private static extern nint GetFocus();
    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool IsChild(nint parent, nint child);
    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool PostMessageW(nint window, uint message, nuint wParam, nint lParam);

    [ComImport, Guid("00000114-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface IOleWindow
    {
        void GetWindow(out nint window);
        void ContextSensitiveHelp([MarshalAs(UnmanagedType.Bool)] bool enter);
    }

    [ComImport, Guid("6D5140C1-7436-11CE-8034-00AA006009FA"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface IServiceProvider
    {
        void QueryService(ref Guid service, ref Guid iid, out IFolderView view);
    }

    [ComImport, Guid("CDE725B0-CCC9-4519-917E-325D72FAB4CE"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface IFolderView
    {
        void GetCurrentViewMode(out uint mode);
        void SetCurrentViewMode(uint mode);
        void GetFolder(ref Guid iid, out nint folder);
        void Item(int index, out nint item);
        void ItemCount(uint flags, out int count);
        void Items(uint flags, ref Guid iid, out IShellItemArray items);
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public readonly struct FilterSpec(string name, string spec)
    {
        [MarshalAs(UnmanagedType.LPWStr)] public readonly string Name = name;
        [MarshalAs(UnmanagedType.LPWStr)] public readonly string Spec = spec;
    }

    // 接口方法按 Windows SDK 的原始虚表顺序声明；未调用的方法也必须保留其位置。
    [ComImport, Guid("D57C7288-D4AD-4768-BE02-9D969532D960"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface IFileOpenDialog
    {
        [PreserveSig] int Show(nint owner);
        void SetFileTypes(uint count, [MarshalAs(UnmanagedType.LPArray, SizeParamIndex = 0)] FilterSpec[] filters);
        void SetFileTypeIndex(uint index);
        void GetFileTypeIndex(out uint index);
        void Advise(IFileDialogEvents events, out uint cookie);
        void Unadvise(uint cookie);
        void SetOptions(uint options);
        void GetOptions(out uint options);
        void SetDefaultFolder(IShellItem folder);
        void SetFolder(IShellItem folder);
        void GetFolder(out IShellItem folder);
        void GetCurrentSelection(out IShellItem item);
        void SetFileName([MarshalAs(UnmanagedType.LPWStr)] string name);
        void GetFileName([MarshalAs(UnmanagedType.LPWStr)] out string name);
        void SetTitle([MarshalAs(UnmanagedType.LPWStr)] string title);
        void SetOkButtonLabel([MarshalAs(UnmanagedType.LPWStr)] string label);
        void SetFileNameLabel([MarshalAs(UnmanagedType.LPWStr)] string label);
        void GetResult(out IShellItem item);
        void AddPlace(IShellItem item, uint placement);
        void SetDefaultExtension([MarshalAs(UnmanagedType.LPWStr)] string extension);
        void Close(int result);
        void SetClientGuid(ref Guid guid);
        void ClearClientData();
        void SetFilter(nint filter);
        void GetResults(out IShellItemArray items);
        void GetSelectedItems(out IShellItemArray items);
    }

    [ComImport, Guid("B63EA76D-1F85-456F-A19C-48159EFA858B"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface IShellItemArray
    {
        void BindToHandler(nint context, ref Guid handler, ref Guid iid, out nint result);
        void GetPropertyStore(uint flags, ref Guid iid, out nint result);
        void GetPropertyDescriptionList(nint key, ref Guid iid, out nint result);
        void GetAttributes(uint flags, uint mask, out uint attributes);
        void GetCount(out uint count);
        void GetItemAt(uint index, out IShellItem item);
        void EnumItems(out nint items);
    }

    [ComImport, Guid("43826D1E-E718-42EE-BC55-A1E261C37BFE"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface IShellItem
    {
        void BindToHandler(nint context, ref Guid handler, ref Guid iid, out nint result);
        void GetParent(out IShellItem parent);
        void GetDisplayName(uint kind, out nint name);
        void GetAttributes(uint mask, out uint attributes);
        void Compare(IShellItem other, uint hint, out int order);
    }

    [ComVisible(true), Guid("973510DB-7D7F-452B-8975-74A85828D354"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface IFileDialogEvents
    {
        [PreserveSig] int OnFileOk(nint sender);
        [PreserveSig] int OnFolderChanging(nint sender, IShellItem folder);
        [PreserveSig] int OnFolderChange(nint sender);
        [PreserveSig] int OnSelectionChange(nint sender);
        [PreserveSig] int OnShareViolation(nint sender, IShellItem item, out uint response);
        [PreserveSig] int OnTypeChange(nint sender);
        [PreserveSig] int OnOverwrite(nint sender, IShellItem item, out uint response);
    }

}
