using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;

namespace Ugreen.Desktop;

/// <summary>按缩放前的逻辑空间测量正文，使滚动区域、命中区域和图文使用同一个比例。系统标题栏独立布局。</summary>
public sealed class WindowContentZoom : Panel
{
    private readonly ScaleTransform _transform = new();
    internal double Factor => _transform.ScaleX;

    internal void SetFactor(double factor)
    {
        if (factor <= 0 || !double.IsFinite(factor) || Math.Abs(Factor - factor) < 0.00001) return;
        _transform.ScaleX = _transform.ScaleY = factor;
        InvalidateMeasure();
    }

    protected override Size MeasureOverride(Size availableSize)
    {
        var child = Children[0];
        if (child.RenderTransform != _transform) child.RenderTransform = _transform;
        child.Measure(new Size(availableSize.Width / Factor, availableSize.Height / Factor));
        return new Size(Math.Min(availableSize.Width, child.DesiredSize.Width * Factor),
            Math.Min(availableSize.Height, child.DesiredSize.Height * Factor));
    }

    protected override Size ArrangeOverride(Size finalSize)
    {
        Children[0].Arrange(new Rect(0, 0, finalSize.Width / Factor, finalSize.Height / Factor));
        return finalSize;
    }
}
