using System.Collections.Concurrent;
using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Ugreen.Desktop;

/// <summary>
/// 隐藏核心通过重定向管道传递 UTF-8 JSON 行。读取不阻塞 UI，请求 ID 对应等待者，
/// 事件由窗口调度到 UI 线程。核心归属 Job Object，正常退出先取消并等待，异常退出由作业清理。
/// </summary>
internal sealed class CoreClient : IAsyncDisposable
{
    private Process? _process;
    private ProcessJob? _job;
    private readonly SemaphoreSlim _write = new(1, 1);
    private readonly ConcurrentDictionary<string, TaskCompletionSource<JsonElement>> _pending = new();
    private long _sequence;
    private bool _stopping;
    public event Action<string, JsonElement>? Event;
    public event Action<string>? Disconnected;
    public static string Executable => Path.Combine(AppContext.BaseDirectory, "ugreen-diag-core.exe");
    internal int ProcessId => _process is { HasExited: false } process ? process.Id : throw new IOException("分析服务已停止，无法交接更新。");

    public async Task<JsonElement> StartAsync(string? dataDirectory)
    {
        var start = new ProcessStartInfo(Executable)
        {
            UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
            StandardInputEncoding = new UTF8Encoding(false), StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8, WorkingDirectory = AppContext.BaseDirectory
        };
        start.ArgumentList.Add("--core-service");
        if (dataDirectory != null) { start.ArgumentList.Add("--data-dir"); start.ArgumentList.Add(dataDirectory); }
        _process = Process.Start(start) ?? throw new IOException("无法启动分析服务，请检查核心文件是否完整。");
        try { _job = new ProcessJob(_process); }
        catch { _process.Kill(true); _process.Dispose(); _process = null; throw; }
        _ = ReadAsync(_process);
        _ = ReadErrorsAsync(_process);
        return await RequestAsync("initialize");
    }
    private async Task ReadErrorsAsync(Process process)
    {
        try
        {
            while (await process.StandardError.ReadLineAsync() is { } line)
                Event?.Invoke("log", JsonSerializer.SerializeToElement(new { text = line, task_id = "" }));
        }
        catch (Exception ex) when (ex is IOException or InvalidOperationException)
        { if (!_stopping) Event?.Invoke("log", JsonSerializer.SerializeToElement(new { text = $"读取核心错误日志失败：{ex.Message}", task_id = "" })); }
    }
    private async Task ReadAsync(Process process)
    {
        string reason = "分析服务已停止，请恢复服务后重试未完成任务。";
        try
        {
            while (await process.StandardOutput.ReadLineAsync() is { } line)
            {
                using var document = JsonDocument.Parse(line);
                var root = document.RootElement;
                if (root.TryGetProperty("id", out var id) && _pending.TryRemove(id.GetString()!, out var waiter))
                {
                    if (root.TryGetProperty("error", out var error)) waiter.TrySetException(new IOException(error.GetString()));
                    else waiter.TrySetResult(root.TryGetProperty("data", out var data) ? data.Clone() : JsonSerializer.SerializeToElement<object?>(null));
                }
                else if (root.TryGetProperty("event", out var kind))
                    Event?.Invoke(kind.GetString()!, root.GetProperty("data").Clone());
            }
        }
        catch (Exception ex) when (ex is IOException or JsonException or InvalidOperationException)
        { reason = $"分析服务通信中断：{ex.Message}。请恢复服务。"; }
        finally
        {
            foreach (var pair in _pending) if (_pending.TryRemove(pair.Key, out var waiter)) waiter.TrySetException(new IOException(reason));
            if (!_stopping) Disconnected?.Invoke(reason);
        }
    }
    public async Task<JsonElement> RequestAsync(string method, object? arguments = null)
    {
        if (_process == null || _process.HasExited) throw new IOException("分析服务不可用，请先恢复服务。");
        var id = Interlocked.Increment(ref _sequence).ToString();
        var request = arguments == null ? new JsonObject() : JsonSerializer.SerializeToNode(arguments)!.AsObject();
        request["id"] = id; request["method"] = method;
        var waiter = new TaskCompletionSource<JsonElement>(TaskCreationOptions.RunContinuationsAsynchronously);
        _pending[id] = waiter;
        try
        {
            await _write.WaitAsync();
            try { await _process.StandardInput.WriteLineAsync(request.ToJsonString()); await _process.StandardInput.FlushAsync(); }
            finally { _write.Release(); }
            // 序列号可能位于大包末尾；只读预览提供显式取消，不沿用普通请求的 30 秒期限。
            if (method == "client_delete") return await waiter.Task;
            return await waiter.Task.WaitAsync(method == "archive_preview" ? TimeSpan.FromMinutes(30) : TimeSpan.FromSeconds(30));
        }
        finally { _pending.TryRemove(id, out _); }
    }
    public async ValueTask DisposeAsync()
    {
        _stopping = true;
        if (_process is { HasExited: false } process)
        {
            try { await RequestAsync("shutdown").WaitAsync(TimeSpan.FromSeconds(8)); }
            catch (Exception ex) when (ex is IOException or TimeoutException or InvalidOperationException) { }
            if (!process.HasExited) { process.StandardInput.Close(); await Task.WhenAny(process.WaitForExitAsync(), Task.Delay(2000)); }
            if (!process.HasExited) process.Kill(true);
            await process.WaitForExitAsync();
        }
        _job?.Dispose(); _process?.Dispose(); _process = null;
    }
}
