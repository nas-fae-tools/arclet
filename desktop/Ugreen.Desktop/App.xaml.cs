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
    private string? _installerTestRoot;
    internal static string RuntimeMutexName { get; private set; } = "UGREEN-NAS-Diag-Tools";
    private readonly Queue<(string Path, bool Archive)> _pendingShellInputs = new();
    internal static InstanceGate? Instance { get; private set; }
    internal static DesktopDiagnostics? Diagnostics { get; private set; }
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
        if (installerArguments.FirstOrDefault() == ReportFolderProtocol.Option && !ReportFolderProtocol.HasSingleUri(installerArguments))
        { WindowsError.Show(ReportFolderProtocol.Error); Environment.Exit(2); return; }
        if (!IsPreview && installerArguments.FirstOrDefault() is "--installer-migrate" or "--installer-remove-startup" or
            "--installer-add-context-menu" or "--installer-remove-context-menu" or
            "--installer-add-report-protocol" or "--installer-remove-report-protocol")
        { Environment.Exit(InstallerStartup.Run(installerArguments)); return; }
        if (!IsPreview && installerArguments.Contains("--installer-test-root"))
        {
            try
            {
                var index = Array.IndexOf(installerArguments, "--installer-test-root");
                if (index + 1 >= installerArguments.Length) throw new IOException("缺少安装验证目录。");
                _installerTestRoot = InstallerStartup.ValidateTestRoot(installerArguments[index + 1]);
                if (!string.Equals(Path.GetFullPath(MainWindow.Argument("data-dir") ?? ""),
                    Path.Combine(_installerTestRoot, "data"), StringComparison.OrdinalIgnoreCase))
                    throw new IOException("安装窗口验证必须使用测试目录内的独立数据目录。");
                RuntimeMutexName += "-Test-" + Path.GetFileName(_installerTestRoot)[17..];
            }
            catch (Exception ex) { WindowsError.Show(ex.Message); Environment.Exit(2); return; }
        }
        if (!IsPreview && (Mutex.TryOpenExisting(RuntimeMutexName + "-Updating", out var updating)))
        { updating.Dispose(); WindowsError.Show("正在安装更新，请等待完成后再打开 NAS诊断助手。"); Environment.Exit(1); return; }
        // GUI、托盘驻留和 CLI 的整个前端生命周期都阻止覆盖安装，安装内部入口除外。
        _installerMutex = new Mutex(false, RuntimeMutexName);
        if (!IsPreview && installerArguments.FirstOrDefault() != ReportFolderProtocol.Option)
            Diagnostics = new DesktopDiagnostics(MainWindow.Argument("data-dir") ??
                Path.Combine(Environment.GetEnvironmentVariable("APPDATA") ?? Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "ugreen-tgz-monitor"));
        InitializeComponent();
        UnhandledException += (_, e) =>
        {
            // 启动或绘制失败时保留中文上下文，不把异常吞掉后继续展示损坏的窗口。
            if (Diagnostics != null) { Diagnostics.Write("WinUI 未处理异常", e.Exception); return; }
            try { File.AppendAllText(Path.Combine(AppContext.BaseDirectory, IsPreview ? "preview-error.log" : "app-error.log"),
                $"{DateTime.Now:O} 界面异常，请重新启动程序：{e.Message}\n{e.Exception}\n"); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException) { }
        };
    }

    protected override async void OnLaunched(LaunchActivatedEventArgs args)
    {
        var arguments = Environment.GetCommandLineArgs().Skip(1).ToArray();
        if (!IsPreview && arguments.FirstOrDefault() == ReportFolderProtocol.Option)
        { Environment.Exit(await CliRunner.RunAsync(arguments, WindowsError.Show)); return; }
        if (_installerTestRoot != null)
        {
            var index = Array.IndexOf(arguments, "--installer-test-root");
            arguments = arguments[..index].Concat(arguments[(index + 2)..]).ToArray();
        }
        string? shellPath = null;
        var shellArchive = false;
        if (!IsPreview)
        {
            try { shellPath = ShellAnalysisInput.Parse(arguments, ShellAnalysisInput.ArchiveOption); shellArchive = shellPath != null; shellPath ??= ShellAnalysisInput.Parse(arguments); }
            catch (Exception ex) { WindowsError.Show(ex.Message); Environment.ExitCode = 2; Exit(); return; }
        }
        var uiArguments = new List<string>();
        for (var i = 0; i < arguments.Length; i++)
        {
            if (arguments[i] is "--data-dir" or "--after-update" && i + 1 < arguments.Length) { i++; continue; }
            uiArguments.Add(arguments[i]);
        }
        if (!IsPreview && shellPath == null && uiArguments.Any(a => a is not ("--silent" or "-silent" or "-s")))
        { Environment.Exit(await CliRunner.RunAsync(arguments)); return; }
        if (!IsPreview)
        {
            try
            {
                // 真实安装验收隔离单实例端口、管道和安装互斥，不唤起或关闭用户正在使用的程序。
                Instance = _installerTestRoot == null ? new InstanceGate() : new InstanceGate(0, RuntimeMutexName + "-Analyze");
                var dispatcher = Microsoft.UI.Dispatching.DispatcherQueue.GetForCurrentThread();
                // 在监听建立前绑定接收者，窗口创建期间的请求仍留在 UI 线程内存中。
                Instance.Analyze += path => dispatcher.TryEnqueue(() => ReceiveShellInput(path, false));
                Instance.Archive += path => dispatcher.TryEnqueue(() => ReceiveShellInput(path, true));
                Instance.Log += message => dispatcher.TryEnqueue(() => _window?.ReportShellFailure(message));
                if (!await Instance.ClaimAsync(shellPath, shellArchive)) { await Instance.DisposeAsync(); Exit(); return; }
            }
            catch (Exception ex) { if (Instance != null) await Instance.DisposeAsync(); WindowsError.Show(shellPath == null ? ex.Message : $"无法启动或转交右键任务：{ex.Message}"); if (shellPath != null) Environment.ExitCode = 1; Exit(); return; }
        }
        WindowAppearance.InitializeResources();
        _window = new MainWindow();
        if (Instance != null) Instance.Show += () => _window.DispatcherQueue.TryEnqueue(_window.ShowRuntimeWindow);
        if (shellPath != null) ReceiveShellInput(shellPath, shellArchive);
        while (_pendingShellInputs.TryDequeue(out var pending)) ReceiveShellInput(pending.Path, pending.Archive);
        if (IsPreview || shellArchive || shellPath == null && !arguments.Any(a => a is "--silent" or "-silent" or "-s")) _window.Activate();
    }

    private void ReceiveShellInput(string path, bool archive)
    {
        if (_window == null) _pendingShellInputs.Enqueue((path, archive));
        else if (archive) _window.QueueShellArchive(path);
        else _window.QueueShellAnalysis(path);
    }
}

// 单实例冲突发生在窗口创建之前，只在启动失败时使用系统消息框。
internal static class WindowsError
{
    public static void Show(string message) => MessageBoxW(0, message, "NAS诊断助手", 0x10);
    [System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
    private static extern int MessageBoxW(nint owner, string text, string title, uint type);
}
