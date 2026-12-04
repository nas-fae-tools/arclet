using System.ComponentModel;
using System.Runtime.CompilerServices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;

namespace Ugreen.Desktop;

public enum ReportState { Available, Updated, Missing, Cleaned, Uncertain }

/// <summary>
/// 历史结果来自处理记录，本次活动任务只存于进程。状态、目录可访问性与删除资格分别表达，
/// 不把“分析成功”误写成“没有故障”，也不把被覆盖的报告当作旧任务的结果。
/// 失败任务只提供删除；文件操作资格由核心计算，活动任务始终受保护。
/// </summary>
public sealed class TaskItem : INotifyPropertyChanged
{
    private readonly TaskTiming _timing = new();
    internal CloudTransfer? Cloud { get; init; }
    internal TaskFeedback Feedback { get; } = new();
    public string Id { get; set; } = Guid.NewGuid().ToString("N");
    public string Source { get; set; } = "";
    public string DeviceSerial { get; set; } = "";
    internal string ResolvedDeviceSerial { get; set; } = ""; // 按需只读查询不会写回核心快照，单独保留本会话证据。
    internal string[] DownloadSerials { get; set; } = [];
    public string AssociationSerial => TaskPresentation.ResolveSerial([DeviceSerial, ResolvedDeviceSerial, Cloud?.Serial ?? "", Cloud?.Log?.Sn ?? "", .. DownloadSerials]);
    public string ProcessingKind { get; set; } = "";
    public bool IsClientExtract => ProcessingKind == "client_extract";
    public string Name => Cloud?.Name ?? Path.GetFileName(Source.TrimEnd('\\', '/'));
    private TaskName DisplayName => IsDirectoryInput ? new(Name, "") : TaskName.From(Name, AssociationSerial);
    public string DisplayLeading => DisplayName.Leading;
    public string DisplayTrailing => DisplayName.Trailing;
    internal string SourceTypeLabel { get; set; } = "";
    public string LogTypeLabel => Cloud?.Log?.TypeLabel ?? SourceTypeLabel;
    private TaskHistoryView.Decoration _related;
    public string RelatedText => $"共 {_related.Count} 份" + (_related.CanExpand ? _related.Expanded ? " ▾" : " ▸" : "");
    public string RelatedHint => $"{AssociationSerial} · {LogTypeLabel}，共 {_related.Count} 份" +
        (_related.CanExpand ? _related.Expanded ? "，收起历史日志" : "，展开历史日志" : "，活动和本次异常任务已单独显示");
    public bool CanExpandRelated => _related.CanExpand;
    public Visibility RelatedVisibility => _related.Count > 1 ? Visibility.Visible : Visibility.Collapsed;
    public Thickness RelatedIndent => new(_related.Indented ? 12 : 0, 0, 0, 0);
    internal void UpdateRelated(TaskHistoryView.Decoration value)
    {
        if (_related == value) return;
        _related = value;
        foreach (var property in new[] { nameof(RelatedText), nameof(RelatedHint), nameof(CanExpandRelated), nameof(RelatedVisibility), nameof(RelatedIndent) })
            Changed(property);
    }
    public Visibility LogTypeVisibility => LogTypeLabel.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
    public ImageSource InputIcon => ShellIcons.ForLogType(LogTypeLabel, IsDirectoryInput);
    public string Output { get; set; } = "";
    public string Report => Path.Combine(Output, "report", "report.html");
    public bool IsDirectoryInput { get; set; }
    public DateTime Time { get; set; } = DateTime.Now;
    public DateTime? ExtractedAt { get; set; }
    public bool Historical { get; set; }
    internal long PresentationOrder { get; set; } // 只用于同目录列表聚合，不持久化、不替代核心任务编号。
    public bool SuppressAutoOpen { get; set; } // 仅本次扫描多选批次使用，手动打开结果不受影响。
    public string OutputState { get; set; } = "available";
    public bool IsHistoryResult => Historical || State == TaskState.Succeeded;
    public DateTime SortTime => IsHistoryResult ? ExtractedAt ?? Time : Time;
    public string TimeText => SortTime.ToString(Historical ? "MM-dd HH:mm" : "HH:mm");
    public string TimeDetail => $"{(Cloud != null ? "下载时间" : IsHistoryResult && ExtractedAt.HasValue ? "解压时间" : "处理时间")}：{SortTime:yyyy-MM-dd HH:mm:ss}";
    public long ElapsedMilliseconds => _timing.ElapsedMilliseconds;
    public int Attempt => _timing.Attempt;
    public string DurationText => _timing.Text;
    public string DurationHint => _timing.Hint;
    public Visibility DurationVisibility => Attempt > 0 && State != TaskState.Waiting ? Visibility.Visible : Visibility.Collapsed;
    public string Error { get; set; } = "";
    public string Log { get; set; } = "";
    public string Summary { get; set; } = "";
    public string Stage { get; set; } = "";
    public ReportState ReportState { get; set; } = ReportState.Available;
    internal ReportInfo? ReportInfo { get; set; }
    public TaskState State { get; set; }
    public bool CanRemove => Cloud != null ? !Cloud.Active && !Cloud.RegistrationPending : State is not (TaskState.Waiting or TaskState.Running) && (State != TaskState.Failed || Historical);
    // 缺少能力字段的旧核心继续保护目录输入；预览和旧快照沿用日志包的删除资格。
    public bool? CoreCanDelete { get; set; }
    public bool CoreCanArchive { get; set; }
    public bool ArchiveBusy { get; set; }
    public string ArchiveState { get; set; } = "";
    public string ArchiveHint { get; set; } = "仅归档原包，解压目录和报告保留原位置";
    public bool CanArchive => Cloud == null && State != TaskState.Failed && !ArchiveBusy && CoreCanArchive;
    public Visibility ArchiveVisibility => Cloud != null || IsClientExtract || State == TaskState.Failed ? Visibility.Collapsed : Visibility.Visible;
    public string ArchiveText => ArchiveState switch { "completed" => "已归档", "copying" => "归档中…", _ => "归档…" };
    public string ArchiveName => $"{ArchiveText} {Name}";
    public string ArchiveToolTip => $"{(ArchiveState is "copying" or "completed" ? ArchiveText : "归档原包…")}\n{ArchiveHint}";
    // ArchiveBusy 是全局互斥状态；仅本任务进入 copying 时显示进度，避免其它任务也显示正在归档。
    public bool IsArchiving => ArchiveState == "copying";
    public Visibility ArchiveIconVisibility => ArchiveState is "copying" or "completed" ? Visibility.Collapsed : Visibility.Visible;
    public Visibility ArchivedVisibility => ArchiveState == "completed" ? Visibility.Visible : Visibility.Collapsed;
    public Visibility ArchivingVisibility => IsArchiving ? Visibility.Visible : Visibility.Collapsed;
    public bool CanDelete => Cloud == null && (CoreCanDelete ?? !IsDirectoryInput) && State is not (TaskState.Waiting or TaskState.Running);
    public Visibility DeleteVisibility => State == TaskState.Failed && CanDelete ? Visibility.Visible : Visibility.Collapsed;
    public string DeleteName => $"删除 {Name}";
    public string DeleteHint => IsDirectoryInput ? CanDelete ? "删除解压文件夹及报告" : "日志文件夹输入保留" : !CanDelete ? "任务结束后可删除" : "删除源日志包、解压文件夹及报告";
    // 历史记录只有失败状态，不能把本次运行日志冒充上次的失败原因；当前失败保留核心原文。
    public string StatusHint => TaskFeedback.Join(StatusText, Notice, Feedback.Detail);
    public string DetailReason => TaskFeedback.Reason(StatusText, Notice, Feedback.Detail);
    public bool HasReason => DetailReason.Length > 0;
    public Visibility ReasonVisibility => HasReason ? Visibility.Visible : Visibility.Collapsed;
    public Visibility PlainStatusVisibility => HasReason ? Visibility.Collapsed : Visibility.Visible;
    private string FailureReason => State switch
    {
        TaskState.Failed when Historical => "上次失败，未保存原因",
        TaskState.Failed => string.IsNullOrWhiteSpace(Error) ? "未获取到失败原因" : Error,
        TaskState.Interrupted => string.IsNullOrWhiteSpace(Error) ? "任务已中断，可手动重试。" : Error,
        _ => StatusText
    };
    public string Notice => Cloud != null ? TaskFeedback.Join(Cloud.Error, Cloud.Warning) : OutputState == "unavailable" ? "解压目录暂不可访问，请检查磁盘、网络或访问权限。" : State is TaskState.Failed or TaskState.Interrupted ? FailureReason : !string.IsNullOrEmpty(Error) ? Error : IsClientExtract ? "" : ReportState switch
    {
        ReportState.Missing => "报告不存在，可重新分析。",
        ReportState.Cleaned => "报告已随解压文件夹清理，可重新分析。",
        ReportState.Updated => "报告已更新，当前文件不再属于本次任务。",
        ReportState.Uncertain => "报告归属无法确认，请重新分析。",
        _ => ""
    };
    public string StatusText => Feedback.Title.Length > 0 ? Feedback.Title : Cloud?.Status ?? (OutputState == "unavailable" ? "暂不可访问" : State switch
    {
        TaskState.Waiting => string.IsNullOrEmpty(Stage) ? IsClientExtract ? "等待解压" : "等待分析" : Stage,
        TaskState.Running => string.IsNullOrEmpty(Stage) ? IsClientExtract ? "解压中" : "正在分析" : Stage,
        TaskState.Succeeded when IsClientExtract => "已解压",
        TaskState.Succeeded => ReportState switch
        {
            ReportState.Updated => "报告已更新", ReportState.Missing => "报告不存在",
            ReportState.Cleaned => "报告已清理", ReportState.Uncertain => "报告需确认",
            _ => Summary.Contains("未命中规则", StringComparison.Ordinal) ? "未命中规则" : "已完成"
        },
        TaskState.Failed => IsClientExtract ? "解压失败" : "分析失败", _ => "已中断"
    });
    // 只给处理中和异常任务显示状态标记，普通完成和等待任务保留原生文件图标。
    // 普通完成项省略重复文字；未命中规则及报告异常仍需准确显示，不能暗示没有故障。
    public string StateGlyph => State == TaskState.Failed ? "\uEA39" : "\uE7BA";
    public bool IsRunning => State == TaskState.Running;
    public Visibility RunningVisibility => IsRunning ? Visibility.Visible : Visibility.Collapsed;
    public Visibility WarningVisibility => State != TaskState.Failed && (Feedback.Detail.Length > 0 || Cloud?.Warning.Length > 0 || OutputState == "unavailable" || State == TaskState.Interrupted || !IsClientExtract && Cloud == null && State == TaskState.Succeeded && ReportState != ReportState.Available) ? Visibility.Visible : Visibility.Collapsed;
    public Visibility FailureVisibility => State == TaskState.Failed ? Visibility.Visible : Visibility.Collapsed;
    public Visibility BadgeVisibility => IsRunning || State == TaskState.Failed || WarningVisibility == Visibility.Visible ? Visibility.Visible : Visibility.Collapsed;
    public Visibility StatusVisibility => Feedback.Detail.Length == 0 && Notice.Length == 0 && !IsClientExtract && Cloud == null && OutputState != "unavailable" && State == TaskState.Succeeded && ReportState == ReportState.Available &&
        !Summary.Contains("未命中规则", StringComparison.Ordinal) ? Visibility.Collapsed : Visibility.Visible;
    public string ActionText => Cloud?.Action ?? (IsClientExtract ? State switch { TaskState.Waiting or TaskState.Running => "取消", TaskState.Succeeded when OutputState != "unavailable" => "打开目录", TaskState.Failed or TaskState.Interrupted => "重试解压", _ => "" } : State switch
    {
        TaskState.Succeeded when ReportState == ReportState.Available && OutputState != "unavailable" => "打开报告",
        TaskState.Succeeded when OutputState == "unavailable" => "",
        TaskState.Succeeded when ReportState != ReportState.Updated => "重新分析",
        TaskState.Interrupted => "重试", _ => ""
    });
    public Visibility ActionVisibility => ActionText.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
    // 行内只展示图标，操作文字继续用于提示、读屏及现有点击分派，不改变任务操作资格。
    public string ActionGlyph => ActionText == "取消" ? "\uE711" : ActionText == "打开目录" ? "\uE8B7" : ActionText == "打开报告" ? "\uE9F9" : "\uE72C";
    public string ActionIconKey => ActionText == "取消" ? "cancel" : ActionText == "打开目录" ? "open-folder" : ActionText == "打开报告" ? "open-report" : "retry";
    public string ActionName => $"{ActionText} {Name}";
    public event PropertyChangedEventHandler? PropertyChanged;

