using Microsoft.UI.Xaml;
using Microsoft.Web.WebView2.Core;

namespace Ugreen.Desktop;

/// <summary>
/// 使用独立 InPrivate profile 承载平台原生认证，不采集密码或钉钉凭据。
/// 只在平台同源导航完成后读令牌 Cookie；窗口关闭立即取消验证，禁止迟到结果重新登录。
/// </summary>
internal sealed partial class ProAdminLoginWindow : Window
{
    private readonly Func<string, CancellationToken, Task> _acceptLogin;
    private readonly string _dataDirectory;
    private readonly CancellationTokenSource _lifetime = new();
    private bool _checking, _closed;
    internal Window Initiator { get; }
    internal Task Pending { get; private set; } = Task.CompletedTask;
    public ProAdminLoginWindow(Window owner, ElementTheme theme, string dataDirectory, Func<string, CancellationToken, Task> acceptLogin)
    {
        Initiator = owner; _acceptLogin = acceptLogin; _dataDirectory = dataDirectory;
        InitializeComponent();
        Title = "登录管理平台 · NAS诊断助手";
        ExtendsContentIntoTitleBar = true; SetTitleBar(LoginTitle);
        WindowLayout.Initialize(this, 900, 680, LoginTitle, owner, WindowSizeRange.Login);
        WindowLayout.ScaleContent(this, BodyZoom, 900, 680);
        LoginRoot.RequestedTheme = theme;
        LoginRoot.Loaded += async (_, _) => await InitializeAsync();
        Closed += (_, _) => { _closed = true; _lifetime.Cancel(); Browser.Close(); };
    }

    private async Task InitializeAsync()
    {
        try
        {
            var environment = await CoreWebView2Environment.CreateWithOptionsAsync(null, Path.Combine(_dataDirectory, "proadmin-webview"), null);
            if (_closed) return;
            var options = environment.CreateCoreWebView2ControllerOptions();
            options.ProfileName = "ProAdmin";
            options.IsInPrivateModeEnabled = true;
            await Browser.EnsureCoreWebView2Async(environment, options);
            if (_closed) return;
            var web = Browser.CoreWebView2;
            web.Settings.IsPasswordAutosaveEnabled = false;
            web.Settings.IsGeneralAutofillEnabled = false;
            web.Settings.AreDevToolsEnabled = false;
            web.PermissionRequested += (_, args) => args.State = CoreWebView2PermissionState.Deny;
            web.DownloadStarting += (_, args) => { args.Cancel = true; LoginStatus.Text = "请登录后回到云端日志窗口选择下载。"; };
            web.NewWindowRequested += (_, args) =>
            {
                args.Handled = true;
                if (Uri.TryCreate(args.Uri, UriKind.Absolute, out var uri) && uri.Scheme == "https") web.Navigate(uri.AbsoluteUri);
            };
            web.NavigationStarting += (_, args) =>
            {
                // 登录可以经过钉钉等 HTTPS 认证页面；不从这些来源读取会话，也不启动任意本地协议。
                if (!Uri.TryCreate(args.Uri, UriKind.Absolute, out var uri) || uri.Scheme != "https") args.Cancel = true;
            };
            web.NavigationCompleted += async (_, args) =>
            {
                if (!_closed && !_checking && args.IsSuccess) { Pending = TryCompleteAsync(); await Pending; }
            };
            web.SourceChanged += async (_, _) => { if (!_closed && !_checking) { Pending = TryCompleteAsync(); await Pending; } };
            web.Navigate(ProAdminClient.Origin.AbsoluteUri);
        }
        catch (Exception)
        {
            if (_closed) return;
            LoginStatus.Text = "无法打开平台登录页面，请检查网络和 WebView2 Runtime，安装后重新打开登录窗口。";
            RuntimeLink.Visibility = Visibility.Visible;
        }
    }

    private async Task TryCompleteAsync()
    {
        if (_checking || _closed || !Uri.TryCreate(Browser.CoreWebView2.Source, UriKind.Absolute, out var source) ||
            source.GetLeftPart(UriPartial.Authority) != ProAdminClient.Origin.GetLeftPart(UriPartial.Authority)) return;
        _checking = true;
        try
        {
            var cookies = await Browser.CoreWebView2.CookieManager.GetCookiesAsync(ProAdminClient.Origin.AbsoluteUri);
            var token = cookies.FirstOrDefault(c => c.Name == "Admin-Token")?.Value;
            if (string.IsNullOrWhiteSpace(token) || _closed) return;
            await _acceptLogin(Uri.UnescapeDataString(token), _lifetime.Token);
            if (!_closed) Close();
        }
        catch (OperationCanceledException) { }
        catch (IOException ex) { if (!_closed) LoginStatus.Text = ex.Message; }
        catch (Exception) { if (!_closed) LoginStatus.Text = "登录信息无法读取，请重新完成平台登录。"; }
        finally { _checking = false; }
    }
}
