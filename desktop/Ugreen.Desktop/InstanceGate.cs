using System.Net;
using System.Net.Sockets;
using System.Text;

namespace Ugreen.Desktop;

/// <summary>与旧版共用单实例端口及协议；第二次启动只显示原窗口，退出才释放监听。</summary>
internal sealed class InstanceGate : IDisposable
{
    private TcpListener? _listener;
    public event Action? Show;
    public async Task<bool> ClaimAsync()
    {
        var listener = new TcpListener(IPAddress.Loopback, 53217);
        try { listener.Start(); }
        catch (SocketException)
        {
            listener.Stop();
            using var client = new TcpClient();
            await client.ConnectAsync(IPAddress.Loopback, 53217).WaitAsync(TimeSpan.FromSeconds(2));
            using var stream = client.GetStream();
            await stream.WriteAsync(Encoding.UTF8.GetBytes("HELLO\n"));
            using var reader = new StreamReader(stream, Encoding.UTF8);
            if (await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(2)) != "UGREEN-NAS-DIAG/1")
                throw new IOException("旧版监控器或其他程序占用了端口 53217，请先退出旧版。");
            using var show = new TcpClient();
            await show.ConnectAsync(IPAddress.Loopback, 53217);
            await show.GetStream().WriteAsync(Encoding.UTF8.GetBytes("SHOW\n"));
            return false;
        }
        _listener = listener; _ = ListenAsync(listener); return true;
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
    public void Dispose() => _listener?.Stop();
}
