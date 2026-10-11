using System.ComponentModel;
using Microsoft.Win32;
using Microsoft.UI;
using Microsoft.UI.System;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Graphics.Imaging;
using Windows.UI;
using Windows.UI.ViewManagement;

namespace Ugreen.Desktop;

/// <summary>
/// 为主窗口和独立设置窗口应用同一外观，保留原生控件模板与状态语义色。
/// 装饰图、遮罩和内容底色分层；高对比度时恢复系统资源并隐藏装饰，用户选择不变。
/// 图片按显示尺寸缩小解码，异步加载只接受最后一次请求，避免快速切换时旧图覆盖新图。
/// </summary>
internal sealed class WindowAppearance : IDisposable
{
    private readonly Window _window;
    private readonly FrameworkElement _root;
    private readonly Border _wallpaper, _tint;
    private readonly PreviewSettings _settings;
    private readonly BackgroundFile _files;
    private readonly ThemeCatalog _themes;
    private readonly Action<string> _report;
    private readonly ThemeSettings _systemTheme;
    private readonly ImageBrush _image = new() { Stretch = Stretch.UniformToFill };
    private readonly SolidColorBrush _tintBrush = new();
    private string _loadedPath = "", _reportedPath = "";
    private int _loadVersion, _decodedSize;
    private bool _applying, _disposed, _adjustableBackground;
    public ImageSource? Background => HighContrast ? null : _image.ImageSource;
    public double BackgroundOpacity => _wallpaper.Opacity;
    public bool HighContrast => _systemTheme.HighContrast;
    public string Warning { get; private set; } = "";
    public event Action? Changed;

    public WindowAppearance(Window window, FrameworkElement root, Border wallpaper, Border tint,
        PreviewSettings settings, BackgroundFile files, ThemeCatalog themes, Action<string> report)
    {
        _window = window; _root = root; _wallpaper = wallpaper; _tint = tint;
        _settings = settings; _files = files; _themes = themes; _report = report;
        _systemTheme = ThemeSettings.CreateForWindowId(window.AppWindow.Id);
        _wallpaper.Background = _image; _tint.Background = _tintBrush;
        _settings.PropertyChanged += SettingsChanged;
        _themes.Changed += CatalogChanged;
        // WinUI 的窗口主题通知支持非打包应用；系统颜色通知用于刷新默认强调色。
        _systemTheme.Changed += SystemThemeChanged;
        SystemEvents.UserPreferenceChanged += SystemPreferenceChanged;
        _root.ActualThemeChanged += ActualThemeChanged;
        _root.SizeChanged += RootSizeChanged;
        _window.Closed += (_, _) => Dispose();
        Apply(true);
    }

