using System.Globalization;
using System.Text.RegularExpressions;

namespace Ugreen.Desktop;

/// <summary>仅缩短已确认设备的已知文件名模板；显示名不参与身份、路径或文件操作。</summary>
internal readonly record struct TaskName(string Leading, string Trailing)
{
    private static readonly Regex MobileName = new(@"^(?<description>.+)_(?<uuid>[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})_(?<time>\d{4}-\d{2}-\d{2}_\d{2}_\d{2}_\d{2})_Logs(?<copy> \([1-9][0-9]*\))?(?<extension>\.zip)$",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant | RegexOptions.NonBacktracking, TimeSpan.FromMilliseconds(100));

    public static TaskName From(string original, string serial)
    {
        serial = serial.Trim();
        if (serial.Length == 0 || !original.StartsWith(serial + "_", StringComparison.OrdinalIgnoreCase)) return new(original, "");
        var match = MobileName.Match(original[(serial.Length + 1)..]);
        if (!match.Success || !Guid.TryParseExact(match.Groups["uuid"].Value, "D", out _) ||
            !DateTime.TryParseExact(match.Groups["time"].Value, "yyyy-MM-dd_HH_mm_ss", CultureInfo.InvariantCulture, DateTimeStyles.None, out var time))
            return new(original, "");
        return new(original[..serial.Length] + " · " + match.Groups["description"].Value,
            " · " + time.ToString("MM-dd HH:mm:ss", CultureInfo.InvariantCulture) + match.Groups["copy"].Value + match.Groups["extension"].Value);
    }
}
