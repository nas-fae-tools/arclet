using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using Interop.UIAutomationClient;

namespace Ugreen.Desktop;

internal enum ReportActivation { NotFound, Activated, CannotActivate }

/// <summary>
/// 通过系统 .html 关联定位浏览器，只在标签栏按报告标题筛选，再以地址栏的完整文件
/// 路径确认归属。标题相同不代表同一报告；不匹配时恢复原标签。浏览器未暴露所需
/// UIA 接口时回退 Shell；已确认目标后失败则不再打开一份。控件查询在后台且有超时，
/// 不读取网页正文、不发送全局快捷键。所有 COM 对象仅由本次调用持有并统一释放。
/// </summary>
internal sealed class BrowserReportTabs : IDisposable
{
    internal const string LegacyTitle = "系统日志分析报告";
    private readonly IUIAutomation _automation = new CUIAutomation8();
    private readonly HashSet<object> _objects = new(ReferenceEqualityComparer.Instance);
    private readonly Stopwatch _budget = Stopwatch.StartNew();
    private bool _matched;
    private static readonly Dictionary<string, nint> ConfirmedWindows = new(StringComparer.OrdinalIgnoreCase);

    private BrowserReportTabs()
    {
        var timeouts = (IUIAutomation2)_automation;
        timeouts.ConnectionTimeout = 500;
        timeouts.TransactionTimeout = 1000;
        _objects.Add(_automation);
    }

    internal static ReportActivation TryActivate(string path, string title, bool refresh, Action verify, string? previousTitle = null)
    {
        BrowserReportTabs? tabs = null;
        try { using (tabs = new BrowserReportTabs()) return tabs.Activate(path, title, refresh, verify, previousTitle, false); }
        catch (Exception ex) when (ex is COMException or InvalidOperationException or UnauthorizedAccessException)
        { return tabs?._matched == true ? ReportActivation.CannotActivate : ReportActivation.NotFound; }
    }

    // Shell 后仅确认当前可见标签，不恢复窗口、不切候选，也不抢前台。
    internal static ReportActivation TryConfirm(string path, string title, Action verify)
    {
        BrowserReportTabs? tabs = null;
        try { using (tabs = new BrowserReportTabs()) return tabs.Activate(path, title, false, verify, null, true); }
        catch (Exception ex) when (ex is COMException or InvalidOperationException or UnauthorizedAccessException)
        { return tabs?._matched == true ? ReportActivation.CannotActivate : ReportActivation.NotFound; }
    }

    internal static bool MayProbeMinimizedWindow(bool confirmOnly, bool knownWindow, bool titleMatches) =>
        !confirmOnly && (knownWindow || titleMatches);

    internal static string? DefaultBrowser()
    {
        var executable = new StringBuilder(1024);
        var length = (uint)executable.Capacity;
        return AssocQueryStringW(0, 2, ".html", null, executable, ref length) == 0 ? executable.ToString() : null;
    }

