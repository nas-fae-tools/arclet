using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
using System.Text;

namespace Ugreen.Desktop;

[StructLayout(LayoutKind.Sequential)]
public struct FloatingBallDropPoint { public int X, Y; }

// 标准 IDropTarget 顺序和 IID 不能改变；Explorer 跨进程通过系统 COM 封送调用。
[ComVisible(true), Guid("00000122-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IFloatingBallDropTarget
{
    [PreserveSig] int DragEnter(nint data, uint keys, FloatingBallDropPoint point, ref uint effect);
    [PreserveSig] int DragOver(uint keys, FloatingBallDropPoint point, ref uint effect);
    [PreserveSig] int DragLeave();
    [PreserveSig] int Drop(nint data, uint keys, FloatingBallDropPoint point, ref uint effect);
}

/// <summary>
/// 只接收 CF_HDROP 的真实文件路径，复用前端输入和就绪判断，不新增文件扫描或分析流程。
/// STGMEDIUM 由 ReleaseStgMedium 释放；DragQueryFile 接收 HGLOBAL 句柄而非锁定后的地址。
/// 回调不保留 Explorer 的 IDataObject，并把异常转换为中文反馈，避免越过 COM 边界。
/// </summary>
[ComVisible(true), ClassInterface(ClassInterfaceType.None)]
public sealed class FloatingBallDropTarget : IFloatingBallDropTarget
{
    private readonly Func<string[], bool> _accept;
    private readonly Action<bool> _hover;
    private readonly Action<string[]> _drop;
    private readonly Action<string> _error;
    private readonly Action<bool>? _presence;
    private string[] _paths = [];

    internal FloatingBallDropTarget(Func<string[], bool> accept, Action<bool> hover, Action<string[]> drop, Action<string> error, Action<bool>? presence = null)
    { _accept = accept; _hover = hover; _drop = drop; _error = error; _presence = presence; }

    public int DragEnter(nint data, uint keys, FloatingBallDropPoint point, ref uint effect)
    {
        // 无效内容也属于拖入过程，只抑制悬停汇报，不改变已有的接收判定与拒绝规则。
        try { _presence?.Invoke(true); _paths = ReadPaths(data); effect = Effect(effect); _hover(effect != 0); }
        catch (Exception ex) { _paths = []; effect = 0; _hover(false); _error("无法读取拖入内容：" + ex.Message); }
        return 0;
    }
    public int DragOver(uint keys, FloatingBallDropPoint point, ref uint effect)
    {
        try { effect = Effect(effect); _hover(effect != 0); }
        catch (Exception ex) { effect = 0; _hover(false); _error("无法接收拖入内容：" + ex.Message); }
        return 0;
    }
    public int DragLeave()
    {
        _paths = [];
        try { _hover(false); _presence?.Invoke(false); }
        catch (Exception ex) { _error("无法恢复悬浮球状态：" + ex.Message); }
        return 0;
    }
    public int Drop(nint data, uint keys, FloatingBallDropPoint point, ref uint effect)
    {
        try
        {
            _paths = ReadPaths(data);
            effect = Effect(effect);
            if (effect != 0) _drop(_paths);
        }
        catch (Exception ex) { effect = 0; _error("无法提交拖入内容：" + ex.Message); }
        finally { DragLeave(); }
        return 0;
    }
    private uint Effect(uint allowed) => (allowed & 1) != 0 && _paths.Length > 0 && _accept(_paths) ? 1u : 0;

    private static string[] ReadPaths(nint data)
    {
        if (data == 0) return [];
        // 借用 IDataObject 原始指针读取原生 CF_HDROP，避免依赖 WinRT 对象包装。
        // 仅调用 IDataObject 的标准 GetData / QueryGetData 槽位，不持有或释放源对象引用。
        var table = Marshal.ReadIntPtr(data);
        var query = Marshal.GetDelegateForFunctionPointer<QueryData>(Marshal.ReadIntPtr(table, 5 * nint.Size));
        var get = Marshal.GetDelegateForFunctionPointer<GetData>(Marshal.ReadIntPtr(table, 3 * nint.Size));
        var format = new FORMATETC { cfFormat = 15, dwAspect = DVASPECT.DVASPECT_CONTENT, lindex = -1, tymed = TYMED.TYMED_HGLOBAL };
        if (query(data, ref format) != 0) return [];
        Marshal.ThrowExceptionForHR(get(data, ref format, out var medium));
        try
        {
            if (medium.Type != TYMED.TYMED_HGLOBAL || medium.Handle == 0) return [];
            var count = DragQueryFileW(medium.Handle, uint.MaxValue, null, 0);
            var paths = new string[count];
            for (uint i = 0; i < count; i++)
            {
                var length = DragQueryFileW(medium.Handle, i, null, 0);
                var buffer = new StringBuilder((int)length + 1);
                DragQueryFileW(medium.Handle, i, buffer, (uint)buffer.Capacity);
                paths[i] = buffer.ToString();
            }
            return paths;
        }
        finally { ReleaseStgMedium(ref medium); }
    }
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] private static extern uint DragQueryFileW(nint drop, uint index, StringBuilder? path, uint size);
    [StructLayout(LayoutKind.Sequential)] private struct DropMedium { public TYMED Type; public nint Handle, Release; }
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] private delegate int QueryData(nint data, ref FORMATETC format);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] private delegate int GetData(nint data, ref FORMATETC format, out DropMedium medium);
    [DllImport("ole32.dll")] private static extern void ReleaseStgMedium(ref DropMedium medium);
}
