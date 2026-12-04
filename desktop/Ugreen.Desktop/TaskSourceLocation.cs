namespace Ugreen.Desktop;

/// <summary>
/// 原包定位只使用任务登记路径，不从名称、当前默认目录或归档提示猜测位置。
/// 文件系统核验由调用方放到后台；返回值不授予删除、归档或重新处理资格。
/// </summary>
internal readonly record struct TaskSourceLocation(string Path, string Label, string Hint, bool SelectFile, bool Available)
{
    internal readonly record struct Input(string Source, bool DirectoryInput, string DownloadDirectory = "");
    public bool CanReveal => Available && SelectFile;

    public static TaskSourceLocation Probe(Input input)
    {
        var label = input.DirectoryInput ? "打开源目录" : "定位日志包";
        try
        {
            if (input.Source.Length > 0)
            {
                if (!System.IO.Path.IsPathFullyQualified(input.Source))
                    return new("", label, "日志路径无效，无法定位。", false, false);
                var source = System.IO.Path.GetFullPath(input.Source);
                try
                {
                    var directory = (File.GetAttributes(source) & FileAttributes.Directory) != 0;
                    if (directory != input.DirectoryInput)
                        return new(source, label, "原路径的文件类型已改变，请检查日志位置。", false, false);
                    return new(source, label, source, !directory, true);
                }
                catch (Exception ex) when (ex is FileNotFoundException or DirectoryNotFoundException) { }
                if (input.DirectoryInput) return new(source, label, "源目录不存在或暂不可访问。", false, false);
                return Folder(System.IO.Path.GetDirectoryName(source) ?? "",
                    input.DownloadDirectory.Length > 0 ? "打开下载目录" : "打开原包所在目录",
                    "原日志包不存在，打开其原所在目录。", label);
            }
            if (input.DownloadDirectory.Length > 0)
                return Folder(input.DownloadDirectory, "打开下载目录", "日志包尚未完整下载，打开本批次下载目录。", label);
            return new("", label, "尚无完整日志包可定位。", false, false);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
        {
            return new("", label, "日志位置暂不可访问，请检查磁盘、网络和访问权限。", false, false);
        }
    }

    private static TaskSourceLocation Folder(string path, string label, string hint, string unavailableLabel)
    {
        if (path.Length == 0 || !System.IO.Path.IsPathFullyQualified(path) || !Directory.Exists(path))
            return new("", unavailableLabel, "原日志包不存在，原所在目录也不存在或暂不可访问。", false, false);
        return new(System.IO.Path.GetFullPath(path), label, hint + "\n" + path, false, true);
    }
}
