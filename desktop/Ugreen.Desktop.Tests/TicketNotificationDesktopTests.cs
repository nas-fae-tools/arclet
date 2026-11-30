using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text.Json;
using Interop.UIAutomationClient;
using Ugreen.Desktop;

internal static class TicketNotificationDesktopTests
{
    // 仅显式指定 --ticket-notifications 时提交真实系统通知；不登录、不接触正式程序或用户配置。
    internal static void Run(string output)
    {
        Directory.CreateDirectory(output);
        var window = CreateWindowExW(0, "STATIC", "UGREEN 工单通知隔离验收", 0, 0, 0, 100, 100, 0, 0, 0, 0);
        if (window == 0) throw new IOException("无法创建通知验收窗口。");
        try
        {
            using var integration = new WindowsIntegration(window);
            var logs = new List<string>();
            integration.Log += text => { logs.Add(text); Console.WriteLine(text); };
            var results = new List<object>();
            foreach (var (name, text) in new[] { ("alone", "当前仅你在线"),
                ("gap", "今日接待 8 个，比其他在线最低多 3 个"),
                ("resume", "今日接待 5 个，其他在线最低 5 个，可上线接待。"),
                ("clock-out", "今日班次已结束，记得下班打卡。辛苦了。") })
            {
                var foreground = GetForegroundWindow();
                var start = logs.Count;
                integration.NotifyInfo("工单状态提醒", text);
                // SHOW 回调可能早于通知展开，须另查 UIA 正文，不能把排队中的前一条截图误归给本条。
                var until = DateTimeOffset.UtcNow.AddSeconds(25);
                var bodyVisible = false;
                while (DateTimeOffset.UtcNow < until && !(bodyVisible = BodyVisible(text))) Pump();
                var shown = logs.Skip(start).Any(x => x == "Windows 已显示气泡通知");
                var submitted = logs.Skip(start).Any(x => x == "已请求系统提示：工单状态提醒");
                var keptForeground = foreground == GetForegroundWindow();
                if (!submitted || integration.AlertActive || !keptForeground || IsWindowVisible(window))
                    throw new IOException("普通工单通知提交失败或改变了窗口/异常状态。");
                // 留出通知展开动画时间，只截图右下角，避免收集整个桌面。
                var settle = DateTimeOffset.UtcNow.AddMilliseconds(1200);
                while (DateTimeOffset.UtcNow < settle) Pump();
                var width = Math.Min(620, GetSystemMetrics(0));
                var height = Math.Min(350, GetSystemMetrics(1));
                using (var image = new Bitmap(width, height))
                {
                    using var graphics = Graphics.FromImage(image);
                    graphics.CopyFromScreen(GetSystemMetrics(0) - width, GetSystemMetrics(1) - height, 0, 0, image.Size);
                    image.Save(Path.Combine(output, name + ".png"), ImageFormat.Png);
                }
                results.Add(new { name, submitted, displayCallback = shown, bodyVisible, keptForeground, alertActive = integration.AlertActive });
                Console.WriteLine($"{name}：系统接收={submitted}，显示回调={shown}，正文可见={bodyVisible}，前台保持={keptForeground}");
                var gap = DateTimeOffset.UtcNow.AddSeconds(15);
                while (DateTimeOffset.UtcNow < gap) Pump();
            }
            File.WriteAllText(Path.Combine(output, "results.json"), JsonSerializer.Serialize(results, new JsonSerializerOptions { WriteIndented = true }));
        }
        finally { DestroyWindow(window); }
    }
    private static bool BodyVisible(string text)
    {
        IUIAutomation automation = new CUIAutomation8();
        var root = automation.GetRootElement();
        var condition = automation.CreatePropertyCondition(UIA_PropertyIds.UIA_NamePropertyId, text);
        IUIAutomationElement? element = null;
        try
        {
            element = root.FindFirst(TreeScope.TreeScope_Descendants, condition);
            return element != null && element.CurrentIsOffscreen == 0;
        }
        catch (COMException) { return false; }
        finally
        {
            if (element != null) Marshal.FinalReleaseComObject(element);
            Marshal.FinalReleaseComObject(condition); Marshal.FinalReleaseComObject(root); Marshal.FinalReleaseComObject(automation);
        }
    }
    private static void Pump()
    {
        while (PeekMessageW(out var message, 0, 0, 0, 1)) { TranslateMessage(ref message); DispatchMessageW(ref message); }
        Thread.Sleep(20);
    }
    [StructLayout(LayoutKind.Sequential)]
    private struct Message { public nint Window; public uint Id; public nuint WParam; public nint LParam; public uint Time; public int X, Y; public uint Private; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern nint CreateWindowExW(uint extendedStyle, string className, string title, uint style, int x, int y, int width, int height, nint parent, nint menu, nint instance, nint parameter);
    [DllImport("user32.dll")] private static extern bool DestroyWindow(nint window);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(nint window);
    [DllImport("user32.dll")] private static extern nint GetForegroundWindow();
    [DllImport("user32.dll")] private static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] private static extern bool PeekMessageW(out Message message, nint window, uint first, uint last, uint remove);
    [DllImport("user32.dll")] private static extern bool TranslateMessage(ref Message message);
    [DllImport("user32.dll")] private static extern nint DispatchMessageW(ref Message message);
}
