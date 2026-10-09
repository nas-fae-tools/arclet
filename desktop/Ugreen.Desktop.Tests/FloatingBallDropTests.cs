using System.Runtime.InteropServices;
using Ugreen.Desktop;

/// <summary>
/// 用 Shell 创建的真实 IDataObject 经过原生 COM 槽位调用接收器，验证 Unicode 多路径、
/// CF_HDROP 读取和状态拒绝；不以假数组绕过 COM 封送，也不依赖桌面拖放源是否可操作。
/// </summary>
internal static class FloatingBallDropTests
{
    public static void Run(Action<bool, string> check)
    {
        Exception? failure = null;
        var thread = new Thread(() => { try { Verify(check); } catch (Exception ex) { failure = ex; } });
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start(); thread.Join();
        if (failure != null) throw new Exception("悬浮球原生拖放测试失败", failure);
    }

    private static void Verify(Action<bool, string> check)
    {
        Marshal.ThrowExceptionForHR(OleInitialize(0));
        var directory = Path.Combine(Path.GetTempPath(), "ugreen-ball-com-" + Guid.NewGuid().ToString("N"));
        nint folder = 0, data = 0, pointer = 0, children = 0;
        var full = new nint[3];
        try
        {
            Directory.CreateDirectory(directory);
            var paths = new[] { Path.Combine(directory, "日志 A.tgz"), Path.Combine(directory, "日志 B.tar.gz"), Path.Combine(directory, "已解压日志") };
            File.WriteAllText(paths[0], "fixture"); File.WriteAllText(paths[1], "fixture"); Directory.CreateDirectory(paths[2]);
            folder = ILCreateFromPathW(directory);
            children = Marshal.AllocHGlobal(paths.Length * nint.Size);
            for (var i = 0; i < paths.Length; i++)
            {
                full[i] = ILCreateFromPathW(paths[i]);
                Marshal.WriteIntPtr(children, i * nint.Size, ILFindLastID(full[i]));
            }
            var iid = new Guid("0000010E-0000-0000-C000-000000000046");
            Marshal.ThrowExceptionForHR(SHCreateDataObject(folder, (uint)paths.Length, children, 0, ref iid, out data));
            var ready = true; var valid = true; var hovering = false; var inside = false; string[] received = []; string error = "";
            var target = new FloatingBallDropTarget(p => ready && valid && p.SequenceEqual(paths), v => hovering = v, p => received = p, text => error = text, v => inside = v);
            pointer = Marshal.GetComInterfaceForObject(target, typeof(IFloatingBallDropTarget));
            var table = Marshal.ReadIntPtr(pointer);
            var enter = Marshal.GetDelegateForFunctionPointer<DataCall>(Marshal.ReadIntPtr(table, 3 * nint.Size));
            var over = Marshal.GetDelegateForFunctionPointer<OverCall>(Marshal.ReadIntPtr(table, 4 * nint.Size));
            var leave = Marshal.GetDelegateForFunctionPointer<LeaveCall>(Marshal.ReadIntPtr(table, 5 * nint.Size));
            var drop = Marshal.GetDelegateForFunctionPointer<DataCall>(Marshal.ReadIntPtr(table, 6 * nint.Size));
            uint effect = 1;
            check(enter(pointer, data, 1, default, ref effect) == 0 && effect == 1 && hovering && error == "", "Shell 多文件与目录经原生 COM 进入后显示接收状态");
            check(drop(pointer, data, 0, default, ref effect) == 0 && received.SequenceEqual(paths) && !hovering, "原生 Drop 保留中文和空格路径，提交一次并清除悬停状态");
            received = []; ready = false; effect = 1;
            enter(pointer, data, 1, default, ref effect);
            drop(pointer, data, 0, default, ref effect);
            check(effect == 0 && received.Length == 0 && !hovering, "服务未就绪时原生拖入拒绝提交");
            ready = true; effect = 1;
            enter(pointer, data, 1, default, ref effect);
            ready = false; effect = 1;
            over(pointer, 1, default, ref effect);
            drop(pointer, data, 0, default, ref effect);
            check(effect == 0 && !hovering && received.Length == 0, "拖入途中核心不可用时收起接收形态，松开不提交");
            ready = true; valid = false; effect = 1;
            enter(pointer, data, 1, default, ref effect);
            check(inside && !hovering, "无效拖入仍抑制状态气泡，同时保持接收形态关闭");
            drop(pointer, data, 0, default, ref effect);
            check(effect == 0 && !hovering && received.Length == 0, "输入验证拒绝时不展开接收形态或提交任务");
            valid = true; effect = 1;
            enter(pointer, data, 1, default, ref effect);
            check(hovering && inside && leave(pointer) == 0 && !hovering && !inside && received.Length == 0, "移出或取消原生拖入时清除接收状态，不提交任务");
            ready = true; effect = 2;
            drop(pointer, data, 0, default, ref effect);
            check(effect == 0 && received.Length == 0 && error == "", "拖放源未允许复制时不执行文件移动或分析");
            GC.KeepAlive(target);
        }
        finally
        {
            if (pointer != 0) Marshal.Release(pointer);
            if (data != 0) Marshal.Release(data);
            if (children != 0) Marshal.FreeHGlobal(children);
            if (folder != 0) ILFree(folder);
            foreach (var item in full) if (item != 0) ILFree(item);
            // 仅清理本测试新建的准确目录；不遍历或删除其它临时文件。
            if (Directory.Exists(directory)) Directory.Delete(directory, true);
            OleUninitialize();
        }
    }

    [UnmanagedFunctionPointer(CallingConvention.StdCall)] private delegate int DataCall(nint self, nint data, uint keys, FloatingBallDropPoint point, ref uint effect);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] private delegate int OverCall(nint self, uint keys, FloatingBallDropPoint point, ref uint effect);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] private delegate int LeaveCall(nint self);
    [DllImport("ole32.dll")] private static extern int OleInitialize(nint reserved);
    [DllImport("ole32.dll")] private static extern void OleUninitialize();
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] private static extern nint ILCreateFromPathW(string path);
    [DllImport("shell32.dll")] private static extern nint ILFindLastID(nint full);
    [DllImport("shell32.dll")] private static extern void ILFree(nint pidl);
    [DllImport("shell32.dll")] private static extern int SHCreateDataObject(nint folder, uint count, nint children, nint inner, ref Guid iid, out nint data);
}
