using Ugreen.Desktop;

internal static class FloatingBallStatusInteractionTests
{
    public static void Run(Action<bool, string> check)
    {
        const FloatingBallStatusSource none = FloatingBallStatusSource.None, business = FloatingBallStatusSource.Business, ticket = FloatingBallStatusSource.Ticket;
        var interaction = new FloatingBallStatusInteraction();
        interaction.Update(none, true, true, false, 0);
        check(interaction.Source == business && !interaction.Pending, "后台运行、排队或下载任务无需鼠标移动即可自动汇报");
        interaction.Update(none, true, false, true, 1);
        check(interaction.Source == none, "切回前台只取消自动展开，保留真实有任务资格");

        interaction.Update(ticket, true, false, false, 10);
        interaction.Update(ticket, true, false, false, 200);
        check(interaction.Source == none && interaction.Pending && interaction.RemainingDelay(200) == 110, "前台有任务时仍可悬停工单，内容刷新不重置300ms等待");
        interaction.Update(ticket, true, false, false, 310);
        interaction.Update(ticket, true, false, false, 310);
        check(interaction.Source == ticket && !interaction.Pending, "工单首次展开后实时状态回调重入不会重新延迟或取消展开");
        interaction.Update(ticket, true, true, true, 320);
        check(interaction.Source == ticket, "悬停工单时切到后台仍保留相同内容");
        interaction.Update(business, true, true, true, 330);
        check(interaction.Source == business && !interaction.Pending, "气泡可见时移入机器人直接切换业务内容，不重播入场等待");
        interaction.Update(ticket, true, true, true, 340);
        interaction.Update(none, true, true, true, 350);
        check(interaction.Source == business, "后台离开工单区域立即恢复当前任务汇报");
        interaction.Update(ticket, false, true, true, 360);
        check(interaction.Source == ticket, "任务结束时仍在工单区域，保留值班详情");
        interaction.Update(none, false, true, true, 370);
        check(interaction.Source == none, "后台任务全部结束且鼠标离开后收起气泡");

        interaction.Reset();
        interaction.Update(business, false, false, false, 400);
        interaction.Update(none, false, false, false, 500);
        interaction.Update(ticket, false, false, false, 600);
        interaction.Update(ticket, false, false, false, 700);
        check(interaction.Source == none && interaction.Pending && interaction.RemainingDelay(700) == 200, "短暂悬停取消后进入另一区域，不能借用之前的等待时间");
        interaction.Update(ticket, false, false, false, 900);
        check(interaction.Source == ticket, "折叠标记与名单共用工单入口，隐藏后的首次进入等待300ms");
        interaction.Update(none, false, false, true, 910);
        interaction.Update(business, false, false, true, 920);
        check(interaction.Source == business && !interaction.Pending, "淡出途中重新进入可直接恢复，沿用现有透明度");
        interaction.Reset();
        interaction.Update(ticket, true, true, false, 1000);
        check(interaction.Source == business && interaction.Pending, "隐藏后进入工单区域时，后台任务可先继续汇报");
        interaction.Update(ticket, true, true, false, 1300);
        check(interaction.Source == ticket, "后台即使有任务也能切换为工单详情");
        interaction.Reset();
        check(interaction.Source == none && !interaction.Pending, "隐藏、拖放及菜单中断清除悬停等待，不残留旧计时");
        interaction.Update(none, true, true, false, 1400);
        check(interaction.Source == business, "交互结束按当前任务恢复自动汇报");
    }
}
