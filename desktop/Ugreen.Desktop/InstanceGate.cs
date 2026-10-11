using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;
using System.IO.Pipes;
using System.Security.Principal;

namespace Ugreen.Desktop;

/// <summary>
/// 保留旧版 TCP 的 HELLO/SHOW 协议。分析与归档只经当前用户、当前会话的命名管道转交，
/// 不赋予未鉴权端口文件操作能力。接收确认仅表示主实例已暂存请求，不表示分析已成功。
/// 完全退出时异步等待两路监听结束，避免尚未释放的管道句柄阻止下一次启动。
/// </summary>
internal sealed class InstanceGate : IDisposable, IAsyncDisposable
{
    private TcpListener? _listener;
    private NamedPipeServerStream? _pipe;
    private Task _listenerTask = Task.CompletedTask, _pipeTask = Task.CompletedTask;
    private int _disposeStarted;
    private readonly CancellationTokenSource _stop = new();
    private readonly int _port;
    private readonly string _pipeName;
    public event Action? Show;
    public event Func<string, bool>? Analyze;
    public event Func<string, bool>? Archive;
    public event Action<string>? Log;

    // 测试使用独立端口和管道，避免唤起或占用正在运行的正式实例。
    internal InstanceGate(int port = 53217, string? pipeName = null)
    {
        _port = port;
        using var process = System.Diagnostics.Process.GetCurrentProcess();
        using var identity = WindowsIdentity.GetCurrent();
        _pipeName = pipeName ?? $"UGREEN-NAS-DIAG-Analyze-{identity.User!.Value}-{process.SessionId}";
    }

    public async Task<bool> ClaimAsync(string? analysisPath = null, bool archive = false)
    {
        var listener = new TcpListener(IPAddress.Loopback, _port);
        try { listener.Start(); }
        catch (SocketException)
        {
            listener.Stop();
            if (analysisPath != null)
            {
                try
                {
                    // 右键操作只走已限定当前用户/会话的管道；不让无权限意义的 TCP
                    // 探测成为并发转交的第二道队列。主实例确认仍必须收到 OK。
                    await ForwardAnalysisAsync(analysisPath, archive);
                    return false;
                }
                catch (IOException)
                {
                    // 不支持管道的旧版本仍按原 HELLO 协议诊断，再保留原转交错误。
                    await ProbeExistingAsync();
                    throw;
                }
            }
            await ProbeExistingAsync();
            using var show = new TcpClient();
            await show.ConnectAsync(IPAddress.Loopback, _port);
            await show.GetStream().WriteAsync(Encoding.UTF8.GetBytes("SHOW\n"));
            return false;
        }
        try { _pipe = CreatePipe(); }
        catch { listener.Stop(); throw; }
        _listener = listener;
        _listenerTask = ListenAsync(listener, _stop.Token);
        _pipeTask = ListenAnalysisAsync(_pipe, _stop.Token);
        return true;
    }