    public static string NormalizeTheme(string? id) => ThemeCatalog.Normalize(id);
    public static string ThemeImage(string id) => Path.Combine(AppContext.BaseDirectory, "Assets", "Themes", id + ".png");
    private void SettingsChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName is nameof(PreviewSettings.ThemeId) or nameof(PreviewSettings.Theme)) Apply(true);
        else if (e.PropertyName == nameof(PreviewSettings.Background)) Apply(false);
        else if (e.PropertyName == nameof(PreviewSettings.BackgroundTransparency)) { ApplyImageOpacity(); Changed?.Invoke(); }
    }
    private void CatalogChanged() { _loadedPath = ""; Apply(true); }
    private void SystemPreferenceChanged(object sender, UserPreferenceChangedEventArgs args) => _root.DispatcherQueue.TryEnqueue(() => Apply(true));
    private void SystemThemeChanged(ThemeSettings sender, object args) => _root.DispatcherQueue.TryEnqueue(() => Apply(true));
    private void ActualThemeChanged(FrameworkElement sender, object args) { if (!_applying) Apply(false); }
    private void RootSizeChanged(object sender, SizeChangedEventArgs e) { if (!_applying) _ = LoadBackgroundAsync(); }

    private void Apply(bool refreshTheme)
    {
        if (_disposed) return;
        _applying = true;
        try
        {
            var package = _themes.Find(_settings.ThemeId);
            var id = EffectiveTheme(package);
            ThemeVisuals.Current?.SetHighContrast(HighContrast);
            if (refreshTheme)
            {
                var theme = HighContrast ? ElementTheme.Default : package != null ? (package.Manifest.Mode == "dark" ? ElementTheme.Dark : ElementTheme.Light) : id switch {
                    "softlight" => ElementTheme.Light, "obsidian" or "starry" => ElementTheme.Dark, _ => _settings.Theme
                };
                _root.RequestedTheme = theme;
            }
            var hasBackground = id != "system" || _settings.Background.Length > 0;
            var dark = _root.ActualTheme == ElementTheme.Dark;
            ApplyAccent(HighContrast ? "system" : id, dark, HighContrast, hasBackground, package?.Manifest.Colors);
            var baseColor = package != null ? ParseColor(package.Manifest.Colors.Background) : dark ? (id == "starry" ? Color(0x15, 0x16, 0x2C) : Color(0x18, 0x1C, 0x24)) : Color(0xFC, 0xF7, 0xF8);
            if (_root is Panel panel) panel.Background = HighContrast || !hasBackground ? null : new SolidColorBrush(baseColor);
            _tint.Visibility = hasBackground && !HighContrast ? Visibility.Visible : Visibility.Collapsed;
            // 背景整体轻度压暗或提亮，列表不增加外层实色卡片，按钮底色单独保持可读。
            _tintBrush.Color = WithAlpha(baseColor, 90);
            ApplyImageOpacity();
            WindowLayout.UpdateCaption(_window, _root);
            Changed?.Invoke();
            _ = LoadBackgroundAsync();
        }
        finally { _applying = false; }
    }

    private string EffectiveTheme(ThemeDefinition? package) => _settings.ThemeId.StartsWith("package:", StringComparison.Ordinal) && package == null ? "system" : NormalizeTheme(_settings.ThemeId);

    private void ApplyImageOpacity()
    {
        // 只调整图片层；0% 完整显示，100% 露出底色。内置主题继续使用原遮罩。
        _wallpaper.Opacity = _adjustableBackground ? 1 - Math.Clamp(_settings.BackgroundTransparency, 0, 100) / 100.0 : 1;
        _tintBrush.Color = WithAlpha(_tintBrush.Color, _adjustableBackground || _themes.Find(_settings.ThemeId) != null ? (byte)0 : (byte)90);
    }

    private string DefaultBackgroundPath()
    {
        var package = _themes.Find(_settings.ThemeId);
        if (package != null) return package.Manifest.Background is { } path ? package.Asset(path) : "";
        var id = EffectiveTheme(package);
        return id == "system" ? "" : ThemeImage(id);
    }

    private async Task LoadBackgroundAsync()
    {
        if (_disposed) return;
        if (HighContrast) { _loadVersion++; _wallpaper.Visibility = Visibility.Collapsed; Changed?.Invoke(); return; }
        var package = _themes.Find(_settings.ThemeId);
        var id = EffectiveTheme(package);
        var fallback = "";
        var path = "";
        var version = ++_loadVersion;
        var size = Math.Clamp((int)(Math.Ceiling(Math.Max(_root.ActualWidth, _root.ActualHeight) * (_root.XamlRoot?.RasterizationScale ?? 1) / 256) * 256), 768, 2048);
        try
        {
            path = _settings.Background.Length > 0 ? _files.Resolve(_settings.Background) : DefaultBackgroundPath();
            Warning = _settings.ThemeId.StartsWith("package:", StringComparison.Ordinal) && package == null ? "主题已失效，请重新导入。" : "";
            if (Warning.Length > 0 && _reportedPath != _settings.ThemeId) { _reportedPath = _settings.ThemeId; _report(Warning + " 已使用系统外观。"); }
            if (path == _loadedPath && size <= _decodedSize) { _wallpaper.Visibility = _image.ImageSource != null ? Visibility.Visible : Visibility.Collapsed; ApplyImageOpacity(); Changed?.Invoke(); return; }
            var source = path.Length == 0 ? null : await LoadBitmapAsync(path, size);
            if (_disposed || version != _loadVersion) return;
            _image.ImageSource = source; _loadedPath = path; _decodedSize = size;
            _adjustableBackground = _settings.Background.Length > 0 || package?.Manifest.Background != null;
        }
        catch (Exception ex)
        {
            if (_disposed || version != _loadVersion) return;
            Warning = "背景图片无法读取，已使用主题默认背景。";
            if (_reportedPath != path) { _reportedPath = path; _report($"{Warning} {ex.Message}"); }
            try
            {
                fallback = DefaultBackgroundPath();
                var source = fallback.Length == 0 ? null : await LoadBitmapAsync(fallback, size);
                if (_disposed || version != _loadVersion) return;
                _image.ImageSource = source; _loadedPath = fallback; _decodedSize = size;
                _adjustableBackground = package?.Manifest.Background != null;
            }
            catch (Exception fallbackError)
            {
                if (_disposed || version != _loadVersion) return;
                _image.ImageSource = null;
                _loadedPath = ""; _adjustableBackground = false;
                Warning = "主题背景无法读取，已使用纯色背景。";
                _report($"{Warning} {fallbackError.Message}");
            }
        }
        _wallpaper.Visibility = _image.ImageSource != null ? Visibility.Visible : Visibility.Collapsed;
        // 自定义图失效后恢复当前主题的遮罩；系统主题恢复原有毛玻璃背景。
        if (id == "system" && _image.ImageSource == null)
        {
            if (_root is Panel panel) panel.Background = null;
            _tint.Visibility = Visibility.Collapsed;
            ApplyAccent(id, _root.ActualTheme == ElementTheme.Dark, false);
        }
        ApplyImageOpacity();
        Changed?.Invoke();
    }

    internal static async Task<BitmapImage> LoadBitmapAsync(string path, int size)
    {
        using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
        using var stream = file.AsRandomAccessStream();
        var decoder = await BitmapDecoder.CreateAsync(stream);
        var bitmap = new BitmapImage();
        if (decoder.PixelWidth >= decoder.PixelHeight) bitmap.DecodePixelWidth = size;
        else bitmap.DecodePixelHeight = size;
        stream.Seek(0);
        await bitmap.SetSourceAsync(stream);
        return bitmap;
    }

    private static readonly string[] AccentKeys = ["SystemAccentColor", "SystemAccentColorLight1", "SystemAccentColorLight2", "SystemAccentColorLight3", "SystemAccentColorDark1", "SystemAccentColorDark2", "SystemAccentColorDark3"];
    private static readonly Dictionary<string, SolidColorBrush> Palette = [];
    private static readonly Dictionary<string, string> BrushAliases = new() {
        ["SelectorBarItemPillFill"] = "AccentFillColorDefaultBrush",
        ["ExpanderContentBackground"] = "CardBackgroundFillColorSecondaryBrush"
    };
    public static void InitializeResources()
    {
        // 在控件创建前提供可更新的画刷。只替换颜色对象会让原生模板内已解析的画刷保留旧色。
        foreach (var key in new[] { "AccentFillColorDefaultBrush", "AccentFillColorSecondaryBrush", "AccentFillColorTertiaryBrush",
            "AccentTextFillColorPrimaryBrush", "AccentTextFillColorSecondaryBrush", "AccentTextFillColorTertiaryBrush",
            "SystemControlHighlightAccentBrush", "CardBackgroundFillColorDefaultBrush", "CardBackgroundFillColorSecondaryBrush",
            "ControlFillColorDefaultBrush", "ControlFillColorSecondaryBrush", "ControlFillColorTertiaryBrush" }) Palette[key] = new SolidColorBrush();
        foreach (var prefix in new[] { "ButtonBackground", "ToggleButtonBackground" })
            AddAliases(prefix, "ControlFillColor");
        foreach (var prefix in new[] { "ToggleButtonBackgroundChecked", "ToggleSwitchFillOn", "ToggleSwitchStrokeOn", "CheckBoxCheckBackgroundFillChecked", "CheckBoxCheckBackgroundStrokeChecked" })
            AddAliases(prefix, "AccentFillColor");
        foreach (var prefix in new[] { "AccentButtonBackground", "SliderThumbBackground", "SliderTrackValueFill" })
            AddAliases(prefix, "AccentFillColor");
        AddAliases("HyperlinkButtonForeground", "AccentTextFillColor");
        ApplyAccent("system", Application.Current.RequestedTheme == ApplicationTheme.Dark, new AccessibilitySettings().HighContrast);
    }
    private static void AddAliases(string prefix, string palette)
    {
        BrushAliases[prefix] = palette + (palette == "AccentTextFillColor" ? "PrimaryBrush" : "DefaultBrush");
        BrushAliases[prefix + "PointerOver"] = palette + "SecondaryBrush";
        BrushAliases[prefix + "Pressed"] = palette + "TertiaryBrush";
    }
    private static void ApplyAccent(string id, bool dark, bool highContrast, bool hasBackground = false, ThemeColors? colors = null)
    {
        var resources = Application.Current.Resources;
        var system = new UISettings();
        var accent = colors != null && !highContrast ? ParseColor(colors.Accent) : id switch {
            "softlight" => Color(0xC8, 0x44, 0x76), "starry" => Color(0x98, 0x70, 0xDD), "obsidian" => Color(0x23, 0x8A, 0xFF), _ => system.GetColorValue(UIColorType.Accent)
        };
        if (id == "system") foreach (var key in AccentKeys) resources.Remove(key);
        else
        {
            resources[AccentKeys[0]] = accent;
            for (var i = 1; i <= 3; i++)
            {
                resources[AccentKeys[i]] = Mix(accent, Colors.White, i * 0.16);
                resources[AccentKeys[i + 3]] = Mix(accent, Colors.Black, i * 0.12);
            }
        }
        if (highContrast)
        {
            // 高对比度移除全部覆盖，原生控件重新使用系统画刷。
            foreach (var key in Palette.Keys) resources.Remove(key);
            foreach (var key in BrushAliases.Keys) resources.Remove(key);
            return;
        }
        var fill = id == "system" ? system.GetColorValue(dark ? UIColorType.AccentLight2 : UIColorType.AccentDark1) : Mix(accent, dark ? Colors.White : Colors.Black, dark ? 0.32 : 0.12);
        var text = id == "system" ? system.GetColorValue(dark ? UIColorType.AccentLight3 : UIColorType.AccentDark2) : Mix(accent, dark ? Colors.White : Colors.Black, dark ? 0.48 : 0.24);
        void Brush(string key, Color color, double opacity = 1)
        {
            var brush = Palette[key]; brush.Color = color; brush.Opacity = opacity;
            resources[key] = brush;
        }
        Brush("AccentFillColorDefaultBrush", fill);
        Brush("AccentFillColorSecondaryBrush", fill, 0.9);
        Brush("AccentFillColorTertiaryBrush", fill, 0.8);
        Brush("AccentTextFillColorPrimaryBrush", text);
        Brush("AccentTextFillColorSecondaryBrush", text, 0.9);
        Brush("AccentTextFillColorTertiaryBrush", text, 0.8);
        Brush("SystemControlHighlightAccentBrush", accent);
        var baseColor = colors != null ? ParseColor(colors.Background) : id switch {
            "starry" => Color(0x15, 0x16, 0x2C), "softlight" => Color(0xFC, 0xF7, 0xF8), _ => dark ? Color(0x18, 0x1C, 0x24) : Colors.White
        };
        Brush("ControlFillColorDefaultBrush", hasBackground ? WithAlpha(baseColor, 135) : WithAlpha(Colors.White, dark ? (byte)15 : (byte)179));
        Brush("ControlFillColorSecondaryBrush", hasBackground ? WithAlpha(baseColor, 170) : WithAlpha(dark ? Colors.White : Color(0xF9, 0xF9, 0xF9), dark ? (byte)21 : (byte)128));
        Brush("ControlFillColorTertiaryBrush", hasBackground ? WithAlpha(baseColor, 195) : WithAlpha(dark ? Colors.White : Color(0xF9, 0xF9, 0xF9), dark ? (byte)8 : (byte)77));
        Brush("CardBackgroundFillColorDefaultBrush", id switch {
            "obsidian" or "starry" or "softlight" => WithAlpha(baseColor, 155),
            _ => hasBackground ? WithAlpha(baseColor, 155) : WithAlpha(Colors.White, dark ? (byte)13 : (byte)179)
        });
        Brush("CardBackgroundFillColorSecondaryBrush", hasBackground ? WithAlpha(baseColor, 155) : WithAlpha(dark ? Colors.White : Color(0xF6, 0xF6, 0xF6), dark ? (byte)8 : (byte)128));
        foreach (var (key, target) in BrushAliases) resources[key] = Palette[target];
    }
    private static Color ParseColor(string value) => Color(Convert.ToByte(value[1..3], 16), Convert.ToByte(value[3..5], 16), Convert.ToByte(value[5..7], 16));
    private static Color Color(byte r, byte g, byte b) => Windows.UI.Color.FromArgb(255, r, g, b);
    private static Color WithAlpha(Color color, byte alpha) => Windows.UI.Color.FromArgb(alpha, color.R, color.G, color.B);
    private static Color Mix(Color color, Color other, double ratio) => Color(
        (byte)(color.R + (other.R - color.R) * ratio), (byte)(color.G + (other.G - color.G) * ratio), (byte)(color.B + (other.B - color.B) * ratio));

    public void Dispose()
    {
        _disposed = true; _loadVersion++;
        _settings.PropertyChanged -= SettingsChanged;
        _themes.Changed -= CatalogChanged;
        _systemTheme.Changed -= SystemThemeChanged;
        SystemEvents.UserPreferenceChanged -= SystemPreferenceChanged;
        _root.ActualThemeChanged -= ActualThemeChanged;
        _root.SizeChanged -= RootSizeChanged;
        _image.ImageSource = null;
    }
}