    private ReportActivation Activate(string path, string title, bool refresh, Action verify, string? previousTitle, bool confirmOnly)
    {
        var browser = DefaultBrowser();
        if (string.IsNullOrEmpty(browser)) return ReportActivation.NotFound;
        var windows = new List<nint>();
        EnumWindows((window, _) =>
        {
            if (!IsWindowVisible(window)) return true;
            GetWindowThreadProcessId(window, out var id);
            try
            {
                using var process = Process.GetProcessById((int)id);
                if (string.Equals(process.MainModule?.FileName, browser, StringComparison.OrdinalIgnoreCase)) windows.Add(window);
            }
            catch (Exception ex) when (ex is ArgumentException or InvalidOperationException or System.ComponentModel.Win32Exception) { }
            return true;
        }, 0);
        foreach (var window in windows)
        {
            if (_budget.Elapsed > TimeSpan.FromSeconds(3)) break;
            var minimized = IsIconic(window);
            if (minimized)
            {
                var caption = new StringBuilder(1024);
                GetWindowTextW(window, caption, caption.Capacity);
                var windowTitle = caption.ToString();
                bool known;
                lock (ConfirmedWindows) known = ConfirmedWindows.TryGetValue(path, out var confirmed) && confirmed == window;
                var titleMatches = MatchesTitle(windowTitle, title) ||
                    (previousTitle != null && MatchesTitle(windowTitle, previousTitle));
                if (!MayProbeMinimizedWindow(confirmOnly, known, titleMatches)) continue;
            }
            try
            {
                // 仅有目标标题或之前已核对完整路径的窗口允许临时恢复。
                // 无关最小化窗口及Shell后的只读确认不得有恢复/缩回副作用。
                if (minimized)
                {
                    ShowWindowAsync(window, 4);
                    var restoreWait = Stopwatch.StartNew();
                    while (IsIconic(window) && restoreWait.Elapsed < TimeSpan.FromMilliseconds(500)) Thread.Sleep(50);
                }
                var root = Own(_automation.ElementFromHandle(window));
                var tabItems = Find(root, UIA_ControlTypeIds.UIA_TabItemControlTypeId);
                if (minimized && tabItems.Count == 0)
                {
                    Thread.Sleep(100);
                    tabItems = Find(root, UIA_ControlTypeIds.UIA_TabItemControlTypeId);
                }
                IUIAutomationSelectionItemPattern? previous = null;
                var candidates = new List<IUIAutomationElement>();
                foreach (var tab in tabItems)
                {
                    var selection = Pattern<IUIAutomationSelectionItemPattern>(tab, UIA_PatternIds.UIA_SelectionItemPatternId);
                    var selected = selection?.CurrentIsSelected == 1;
                    if (selected) previous = selection;
                    var name = tab.CurrentName;
                    // 旧版本报告标题固定，只能靠 LegacyTitle 兜底；新版本报告标题唯一。
                    // 若新报告也按 LegacyTitle 匹配，浏览器里所有旧报告都会变成候选而被逐个
                    // 切换核对（用户提报的来回跳）。所以只在本次报告自己就是旧标题、或该路径
                    // 上次显示的就是旧标题时才走兜底。同一输出从日志包改用解压目录分析时，
                    // 旧页面仍显示旧对象名，靠 previousTitle 覆盖。
                    var legacy = title == LegacyTitle || previousTitle == LegacyTitle;
                    if ((!confirmOnly || selected) && (MatchesTitle(name, title) || (legacy && MatchesTitle(name, LegacyTitle)) ||
                        (previousTitle != null && MatchesTitle(name, previousTitle))))
                    {
                        // 先核对当前标签，避免同名候选切换期间地址栏尚未更新造成误认。
                        if (selected) candidates.Insert(0, tab);
                        else candidates.Add(tab);
                    }
                }
                foreach (var tab in candidates)
                {
                    if (_budget.Elapsed > TimeSpan.FromSeconds(3)) break;
                    var selection = Pattern<IUIAutomationSelectionItemPattern>(tab, UIA_PatternIds.UIA_SelectionItemPatternId);
                    if (selection == null || previous == null) continue;
                    try
                    {
                        if (confirmOnly && selection.CurrentIsSelected != 1) continue; // 用户切走时只读确认立即放弃。
                        if (!confirmOnly && selection.CurrentIsSelected != 1) selection.Select();
                        var addressWait = Stopwatch.StartNew();
                        do
                        {
                            if (MatchesAddress(root, path)) { _matched = true; break; }
                            Thread.Sleep(50);
                        } while (addressWait.Elapsed < TimeSpan.FromMilliseconds(500));
                        if (!_matched) continue;
                        verify();
                        lock (ConfirmedWindows) ConfirmedWindows[path] = window;
                        if (confirmOnly) return ReportActivation.Activated; // 只确认，不切换/刷新/前台操作。
                        if (IsIconic(window)) ShowWindowAsync(window, 9);
                        if (!SetForegroundWindow(window) && GetForegroundWindow() != window) return ReportActivation.CannotActivate;
                        if (refresh && !Reload(root)) return ReportActivation.CannotActivate;
                        return ReportActivation.Activated;
                    }
                    finally { if (!confirmOnly && !_matched && previous.CurrentIsSelected != 1) previous.Select(); }
                }
            }
            catch (COMException) { if (_matched) return ReportActivation.CannotActivate; }
            finally
            {
                if (!_matched)
                {
                    lock (ConfirmedWindows)
                        if (ConfirmedWindows.TryGetValue(path, out var confirmed) && confirmed == window) ConfirmedWindows.Remove(path);
                }
                if (!confirmOnly && minimized && !_matched) ShowWindowAsync(window, 6);
            }
        }
        return ReportActivation.NotFound;
    }

