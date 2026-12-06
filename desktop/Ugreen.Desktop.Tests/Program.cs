using Microsoft.Win32;
using System.Runtime.InteropServices;
using Ugreen.Desktop;

if (args is ["--desktop-layout"])
{
    DesktopLayoutTests.Run((condition, message) => { if (!condition) throw new Exception(message); Console.WriteLine(message); });
    return;
}
if (args is ["--floating-status"])
{
    FloatingBallStatusTests.Run((condition, message) => { if (!condition) throw new Exception(message); Console.WriteLine(message); });
    return;
}
if (args is ["--task-list"])
{
    TaskListTests.Run((condition, message) => { if (!condition) throw new Exception(message); Console.WriteLine(message); });
    TaskPresentationTests.Run((condition, message) => { if (!condition) throw new Exception(message); Console.WriteLine(message); });
    return;
}
if (args is ["--feedback"])
{
    FeedbackTests.Run((condition, message) => { if (!condition) throw new Exception(message); Console.WriteLine(message); });
    return;
}
if (args is ["--desktop-layout-art", var layoutDirectory])
{
    DesktopLayoutTests.SaveArtwork(Path.GetFullPath(layoutDirectory));
    return;
}

if (args is ["--mobile-decode-live", var mobileSerial, var mobileOutput])
{
    await MobileLogTests.LiveAsync(mobileSerial, mobileOutput);
    return;
}
if (args is ["--mobile-recovery-live", var originalMobile, var recoveryCore, var recoveryDirectory, .. var recoveryOptions] &&
    recoveryOptions is [] or ["--anonymous"])
{
    await MobileRecoveryLiveTests.RunAsync(originalMobile, recoveryCore, recoveryDirectory);
    return;
}
if (args is ["--mobile-decode"])
{
    await MobileLogTests.RunAsync();
    return;
}
if (args is ["--cloud-transfer"])
{
    await CloudTransferTests.RunAsync();
    return;
}
if (args is ["--core-task-json"])
{
    CoreTaskJsonTests.Run((condition, message) => {
        if (!condition) throw new Exception(message);
        Console.WriteLine(message);
    });
    return;
}

if (args is ["--cloud-logs"])
{
    await ProAdminTests.RunAsync();
    return;
}

if (args is ["--ticket-notifications", var notificationOutput])
{
    TicketNotificationDesktopTests.Run(Path.GetFullPath(notificationOutput));
    return;
}
if (args is ["--tickets"])
{
    await TicketTests.RunAsync();
    return;
}
if (args is ["--process-job"])
{
    ProcessJobTests.Run((condition, message) => {
        if (!condition) throw new Exception(message);
        Console.WriteLine(message);
    });
    return;
}

if (args is ["--restart-manager"])
{
    RestartManagerTests.Run((condition, message) => {
        if (!condition) throw new Exception(message);
        Console.WriteLine(message);
    });
    return;
}

if (args is [var verificationMode, var verificationInput, var verificationManifest] &&
    verificationMode is "--verify-release-installer" or "--verify-update-source" or "--verify-update-candidate" or "--verify-tool-store")
{
    try
    {
        if (verificationMode == "--verify-release-installer")
            ReleaseVerification.VerifyInstaller(verificationInput, verificationManifest);
        else
            await ReleaseVerification.RunAsync(verificationInput, verificationManifest, verificationMode == "--verify-update-candidate", verificationMode == "--verify-tool-store");
    }
    catch (Exception error)
    {
        Console.Error.WriteLine("发布验收失败：" + error.Message);
        Environment.ExitCode = 1;
    }
    return;
}

if (args is ["--floating-ball-art", var artworkDirectory])
{
    FloatingBallTests.GenerateArtwork(Path.GetFullPath(artworkDirectory));
    return;
}
if (args is ["--report-browser"])
{
    await ReportBrowserTests.RunAsync();
    return;
}

