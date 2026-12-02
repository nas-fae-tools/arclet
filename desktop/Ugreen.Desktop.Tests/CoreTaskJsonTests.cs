using System.Text.Json;
using Ugreen.Desktop;

internal static class CoreTaskJsonTests
{
    public static void Run(Action<bool, string> check)
    {
        // 恢复历史与实时事件都会经过同一字符串读取入口；核心对未知 SN 使用 omitempty。
        foreach (var historical in new[] { true, false })
        {
            using var document = JsonDocument.Parse($$"""
                {"id":"task-1","source":"diag.tgz","historical":{{historical.ToString().ToLowerInvariant()}},
                 "state":"succeeded","stage":"","error":"","summary":"","output":"diag","log":"","report_state":"available"}
                """);
            var task = document.RootElement;
            check(CoreTaskJson.ReadString(task, "id") == "task-1" &&
                CoreTaskJson.ReadString(task, "source") == "diag.tgz" &&
                CoreTaskJson.ReadString(task, "device_serial", optional: true) == "",
                historical ? "旧历史缺少序列号时可恢复任务，不触发启动异常" : "新任务尚无序列号时可读取事件，不触发界面异常");
        }
        foreach (var (json, expected) in new[] { ("\"SN001\"", "SN001"), ("\"\"", ""), ("null", "") })
        {
            using var document = JsonDocument.Parse("{\"device_serial\":" + json + "}");
            check(CoreTaskJson.ReadString(document.RootElement, "device_serial", optional: true) == expected,
                "序列号读取兼容有效值、空字符串及 null：" + json);
        }
        using var missing = JsonDocument.Parse("{}");
        try
        {
            CoreTaskJson.ReadString(missing.RootElement, "id");
            throw new Exception("缺少必填任务编号时应保留协议错误。");
        }
        catch (KeyNotFoundException) { check(true, "必填字段缺失仍报错，不掩盖任务协议错误"); }
        using var invalid = JsonDocument.Parse("{\"device_serial\":123}");
        try
        {
            CoreTaskJson.ReadString(invalid.RootElement, "device_serial", optional: true);
            throw new Exception("序列号类型无效时应保留协议错误。");
        }
        catch (InvalidOperationException) { check(true, "可选字段只兼容缺省，不吞掉字段类型错误"); }
    }
}