    private async Task ProbeExistingAsync()
    {
        using var client = new TcpClient();
        await client.ConnectAsync(IPAddress.Loopback, _port).WaitAsync(TimeSpan.FromSeconds(2));
        using var stream = client.GetStream();
        await stream.WriteAsync(Encoding.UTF8.GetBytes("HELLO\n"));
        using var reader = new StreamReader(stream, Encoding.UTF8);
        if (await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(2)) != "UGREEN-NAS-DIAG/1")
            throw new IOException("旧版监控器或其他程序占用了端口 53217，请先退出旧版。");
    }

    private NamedPipeServerStream CreatePipe() => new(_pipeName,
        PipeDirection.InOut, 1, PipeTransmissionMode.Byte,
        PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly | PipeOptions.FirstPipeInstance);

    private async Task ForwardAnalysisAsync(string path, bool archive)
    {
        try
        {
            using var pipe = new NamedPipeClientStream(".", _pipeName, PipeDirection.InOut,
                PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);
            await pipe.ConnectAsync(5000);
            await pipe.WriteAsync(Encoding.UTF8.GetBytes((archive ? JsonSerializer.Serialize(new { action = "archive", path }) : JsonSerializer.Serialize(path)) + "\n"));
            using var reader = new StreamReader(pipe, Encoding.UTF8);
            var reply = await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(5));
            if (reply != "OK") throw new IOException(reply ?? "主实例未确认接收任务。");
        }
        catch (Exception ex) when (ex is IOException or TimeoutException or UnauthorizedAccessException)
        {
            throw new IOException("无法转交右键任务：正在运行的程序尚未就绪、权限不同，或旧版本不支持此入口。请从托盘退出后重试。", ex);
        }
    }

    private async Task ListenAnalysisAsync(NamedPipeServerStream pipe, CancellationToken cancellation)
    {
        try
        {
            while (!cancellation.IsCancellationRequested)
            {
                await pipe.WaitForConnectionAsync(cancellation);
                try
                {
                    using var requestStop = CancellationTokenSource.CreateLinkedTokenSource(cancellation);
                    requestStop.CancelAfter(TimeSpan.FromSeconds(5));
                    using var reader = new StreamReader(pipe, Encoding.UTF8, false, 1024, true);
                    var line = await reader.ReadLineAsync(requestStop.Token);
                    using var document = JsonDocument.Parse(line ?? "null");
                    var root = document.RootElement;
                    var action = root.ValueKind == JsonValueKind.String ? "analyze" : root.GetProperty("action").GetString();
                    var path = root.ValueKind == JsonValueKind.String ? root.GetString() : root.GetProperty("path").GetString();
                    var accepted = !string.IsNullOrWhiteSpace(path) && Path.IsPathFullyQualified(path) &&
                        (action == "archive" ? Archive?.Invoke(path) == true : action == "analyze" && Analyze?.Invoke(path) == true);
                    await pipe.WriteAsync(Encoding.UTF8.GetBytes(accepted ? "OK\n" : "无法接收右键任务，请重新启动程序后重试。\n"), cancellation);
                }
                catch (Exception ex) when (ex is IOException or TimeoutException or JsonException or ArgumentException or InvalidOperationException or KeyNotFoundException)
                { Log?.Invoke($"右键请求无效或连接已断开，请重新选择输入：{ex.Message}"); }
                catch (OperationCanceledException) when (!cancellation.IsCancellationRequested)
                { Log?.Invoke("右键请求读取超时，请重新选择输入后重试。"); }
                // 同一受保护管道断开后继续接收；退出期间不再创建可能逃逸清理的新句柄。
                pipe.Disconnect();
            }
        }
        catch (Exception ex) when (cancellation.IsCancellationRequested && ex is OperationCanceledException or ObjectDisposedException or IOException) { }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        { Log?.Invoke($"右键请求接收已停止，请重新启动程序后重试：{ex.Message}"); }
        finally { pipe.Dispose(); }
    }
    private async Task ListenAsync(TcpListener listener, CancellationToken cancellation)
    {
        var requests = new List<Task>();
        try
        {
            while (!cancellation.IsCancellationRequested)
            {
                // 完成任务也先观察结果，不能因移出列表吞掉 SHOW 回调等异常。
                foreach (var completed in requests.Where(task => task.IsCompleted).ToArray())
                {
                    await completed;
                    requests.Remove(completed);
                }
                var client = await listener.AcceptTcpClientAsync(cancellation);
                if (requests.Count >= 32) { client.Dispose(); continue; } // 限制未完成连接，不无限占用资源。
                // 每个探测独立读取，未完成的 HELLO 不能阻塞后面的正常实例请求。
                // 任务仍由监听生命周期持有，退出时取消并等待，不留下后台连接。
                requests.Add(HandlePeerAsync(client, cancellation));
            }
        }
        catch (Exception ex) when (ex is SocketException or ObjectDisposedException) { }
        catch (InvalidOperationException) when (cancellation.IsCancellationRequested) { } // Stop 与下一次 accept 的退出竞态。
        catch (OperationCanceledException) when (cancellation.IsCancellationRequested) { }
        finally { await Task.WhenAll(requests); }
    }

    private async Task HandlePeerAsync(TcpClient client, CancellationToken cancellation)
    {
        using (client)
        {
            try
            {
                using var requestStop = CancellationTokenSource.CreateLinkedTokenSource(cancellation);
                requestStop.CancelAfter(TimeSpan.FromSeconds(2));
                using var stream = client.GetStream(); using var reader = new StreamReader(stream, Encoding.UTF8);
                var command = await reader.ReadLineAsync(requestStop.Token);
                if (command == "HELLO") await stream.WriteAsync(Encoding.UTF8.GetBytes("UGREEN-NAS-DIAG/1\n"), requestStop.Token);
                else if (command == "SHOW") Show?.Invoke();
            }
            catch (Exception ex) when (ex is IOException or TimeoutException or SocketException or ObjectDisposedException) { }
            catch (OperationCanceledException) { }
        }
    }
    public void Dispose()
    {
        if (Interlocked.Exchange(ref _disposeStarted, 1) != 0) return;
        _stop.Cancel(); _listener?.Stop(); _pipe?.Dispose();
    }
    public async ValueTask DisposeAsync()
    {
        Dispose();
        // UI 调用方异步等待，不能同步阻塞捕获窗口上下文的监听续体。
        await Task.WhenAll(_listenerTask, _pipeTask);
        _stop.Dispose();
    }
}
