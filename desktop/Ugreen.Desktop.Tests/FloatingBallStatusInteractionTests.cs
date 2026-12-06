using Ugreen.Desktop;

internal static class FloatingBallStatusInteractionTests
{
    public static void Run(Action<bool, string> check)
    {
        var interaction = new FloatingBallStatusInteraction();
        interaction.Update(false, false, 0);
        check(!interaction.Showing && !interaction.Pending, "球外及标记、名单不触发悬停等待");
        interaction.Update(true, false, 10);
        interaction.Update(true, false, 200);
        check(!interaction.Showing && interaction.Pending && interaction.RemainingDelay(200) == 110, "内容刷新不重置300ms等待");
        interaction.Update(true, false, 309);
        check(!interaction.Showing && interaction.Pending, "未满300ms保持隐藏");
        interaction.Update(true, false, 310);
        interaction.Update(true, false, 310);
        check(interaction.Showing && !interaction.Pending, "首次展开时实时刷新重入不会重新等待");
        interaction.Update(true, true, 320);
        check(interaction.Showing && !interaction.Pending, "悬停中任务结束或切换前后台可立即更新内容");
        interaction.Update(false, true, 330);
        check(!interaction.Showing && !interaction.Pending, "离开球体后收起，后台有任务也不常驻");
        interaction.Update(true, true, 340);
        check(interaction.Showing && !interaction.Pending, "淡出途中重新进入可沿用现有透明度恢复");

        interaction.Reset();
        interaction.Update(true, false, 400);
        interaction.Update(false, false, 500);
        interaction.Update(true, false, 600);
        check(!interaction.Showing && interaction.Pending && interaction.RemainingDelay(700) == 200, "短暂悬停取消后重新进入从头等待");
        interaction.Reset();
        interaction.Update(false, false, 900);
        check(!interaction.Showing && !interaction.Pending, "拖放、菜单和隐藏清除等待，结束时鼠标在球外仍保持隐藏");
    }
}
