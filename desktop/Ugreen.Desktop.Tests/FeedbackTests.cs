using Ugreen.Desktop;

internal static class FeedbackTests
{
    public static void Run(Action<bool, string> check)
    {
        check(TaskFeedback.Reason("已下载", "", "") == "" && TaskFeedback.Reason("等待分析", "等待分析") == "",
            "正常状态没有具体原因，不提供原因入口");
        var longReason = new string('因', 4000) + "\n请重新下载。";
        check(TaskFeedback.Reason("上传失败", longReason) == longReason, "长原因完整保留，浮层滚动不截短复制正文");
        var feedback = new TaskFeedback();
        check(feedback.Set("打开失败", "目录不存在") && !feedback.Set("打开失败", "目录不存在"), "同一操作结果重复到达只记录一次");
        feedback.Clear();
        check(feedback.Title == "" && feedback.Detail == "" && feedback.Set("打开失败", "目录不存在"), "用户重试后相同原因可再次提示");
        check(feedback.Observe(1, "登记失败") && !feedback.Observe(1, "登记失败") && feedback.Observe(2, "登记失败"), "云端进度重复刷新不重写原因，新尝试独立记录");
        check(feedback.Observe(2, "收尾异常") && !feedback.Observe(2, "登记失败"), "同次尝试出现独立收尾异常后仍不重复主原因");
        check(TaskFeedback.Join("失败\n原因", "原因", "", "独立警告") == "失败\n原因\n独立警告", "任务详情合并相同原因，同时保留独立的收尾异常");
        check(TaskFeedback.Reason("分析失败", "分析失败。\n日志包已损坏，请重新下载。", "日志包已损坏，请重新下载。") == "日志包已损坏，请重新下载。",
            "详情正文省略重复状态，只保留一次可处理的原因");
    }
}
