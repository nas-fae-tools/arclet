using Ugreen.Desktop;

internal static class UpdatePromptTests
{
    public static void Run(Action<bool, string> check)
    {
        var state = new UpdatePromptState();
        check(state.Start(true) && !state.Start(true), "自动更新每次进程只检查一次");
        var disabled = new UpdatePromptState();
        check(!disabled.Start(false) && !disabled.Start(true), "关闭启动检查后不因运行期间开关变化自动联网");
        var manifest = new UpdateManifest("1.0.24", "", 100, "", "更新说明");
        state.Offer(manifest, false);
        check(state.Take(false) == null && state.Pending == manifest, "有任务或业务对话框时延后提示");
        check(state.Take(true) == manifest && state.Pending == null, "空闲后展示一次并清除待弹状态");
        state.Offer(manifest, false);
        check(state.Take(true) == null, "稍后或关闭后同版本本次运行不再自动弹窗");
        state.Offer(manifest, true);
        check(state.Take(true) == manifest, "手动检查可以再次打开同版提示");
        state.Offer(manifest with { Version = "1.0.25" }, false); state.Clear();
        check(state.Take(true) == null, "来源变化、退出或安装开始清除待弹提示");
        var restarted = new UpdatePromptState(); restarted.Offer(manifest, false);
        check(restarted.Take(true) == manifest, "下次启动仍可提示未安装的版本");
    }
}
