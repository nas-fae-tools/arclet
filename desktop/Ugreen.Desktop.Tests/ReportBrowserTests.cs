using System.Diagnostics;
using System.Runtime.InteropServices;
using Interop.UIAutomationClient;
using Ugreen.Desktop;

/// <summary>
/// 在当前默认 Edge/Chrome 中实测 UIA。独立临时浏览器配置隔离用户标签、历史及设置，
/// 只关闭本测试创建的窗口和进程。页面加载次数验证真正的刷新，滚动位置验证只激活。
/// </summary>
internal static class ReportBrowserTests
{
    internal static async Task RunAsync()
    {
        var browser = BrowserReportTabs.DefaultBrowser() ?? throw new Exception("没有默认 HTML 浏览器");
        if (Path.GetFileName(browser) is not ("msedge.exe" or "chrome.exe")) throw new Exception("此真实验收脚本需要当前默认浏览器为 Edge 或 Chrome");
        var root = Path.Combine(Path.GetTempPath(), "ugreen-report-browser-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        var profile = Path.Combine(root, "profile");
        var title = BrowserReportTabs.LegacyTitle;
        var path = Path.Combine(root, "中文 %井号#", "report.html");
        var other = Path.Combine(root, "同名报告", "report.html");
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        Directory.CreateDirectory(Path.GetDirectoryName(other)!);
        var processes = new List<Process>();
        var opens = 0;
        Process Launch(string uri, bool newWindow = false)
        {
            var start = new ProcessStartInfo(browser) { UseShellExecute = false, RedirectStandardOutput = true, RedirectStandardError = true };
            foreach (var argument in new[] { "--user-data-dir=" + profile, "--no-first-run", "--no-default-browser-check", "--disable-background-mode", "--force-renderer-accessibility" }) start.ArgumentList.Add(argument);
            if (newWindow) start.ArgumentList.Add("--new-window");
            start.ArgumentList.Add(uri);
            var process = Process.Start(start)!;
            process.BeginOutputReadLine(); process.BeginErrorReadLine();
            processes.Add(process); return process;
        }
        void Write(string file, string version, string caption) => File.WriteAllText(file,
            "<!doctype html><title>" + System.Net.WebUtility.HtmlEncode(caption) + "</title><body><p id='v'></p><div style='height:4000px'>" + version + "</div><p>阅读位置</p>" +
            "<script>var n=Number(sessionStorage.getItem('loads')||0)+1;sessionStorage.setItem('loads',n);document.getElementById('v').textContent='" + version + " loads:'+n;</script></body>");
        var opener = new ReportOpener(open: file => { opens++; Launch(new Uri(file).AbsoluteUri); });
        try
        {
            Write(path, "VERSION_ONE", title);
            var info = ReportFile.Read(path);
            await opener.OpenAsync(path, info);
            var window = await WaitWindow(title, path);
            await Wait(() => Text(window).Contains("VERSION_ONE loads:1"), "首次打开真实浏览器并加载报告");
            var tabCount = TabCount(window);
            Scroll(window, 60);
            await Wait(() => Math.Abs(Scroll(window) - 60) < 1, "真实报告滚动到阅读位置");
            var scroll = Scroll(window);
            await opener.OpenAsync(path, info);
            Check(opens == 1 && TabCount(window) == tabCount && Text(window).Contains("loads:1"), "重复打开复用标签，未变化时不刷新");
            Check(Math.Abs(Scroll(window) - scroll) < 1, "未变化的报告保留真实阅读位置");

            Launch("about:blank");
            await Wait(() => TabCount(window) == tabCount + 1 && Address(window) == "about:blank", "创建后台标签测试场景");
            await opener.OpenAsync(path, info);
            Check(TabCount(window) == tabCount + 1 && AddressMatches(window, path), "后台标签切回原报告，不新增标签");
            SelectOtherTab(window, title);
            ShowWindow(window, 6);
            await opener.OpenAsync(path, info);
            Check(!IsIconic(window) && AddressMatches(window, path) && TabCount(window) == tabCount + 1 && opens == 1, "最小化浏览器恢复并显示原报告，不新增标签");

            Write(other, "OTHER_REPORT", title);
            Launch(new Uri(other).AbsoluteUri);
            await Wait(() => AddressMatches(window, other), "创建不同路径同名标题报告");
            var withOther = TabCount(window);
            var absent = Path.Combine(root, "没有此标签", "report.html");
            Check(BrowserReportTabs.TryActivate(absent, title, false, () => throw new Exception("误认不存在的报告")) == ReportActivation.NotFound && AddressMatches(window, other), "候选地址不匹配时恢复原标签");
            var otherOpener = new ReportOpener(open: _ => throw new Exception("同名报告不应新增标签"));
            await otherOpener.OpenAsync(path, info);
            Check(AddressMatches(window, path) && TabCount(window) == withOther, "同名标题通过完整路径定位正确报告");
            Check(Text(window).Contains("VERSION_ONE"), "同名报告未切到其他文件内容");
            await opener.OpenAsync(path, info);
            await Task.Delay(100);
            Check(AddressMatches(window, path) && TabCount(window) == withOther, "当前报告旁有同名标签时重复打开仍保持正确标签");
            await opener.OpenAsync(other, ReportFile.Read(other));
            Check(AddressMatches(window, other) && TabCount(window) == withOther, "不同报告可以分别复用各自标签");

            Write(path, "VERSION_TWO", title);
            await opener.OpenAsync(path, ReportFile.Read(path));
            await Wait(() => Text(window).Contains("VERSION_TWO"), "保留原标题重新分析后原标签加载最新内容");
            Check(TabCount(window) == withOther && opens == 1, $"报告更新使用刷新，不新增标签（打开次数={opens}，标签={TabCount(window)}/{withOther}）");
            var loadText = Text(window);
            await opener.OpenAsync(path, ReportFile.Read(path));
            Check(Text(window) == loadText, "刷新完成后重复打开不再刷新");

            // 只关闭已核对为本测试报告的标签，不发送全局 Ctrl+W。
            CloseSelectedTab(window);
            await Wait(() => TabCount(window) == withOther - 1, "关闭本次报告标签");
            await opener.OpenAsync(path, ReportFile.Read(path));
            await Wait(() => TabCount(window) == withOther && AddressMatches(window, path), "关闭后再次打开正常创建标签");
            Check(opens == 2, "关闭后不会被旧的已打开记录拦截");

            var legacy = Path.Combine(root, "旧报告.html");
            Write(legacy, "LEGACY_REPORT", BrowserReportTabs.LegacyTitle);
            Launch(new Uri(legacy).AbsoluteUri, true);
            var legacyWindow = await WaitWindow(BrowserReportTabs.LegacyTitle, legacy);
            var legacyCount = TabCount(legacyWindow);
            await opener.OpenAsync(legacy, ReportFile.Read(legacy));
            Check(AddressMatches(legacyWindow, legacy) && TabCount(legacyWindow) == legacyCount && opens == 2, "其他浏览器窗口中的旧标题报告仍可复用");
            Console.WriteLine("真实浏览器报告复用验收通过：" + Path.GetFileName(browser));
        }
        finally
        {
            foreach (var process in processes)
            {
                try { if (!process.HasExited) { process.Kill(true); await process.WaitForExitAsync(); } }
                catch (InvalidOperationException) { }
                process.Dispose();
            }
            Directory.Delete(root, true);
        }
    }

    private static async Task Wait(Func<bool> condition, string message)
    {
        var wait = Stopwatch.StartNew();
        while (wait.Elapsed < TimeSpan.FromSeconds(15))
        {
            try { if (condition()) { Check(true, message); return; } } catch (COMException) { }
            await Task.Delay(100);
        }
        throw new Exception("等待失败：" + message);
    }
    private static async Task<nint> WaitWindow(string title, string path)
    {
        nint found = 0;
        await Wait(() =>
        {
            var candidates = new List<nint>();
            EnumWindows((window, _) =>
            {
                var caption = new System.Text.StringBuilder(1024); GetWindowTextW(window, caption, caption.Capacity);
                if (caption.ToString().StartsWith(title, StringComparison.Ordinal)) candidates.Add(window);
                return true;
            }, 0);
            foreach (var window in candidates)
                if (AddressMatches(window, path)) { found = window; break; }
            return found != 0;
        }, "浏览器显示测试报告窗口");
        return found;
    }
    private static T Read<T>(nint window, Func<IUIAutomation, IUIAutomationElement, T> read)
    {
        IUIAutomation automation = new CUIAutomation8();
        var element = automation.ElementFromHandle(window);
        try { return read(automation, element); }
        finally { Marshal.FinalReleaseComObject(element); Marshal.FinalReleaseComObject(automation); }
    }
    private static IUIAutomationElementArray Find(IUIAutomation automation, IUIAutomationElement root, int type) => root.FindAll(TreeScope.TreeScope_Descendants, automation.CreatePropertyCondition(UIA_PropertyIds.UIA_ControlTypePropertyId, type));
    private static int TabCount(nint window) => Read(window, (automation, root) => Find(automation, root, UIA_ControlTypeIds.UIA_TabItemControlTypeId).Length);
    private static string Text(nint window) => Read(window, (automation, root) =>
    {
        var document = Find(automation, root, UIA_ControlTypeIds.UIA_DocumentControlTypeId).GetElement(0);
        return ((IUIAutomationTextPattern)document.GetCurrentPattern(UIA_PatternIds.UIA_TextPatternId)).DocumentRange.GetText(-1);
    });
    private static bool AddressMatches(nint window, string path) => Read(window, (automation, root) =>
    {
        var edits = Find(automation, root, UIA_ControlTypeIds.UIA_EditControlTypeId);
        for (var i = 0; i < edits.Length; i++)
        {
            var edit = edits.GetElement(i);
            if (edit.GetCurrentPattern(UIA_PatternIds.UIA_ValuePatternId) is IUIAutomationValuePattern value && BrowserReportTabs.MatchesPath(value.CurrentValue, path)) return true;
        }
        return false;
    });
    private static string Address(nint window) => Read(window, (automation, root) =>
        ((IUIAutomationValuePattern)Find(automation, root, UIA_ControlTypeIds.UIA_EditControlTypeId).GetElement(0).GetCurrentPattern(UIA_PatternIds.UIA_ValuePatternId)).CurrentValue);
    private static double Scroll(nint window, double? position = null) => Read(window, (automation, root) =>
    {
        var document = Find(automation, root, UIA_ControlTypeIds.UIA_DocumentControlTypeId).GetElement(0);
        var pattern = (IUIAutomationScrollPattern)document.GetCurrentPattern(UIA_PatternIds.UIA_ScrollPatternId);
        if (position != null) pattern.SetScrollPercent(-1, position.Value);
        return pattern.CurrentVerticalScrollPercent;
    });
    private static void CloseSelectedTab(nint window) => Read(window, (automation, root) =>
    {
        var tabs = Find(automation, root, UIA_ControlTypeIds.UIA_TabItemControlTypeId);
        for (var i = 0; i < tabs.Length; i++)
        {
            var tab = tabs.GetElement(i);
            if (((IUIAutomationSelectionItemPattern)tab.GetCurrentPattern(UIA_PatternIds.UIA_SelectionItemPatternId)).CurrentIsSelected != 1) continue;
            var close = Find(automation, tab, UIA_ControlTypeIds.UIA_ButtonControlTypeId).GetElement(0);
            ((IUIAutomationInvokePattern)close.GetCurrentPattern(UIA_PatternIds.UIA_InvokePatternId)).Invoke();
            return true;
        }
        throw new Exception("没有可关闭的测试报告标签");
    });
    private static void SelectOtherTab(nint window, string title) => Read(window, (automation, root) =>
    {
        var tabs = Find(automation, root, UIA_ControlTypeIds.UIA_TabItemControlTypeId);
        for (var i = 0; i < tabs.Length; i++)
        {
            var tab = tabs.GetElement(i);
            if (tab.CurrentName.StartsWith(title, StringComparison.Ordinal)) continue;
            ((IUIAutomationSelectionItemPattern)tab.GetCurrentPattern(UIA_PatternIds.UIA_SelectionItemPatternId)).Select();
            return true;
        }
        throw new Exception("没有后台标签测试场景");
    });
    private static void Check(bool condition, string message) { if (!condition) throw new Exception(message); Console.WriteLine(message); }
    private delegate bool EnumWindowProc(nint window, nint data);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumWindowProc callback, nint data);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowTextW(nint window, System.Text.StringBuilder title, int count);
    [DllImport("user32.dll")] private static extern bool ShowWindow(nint window, int command);
    [DllImport("user32.dll")] private static extern bool IsIconic(nint window);
}