if (args is ["--installer-shortcut-fixture", var fixtureRoot])
{
    // 使用带 UTF-8 manifest 的测试 apphost创建旧快捷方式；PowerShell 的系统 ACP
    // 可能在英文 runner 上损坏中文目标，使迁移测试并未拿到有效的旧安装入口。
    var root = Path.GetFullPath(fixtureRoot);
    var folder = Path.GetFileName(root);
    if (!string.Equals(Path.GetDirectoryName(root), Path.GetTempPath().TrimEnd('\\'), StringComparison.OrdinalIgnoreCase) ||
        !folder.StartsWith("ugreen-installer-", StringComparison.Ordinal) || !Guid.TryParseExact(folder[17..], "N", out _) ||
        !Directory.Exists(root) || (File.GetAttributes(root) & FileAttributes.ReparsePoint) != 0)
        throw new IOException("快捷方式fixture只允许隔离安装测试目录。");
    if (StartupCodePage.GetACP() != 65001) throw new IOException("测试apphost没有启用UTF-8代码页。");
    var target = Path.Combine(root, "旧安装 位置", "ugreen-NAS-Diag-Tools.exe");
    if (!File.Exists(target)) throw new IOException("旧安装fixture不存在。");
    foreach (var relative in new[] { @"programs\UGREEN NAS 诊断助手\UGREEN NAS 诊断助手.lnk", @"desktop\UGREEN NAS 诊断助手.lnk" })
    {
        var path = Path.Combine(root, relative);
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        StartupEntry.CreateLink(path, target);
        object shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell")!)!;
        object shortcut = ((dynamic)shell).CreateShortcut(path);
        try
        {
            if (!string.Equals(((dynamic)shortcut).TargetPath, target, StringComparison.OrdinalIgnoreCase))
                throw new IOException("旧快捷方式目标读回不一致，不能用损坏fixture验收迁移。");
        }
        finally { Marshal.FinalReleaseComObject(shortcut); Marshal.FinalReleaseComObject(shell); }
    }
    Console.WriteLine("有效中文旧快捷方式fixture已创建并读回核对。");
    return;
}

// 自启只写隔离的测试注册表键和临时快捷方式，绝不修改真正的 Run/Startup 入口。
var id = Guid.NewGuid().ToString("N");
var registryPath = @"Software\UGREEN-Diagnostic-Tests\" + id;
var directory = Path.Combine(Path.GetTempPath(), "ugreen-startup-" + id);
Directory.CreateDirectory(directory);
var link = Path.Combine(directory, "startup.lnk");
var executable = Path.Combine(directory, "诊断 助手.exe");
void Check(bool condition, string message) { if (!condition) throw new Exception(message); Console.WriteLine(message); }
FloatingBallTests.Run(Check);
DesktopLayoutTests.Run(Check);
await TicketTests.RunAsync();
await ProAdminTests.RunAsync();
RestartManagerTests.Run(Check);
await CloudTransferTests.RunAsync();
await MobileLogTests.RunAsync();
FeedbackTests.Run((condition, message) => { if (!condition) throw new Exception(message); Console.WriteLine(message); });
ProcessJobTests.Run(Check);
TaskPresentationTests.Run(Check);
TaskListTests.Run(Check);
CoreTaskJsonTests.Run(Check);
// 模拟单调时间与系统时间分别变化；无需等待一分钟，也不改机器时钟。
var clock = new TimingClock();
var timing = new TaskTiming(clock);
timing.Sync(0, 0, false); clock.Ticks += 60000;
Check(timing.ElapsedMilliseconds == 0, "排队期间不累计分析耗时");
timing.Sync(150, 1, true); clock.Ticks += 2000;
Check(timing.ElapsedMilliseconds == 2150 && timing.Text == "已用 2 秒", "处理中从核心快照按单调时间增长");
clock.WallTime = clock.WallTime.AddHours(-8);
Check(timing.ElapsedMilliseconds == 2150, "修改系统时间不影响分析计时");
timing.Sync(2200, 1, false); clock.Ticks += 60000;
Check(timing.ElapsedMilliseconds == 2200, "失败后的重试间隔不计入耗时");
timing.Sync(2200, 2, true); clock.Ticks += 1300; timing.Stop(); clock.Ticks += 5000;
Check(timing.ElapsedMilliseconds == 3500 && timing.Attempt == 2, "自动重试累计处理时间，中断后停止增长");
timing.Sync(3470, 2, false);
Check(timing.ElapsedMilliseconds == 3470 && timing.Hint.Contains("3.470") && timing.Hint.Contains("2"), "终态使用核心精确值校正并显示处理次数");
Check(TaskTiming.Format(26730, false) == "耗时 26.7 秒" && TaskTiming.Format(128000, false) == "耗时 2分08秒" &&
    TaskTiming.Format(3723000, false) == "耗时 1小时02分03秒", "耗时支持秒、分和小时的紧凑显示");
