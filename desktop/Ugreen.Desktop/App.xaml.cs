using Microsoft.UI.Xaml;

namespace Ugreen.Desktop;

/// <summary>
/// 正式模式启动 Go 核心及系统集成，CLI 沿用原入口；预览编译模式或显式 preview 参数
/// 只提供示例窗口，不读取正式配置、不注册自启或快捷键、不执行分析和文件删除。
/// </summary>
public partial class App : Application
{
    private MainWindow? _window;
    private Mutex? _installerMutex;
    internal static InstanceGate? Instance { get; private set; }
    public static bool IsPreview
    {
        get
        {
#if UI_PREVIEW
            return true;
#else
            return Environment.GetCommandLineArgs().Any(a => a.StartsWith("--preview-", StringComparison.Ordinal));
#endif
        }
    }

    public App()
    {
        var installerArguments = Environment.GetCommandLineArgs().Skip(1).ToArray();
        if (installerArguments.FirstOrDefault() is "--installer-migrate" or "--installer-remove-startup")
        { Environment.Exit(InstallerStartup.Run(installerArguments)); return; }
        if (!IsPreview && (Mutex.TryOpenExisting("UGREEN-NAS-Diag-Tools-Updating", out var updating)))
        { updating.Dispose(); WindowsError.Show("正在安装更新，请等待完成后再打开 NAS诊断助手。"); Environment.Exit(1); return; }
        // GUI、托盘驻留和 CLI 的整个前端生命周期都阻止覆盖安装，安装内部入口除外。
        _installerMutex = new Mutex(false, "UGREEN-NAS-Diag-Tools");
        InitializeComponent();
        UnhandledException += (_, e) =>
        {
            // 启动或绘制失败时保留中文上下文，不把异常吞掉后继续展示损坏的窗口。
            try { File.AppendAllText(Path.Combine(AppContext.BaseDirectory, IsPreview ? "preview-error.log" : "app-error.log"),
                $"{DateTime.Now:O} 界面异常，请重新启动程序：{e.Message}\n{e.Exception}\n"); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException) { }
        };
    }

    protected override async void OnLaunched(LaunchActivatedEventArgs args)
    {
        var arguments = Environment.GetCommandLineArgs().Skip(1).ToArray();
        var uiArguments = new List<string>();
        for (var i = 0; i < arguments.Length; i++)
        {
            if (arguments[i] is "--data-dir" or "--after-update" && i + 1 < arguments.Length) { i++; continue; }
            uiArguments.Add(arguments[i]);
        }
        if (!IsPreview && uiArguments.Any(a => a is not ("--silent" or "-silent" or "-s")))
        { Environment.Exit(await CliRunner.RunAsync(arguments)); return; }
        if (!IsPreview)
        {
            try
            {
                Instance = new InstanceGate();
                if (!await Instance.ClaimAsync()) { Exit(); return; }
            }
            catch (Exception ex) { WindowsError.Show(ex.Message); Exit(); return; }
        }
        WindowAppearance.InitializeResources();
        _window = new MainWindow();
        if (Instance != null) Instance.Show += () => _window.DispatcherQueue.TryEnqueue(_window.ShowRuntimeWindow);
        if (IsPreview || !arguments.Any(a => a is "--silent" or "-silent" or "-s")) _window.Activate();
    }
}

// 单实例冲突发生在窗口创建之前，只在启动失败时使用系统消息框。
internal static class WindowsError
{
    public static void Show(string message) => MessageBoxW(0, message, "NAS诊断助手", 0x10);
    [System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
    private static extern int MessageBoxW(nint owner, string text, string title, uint type);
}
