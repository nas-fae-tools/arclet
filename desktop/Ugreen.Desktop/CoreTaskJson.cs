using System.Text.Json;

namespace Ugreen.Desktop;

internal static class CoreTaskJson
{
    public static string ReadString(JsonElement data, string key, bool optional = false)
    {
        // 核心会省略未知的设备 SN；旧历史与尚未分析完成的任务必须仍能正常显示。
        // 必填字段继续严格读取，避免把其他协议错误当成正常空值。
        if (optional && !data.TryGetProperty(key, out _)) return "";
        return data.GetProperty(key).GetString() ?? "";
    }
}
