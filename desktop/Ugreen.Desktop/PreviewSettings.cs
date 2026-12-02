using System.ComponentModel;
using System.Runtime.CompilerServices;
using Microsoft.UI.Xaml;

namespace Ugreen.Desktop;

/// <summary>
/// 两个独立窗口共享同一份设置模型。正式模式通过核心持久化，预览模式仅修改内存。
/// 关闭设置窗口不会丢失本次编辑，
/// 主窗口暂停监控也会同步开关；这些值只在内存中，不写正式用户配置。
/// </summary>
public sealed class PreviewSettings : INotifyPropertyChanged
{
    private bool _monitorEnabled = true, _autostart, _shortcutEnabled, _cleanupEnabled, _cleanSources;
    private bool _updateCheck = true;
    private bool _floatingBallEnabled = true;
    private FloatingBallPosition? _floatingBallPosition;
    private bool _ctrl = true, _alt = true, _shift, _win;
    private int _closeMode, _sortOrder, _shortcutAction;
    private int _completionMode = 1;
    private int _recentCount = 5;
    private int _ticketReminderGap = 2;
    private bool _ticketResumeReminderEnabled;
    private double _days = 3;
    private string _key = "O", _appliedShortcut = "Ctrl + Alt + O";
    private ElementTheme _theme = ElementTheme.Default;
    private string _themeId = "system", _background = "";
    private int _backgroundTransparency = 80;
    private string _archiveDirectory = "";
    private string _toolStoreUrl = "http://192.168.101.104:9863";

    private int _cloudQueryDays = 1;
    private string _cloudListType = "firmware";
    private bool _cloudExpandList;
    private int _cloudSerialHistoryLimit = 5;
    public int CloudQueryDays { get => _cloudQueryDays; set => Set(ref _cloudQueryDays, value); }
    public string CloudListType { get => _cloudListType; set => Set(ref _cloudListType, value); }
    public bool CloudExpandList { get => _cloudExpandList; set => Set(ref _cloudExpandList, value); }
    public int CloudSerialHistoryLimit { get => _cloudSerialHistoryLimit; set => Set(ref _cloudSerialHistoryLimit, value); }

    public bool MonitorEnabled { get => _monitorEnabled; set => Set(ref _monitorEnabled, value); }
    public bool Autostart { get => _autostart; set => Set(ref _autostart, value); }
    public bool ShortcutEnabled { get => _shortcutEnabled; set => Set(ref _shortcutEnabled, value); }
    public bool CleanupEnabled { get => _cleanupEnabled; set => Set(ref _cleanupEnabled, value); }
    // 手动清理是否连源日志包一起删。默认关闭：源包是原始证据，删掉只能重新采集。
    public bool CleanSources { get => _cleanSources; set => Set(ref _cleanSources, value); }
    public bool UpdateCheck { get => _updateCheck; set => Set(ref _updateCheck, value); }
    public bool FloatingBallEnabled { get => _floatingBallEnabled; set => Set(ref _floatingBallEnabled, value); }
    public FloatingBallPosition? FloatingBallPosition { get => _floatingBallPosition; set => Set(ref _floatingBallPosition, value); }
    public bool Ctrl { get => _ctrl; set => Set(ref _ctrl, value); }
    public bool Alt { get => _alt; set => Set(ref _alt, value); }
    public bool Shift { get => _shift; set => Set(ref _shift, value); }
    public bool Win { get => _win; set => Set(ref _win, value); }
    public int CloseMode { get => _closeMode; set => Set(ref _closeMode, value); }
    public int CompletionMode { get => _completionMode; set => Set(ref _completionMode, value); }
    public int SortOrder { get => _sortOrder; set => Set(ref _sortOrder, value); }
    public int RecentCount { get => _recentCount; set => Set(ref _recentCount, value); }
    private string _ticketComparisonMode = "same_shift";
    private string[] _ticketExcludedShifts = [];
    public string TicketComparisonMode { get => _ticketComparisonMode; set => Set(ref _ticketComparisonMode, value); }
    public string[] TicketExcludedShifts { get => _ticketExcludedShifts; set => Set(ref _ticketExcludedShifts, value); }
    public int TicketReminderGap { get => _ticketReminderGap; set => Set(ref _ticketReminderGap, value); }
    public bool TicketResumeReminderEnabled { get => _ticketResumeReminderEnabled; set => Set(ref _ticketResumeReminderEnabled, value); }
    public int ShortcutAction { get => _shortcutAction; set => Set(ref _shortcutAction, value); }
    public double RetentionDays { get => _days; set => Set(ref _days, value); }
    public string Key { get => _key; set => Set(ref _key, value); }
    public string AppliedShortcut { get => _appliedShortcut; set => Set(ref _appliedShortcut, value); }
    public ElementTheme Theme { get => _theme; set => Set(ref _theme, value); }
    // 外观标识与背景副本独立保存：切换配色不会丢失用户自定义图片。
    public string ThemeId { get => _themeId; set => Set(ref _themeId, value); }
    public string Background { get => _background; set => Set(ref _background, value); }
    public int BackgroundTransparency { get => _backgroundTransparency; set => Set(ref _backgroundTransparency, value); }
    public string ArchiveDirectory { get => _archiveDirectory; set => Set(ref _archiveDirectory, value); }
    // 仅保存已提交的地址；设置窗口中的输入草稿不参与其他设置的自动保存。
    public string ToolStoreURL { get => _toolStoreUrl; set => Set(ref _toolStoreUrl, value); }
    public event PropertyChangedEventHandler? PropertyChanged;

    private void Set<T>(ref T field, T value, [CallerMemberName] string? name = null)
    {
        if (EqualityComparer<T>.Default.Equals(field, value)) return;
        field = value;
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
    }
}
