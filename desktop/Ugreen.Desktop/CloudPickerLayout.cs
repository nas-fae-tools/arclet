namespace Ugreen.Desktop;

/// <summary>尺寸只取目标内容和原生客户区边框，不从上一次 XAML 实际高度反推，避免反馈伸缩。</summary>
internal static class CloudPickerLayout
{
    internal const int Width = 480;
    internal static double ContentWidth(double filterWidth) => Math.Max(Width, filterWidth);

    internal static int OuterWidth(double scale, int workWidth, double contentWidth = Width, int frameWidth = 0) =>
        Math.Min((int)Math.Ceiling(contentWidth * scale) + frameWidth, workWidth);

    // 原生 ComboBox 给箭头整列保留 38 DIP，不能只计算 12 像素图标及其边距。
    internal static double TypeWidth(double textWidth, double padding, double arrowWidth = 38) =>
        Math.Max(108, Math.Ceiling(textWidth + padding + arrowWidth));

    internal static (int Width, int Height, double ListHeight) Fit(double contentHeight, double listHeight,
        double scale, int frameHeight, int workWidth, int workHeight, double contentWidth = Width, int frameWidth = 0)
    {
        var height = (int)Math.Ceiling(contentHeight * scale) + frameHeight;
        var overflow = Math.Max(0, height - workHeight);
        return (OuterWidth(scale, workWidth, contentWidth, frameWidth), Math.Min(height, workHeight), Math.Max(0, listHeight - overflow / scale));
    }
}
