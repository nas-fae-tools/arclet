using Ugreen.Desktop;

internal static class CloudPickerTests
{
    internal static void Run(Action<bool, string> check)
    {
        foreach (var scale in new[] { 1.0, 1.25, 1.5, 2.0 })
        {
            var collapsed = CloudPickerLayout.Fit(CloudPickerLayout.Height, 0, scale, 8, 1920, 1080);
            check(collapsed.Height == (int)Math.Ceiling(120 * scale) + 8, $"{scale:P0} 收起窗口仍为输入框与固定下载位置底栏保留高度");
            var capped = CloudPickerLayout.Fit(740, 336, scale, 8, 4000, 3000, CloudPickerLayout.ContentWidth(700), 16);
            check(capped.Width == 560 * scale + 16 && capped.Height == 600 * scale + 8 && capped.ListHeight == 196, $"{scale:P0} 云端客户区封顶后保留滚动结果");
            foreach (var count in new[] { 0, 1, 6, 12 })
            {
                var list = CloudLogDefaults.ListHeight(count);
                var expanded = CloudPickerLayout.Fit(120 + list, list, scale, 8, 1920, 1080);
                check(collapsed.Width == expanded.Width && expanded.Width == (int)(480 * scale), $"{scale:P0} 收起及展开 0/1/6/多条同宽，搜索仅增加高度：{count}");
                check(expanded == CloudPickerLayout.Fit(120 + list, list, scale, 8, 1920, 1080), "同一内容重复刷新或恢复展开状态得到相同尺寸");
            }
        }
        var constrained = CloudPickerLayout.Fit(500, 336, 2, 16, 1000, 700);
        check(constrained.Width == 960 && constrained.Height == 700 && constrained.ListHeight == 178, "工作区不足时限制外框并从列表视口扣除溢出高度");
        check(CloudPickerLayout.Fit(150, 0, 1.5, 12, 1920, 1080).Height == 237, "高度使用目标客户内容加原生边框，不依赖前一次窗口高度");

        check(CloudPickerLayout.OuterWidth(1.5, 1920, 492) == 738 && CloudPickerLayout.OuterWidth(2, 900, 492) == 900,
            "原生模板需要的最小宽度按 DPI 换算，仍受工作区限制");

        check(CloudPickerLayout.ContentWidth(442) == 480 && CloudPickerLayout.ContentWidth(492) == 492,
            "窗口以完整筛选行确定统一宽度，输入文字和搜索前后状态不参与计算");
        foreach (var scale in new[] { 1d, 1.25, 1.5, 2 })
        {
            var typeWidth = CloudPickerLayout.TypeWidth(56, 14);
            check(typeWidth == 108 && Math.Ceiling(typeWidth * scale) - (14 + 38) * scale >= 56 * scale,
                $"{scale:P0} 全部类型扣除内边距、边框及完整箭头列后仍保留四字宽度");
            var outer = CloudPickerLayout.Fit(80, 0, scale, 8, 1920, 1080, 480, 16);
            check(outer.Width == (int)Math.Ceiling(480 * scale) + 16, "统一客户区按 DPI 换算后加原生边框");
            var smallWorkArea = CloudPickerLayout.Fit(500, 336, scale, 8, 220, 200, 480, 16);
            check(smallWorkArea.Width == 220 && smallWorkArea.Height == 200,
                "极小工作区限制外框，优先扣除列表视口高度");
        }
        check(CloudPickerLayout.TypeWidth(56.5, 14, 40) == 111, "模板箭头列或字体改变时完整计入类型框宽度");
        check(Enumerable.Range(0, 4).Select(CloudLogDefaults.TypeForIndex).SequenceEqual(new[] { "firmware", "", "client", "player" }),
            "类型选择统一用于查询、会话恢复及默认设置；全部类型保留空筛选，不回退成固件");
        check(ProAdminRecentSerials.ValidLimit(0) && ProAdminRecentSerials.ValidLimit(10) &&
            !ProAdminRecentSerials.ValidLimit(-1) && !ProAdminRecentSerials.ValidLimit(11), "历史数量接受 0–10，0 是有效的停用值");
        var longPath = @"D:\售后日志\客户设备\完整日志与解密结果";
        var compact = CloudPickerLayout.FitPath(longPath, text => text.Length <= 16);
        check(compact.Length <= 16 && compact.StartsWith(@"D:\") && compact.EndsWith("解密结果") && compact.Contains('…'), "下载路径按可用宽度中间省略，同时保留盘符和末级目录");
        check(CloudPickerLayout.FitPath(longPath, _ => true) == longPath && CloudPickerLayout.FitPath(longPath, _ => false) == "…", "完整路径可容纳时不省略，极窄底栏保持在一行");
        var unicode = CloudPickerLayout.FitPath(@"D:\设备🔧\é日志\结果", text => System.Globalization.StringInfo.ParseCombiningCharacters(text).Length <= 9);
        check(!unicode.Any(char.IsSurrogate) || unicode.Contains("🔧"), "路径省略不截断 emoji 或组合字符");

        var root = Path.Combine(Path.GetTempPath(), "ugreen-cloud-picker-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        try
        {
            var history = new ProAdminRecentSerials(root);
            check(history.Match("", 5).Length == 0 && history.ReadError.Length == 0, "首次打开没有历史，不生成虚假建议");
            for (var i = 0; i < 7; i++) history.Remember("SN" + i, 5);
            check(history.Match("", 5).SequenceEqual(new[] { "SN6", "SN5", "SN4", "SN3", "SN2" }), "默认仅保留最近 5 个序列号");
            history.Remember(" sn4 ", 5);
            check(history.Match("", 5).SequenceEqual(new[] { "sn4", "SN6", "SN5", "SN3", "SN2" }), "重复使用忽略大小写去重、去掉首尾空格并置顶");
            check(history.Match("n6", 5).SequenceEqual(new[] { "SN6" }), "输入匹配历史时忽略大小写");
            history = new(root);
            check(history.Match("", 5).First() == "sn4" && history.Match("", 5).Length == 5, "重启恢复最近设备和使用顺序");
            history.Trim(2);
            check(new ProAdminRecentSerials(root).Match("", 10).SequenceEqual(new[] { "sn4", "SN6" }), "调小上限后持久保留最近记录，调大不恢复已裁剪记录");
            history.Remember("SN7", 10);
            check(history.Match("", 10).Length == 3 && history.Match("", 10)[0] == "SN7", "可提高上限后继续积累新设备");
            var beforeDisabled = File.ReadAllText(Path.Combine(root, "proadmin-recent-serials.json"));
            history.Remember("DISABLED", 0);
            check(history.Match("", 0).Length == 0 && File.ReadAllText(Path.Combine(root, "proadmin-recent-serials.json")) == beforeDisabled,
                "停用历史不显示建议，也不在查询时写入记录");
            history.Trim(0);
            check(new ProAdminRecentSerials(root).Match("", 5).Length == 0, "停用设置保存成功后的裁剪清空旧历史，重启不恢复");
            history.Remember("REENABLED", 5);
            check(history.Match("", 5).SequenceEqual(new[] { "REENABLED" }), "重新启用后只记录后来使用的序列号");
            File.WriteAllText(Path.Combine(root, "proadmin-recent-serials.json"), "broken");
            history = new(root);
            check(history.ReadError.Length > 0 && history.Match("", 5).Length == 0, "损坏的历史不阻止打开选择窗口");
        }
        finally { Directory.Delete(root, true); }
    }
}
