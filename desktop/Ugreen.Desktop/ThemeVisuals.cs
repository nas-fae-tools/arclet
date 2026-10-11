using System.ComponentModel;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.UI.ViewManagement;

namespace Ugreen.Desktop;

/// <summary>
/// 两个窗口共用一套主题位图。切换时清空缓存，异步加载用代次丢弃旧结果；
/// 单个素材失效只恢复该槽位，高对比度禁用装饰。控件模板、命中和状态图标仍归原控件。
/// </summary>
internal sealed class ThemeVisuals : IDisposable
{
    public static ThemeVisuals? Current { get; private set; }
    private readonly PreviewSettings _settings;
    private readonly ThemeCatalog _catalog;
    private readonly Action<string> _report;
    private readonly Dictionary<string, ImageSource> _images = [];
    private int _generation;
    private bool _disposed;
    public bool HighContrast { get; private set; } = new AccessibilitySettings().HighContrast;
    public ThemeDefinition? Theme => HighContrast ? null : _catalog.Find(_settings.ThemeId);
    public event Action? Changed;
    public ImageSource? Image(string key) => _images.GetValueOrDefault(key);

    public ThemeVisuals(PreviewSettings settings, ThemeCatalog catalog, Action<string> report)
    {
        _settings = settings; _catalog = catalog; _report = report;
        Current = this;
        settings.PropertyChanged += SettingsChanged;
        catalog.Changed += Refresh;
        Refresh();
    }
    private void SettingsChanged(object? sender, PropertyChangedEventArgs e)
    { if (e.PropertyName == nameof(PreviewSettings.ThemeId)) Refresh(); }
    public void SetHighContrast(bool enabled)
    { if (HighContrast != enabled) { HighContrast = enabled; Refresh(); } }
    private async void Refresh()
    {
        var generation = ++_generation;
        _images.Clear(); Changed?.Invoke();
        var theme = Theme;
        if (theme == null || _disposed) return;
        foreach (var (key, relative) in theme.Manifest.Icons.Concat(theme.Manifest.Illustrations))
        {
            try
            {
                var image = await WindowAppearance.LoadBitmapAsync(theme.Asset(relative), key.StartsWith("empty-", StringComparison.Ordinal) ? 512 : 128);
                if (_disposed || generation != _generation) return;
                _images[key] = image; Changed?.Invoke();
            }
            catch (Exception ex)
            {
                if (_disposed || generation != _generation) return;
                _report($"主题素材无法读取，已使用内置资源：{relative}；{ex.Message}");
            }
        }
    }
    public void Dispose()
    {
        _disposed = true; _generation++; _images.Clear();
        _settings.PropertyChanged -= SettingsChanged; _catalog.Changed -= Refresh;
        Changed?.Invoke();
        if (Current == this) Current = null;
    }
}

/// <summary>
/// 包内图片叠加在原图标上，原元素保留测量尺寸与绑定；加载失败恢复原图标。
/// 仅在 Loaded 期间订阅共享资源，虚拟化回收与窗口关闭后不保留旧图像或控件引用。
/// </summary>
public sealed class ThemeSlot : Grid
{
    public static readonly DependencyProperty KeyProperty = DependencyProperty.Register(nameof(Key), typeof(string), typeof(ThemeSlot),
        new PropertyMetadata("", (sender, _) => ((ThemeSlot)sender).Update()));
    public string Key { get => (string)GetValue(KeyProperty); set => SetValue(KeyProperty, value); }
    private readonly Image _replacement = new() { Stretch = Stretch.Uniform, IsHitTestVisible = false };
    private ThemeVisuals? _visuals;
    private Control? _control;
    public ThemeSlot()
    {
        IsHitTestVisible = false;
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetAccessibilityView(this, Microsoft.UI.Xaml.Automation.Peers.AccessibilityView.Raw);
        Loaded += (_, _) =>
        {
            if (!Children.Contains(_replacement)) Children.Add(_replacement);
            _visuals = ThemeVisuals.Current;
            if (_visuals != null) _visuals.Changed += Update;
            var parent = VisualTreeHelper.GetParent(this);
            while (parent != null && parent is not Control) parent = VisualTreeHelper.GetParent(parent);
            _control = parent as Control;
            if (_control != null) _control.IsEnabledChanged += EnabledChanged;
            Update();
        };
        Unloaded += (_, _) =>
        {
            if (_visuals != null) _visuals.Changed -= Update;
            if (_control != null) _control.IsEnabledChanged -= EnabledChanged;
            _control = null;
            _visuals = null; _replacement.Source = null;
        };
    }
    private void EnabledChanged(object sender, DependencyPropertyChangedEventArgs e) => Update();
    private void Update()
    {
        _replacement.Source = _visuals?.Image(Key);
        _replacement.Opacity = _control?.IsEnabled == false ? 0.4 : 1;
        foreach (var child in Children)
            if (child != _replacement) child.Opacity = _replacement.Source == null ? 1 : 0;
    }
}
