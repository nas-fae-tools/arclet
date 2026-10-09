using System.Drawing;
using System.Globalization;
using Ugreen.Desktop;

/// <summary>验证真实状态组合的简短汇报、字宽省略和不同 DPI 工作区中的气泡，不依赖主窗口排序。</summary>
internal static class FloatingBallStatusTests
{
    public static void Run(Action<bool, string> check)
    {
        string Format(string status = "", string? name = null, string stage = "", string duration = "", int queued = 0, bool paused = false)
            => FloatingBallStatus.Format(status, name, stage, duration, queued, paused);
        foreach (var status in new[] { "就绪 · 监控中", "就绪 · 未配置监控", "监控已暂停 · 可手动分析", "服务初始化中", "准备更新 · 暂停接收", "日志包处理异常", "监控文件夹不可用", "分析服务已停止" })
            check(Format(status) == status, "状态气泡简洁呈现：" + status);
        check(Format(queued: 2) == "等待分析 · 2 个任务", "只排队时汇报真实数量，不误报正在分析");
        check(Format(name: @"D:\日志\日志 A.tgz", stage: "解析日志", duration: "已用 12 秒", queued: 2) == "分析：日志 A.tgz\n解析日志 · 已用 12 秒 · 排队 2", "运行汇报使用文件名、真实阶段、耗时和非零排队数量");
        check(Format(name: "日志.tgz", duration: "已用 <1 秒") == "分析：日志.tgz\n处理中 · 已用 <1 秒", "缺少阶段时使用处理中，零排队数量省略");
        check(Format(name: "日志.tgz", stage: "正在解压：日志.tgz", duration: "已用 12 秒") == "分析：日志.tgz\n正在解压 · 已用 12 秒", "核心解压阶段省去重复文件名，保持文案简短");
        var combined = Format("日志包处理异常", "日志.tgz", "生成报告", "已用 12 秒", 1, true);
        check(combined == "日志包处理异常\n分析：日志.tgz\n生成报告 · 已用 12 秒 · 排队 1\n监控已暂停", "异常与暂停不隐藏运行任务，组合汇报最多四行");
        check(Format(queued: 1, paused: true) == "等待分析 · 1 个任务\n监控已暂停", "监控暂停期间排队的手动任务继续汇报");
        check(Format(name: "日志.tgz", stage: "解析\r\n日志") == "分析：日志.tgz\n解析  日志", "阶段中的换行不破坏四行排版");
        var longName = "分析：" + string.Concat(Enumerable.Repeat("超长中文日志👩‍💻", 15)) + ".tar.gz";
        var fitted = FloatingBallStatus.FitLine(longName, value => StringInfo.ParseCombiningCharacters(value).Length <= 24);
        check(fitted.StartsWith("分析：") && fitted.EndsWith(".tar.gz") && fitted.Contains('…') && StringInfo.ParseCombiningCharacters(fitted).Length <= 24 && !fitted.Contains('\uFFFD'), "长中文和 emoji 文件名中间省略，保留完整压缩包扩展名");
        check(FloatingBallStatus.FitLine("解析日志 · 已用 12 秒 · 排队 2", value => value.Length <= 12).EndsWith('…'), "超长阶段行使用结尾省略，避免越过气泡边界");
        var longStage = FloatingBallStatus.FitLine("正在读取名称特别长的系统诊断日志文件 · 已用 12 秒 · 排队 2", value => value.Length <= 24);
        check(longStage.Length <= 24 && longStage.EndsWith(" · 已用 12 秒 · 排队 2") && longStage.Contains('…'), "长阶段优先省略自身，保留实时耗时与队列数量");
        foreach (var dpi in new uint[] { 96, 144, 192 })
        {
            var size = (int)(64 * dpi / 96); var work = new Rectangle(-1920, -200, 1920, 1040);
            foreach (var point in new[] { new Point(-size - 8, -192), new Point(-1912, 820 - size) })
            {
                var ball = new Rectangle(point, new Size(size, size));
                var layout = FloatingBallStatus.Layout(combined, ball, work, dpi);
                check(work.Contains(layout.Bounds) && !ball.IntersectsWith(layout.Bounds) && layout.Bounds.Width <= 288 * dpi / 96,
                    $"{dpi / 96d:P0} 缩放负坐标边缘气泡完整可见且避开球体");
                check(layout.TailOnRight == (point.X > -960), "气泡朝工作区内侧展开，尾巴指向球体");
                using var light = FloatingBallStatus.Render(combined, layout, dpi, false, false, true);
                using var dark = FloatingBallStatus.Render(combined, layout, dpi, true, false, true);
                using var contrast = FloatingBallStatus.Render(combined, layout, dpi, true, true, true);
                var sample = new Point(light.Width / 2, light.Height - (int)(9 * dpi / 96));
                check(light.GetPixel(0, 0).A == 0 && light.GetPixel(sample.X, sample.Y).A == 255 && dark.GetPixel(sample.X, sample.Y).A == 255,
                    "浅深主题气泡保持实色内部和透明外缘");
                check(light.GetPixel(sample.X, sample.Y).GetBrightness() > dark.GetPixel(sample.X, sample.Y).GetBrightness() && contrast.GetPixel(sample.X, sample.Y).ToArgb() == SystemColors.Info.ToArgb(),
                    "气泡跟随浅深主题，高对比度使用系统背景色");
            }
        }
    }
}