    private static bool MatchesTitle(string name, string title) => name == title || name.StartsWith(title + " - ", StringComparison.Ordinal);

    private bool MatchesAddress(IUIAutomationElement root, string path)
    {
        var edits = Find(root, UIA_ControlTypeIds.UIA_EditControlTypeId);
        foreach (var edit in edits)
        {
            var value = Pattern<IUIAutomationValuePattern>(edit, UIA_PatternIds.UIA_ValuePatternId);
            if (value != null && MatchesPath(value.CurrentValue, path)) return true;
        }
        return false;
    }

    internal static bool MatchesPath(string address, string path)
    {
        try
        {
            // Edge 地址栏隐藏 file:///，但仍对空格、百分号和井号进行 URL 编码。
            // 这种 C:/... 地址按 URI 还原，不能当普通 Windows 路径保留转义字符。
            if (address.Length >= 3 && char.IsAsciiLetter(address[0]) && address[1] == ':' && address[2] == '/') address = "file:///" + address;
            if (!Uri.TryCreate(address, UriKind.Absolute, out var uri) || !uri.IsFile) return false;
            return string.Equals(Path.GetFullPath(uri.LocalPath), Path.GetFullPath(path), StringComparison.OrdinalIgnoreCase);
        }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException or UriFormatException) { return false; }
    }

    private bool Reload(IUIAutomationElement root)
    {
        var buttons = Find(root, UIA_ControlTypeIds.UIA_ButtonControlTypeId);
        foreach (var button in buttons)
        {
            var name = button.CurrentName;
            if (!(name.StartsWith("刷新", StringComparison.Ordinal) || name.StartsWith("重新加载", StringComparison.Ordinal) ||
                name.StartsWith("Reload", StringComparison.OrdinalIgnoreCase) || name.StartsWith("Refresh", StringComparison.OrdinalIgnoreCase))) continue;
            var invoke = Pattern<IUIAutomationInvokePattern>(button, UIA_PatternIds.UIA_InvokePatternId);
            if (invoke == null) continue;
            invoke.Invoke(); return true;
        }
        return false;
    }

    // 只遍历浏览器控件；跳过整个网页 Document 子树，既避免误认页面按钮，也避免
    // 大报告的几千个折叠条目拖慢打开操作。网页正文不参与报告身份判断。
    private List<IUIAutomationElement> Find(IUIAutomationElement root, int type)
    {
        var walker = Own(_automation.ControlViewWalker);
        var result = new List<IUIAutomationElement>();
        var pending = new Stack<IUIAutomationElement>();
        pending.Push(root);
        while (_budget.Elapsed < TimeSpan.FromSeconds(3) && pending.TryPop(out var element))
        {
            var control = element.CurrentControlType;
            if (control == UIA_ControlTypeIds.UIA_DocumentControlTypeId) continue;
            if (control == type) result.Add(element);
            for (var child = Own(walker.GetFirstChildElement(element)); child != null && _budget.Elapsed < TimeSpan.FromSeconds(3); child = Own(walker.GetNextSiblingElement(child))) pending.Push(child);
        }
        return result;
    }

    private T? Pattern<T>(IUIAutomationElement element, int id) where T : class => Own(element.GetCurrentPattern(id) as T);
    private T Own<T>(T value) { if (value != null && Marshal.IsComObject(value)) _objects.Add(value); return value; }
    public void Dispose() { foreach (var value in _objects) Marshal.FinalReleaseComObject(value); }

    private delegate bool EnumWindowProc(nint window, nint data);
    [DllImport("shlwapi.dll", CharSet = CharSet.Unicode)] private static extern int AssocQueryStringW(uint flags, uint kind, string association, string? extra, StringBuilder output, ref uint length);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumWindowProc callback, nint data);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(nint window, out uint process);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowTextW(nint window, StringBuilder text, int length);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(nint window);
    [DllImport("user32.dll")] private static extern bool IsIconic(nint window);
    [DllImport("user32.dll")] private static extern bool ShowWindowAsync(nint window, int command);
    [DllImport("user32.dll")] private static extern bool SetForegroundWindow(nint window);
    [DllImport("user32.dll")] private static extern nint GetForegroundWindow();
}
