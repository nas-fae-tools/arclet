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
/// </summary>
internal sealed class InstanceGate : IDisposable
{
    private TcpListener? _listener;
    private NamedPipeServerStream? _pipe;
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
            using var client = new TcpClient();
            await client.ConnectAsync(IPAddress.Loopback, _port).WaitAsync(TimeSpan.FromSeconds(2));
            using var stream = client.GetStream();
            await stream.WriteAsync(Encoding.UTF8.GetBytes("HELLO\n"));
            using var reader = new StreamReader(stream, Encoding.UTF8);
            if (await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(2)) != "UGREEN-NAS-DIAG/1")
                throw new IOException("旧版监控器或其他程序占用了端口 53217，请先退出旧版。");
            if (analysisPath != null)
            {
                await ForwardAnalysisAsync(analysisPath, archive);
                return false;
            }
            using var show = new TcpClient();
            await show.ConnectAsync(IPAddress.Loopback, _port);
            await show.GetStream().WriteAsync(Encoding.UTF8.GetBytes("SHOW\n"));
            return false;
        }
        try { _pipe = CreatePipe(PipeOptions.FirstPipeInstance); }
        catch { listener.Stop(); throw; }
        _listener = listener; _ = ListenAsync(listener); _ = ListenAnalysisAsync(_stop.Token); return true;
    }

    private NamedPipeServerStream CreatePipe(PipeOptions options = PipeOptions.None) => new(_pipeName,
        PipeDirection.InOut, 1, PipeTransmissionMode.Byte, PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly | options);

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

    private async Task ListenAnalysisAsync(CancellationToken cancellation)
    {
        try
        {
            while (!cancellation.IsCancellationRequested)
            {
                using var pipe = _pipe!;
                await pipe.WaitForConnectionAsync(cancellation);
                try
                {
                    using var reader = new StreamReader(pipe, Encoding.UTF8, false, 1024, true);
                    var line = await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(5), cancellation);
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
                pipe.Dispose();
                if (!cancellation.IsCancellationRequested) _pipe = CreatePipe();
            }
        }
        catch (Exception ex) when (cancellation.IsCancellationRequested && ex is OperationCanceledException or ObjectDisposedException or IOException) { }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        { Log?.Invoke($"右键请求接收已停止，请重新启动程序后重试：{ex.Message}"); }
    }
    private async Task ListenAsync(TcpListener listener)
    {
        try
        {
            while (true)
            {
                using var client = await listener.AcceptTcpClientAsync();
                try
                {
                    using var stream = client.GetStream(); using var reader = new StreamReader(stream, Encoding.UTF8);
                    var command = await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(2));
                    if (command == "HELLO") await stream.WriteAsync(Encoding.UTF8.GetBytes("UGREEN-NAS-DIAG/1\n"));
                    else if (command == "SHOW") Show?.Invoke();
                }
                catch (Exception ex) when (ex is IOException or TimeoutException) { }
            }
        }
        catch (Exception ex) when (ex is SocketException or ObjectDisposedException) { }
    }
    public void Dispose()
    {
        _stop.Cancel(); _listener?.Stop(); _pipe?.Dispose();
    }
}
