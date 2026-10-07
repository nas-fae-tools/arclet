using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace Ugreen.Desktop;

/// <summary>
/// 只记录本次成功任务报告的文件身份、大小及写入时间，与 Go 的 ReportInfo 一致。
/// 打开前及核心恢复时重新核对；文件替换即使保留时间和大小，也不能成为旧任务的报告。
/// </summary>
internal sealed record ReportInfo(long Size, long WriteTime, string Identity);
internal static class ReportFile
{
    internal static ReportInfo Read(string path)
    {
        for (var current = Path.GetFullPath(path); current != null; current = Path.GetDirectoryName(current))
            if ((File.GetAttributes(current) & FileAttributes.ReparsePoint) != 0)
                throw new IOException("报告路径涉及链接，请重新分析。");
        using var handle = File.OpenHandle(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        if (!GetFileInformationByHandle(handle, out var info)) throw new IOException("无法读取报告文件信息，请检查权限后重新分析。");
        if ((info.Attributes & 0x410) != 0) throw new IOException("报告路径不是普通文件，请重新分析。");
        return new ReportInfo((long)((ulong)info.SizeHigh << 32 | info.SizeLow),
            (long)((ulong)info.WriteTimeHigh << 32 | info.WriteTimeLow),
            $"{info.Volume:X8}:{info.IndexHigh:X8}:{info.IndexLow:X8}");
    }
    [StructLayout(LayoutKind.Sequential)] private struct FileInformation
    {
        public uint Attributes, CreationLow, CreationHigh, AccessLow, AccessHigh, WriteTimeLow, WriteTimeHigh;
        public uint Volume, SizeHigh, SizeLow, Links, IndexHigh, IndexLow;
    }
    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)] private static extern bool GetFileInformationByHandle(SafeFileHandle handle, out FileInformation information);
}
