namespace Ugreen.Desktop;

/// <summary>仅使用已确认的类型标签选择内置素材，不从文件扩展名或用户文件名推断平台。</summary>
internal static class LogTypeArtwork
{
    public static string? FileName(string type) => type switch {
        "固件" => "firmware", "Windows" => "windows", "macOS" => "macos", "Linux" => "linux",
        "安卓" => "android", "鸿蒙" => "harmony", "iOS" => "ios", "PC" => "pc", "播放器" => "player", _ => null
    };
}