    public void UpdateTiming(long elapsed, int attempt)
    {
        _timing.Sync(elapsed, attempt, State == TaskState.Running);
        RefreshTiming();
    }
    public void StopTiming() { _timing.Stop(); RefreshTiming(); }
    public void RefreshTiming()
    {
        // 每秒只更新耗时字段，不触发阶段、任务重排、选中项或滚动位置变更。
        Changed(nameof(DurationText)); Changed(nameof(DurationHint)); Changed(nameof(DurationVisibility));
    }

    public void Refresh()
    {
        RefreshTiming();
        // 阶段变更同时刷新相关字段，列表沿用原对象，保留选择和滚动位置。
        foreach (var property in new[] { nameof(Source), nameof(Name), nameof(DisplayLeading), nameof(DisplayTrailing), nameof(AssociationSerial), nameof(RelatedHint), nameof(CanArchive), nameof(ArchiveVisibility), nameof(ArchiveText), nameof(ArchiveHint), nameof(ArchiveName),
            nameof(ArchiveToolTip), nameof(IsArchiving), nameof(ArchiveIconVisibility), nameof(ArchivedVisibility), nameof(ArchivingVisibility), nameof(State), nameof(StatusText), nameof(StatusHint), nameof(StateGlyph),
            nameof(TimeText), nameof(TimeDetail), nameof(OutputState), nameof(LogTypeLabel), nameof(LogTypeVisibility), nameof(InputIcon),
            nameof(IsRunning), nameof(RunningVisibility), nameof(WarningVisibility), nameof(BadgeVisibility), nameof(StatusVisibility),
            nameof(FailureVisibility), nameof(ActionText), nameof(ActionVisibility), nameof(ActionGlyph), nameof(ActionIconKey), nameof(ActionName),
            nameof(Error), nameof(Log), nameof(Summary), nameof(ReportState), nameof(Notice),
            nameof(DetailReason), nameof(HasReason), nameof(ReasonVisibility), nameof(PlainStatusVisibility), nameof(CanRemove), nameof(CanDelete), nameof(DeleteVisibility), nameof(DeleteHint), nameof(DeleteName) })
            Changed(property);
    }
    private void Changed([CallerMemberName] string? property = null) =>
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(property));
}
