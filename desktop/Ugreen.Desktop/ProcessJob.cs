using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace Ugreen.Desktop;

/// <summary>关闭作业句柄时终止残留核心及子进程，防止前端崩溃后监控仍后台运行。</summary>
internal sealed class ProcessJob : IDisposable
{
    private readonly SafeFileHandle _handle;
    internal static ProcessJob? ForCli(Process process, IReadOnlyList<string> arguments)
    {
        try { return new ProcessJob(process); }
        catch (Win32Exception error) when (error.NativeErrorCode == 5 && process.HasExited &&
            arguments is ["-version" or "--version" or "-h" or "--h" or "-help" or "--help"] or
                [ReportFolderProtocol.Option, _])
        {
            // 信息命令和报告目录入口可能先于作业关联退出，不会留下分析任务。
            return null;
        }
        catch
        {
            // 无法关联仍运行的核心时必须停止并等待，不能让前端报错后继续写文件。
            try
            {
                if (!process.HasExited) process.Kill(true);
                process.WaitForExit();
            }
            catch (Exception error) when (error is Win32Exception or InvalidOperationException && process.HasExited) { }
            throw;
        }
    }
    public ProcessJob(Process process)
    {
        _handle = CreateJobObjectW(0, null);
        if (_handle.IsInvalid) throw new Win32Exception(Marshal.GetLastWin32Error(), "无法创建分析服务作业。");
        var limits = new ExtendedLimits { Basic = new BasicLimits { LimitFlags = 0x2000 } };
        if (!SetInformationJobObject(_handle, 9, ref limits, Marshal.SizeOf<ExtendedLimits>()) || !AssignProcessToJobObject(_handle, process.Handle))
        { var error = Marshal.GetLastWin32Error(); _handle.Dispose(); throw new Win32Exception(error, "无法管理分析服务生命周期。"); }
    }
    public void Dispose() => _handle.Dispose();
    [StructLayout(LayoutKind.Sequential)] private struct BasicLimits
    {
        public long ProcessTime, JobTime;
        public uint LimitFlags;
        public nuint MinWorkingSet, MaxWorkingSet;
        public uint ActiveProcessLimit;
        public nuint Affinity;
        public uint PriorityClass, SchedulingClass;
    }
    [StructLayout(LayoutKind.Sequential)] private struct IoCounters { public ulong ReadOps, WriteOps, OtherOps, ReadBytes, WriteBytes, OtherBytes; }
    [StructLayout(LayoutKind.Sequential)] private struct ExtendedLimits
    { public BasicLimits Basic; public IoCounters Io; public nuint ProcessMemory, JobMemory, PeakProcessMemory, PeakJobMemory; }
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)] private static extern SafeFileHandle CreateJobObjectW(nint attributes, string? name);
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool SetInformationJobObject(SafeFileHandle job, int kind, ref ExtendedLimits limits, int size);
    [DllImport("kernel32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static extern bool AssignProcessToJobObject(SafeFileHandle job, nint process);
}
