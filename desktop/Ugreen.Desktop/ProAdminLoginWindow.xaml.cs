using Microsoft.UI.Xaml;
using Microsoft.Web.WebView2.Core;
using System.Text.Json;

namespace Ugreen.Desktop;

/// <summary>
/// 使用独立 InPrivate profile 承载平台原生认证，不采集密码或钉钉凭据。
/// 分别在各自同源页面读取完成登录后的会话。窗口关闭立即取消验证，禁止迟到结果重新登录。
/// </summary>
internal sealed partial class ProAdminLoginWindow : Window
{
    private readonly Func<string, CancellationToken, Task> _acceptLogin;
    private readonly string _dataDirectory;
    private readonly bool _mobileDecode;
    private readonly CancellationTokenSource _lifetime = new();
    private bool _checking, _closed;
    internal Window Initiator { get; }
    internal Task Pending { get; private set; } = Task.CompletedTask;
    public ProAdminLoginWindow(Window owner, ElementTheme theme, string dataDirectory, Func<string, CancellationToken, Task> acceptLogin, bool mobileDecode = false)
    {
        Initiator = owner; _acceptLogin = acceptLogin; _dataDirectory = dataDirectory; _mobileDecode = mobileDecode;
        InitializeComponent();
        if (_mobileDecode)
        {
            LoginTitle.Title = "登录日志解密";
            LoginStatus.Text = "请在下方使用解密账号登录。";
        }
        Title = LoginTitle.Title + " · NAS诊断助手";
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
            var environment = await CoreWebView2Environment.CreateWithOptionsAsync(null,
                Path.Combine(_dataDirectory, _mobileDecode ? "decode-webview" : "proadmin-webview"), null);
            if (_closed) return;
            var options = environment.CreateCoreWebView2ControllerOptions();
            options.ProfileName = _mobileDecode ? "MobileDecode" : "ProAdmin";
            options.IsInPrivateModeEnabled = true;
            await Browser.EnsureCoreWebView2Async(environment, options);
            if (_closed) return;
            var web = Browser.CoreWebView2;
            web.Settings.IsPasswordAutosaveEnabled = false;
            web.Settings.IsGeneralAutofillEnabled = false;
            web.Settings.AreDevToolsEnabled = false;
            web.PermissionRequested += (_, args) => args.State = CoreWebView2PermissionState.Deny;
            web.DownloadStarting += (_, args) =>
            {
                args.Cancel = true;
                LoginStatus.Text = _mobileDecode ? "登录后由桌面工具获取解密结果。" : "请登录后回到云端日志窗口选择下载。";
            };
            web.NewWindowRequested += (_, args) =>
            {
                args.Handled = true;
                if (!_mobileDecode && Uri.TryCreate(args.Uri, UriKind.Absolute, out var uri) && uri.Scheme == "https") web.Navigate(uri.AbsoluteUri);
            };
            web.NavigationStarting += (_, args) =>
            {
                // 登录可以经过钉钉等 HTTPS 认证页面；不从这些来源读取会话，也不启动任意本地协议。
                if (!Uri.TryCreate(args.Uri, UriKind.Absolute, out var uri) ||
                    (_mobileDecode ? !IsDecodePage(uri) : uri.Scheme != "https")) args.Cancel = true;
            };
            web.NavigationCompleted += async (_, args) =>
            {
                if (_closed) return;
                if (!args.IsSuccess && _mobileDecode && args.WebErrorStatus != CoreWebView2WebErrorStatus.OperationCanceled)
                    LoginStatus.Text = "无法打开解密登录页，请检查内网连接后重新打开。";
                if (!_checking && args.IsSuccess) { Pending = TryCompleteAsync(); await Pending; }
            };
            web.SourceChanged += async (_, _) => { if (!_closed && !_checking) { Pending = TryCompleteAsync(); await Pending; } };
            web.Navigate(_mobileDecode ? MobileLogDecoder.Page.AbsoluteUri + "#/login" : ProAdminClient.Origin.AbsoluteUri);
        }
        catch (Exception)
        {
            if (_closed) return;
            LoginStatus.Text = _mobileDecode ? "无法加载解密登录页，请检查 WebView2 Runtime 后重新打开。"
                : "无法打开平台登录页面，请检查网络和 WebView2 Runtime，安装后重新打开登录窗口。";
            RuntimeLink.Visibility = Visibility.Visible;
        }
    }

    private async Task TryCompleteAsync()
    {
        if (_checking || _closed || Browser.CoreWebView2 is not { } web ||
            !Uri.TryCreate(web.Source, UriKind.Absolute, out var source)) return;
        if (_mobileDecode ? !IsDecodePage(source) || source.Fragment != "#/main" :
            source.GetLeftPart(UriPartial.Authority) != ProAdminClient.Origin.GetLeftPart(UriPartial.Authority)) return;
        _checking = true;
        try
        {
            var token = _mobileDecode ? await ReadDecodeSessionAsync() : await ReadPlatformSessionAsync();
            if (!string.IsNullOrWhiteSpace(token) && !_closed) await AcceptSessionAsync(token);
        }
        catch (Exception) { if (!_closed) LoginStatus.Text = "登录会话无法读取，请重新打开窗口完成登录。"; }
        finally { _checking = false; }
    }

    private async Task AcceptSessionAsync(string token)
    {
        try
        {
            await _acceptLogin(token, _lifetime.Token);
            if (!_closed) Close();
        }
        catch (OperationCanceledException) { }
        catch (IOException ex) { if (!_closed) LoginStatus.Text = ex.Message; }
        catch (Exception) { if (!_closed) LoginStatus.Text = "无法继续登录，请重新打开窗口后重试。"; }
    }

    private static bool IsDecodePage(Uri source) => source.UserInfo.Length == 0 &&
        source.GetLeftPart(UriPartial.Path) == MobileLogDecoder.Page.AbsoluteUri;

    private async Task<string?> ReadPlatformSessionAsync()
    {
        var cookies = await Browser.CoreWebView2.CookieManager.GetCookiesAsync(ProAdminClient.Origin.AbsoluteUri);
        return cookies.FirstOrDefault(cookie => cookie.Name == "Admin-Token")?.Value is { Length: > 0 } token
            ? Uri.UnescapeDataString(token) : null;
    }

    private async Task<string?> ReadDecodeSessionAsync()
    {
        // 再在脚本端核对地址，避免调用与导航之间的时序差异导致读取错误的页面。
        var page = JsonSerializer.Serialize(MobileLogDecoder.Page.AbsoluteUri);
        var result = await Browser.CoreWebView2.ExecuteScriptAsync($$"""
            (() => {
                if (location.origin + location.pathname !== {{page}} || location.hash !== '#/main') return null;
                const token = JSON.parse(localStorage.getItem('userInfo') || 'null')?.userToken;
                return typeof token === 'string' ? token : null;
            })()
            """);
        var token = JsonSerializer.Deserialize<string?>(result)?.Trim();
        return token is { Length: > 0 and <= 8192 } && !token.Any(char.IsControl) ? token : null;
    }
}
