namespace Ugreen.Desktop;

/// <summary>
/// 资源管理器使用独立 GUI 参数，不改变原 CLI 的参数含义。只接受一个路径，
/// 测试和开发仍可指定数据目录；路径在调用进程中转为绝对路径，再交给主实例。
/// </summary>
internal static class ShellAnalysisInput
{
    internal const string Option = "--shell-analyze";
    internal const string ArchiveOption = "--shell-archive";

    internal static string? Parse(string[] arguments, string option = Option)
    {
        if (!arguments.Any(a => a == option || a.StartsWith(option + "=", StringComparison.Ordinal))) return null;
        var inputs = new List<string>();
        for (var i = 0; i < arguments.Length; i++)
        {
            if (arguments[i] == "--data-dir" && i + 1 < arguments.Length) { i++; continue; }
            inputs.Add(arguments[i]);
        }
        if (inputs.Count != 2 || inputs[0] != option || string.IsNullOrWhiteSpace(inputs[1]))
            throw new IOException("右键操作仅支持单选，请选择一个日志包或文件夹后重试。");
        try { return Path.GetFullPath(inputs[1]); }
        catch (ArgumentException ex) { throw new IOException("右键操作路径无效，请重新选择日志包或文件夹。", ex); }
    }
}
