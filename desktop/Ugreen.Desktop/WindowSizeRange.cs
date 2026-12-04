namespace Ugreen.Desktop;

internal readonly record struct WindowSizeRange(int MinWidth, int MinHeight, int MaxWidth, int MaxHeight)
{
    public static readonly WindowSizeRange Main = new(520, 360, 1040, 800);
    public static readonly WindowSizeRange Settings = new(480, 350, 840, 720);
    public static readonly WindowSizeRange Login = new(720, 520, 1280, 900);
    public static readonly WindowSizeRange Update = new(400, 300, 720, 640);
    public static readonly WindowSizeRange Cloud = new(480, 120, 560, 600);

    internal (int Width, int Height) Proportional(int startWidth, int startHeight, int width, int height)
    {
        var horizontal = width / (double)startWidth;
        var vertical = height / (double)startHeight;
        var requested = Math.Abs(horizontal - 1) >= Math.Abs(vertical - 1) ? horizontal : vertical;
        var minimum = Math.Max(MinWidth / (double)startWidth, MinHeight / (double)startHeight);
        var maximum = Math.Min(MaxWidth / (double)startWidth, MaxHeight / (double)startHeight);
        if (minimum > maximum) return (Math.Clamp(width, MinWidth, MaxWidth), Math.Clamp(height, MinHeight, MaxHeight));
        var factor = Math.Clamp(requested, minimum, maximum);
        return ((int)Math.Round(startWidth * factor), (int)Math.Round(startHeight * factor));
    }

    public WindowSizeRange Pixels(double scale, int workWidth, int workHeight) => new(
        Math.Min(workWidth, (int)Math.Ceiling(MinWidth * scale)), Math.Min(workHeight, (int)Math.Ceiling(MinHeight * scale)),
        Math.Min(workWidth, (int)Math.Floor(MaxWidth * scale)), Math.Min(workHeight, (int)Math.Floor(MaxHeight * scale)));
}
