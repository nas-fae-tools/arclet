using System.Drawing;
using System.Globalization;
using Ugreen.Desktop;

/// <summary>验证真实状态组合的简短汇报、字宽省略和不同 DPI 工作区中的气泡，不依赖主窗口排序。</summary>
internal static class FloatingBallStatusTests
{
    public static void Run(Action<bool, string> check)
    {
        FloatingBallStatusInteractionTests.Run(check);
        FloatingBallForegroundTests.Run(check);
        string Format(string status = "", string? name = null, string stage = "", string duration = "", int queued = 0, bool paused = false)
            => FloatingBallStatus.Format(status, name, stage, duration, queued, paused);
        check(Format(" \r\n就绪 · 监控中\t ") == "就绪 · 监控中", "状态气泡保留状态原文并清理首尾空白");
        check(Format(queued: 2) == "等待分析 · 2 个任务", "只排队时汇报真实数量，不误报正在分析");
        check(Format(name: @"D:\日志\日志 A.tgz", stage: "解析日志", duration: "已用 12 秒", queued: 2) == "分析：日志 A.tgz\n解析日志 · 已用 12 秒 · 排队 2", "运行汇报使用文件名、真实阶段、耗时和非零排队数量");
        check(Format(name: "日志.tgz", duration: "已用 <1 秒") == "分析：日志.tgz\n处理中 · 已用 <1 秒", "缺少阶段时使用处理中，零排队数量省略");
        check(Format(name: "日志.tgz", stage: "正在解压：日志.tgz", duration: "已用 12 秒") == "分析：日志.tgz\n正在解压 · 已用 12 秒", "核心解压阶段省去重复文件名，保持文案简短");
        var combined = Format("日志包处理异常", "日志.tgz", "生成报告", "已用 12 秒", 1, true);
        check(combined == "日志包处理异常\n分析：日志.tgz\n生成报告 · 已用 12 秒 · 排队 1\n监控已暂停", "异常与暂停不隐藏运行任务，组合汇报最多四行");
        check(Format(queued: 1, paused: true) == "等待分析 · 1 个任务\n监控已暂停", "监控暂停期间排队的手动任务继续汇报");
        check(Format(name: "日志.tgz", stage: "解析\r\n日志") == "分析：日志.tgz\n解析  日志", "阶段中的换行不破坏四行排版");
        const string ready = "就绪 · 监控中";
        const string duty = "A1 · 09:00–18:00 · 在线\n距下班 2 小时 18 分钟\n比最低多 3 个";
        foreach (var state in Enum.GetValues<FloatingBallState>())
        {
            var idleDuty = state is FloatingBallState.Idle or FloatingBallState.Reception or FloatingBallState.Information or FloatingBallState.Offline;
            check(FloatingBallStatus.ForState(state, combined, duty) == (idleDuty ? duty : combined), $"{state} 按当前状态显示完整业务或值班内容");
        }
        check(FloatingBallStatus.ForState(FloatingBallState.Idle, ready, null) == ready, "不当班时空闲气泡显示就绪状态");
        check(FloatingBallStatus.ForState(FloatingBallState.Idle, "准备更新 · 暂停接收", duty, true) == "准备更新 · 暂停接收", "准备更新不被值班详情覆盖");
        var longName = "分析：" + string.Concat(Enumerable.Repeat("超长中文日志👩‍💻", 15)) + ".tar.gz";
        var fitted = FloatingBallStatus.FitLine(longName, value => StringInfo.ParseCombiningCharacters(value).Length <= 24);
        check(fitted.StartsWith("分析：") && fitted.EndsWith(".tar.gz") && fitted.Contains('…') && StringInfo.ParseCombiningCharacters(fitted).Length <= 24 && !fitted.Contains('\uFFFD'), "长中文和 emoji 文件名中间省略，保留完整压缩包扩展名");
        check(FloatingBallStatus.FitLine("解析日志 · 已用 12 秒 · 排队 2", value => value.Length <= 12).EndsWith('…'), "超长阶段行使用结尾省略，避免越过气泡边界");
        var longStage = FloatingBallStatus.FitLine("正在读取名称特别长的系统诊断日志文件 · 已用 12 秒 · 排队 2", value => value.Length <= 24);
        check(longStage.Length <= 24 && longStage.EndsWith(" · 已用 12 秒 · 排队 2") && longStage.Contains('…'), "长阶段优先省略自身，保留实时耗时与队列数量");
        // 三个缩放级别与左右边缘交错取样，每个样本仍核对全部主题分支。
        foreach (var (dpi, right) in new[] { (96u, true), (144u, false), (192u, true) })
        {
            var size = (int)(64 * dpi / 96); var work = new Rectangle(-1920, -200, 1920, 1040);
            var point = right ? new Point(-size - 8, -192) : new Point(-1912, 820 - size);
            var ball = new Rectangle(point, new Size(size, size));
            var layout = FloatingBallStatus.Layout(combined, ball, work, dpi);
            check(work.Contains(layout.Bounds) && !ball.IntersectsWith(layout.Bounds) && layout.Bounds.Width <= 288 * dpi / 96,
                $"{dpi / 96d:P0} 缩放负坐标边缘气泡完整可见且避开球体");
            check(layout.TailOnRight == (point.X > -960), "气泡朝工作区内侧展开，尾巴指向球体");
            var roster = TicketBadgeLayout.Create(ball, work, TicketBadgeArtwork.MeasureHeader("在线 3 · 接待 7", dpi), 12, true, dpi);
            var badge = TicketBadgeLayout.Create(ball, work, TicketBadgeArtwork.MeasureHeader("在线 3 · 接待 7", dpi), 12, false, dpi);
            var besideBadge = FloatingBallStatus.Layout(duty, ball, work, dpi, badge.Bounds);
            check(!besideBadge.Bounds.IsEmpty && work.Contains(besideBadge.Bounds) && !besideBadge.Bounds.IntersectsWith(badge.Bounds) &&
                !besideBadge.Bounds.IntersectsWith(ball), $"{dpi / 96d:P0} 悬停球体时，值班气泡避开折叠标记与球体");
            var besideRoster = FloatingBallStatus.Layout(combined, ball, work, dpi, roster.Bounds);
            check(!besideRoster.Bounds.IsEmpty && work.Contains(besideRoster.Bounds) && !besideRoster.Bounds.IntersectsWith(roster.Bounds) &&
                !besideRoster.Bounds.IntersectsWith(ball) && besideRoster.Bounds.Size == layout.Bounds.Size,
                $"{dpi / 96d:P0} 边缘展开名单时，状态气泡完整显示并避开名单和球体");
            using var light = FloatingBallStatus.Render(combined, layout, dpi, false, true);
            using var dark = FloatingBallStatus.Render(combined, layout, dpi, true, true);
            var sample = new Point(light.Width / 2, light.Height - (int)(9 * dpi / 96));
            check(light.GetPixel(0, 0).A == 0 && light.GetPixel(sample.X, sample.Y).A == 255 && dark.GetPixel(sample.X, sample.Y).A == 255,
                "浅深主题气泡保持实色内部和透明外缘");
            check(light.GetPixel(sample.X, sample.Y).GetBrightness() > dark.GetPixel(sample.X, sample.Y).GetBrightness(),
                "气泡跟随浅深主题");
        }
        var narrowWork = new Rectangle(0, 0, 320, 480);
        var middleBall = new Rectangle(128, 168, 64, 64);
        var narrowRoster = TicketBadgeLayout.Create(middleBall, narrowWork, new Size(110, 23), 12, true, 96);
        var narrowLayout = FloatingBallStatus.Layout(combined, middleBall, narrowWork, 96, narrowRoster.Bounds);
        check(!narrowLayout.Bounds.IsEmpty && narrowWork.Contains(narrowLayout.Bounds) && !narrowLayout.Bounds.IntersectsWith(narrowRoster.Bounds) &&
            !narrowLayout.Bounds.IntersectsWith(middleBall), "展开名单两侧太窄时，气泡向名单另一侧避让并保持可见");
    }
}
