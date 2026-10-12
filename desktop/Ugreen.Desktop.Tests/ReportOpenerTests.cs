using Ugreen.Desktop;

/// <summary>隔离浏览器操作，验证打开合并、版本刷新及报告归属边界；不接触用户浏览器。</summary>
internal static class ReportOpenerTests
{
    internal static async Task RunAsync(string directory, Action<bool, string> check)
    {
        var path = Path.Combine(directory, "报告 空格%#&.html");
        File.WriteAllText(path, "<title>diag_中文 &amp; 日志.tgz · 系统日志分析报告</title>first");
        var info = ReportFile.Read(path);
        var uri = new Uri(path).AbsoluteUri;
        check(BrowserReportTabs.MatchesPath(uri + "#section", path), "报告地址支持中文、空格、百分号、井号和页内锚点");
        check(BrowserReportTabs.MatchesPath(uri[8..], path), "Edge 隐藏 file 协议的编码地址仍可准确识别");
        check(BrowserReportTabs.MatchesPath(path.ToUpperInvariant(), path), "报告完整路径按 Windows 规则忽略大小写");
        check(!BrowserReportTabs.MatchesPath(new Uri(Path.Combine(directory, "other", Path.GetFileName(path))).AbsoluteUri, path), "不同目录同名报告不能复用");
        check(!BrowserReportTabs.MatchesPath("https://example.com/?report=" + uri, path), "网页地址不能冒充本地报告");

        var exists = false;
        var opened = 0;
        var refreshed = 0;
        string? observedTitle = null;
        var opener = new ReportOpener((_, title, refresh, verify) =>
        {
            verify(); observedTitle = title;
            if (!exists) return ReportActivation.NotFound;
            if (refresh) refreshed++;
            return ReportActivation.Activated;
        }, _ => { exists = true; opened++; }, (_, _, verify) =>
        { verify(); return exists ? ReportActivation.Activated : ReportActivation.NotFound; });
        await opener.OpenAsync(path, info);
        await opener.OpenAsync(path, info);
        check(opened == 1 && refreshed == 0, "首次打开后复用同一报告，未变化时不刷新");
        check(observedTitle == "diag_中文 & 日志.tgz · 系统日志分析报告", "查找标签使用解码后的真实报告标题");
        exists = false;
        await opener.OpenAsync(path, info);
        check(opened == 2, "标签关闭后可以重新打开，不能用历史标记阻止");
        File.AppendAllText(path, "latest");
        var latest = ReportFile.Read(path);
        await opener.OpenAsync(path, latest);
        check(opened == 2 && refreshed == 1, "报告版本变化时只刷新已有标签");
        await opener.OpenAsync(path, latest);
        check(refreshed == 1, "刷新成功后再次打开保留页面位置");

        var takeover = new ReportOpener((_, _, refresh, verify) =>
        { verify(); check(refresh, "首次接管已有标签刷新未知版本"); return ReportActivation.Activated; }, _ => throw new Exception("已有标签不应重新打开"));
        await takeover.OpenAsync(path, latest);
        var refused = new ReportOpener((_, _, _, _) => ReportActivation.CannotActivate, _ => throw new Exception("已确认存在的标签激活失败后重复打开"));
        try { await refused.OpenAsync(path, latest); throw new Exception("激活失败未提示"); }
        catch (IOException ex) { check(ex.Message.Contains("切换到浏览器"), "激活失败明确提示切换浏览器且不新增报告"); }
        try { await opener.OpenAsync(path, info); throw new Exception("旧任务打开了新报告"); }
        catch (IOException) { check(opened == 2, "被替换的报告仍不能成为旧任务的结果"); }

        using var entered = new ManualResetEventSlim();
        using var release = new ManualResetEventSlim();
        var activations = 0;
        var concurrent = new ReportOpener((_, _, _, verify) =>
        { entered.Set(); release.Wait(); verify(); Interlocked.Increment(ref activations); return ReportActivation.Activated; });
        var first = concurrent.OpenAsync(path, latest);
        check(entered.Wait(5000), "后台报告查找已开始");
        var repeated = Enumerable.Range(0, 10).Select(_ => concurrent.OpenAsync(path, latest)).ToArray();
        release.Set();
        await Task.WhenAll(repeated.Append(first));
        check(repeated.All(task => task == first) && activations == 1, "同一报告连续点击共用一次打开请求");
        var fallbacks = 0;
        var lookupCount = 0;
        var confirmations = 0;
        var unsupported = new ReportOpener((_, _, _, _) => { lookupCount++; return ReportActivation.NotFound; },
            _ => fallbacks++, (_, _, verify) => { verify(); confirmations++; return ReportActivation.NotFound; });
        await Task.WhenAll(Enumerable.Range(0, 4).Select(_ => unsupported.OpenAsync(path, latest)));
        check(fallbacks == 1, "无法识别的浏览器仍可正常打开，并发请求只回退一次");
        check(lookupCount == 1 && confirmations > 0, "Shell后重试只读确认，不重复主动查找改变窗口状态");
        check(!BrowserReportTabs.MayProbeMinimizedWindow(true, true, true), "Shell后确认即使有目标线索也不恢复最小化窗口");
        check(!BrowserReportTabs.MayProbeMinimizedWindow(false, false, false), "无目标线索的最小化浏览器不被恢复再缩回");
        check(BrowserReportTabs.MayProbeMinimizedWindow(false, true, false), "已经路径核对的报告窗口保留后台最小化复用");
        check(BrowserReportTabs.MayProbeMinimizedWindow(false, false, true), "目标标题窗口仍须恢复后核对完整路径");

        var changedDuringLookup = new ReportOpener((_, _, _, verify) =>
        { File.AppendAllText(path, "changed again"); verify(); return ReportActivation.Activated; }, _ => throw new Exception("查找期间被替换的报告被打开"));
        try { await changedDuringLookup.OpenAsync(path, latest); throw new Exception("查找期间变化未核对"); }
        catch (IOException) { check(true, "激活或刷新前再次核对文件归属"); }
        File.Delete(path);
        try { await opener.OpenAsync(path, latest); throw new Exception("缺失报告被打开"); }
        catch (IOException) { check(true, "报告不存在时不启动浏览器"); }
    }
}
