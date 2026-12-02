namespace Ugreen.Desktop;

/// <summary>只在展开状态改变时调整外框，记录实际增加的逻辑高度，避免动画采样和跨 DPI 累积误差。</summary>
internal sealed class RunLogLayout
{
    private double _added;

    public int Toggle(bool expanded, double contentHeight, int currentHeight, double scale, int availableHeight, int minimumHeight)
    {
        if (expanded)
        {
            var added = Math.Max(0, Math.Min((int)Math.Ceiling(contentHeight * scale), availableHeight));
            _added = added / scale;
            return currentHeight + added;
        }
        var height = Math.Max(Math.Min(currentHeight, (int)Math.Ceiling(minimumHeight * scale)), currentHeight - (int)Math.Round(_added * scale));
        _added = 0;
        return height;
    }

    public void Reset() => _added = 0;
}
