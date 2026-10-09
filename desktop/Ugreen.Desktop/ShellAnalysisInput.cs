namespace Ugreen.Desktop;

/// <summary>
/// 资源管理器使用独立 GUI 参数，不改变原 CLI 的参数含义。只接受一个路径，
/// 测试和开发仍可指定数据目录；路径在调用进程中转为绝对路径，再交给主实例。
/// </summary>
internal static class ShellAnalysisInput
{
    internal const string Option = "--shell-analyze";

    internal static string? Parse(string[] arguments)
    {
        if (!arguments.Any(a => a == Option || a.StartsWith(Option + "=", StringComparison.Ordinal))) return null;
        var inputs = new List<string>();
        for (var i = 0; i < arguments.Length; i++)
        {
            if (arguments[i] == "--data-dir" && i + 1 < arguments.Length) { i++; continue; }
            inputs.Add(arguments[i]);
        }
        if (inputs is not [Option, var path] || string.IsNullOrWhiteSpace(path))
            throw new IOException("右键分析仅支持单选，请选择一个日志包或文件夹后重试。");
        try { return Path.GetFullPath(path); }
        catch (ArgumentException ex) { throw new IOException("右键分析路径无效，请重新选择日志包或文件夹。", ex); }
    }
}
