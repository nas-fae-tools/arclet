using System.ComponentModel;

namespace Ugreen.Desktop;

/// <summary>目录行保留路径身份和独立操作状态；真实监控状态由核心快照提供，暂停不禁用手动操作。</summary>
public sealed class WatchFolderItem(string path) : INotifyPropertyChanged
{
    public string Path { get; } = path;
    public string Status { get; private set; } = "正在初始化";
    public string Description { get; private set; } = path;
    public bool Enabled { get; private set; }
    public bool ScanEnabled { get; private set; }
    public bool Busy { get; set; }
    public bool Cleaning { get; set; }
    public event PropertyChangedEventHandler? PropertyChanged;
    public void Refresh(string status, string description, bool enabled, bool scanEnabled = true)
    {
        Status = Busy ? Cleaning ? "正在清理…" : "正在扫描…" : status;
        Description = description;
        Enabled = enabled && !Busy;
        ScanEnabled = Enabled && scanEnabled;
        foreach (var property in new[] { nameof(Status), nameof(Description), nameof(Enabled), nameof(ScanEnabled) })
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(property));
    }
}
