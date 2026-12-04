using Ugreen.Desktop;

internal static class TaskSourceLocationTests
{
    public static void Run(Action<bool, string> check)
    {
        var root = Path.Combine(Path.GetTempPath(), "ugreen-locate-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        try
        {
            var first = Path.Combine(root, "原下载目录");
            var second = Path.Combine(root, "新下载目录");
            Directory.CreateDirectory(first); Directory.CreateDirectory(second);
            var file = Path.Combine(first, "诊断 日志,一份#测试.tgz.temp");
            File.WriteAllText(file, "fixture");
            var input = new TaskSourceLocation.Input(file, false, first);
            var target = TaskSourceLocation.Probe(input);
            check(target.CanReveal && target.Path == file && target.Label == "定位日志包", "中文、空格及逗号原包路径保持完整，只定位不打开文件");
            check(TaskSourceLocation.Probe(input with { DownloadDirectory = second }).Path == file,
                "修改默认下载目录不改变已完成原包的定位目标");
            check(TaskSourceLocation.Probe(new(first, true)).Available && !TaskSourceLocation.Probe(new(first, true)).CanReveal,
                "目录输入只提供打开源目录，不冒充日志压缩包");
            var pending = TaskSourceLocation.Probe(new("", false, first));
            check(pending.Available && !pending.CanReveal && pending.Path == first && pending.Label == "打开下载目录",
                "未下载完整时只打开本批次目录，不定位临时文件");
            File.Delete(file);
            var removed = TaskSourceLocation.Probe(input);
            check(removed.Available && !removed.CanReveal && removed.Path == first && removed.Label == "打开下载目录",
                "原包删除后只打开原下载目录，不切换新默认位置");
            check(TaskSourceLocation.Probe(input with { DownloadDirectory = "" }).Label == "打开原包所在目录",
                "本地任务原包缺失时明确使用原包所在目录文案");
            Directory.Delete(first);
            check(!TaskSourceLocation.Probe(input).Available, "原目录移除后禁用定位，不回退到其他目录");
            check(!TaskSourceLocation.Probe(new("relative.tgz", false, second)).Available,
                "无效源路径不能借当前下载目录定位其他文件");
            check(!TaskSourceLocation.Probe(new(second, false)).Available,
                "源文件被同名目录替换时拒绝定位");
            check(!TaskSourceLocation.Probe(new("", false)).Available, "没有原包路径时不提供虚假的定位入口");
        }
        finally { Directory.Delete(root, true); }
    }
}
