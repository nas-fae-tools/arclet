using System.Net;
using System.Net.Http.Headers;
using System.Net.Http.Json;
using System.Text.Json;

namespace Ugreen.Desktop;

/// <summary>
/// 工单联网与 Go 分析核心完全独立。调用方在 UI 线程启动，所有状态通知回到同一上下文；
/// 每次会话持有自己的取消源，退出/换账号后旧请求即使迟到也不能发布数据或写回令牌。
/// </summary>
internal sealed class TicketClient : IAsyncDisposable
{
    private readonly HttpClient _http;
    private readonly TicketSessionStore _store;
    private readonly Func<DateTimeOffset> _now;
    private readonly CancellationTokenSource _lifetime = new();
    private CancellationTokenSource _sessionLifetime = new();
    private readonly SemaphoreSlim _authGate = new(1, 1), _refreshGate = new(1, 1);
    private Task? _loop;
    private TicketSession? _session;
    private TicketRealtime? _realtime;
    private TicketSchedule[]? _schedules;
    private TicketUser[]? _users;
    private DateOnly? _usersDate;
    private DateTimeOffset _nextUsers;
    private TicketShiftDefinition[]? _definitions;
    private DateOnly? _definitionDate;
    private DateOnly? _scheduleDate;
    private DateTimeOffset _nextSchedule;
    private bool _disposed;
    private static readonly JsonSerializerOptions Json = new(JsonSerializerDefaults.Web);
    public event Action? Changed;
    public bool SignedIn => _session != null;
    public string Username => _session?.User.Username ?? "";
    public string AccountStatus { get; private set; } = "未登录";
    public string StatisticsError { get; private set; } = "";
    public string ScheduleError { get; private set; } = "";
    public string UsersError { get; private set; } = "";
    public bool Remembered { get; private set; }
    // 初次读取尚未完成时不把空数据当作故障；明确失败仍需展示原因。
    public bool ComparisonLoading => SignedIn && (_users == null || _schedules == null || _definitions == null || _realtime == null)
        && UsersError.Length == 0 && ScheduleError.Length == 0 && StatisticsError.Length == 0;