Check(new TaskTiming(clock).ElapsedMilliseconds == 0, "手动重新分析的计时与旧任务隔离");
try
{
    DiagnosticLogExportTests.Run(directory, Check);
    DesktopDiagnosticsTests.Run(directory, Check);
    await ReportOpenerTests.RunAsync(directory, Check);
    Check(ReportFolderProtocol.HasSingleUri([ReportFolderProtocol.Option, "ugreen-nasdiag-report://open-folder/root"]) &&
          ReportFolderProtocol.HasSingleUri([ReportFolderProtocol.Option, "ugreen-nasdiag-report://locate-source/root/source"]), "报告入口接受打开目录和定位日志包");
    Check(!ReportFolderProtocol.HasSingleUri([ReportFolderProtocol.Option, "ugreen-nasdiag-report://other/root"]) &&
          !ReportFolderProtocol.HasSingleUri([ReportFolderProtocol.Option, "ugreen-nasdiag-report://locate-source/root/source", "--silent"]), "报告入口拒绝未知动作及额外参数");
    await ShellAnalysisTests.RunAsync(directory, registryPath, Check);
    ShellMenuTests.Run(directory, executable, Check);
    await BackgroundTests.RunAsync(directory);
    await ThemeTests.RunAsync(directory, Check);
    await UpdateTests.RunAsync(directory, args.FirstOrDefault());
    File.WriteAllText(executable, "fixture");
    Check(StartupCodePage.GetACP() == 65001, "快捷方式验收使用 UTF-8 代码页，不依赖 Windows 系统语言");
    StartupEntry.CreateLink(link, executable);
    Check(File.Exists(link), "Shell 启动快捷方式可创建");
    object shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell")!)!;
    object shortcut = ((dynamic)shell).CreateShortcut(link);
    try
    {
        Check(string.Equals(((dynamic)shortcut).TargetPath, executable, StringComparison.OrdinalIgnoreCase), "快捷方式目标保留中文和空格");
        Check(((dynamic)shortcut).Arguments == "--silent", "快捷方式使用静默参数");
    }
    finally { Marshal.FinalReleaseComObject(shortcut); Marshal.FinalReleaseComObject(shell); }
    StartupEntry.Set(true, executable, registryPath, "test", link);
    using (var key = Registry.CurrentUser.OpenSubKey(registryPath))
        Check((string?)key?.GetValue("test") == $"\"{executable}\" --silent", "Run 命令正确引用路径并静默启动");
    Check(!File.Exists(link), "启用 Run 移除重复快捷方式");
    StartupEntry.Set(false, executable, registryPath, "test", link);
    using (var key = Registry.CurrentUser.OpenSubKey(registryPath))
        Check(key?.GetValue("test") == null && !File.Exists(link), "关闭自启移除两种入口");
    var report = Path.Combine(directory, "report.html");
    File.WriteAllText(report, "first report");
    var original = ReportFile.Read(report);
    Check(ReportFile.Read(report) == original, "未修改报告的信息保持一致");
    var replacement = Path.Combine(directory, "replacement.html");
    File.WriteAllText(replacement, "other report");
    File.SetLastWriteTimeUtc(replacement, File.GetLastWriteTimeUtc(report));
    File.Move(replacement, report, true);
    var changed = ReportFile.Read(report);
    Check(changed.Size == original.Size && changed.WriteTime == original.WriteTime && changed.Identity != original.Identity,
        "同大小同时间的报告替换仍能识别，旧任务不能取得归属");

    var data = Path.Combine(directory, "data"); Directory.CreateDirectory(data);
    var config = Path.Combine(data, "config.json");
    var oldFolder = Path.Combine(directory, "old"); var installed = Path.Combine(directory, "installed");
    Directory.CreateDirectory(oldFolder); Directory.CreateDirectory(installed);
    var oldExecutable = Path.Combine(oldFolder, "ugreen-NAS-Diag-Tools.exe");
    var installedExecutable = Path.Combine(installed, "UGREEN-NasDiag.exe");
    File.WriteAllText(oldExecutable, "old"); File.WriteAllText(installedExecutable, "new");
    File.WriteAllText(Path.Combine(oldFolder, "rules.json"), "old rules");
    var originalConfig = "{\"autostart\":true,\"open_mode\":\"none\",\"custom\":42}";
    File.WriteAllText(config, originalConfig);
    StartupEntry.Set(true, oldExecutable, registryPath, "test", link);
    StartupEntry.CreateLink(link, oldExecutable);
    InstallerStartup.Migrate(installedExecutable, data, registryPath, "test", link);
    using (var key = Registry.CurrentUser.OpenSubKey(registryPath))
        Check((string?)key?.GetValue("test") == $"\"{installedExecutable}\" --silent" && !File.Exists(link), "安装迁移旧 Run，移除重复快捷方式");
    Check(File.ReadAllText(config) == originalConfig, "迁移不改写有效配置和不自动打开选项");
    Check(File.ReadAllText(Path.Combine(installed, "rules.json")) == "old rules", "保留旧 EXE 旁的外部规则");
    File.WriteAllText(Path.Combine(installed, "rules.json"), "installed rules");
    InstallerStartup.Migrate(installedExecutable, data, registryPath, "test", link);
    Check(File.ReadAllText(Path.Combine(installed, "rules.json")) == "installed rules", "升级不覆盖已安装的外部规则");
    var programs = Path.Combine(directory, "programs"); var desktop = Path.Combine(directory, "desktop");
    var oldGroup = Path.Combine(programs, "UGREEN NAS 诊断助手");
    var oldMenu = Path.Combine(oldGroup, "UGREEN NAS 诊断助手.lnk");
    var oldDesktop = Path.Combine(desktop, "UGREEN NAS 诊断助手.lnk");
    var ownedOldExecutable = Path.Combine(installed, "ugreen-NAS-Diag-Tools.exe");
    foreach (var suffix in new[] { ".exe", ".dll", ".deps.json", ".runtimeconfig.json", ".pdb" })
        File.WriteAllText(Path.Combine(installed, "ugreen-NAS-Diag-Tools" + suffix), "old component");
    StartupEntry.CreateLink(oldMenu, ownedOldExecutable);
    StartupEntry.CreateLink(oldDesktop, ownedOldExecutable);
    File.WriteAllText(Path.Combine(oldGroup, "用户说明.txt"), "keep");
    InstallerStartup.MigrateProductNames(installedExecutable, programs, desktop);
    var newMenu = Path.Combine(programs, "NAS诊断助手", "NAS诊断助手.lnk");
    var newDesktop = Path.Combine(desktop, "NAS诊断助手.lnk");
    Check(File.Exists(newMenu) && File.Exists(newDesktop) && !File.Exists(oldMenu) && !File.Exists(oldDesktop), "改名升级迁移本安装的开始菜单和桌面快捷方式");
    Check(!File.Exists(ownedOldExecutable) && File.Exists(installedExecutable) && File.Exists(oldExecutable), "只清理本安装旧前端，保留新前端及其它位置的便携版");
    Check(File.Exists(Path.Combine(oldGroup, "用户说明.txt")) && File.ReadAllText(Path.Combine(installed, "rules.json")) == "installed rules", "改名清理保留规则及旧快捷方式目录中的用户文件");
    foreach (var path in new[] { newMenu, newDesktop })
    {
        object shortcutShell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell")!)!;
        object renamed = ((dynamic)shortcutShell).CreateShortcut(path);
        try { Check(string.Equals(((dynamic)renamed).TargetPath, installedExecutable, StringComparison.OrdinalIgnoreCase), "改名后的快捷方式指向 UGREEN-NasDiag.exe"); }
        finally { Marshal.FinalReleaseComObject(renamed); Marshal.FinalReleaseComObject(shortcutShell); }
    }
    StartupEntry.CreateLink(oldDesktop, oldExecutable);
    InstallerStartup.MigrateProductNames(installedExecutable, programs, desktop);
    Check(File.Exists(oldDesktop), "改名升级保留指向其它安装的同名快捷方式");
    File.Delete(Path.Combine(installed, "rules.json"));
    var previousNasDiag = Path.Combine(oldFolder, "NasDiag.exe"); File.WriteAllText(previousNasDiag, "previous");
    StartupEntry.Set(true, previousNasDiag, registryPath, "test", link);
    InstallerStartup.Migrate(installedExecutable, data, registryPath, "test", link);
    Check(File.ReadAllText(Path.Combine(installed, "rules.json")) == "old rules", "后续 NasDiag 版本升级仍能迁移旧入口旁的规则");
    InstallerStartup.Remove(installedExecutable, registryPath, "test", link);
    using (var key = Registry.CurrentUser.OpenSubKey(registryPath))
        Check(key?.GetValue("test") == null && File.Exists(config), "卸载只移除本安装入口并保留配置");
    StartupEntry.Set(true, oldExecutable, registryPath, "test", link);
    StartupEntry.CreateLink(link, oldExecutable);
    InstallerStartup.Remove(installedExecutable, registryPath, "test", link);
    using (var key = Registry.CurrentUser.OpenSubKey(registryPath))
        Check(key?.GetValue("test") != null && File.Exists(link), "卸载保留已经转向其它版本的入口");
    File.WriteAllText(config, "{\"autostart\":false}");
    InstallerStartup.Migrate(installedExecutable, data, registryPath, "test", link);
    using (var key = Registry.CurrentUser.OpenSubKey(registryPath))
        Check(key?.GetValue("test") == null && !File.Exists(link), "有效关闭偏好保留并清除陈旧入口");
    File.Delete(config); StartupEntry.CreateLink(link, oldExecutable);
    InstallerStartup.Migrate(installedExecutable, data, registryPath, "test", link);
    Check(File.ReadAllText(config).Contains("\"autostart\":true"), "无配置但旧快捷方式已启用时保留启用偏好");
    File.WriteAllText(config, "broken json");
    try { InstallerStartup.Migrate(installedExecutable, data, registryPath, "test", link); throw new Exception("损坏配置被忽略"); }
    catch (IOException ex) when (ex.InnerException is System.Text.Json.JsonException) { Check(File.ReadAllText(config) == "broken json", "损坏配置提示失败并保留原文件"); }
}

finally
{
    Registry.CurrentUser.DeleteSubKeyTree(registryPath, false);
    // 仅清理本测试新建且已确认位于 TEMP 的目录。
    if (!string.Equals(Path.GetDirectoryName(Path.GetFullPath(directory)), Path.GetTempPath().TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))
        throw new IOException("测试目录不在 TEMP 内，已停止清理。");
    Directory.Delete(directory, true);
}

sealed class TimingClock : TimeProvider
{
    public long Ticks;
    public DateTimeOffset WallTime = DateTimeOffset.Now;
    public override long TimestampFrequency => 1000;
    public override long GetTimestamp() => Ticks;
    public override DateTimeOffset GetUtcNow() => WallTime;
}

static class StartupCodePage
{
    [DllImport("kernel32.dll")] internal static extern uint GetACP();
}