    public TicketClient(string dataDirectory, HttpMessageHandler? handler = null, Func<DateTimeOffset>? now = null)
    {
        _store = new(dataDirectory);
        _now = now ?? (() => DateTimeOffset.UtcNow);
        _http = new(handler ?? new HttpClientHandler { AllowAutoRedirect = false })
        { BaseAddress = new Uri("https://go.axname.top:3001/"), Timeout = TimeSpan.FromSeconds(15) };
    }
    public async Task StartAsync()
    {
        if (_loop != null || _disposed) return;
        try
        {
            _session = _store.Read();
            Remembered = _session != null;
            if (_session != null) AccountStatus = "已登录 · " + Username;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { AccountStatus = "保存的工单会话无法读取，请重新登录。"; }
        catch (JsonException) { AccountStatus = "保存的工单会话不完整，请重新登录。"; }
        Changed?.Invoke();
        _loop = RunAsync();
        await Task.CompletedTask;
    }
    private async Task RunAsync()
    {
        using var timer = new PeriodicTimer(TimeSpan.FromSeconds(60));
        try
        {
            do { await RefreshAsync(); }
            while (await timer.WaitForNextTickAsync(_lifetime.Token));
        }
        catch (OperationCanceledException) when (_lifetime.IsCancellationRequested) { }
    }

    public async Task LoginAsync(string username, string password, bool remember)
    {
        if (_disposed) return;
        if (string.IsNullOrWhiteSpace(username) || password.Length == 0) throw new IOException("请输入工单账号和密码。");
        await _authGate.WaitAsync(_lifetime.Token);
        try
        {
            ResetSession();
            _store.Clear();
            Changed?.Invoke();
            var scope = _sessionLifetime;
            using var request = new HttpRequestMessage(HttpMethod.Post, "api/auth/login")
            { Content = JsonContent.Create(new { username = username.Trim(), password, rememberMe = remember }) };
            using var response = await _http.SendAsync(request, scope.Token);
            EnsureCurrent(scope);
            if (!response.IsSuccessStatusCode)
                throw new IOException(response.StatusCode is HttpStatusCode.Unauthorized or HttpStatusCode.BadRequest ?
                    "账号或密码不正确，请检查后重试。" : $"工单登录失败（HTTP {(int)response.StatusCode}），请稍后重试。");
            var result = await response.Content.ReadFromJsonAsync<LoginResult>(Json, scope.Token);
            EnsureCurrent(scope);
            if (result is not { Token.Length: > 0, User.Id.Length: > 0, User.Username.Length: > 0 })
                throw new IOException("工单登录响应不完整，请稍后重试。");
            var session = new TicketSession(result.Token, result.User);
            if (remember) _store.Save(session);
            else _store.Clear();
            _session = session; Remembered = remember; AccountStatus = "已登录 · " + Username;
            Changed?.Invoke();
        }
        catch (HttpRequestException) { throw new IOException("无法连接工单系统，请检查网络后重试。"); }
        catch (OperationCanceledException) when (!_sessionLifetime.IsCancellationRequested && !_lifetime.IsCancellationRequested)
        { throw new IOException("工单登录超时，请稍后重试。"); }
        catch (JsonException) { throw new IOException("工单登录响应格式异常，请稍后重试。"); }
        finally { _authGate.Release(); }
        await RefreshAsync();
    }
    private sealed record LoginResult(string? Token, TicketIdentity? User);

    public async Task LogoutAsync()
    {
        // 先取消再等待登录临界区，不能等十五秒登录请求结束后才发出取消。
        _sessionLifetime.Cancel();
        await _authGate.WaitAsync();
        try { ResetSession(); _store.Clear(); Changed?.Invoke(); }
        finally { _authGate.Release(); }
    }
    public void CancelLogin() { if (_session == null) _sessionLifetime.Cancel(); }
    private void ResetSession()
    {
        _sessionLifetime.Cancel();
        _sessionLifetime.Dispose();
        _sessionLifetime = CancellationTokenSource.CreateLinkedTokenSource(_lifetime.Token);
        _session = null; _realtime = null; _schedules = null; _definitions = null; _users = null;
        _usersDate = null; _nextUsers = default; UsersError = "";
        _definitionDate = _scheduleDate = null; _nextSchedule = default;
        Remembered = false; AccountStatus = "未登录"; StatisticsError = ScheduleError = "";
    }
    private void EnsureCurrent(CancellationTokenSource scope)
    {
        if (!ReferenceEquals(scope, _sessionLifetime)) throw new OperationCanceledException();
        scope.Token.ThrowIfCancellationRequested();
    }
    private TicketRealtime? MatchedStatistics => TicketStatus.MatchStatistics(_realtime, _users);

    public TicketComparison Comparison(string mode = "same_shift", string[]? excluded = null, DateTimeOffset? now = null) =>
        TicketStatus.Compare(MatchedStatistics, _users, _schedules, _definitions, _session?.User.Id ?? "", Username, mode, excluded ?? [], now ?? _now());

    public TicketDutyRoster DutyRoster(DateTimeOffset? now = null) =>
        TicketStatus.DutyRoster(MatchedStatistics, _users, _schedules, _definitions, _session?.User.Id ?? "", now ?? _now());

    public TicketDisplay Display(int gap, DateTimeOffset? now = null, bool resumeReminderEnabled = false, string comparisonMode = "same_shift", string[]? excluded = null)
    {
        var time = now ?? _now();
        return new(TicketStatus.Reception(MatchedStatistics, Username, gap, time, resumeReminderEnabled, Comparison(comparisonMode, excluded, time)),
            TicketStatus.Shift(_schedules, _definitions, _session?.User.Id ?? "", time));
    }

    public async Task RefreshAsync()
    {
        if (_disposed || _session == null || !await _refreshGate.WaitAsync(0)) return;
        var scope = _sessionLifetime;
        var session = _session;
        try
        {
            var now = _now();
            // 各来源独立发布成功/失败，人员或排班异常不能抹掉仍有效的在线人数。
            await Task.WhenAll(RefreshStatisticsAsync(session, scope), RefreshScheduleAsync(session, scope, now), RefreshUsersAsync(session, scope, now));
            EnsureCurrent(scope);
            Changed?.Invoke();
        }
        catch (OperationCanceledException) { }
        finally { _refreshGate.Release(); }
    }
    private async Task<T> GetAsync<T>(string path, TicketSession session, CancellationTokenSource scope)
    {
        using var request = new HttpRequestMessage(HttpMethod.Get, path);
        request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", session.Token);
        using var response = await _http.SendAsync(request, scope.Token);
        EnsureCurrent(scope);
        if (response.StatusCode == HttpStatusCode.Unauthorized)
        {
            // 只清理本次令牌，不能让旧账号的迟到 401 退出新账号。
            _session = null; _realtime = null; _schedules = null; _definitions = null; _users = null;
            AccountStatus = "工单登录已失效，请重新登录。"; Remembered = false;
            try { _store.Clear(); } catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { AccountStatus += " 本地会话清除失败，请退出登录后重试。"; }
            scope.Cancel(); Changed?.Invoke();
            throw new OperationCanceledException();
        }
        if (!response.IsSuccessStatusCode) throw new HttpRequestException("工单读取失败", null, response.StatusCode);
        return await response.Content.ReadFromJsonAsync<T>(Json, scope.Token) ?? throw new JsonException();
    }
    private async Task RefreshStatisticsAsync(TicketSession session, CancellationTokenSource scope)
    {
        try
        {
            var data = await GetAsync<TicketRealtime>("api/statistics/engineer-realtime", session, scope);
            EnsureCurrent(scope);
            _realtime = data;
            StatisticsError = TicketStatus.Reception(data, session.User.Username, 2, _now()).Available ? "" : "工单数据暂不可用，请稍后重试。";
        }
        catch (Exception ex) when (ex is HttpRequestException or JsonException or OperationCanceledException)
        {
            if (scope.IsCancellationRequested || !ReferenceEquals(scope, _sessionLifetime)) return;
            _realtime = null; StatisticsError = ReadError(ex, "工单数据");
        }
    }
    private async Task RefreshScheduleAsync(TicketSession session, CancellationTokenSource scope, DateTimeOffset now)
    {
        var today = TicketStatus.Date(now);
        if (now < _nextSchedule && _scheduleDate == today) return;
        // 排班变化很少，同一北京时间日期内复用结果；跨日重新读取当天及前一日排班。
        // 统计仍每分钟刷新，不能因此重复请求月排班。
        _nextSchedule = now.AddDays(1);
        _scheduleDate = today;
        try
        {
            var definitions = _definitions;
            if (_definitionDate != today || definitions == null)
                definitions = await GetAsync<TicketShiftDefinition[]>("api/shifts/definitions", session, scope);
            var dates = new[] { today, today.AddDays(-1) }.Select(x => (x.Year, x.Month)).Distinct();
            var rows = new List<TicketSchedule>();
            foreach (var (year, month) in dates)
                rows.AddRange(await GetAsync<TicketSchedule[]>($"api/shifts/schedules?year={year}&month={month}", session, scope));
            EnsureCurrent(scope);
            if (definitions.Any(x => x == null || string.IsNullOrWhiteSpace(x.Code)) || rows.Any(x => x == null || string.IsNullOrWhiteSpace(x.EngineerId)))
                throw new JsonException();
            _definitions = definitions; _definitionDate = today;
            // 只在会话内保留比较所需的两天排班，不保存团队身份或排班到磁盘。
            _schedules = rows.Where(x => TicketStatus.Date(x.ScheduleDate) == today || TicketStatus.Date(x.ScheduleDate) == today.AddDays(-1)).ToArray();
            ScheduleError = "";
        }
        catch (Exception ex) when (ex is HttpRequestException or JsonException or OperationCanceledException)
        {
            if (scope.IsCancellationRequested || !ReferenceEquals(scope, _sessionLifetime)) return;
            _nextSchedule = now.AddMinutes(30);
            _schedules = null; ScheduleError = ReadError(ex, "班次信息");
        }
    }
    private async Task RefreshUsersAsync(TicketSession session, CancellationTokenSource scope, DateTimeOffset now)
    {
        var today = TicketStatus.Date(now);
        if (_usersDate == today && now < _nextUsers) return;
        _usersDate = today; _nextUsers = now.AddDays(1);
        try
        {
            var users = await GetAsync<TicketUser[]>("api/users", session, scope);
            EnsureCurrent(scope);
            if (users.Any(x => x == null || string.IsNullOrWhiteSpace(x.Id) || string.IsNullOrWhiteSpace(x.Username) || string.IsNullOrWhiteSpace(x.Role))) throw new JsonException();
            _users = users; UsersError = "";
        }
        catch (Exception ex) when (ex is HttpRequestException or JsonException or OperationCanceledException)
        {
            if (scope.IsCancellationRequested || !ReferenceEquals(scope, _sessionLifetime)) return;
            _users = null; _nextUsers = now.AddMinutes(30); UsersError = ReadError(ex, "人员信息");
        }
    }
    private static string ReadError(Exception error, string subject) => error is HttpRequestException { StatusCode: { } status }
        ? $"{subject}暂不可用（HTTP {(int)status}），请稍后重试。" : $"{subject}暂不可用，请检查网络或稍后重试。";

    public async ValueTask DisposeAsync()
    {
        if (_disposed) return;
        _disposed = true; _lifetime.Cancel(); _sessionLifetime.Cancel();
        if (_loop != null) await _loop;
        await _authGate.WaitAsync();
        await _refreshGate.WaitAsync();
        _http.Dispose(); _sessionLifetime.Dispose(); _lifetime.Dispose();
        _authGate.Release(); _refreshGate.Release();
    }
}
