using System.IO.Pipes;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;
using Microsoft.Win32;
using Ugreen.Desktop;

/// <summary>只使用独立 HKCU 测试键、随机端口和随机管道，正式菜单与运行实例均不受影响。</summary>
internal static class ShellAnalysisTests
{
    internal static async Task RunAsync(string directory, string registryPath, Action<bool, string> check)
    {
        var input = Path.Combine(directory, "中文 空格 & 日志.tgz");
        check(ShellAnalysisInput.Parse(["-d", input]) == null, "原 CLI 路径参数不会进入右键分支");
        check(ShellAnalysisInput.Parse(["--shell-analyze", input]) == input, "单选右键参数保留中文、空格和特殊字符");
        check(ShellAnalysisInput.Parse(["--data-dir", directory, "--shell-analyze", input]) == input, "右键入口支持隔离数据目录");
        check(ShellAnalysisInput.Parse(["--shell-analyze", "relative.tgz"]) == Path.GetFullPath("relative.tgz"), "右键路径在转交前按调用目录绝对化");
        foreach (var arguments in new[] {
            new[] { "--shell-analyze" }, new[] { "--shell-analyze", "" },
            new[] { "--shell-analyze", input, input }, new[] { "--shell-analyze=" + input },
            new[] { "-d", input, "--shell-analyze", input }
        })
        {
            try { ShellAnalysisInput.Parse(arguments); throw new Exception("无效右键参数被接受。"); }
            catch (IOException ex) { check(ex.Message.Contains("单选"), "缺失、多选及混合 CLI 参数给出中文错误"); }
        }

        check(ShellAnalysisInput.Parse(["--shell-archive", input], ShellAnalysisInput.ArchiveOption) == input, "归档参数保留独立单选路径");
        try { ShellAnalysisInput.Parse(["--shell-archive", input, "--shell-analyze", input], ShellAnalysisInput.ArchiveOption); throw new Exception("混合操作未拒绝"); }
        catch (IOException) { check(true, "归档与分析混合参数被拒绝"); }
        var classes = registryPath + @"\Classes";
        var executable = Path.Combine(directory, "安装 目录", "UGREEN-NasDiag.exe");
        ExplorerContextMenu.Set(true, executable, classes);
        foreach (var entry in ExplorerContextMenu.Entries)
        {
            var path = $@"{classes}\{entry.Class}\shell\{ExplorerContextMenu.Verb}";
            using var key = Registry.CurrentUser.OpenSubKey(path);
            using var command = Registry.CurrentUser.OpenSubKey(path + @"\command");
            check(key?.GetValue("") as string == ExplorerContextMenu.Text && key.GetValue("MultiSelectModel") as string == "Single" &&
                command?.GetValue("") as string == $"\"{executable}\" --shell-analyze \"%1\"", "菜单单选、中文名称及直接 EXE 调用正确注册");
            using var archiveKey = Registry.CurrentUser.OpenSubKey($@"{classes}\{entry.Class}\shell\{ExplorerContextMenu.ArchiveVerb}");
            using var archiveCommand = Registry.CurrentUser.OpenSubKey($@"{classes}\{entry.Class}\shell\{ExplorerContextMenu.ArchiveVerb}\command");
            check(archiveKey?.GetValue("") as string == ExplorerContextMenu.ArchiveText && archiveKey.GetValue("MultiSelectModel") as string == "Single" &&
                archiveCommand?.GetValue("") as string == ExplorerContextMenu.Command(executable, true), "归档菜单注册独立命令并保持单选");
            check(key!.GetValue("AppliesTo") as string == entry.Filter, "文件系统菜单按日志包文件名过滤，普通目录使用独立入口");
        }
        using (var background = Registry.CurrentUser.OpenSubKey(classes + @"\Directory\Background"))
            check(background == null, "不注册文件夹空白处菜单");
        var relocated = Path.Combine(directory, "新安装 目录", "UGREEN-NasDiag.exe");
        ExplorerContextMenu.Set(true, relocated, classes);
        ExplorerContextMenu.Set(false, executable, classes);
        using (var command = Registry.CurrentUser.OpenSubKey(classes + @"\Directory\shell\NasDiag.Analyze\command"))
            check(command?.GetValue("") as string == ExplorerContextMenu.Command(relocated), "旧目录卸载保留已改指向新目录的菜单");
        ExplorerContextMenu.Set(false, relocated, classes);
        foreach (var entry in ExplorerContextMenu.Entries)
        {
            using var key = Registry.CurrentUser.OpenSubKey($@"{classes}\{entry.Class}\shell\{ExplorerContextMenu.Verb}");
            check(key == null, "取消勾选或卸载只移除本安装菜单");
            using var archiveKey = Registry.CurrentUser.OpenSubKey($@"{classes}\{entry.Class}\shell\{ExplorerContextMenu.ArchiveVerb}");
            check(archiveKey == null, "卸载同时移除本安装归档菜单");
        }

        await VerifyRepeatedShutdownAsync(input, check);

        var socket = new TcpListener(IPAddress.Loopback, 0);
        socket.Start(); var port = ((IPEndPoint)socket.LocalEndpoint).Port; socket.Stop();
        var pipeName = "UGREEN-Analyze-Test-" + Guid.NewGuid().ToString("N");
        await using var primary = new InstanceGate(port, pipeName);
        var received = new List<string>();
        var shown = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        primary.Show += () => shown.TrySetResult();
        primary.Analyze += path => { lock (received) received.Add(path); return true; };
        check(await primary.ClaimAsync(), "独立单实例监听创建成功");
        using (var stalled = new TcpClient())
        {
            await stalled.ConnectAsync(IPAddress.Loopback, port);
            await stalled.GetStream().WriteAsync(Encoding.UTF8.GetBytes("HE"));
            // 等待前一个连接进入读取，保留坏请求2秒的原期限，正常请求必须独立完成。
            await Task.Delay(100);
            using var healthy = new TcpClient();
            await healthy.ConnectAsync(IPAddress.Loopback, port);
            await healthy.GetStream().WriteAsync(Encoding.UTF8.GetBytes("HELLO\n"));
            using var reader = new StreamReader(healthy.GetStream());
            check(await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(1.5)) == "UGREEN-NAS-DIAG/1",
                "未完成的TCP探测不会阻塞正常HELLO，且未放宽原超时");
        }
        await Task.WhenAll(Enumerable.Range(0, 6).Select(async i => {
            using var secondary = new InstanceGate(port, pipeName);
            check(!await secondary.ClaimAsync(input + i), "并发右键请求转交后次实例退出");
        }));
        lock (received) check(received.Count == 6 && received.Distinct().Count() == 6, "并发单选请求逐个确认且不丢失路径");
        check(!shown.Task.IsCompleted, "分析转交不发送 SHOW、不唤起主窗口");
        var archived = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
        primary.Archive += path => { archived.TrySetResult(path); return true; };
        using (var secondary = new InstanceGate(port, pipeName))
            check(!await secondary.ClaimAsync(input, true), "归档请求使用独立动作转交主实例");
        check(await archived.Task.WaitAsync(TimeSpan.FromSeconds(3)) == input, "归档转交保留路径且不会进入分析接收者");
        using (var second = new InstanceGate(port, pipeName))
            check(!await second.ClaimAsync(), "原普通启动仍转交到现有实例");
        await shown.Task.WaitAsync(TimeSpan.FromSeconds(3));
        check(true, "原 HELLO/SHOW 显示协议保持兼容");
        using (var malformed = new NamedPipeClientStream(".", pipeName, PipeDirection.InOut, PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly))
        {
            await malformed.ConnectAsync(3000);
            await malformed.WriteAsync(Encoding.UTF8.GetBytes("not-json\n"));
        }
        using (var second = new InstanceGate(port, pipeName))
            check(!await second.ClaimAsync(input), "畸形通信不会阻止下一次正常转交");
        var timedOut = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        primary.Log += message => { if (message.Contains("读取超时")) timedOut.TrySetResult(); };
        using (var incomplete = new NamedPipeClientStream(".", pipeName, PipeDirection.InOut, PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly))
        {
            await incomplete.ConnectAsync(3000);
            await incomplete.WriteAsync(Encoding.UTF8.GetBytes("\"未完成的请求"));
            await timedOut.Task.WaitAsync(TimeSpan.FromSeconds(8));
        }
        using (var second = new InstanceGate(port, pipeName))
            check(!await second.ClaimAsync(input), "未完成请求超时后仍能接收下一次正常转交");
        using (var relative = new NamedPipeClientStream(".", pipeName, PipeDirection.InOut, PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly))
        {
            await relative.ConnectAsync(3000);
            await relative.WriteAsync(Encoding.UTF8.GetBytes(JsonSerializer.Serialize("relative.tgz") + "\n"));
            using var reader = new StreamReader(relative);
            check(await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(3)) != "OK", "接收端拒绝未经绝对化的路径");
        }
        await primary.DisposeAsync();
        await using var replacement = new InstanceGate(port, pipeName);
        check(await replacement.ClaimAsync(), "退出后释放端口和命名管道供下次启动");
        using var rejected = new InstanceGate(port, pipeName);
        try { await rejected.ClaimAsync(input); throw new Exception("主实例未暂存请求却返回成功。"); }
        catch (IOException) { check(true, "主实例无法暂存请求时拒绝确认，不冒充已入队"); }
        var legacy = new TcpListener(IPAddress.Loopback, 0);
        legacy.Start(); var legacyPort = ((IPEndPoint)legacy.LocalEndpoint).Port;
        var greeting = Task.Run(async () => {
            using var peer = await legacy.AcceptTcpClientAsync();
            using var reader = new StreamReader(peer.GetStream());
            check(await reader.ReadLineAsync() == "HELLO", "旧实例冲突只探测 HELLO，不发送 SHOW");
            await peer.GetStream().WriteAsync(Encoding.UTF8.GetBytes("UGREEN-NAS-DIAG/1\n"));
        });
        try
        {
            using var old = new InstanceGate(legacyPort, "UGREEN-Analyze-Missing-" + Guid.NewGuid().ToString("N"));
            try { await old.ClaimAsync(input); throw new Exception("旧实例无分析接收者却返回成功。"); }
            catch (IOException ex) { check(ex.Message.Contains("旧版本不支持"), "旧实例不支持分析时给出中文启动错误"); }
            await greeting;
        }
        finally { legacy.Stop(); }
    }

    // 复用同一独立端口和管道，覆盖回复刚送达、监听仍在收尾时立即退出并重启的竞态。
    private static async Task VerifyRepeatedShutdownAsync(string input, Action<bool, string> check)
    {
        var socket = new TcpListener(IPAddress.Loopback, 0);
        socket.Start(); var port = ((IPEndPoint)socket.LocalEndpoint).Port; socket.Stop();
        var pipeName = "UGREEN-Shutdown-Test-" + Guid.NewGuid().ToString("N");
        for (var i = 0; i < 100; i++)
        {
            await using var primary = new InstanceGate(port, pipeName);
            primary.Analyze += _ => true;
            primary.Archive += _ => true;
            if (!await primary.ClaimAsync()) throw new Exception("上次退出后未释放单实例端口。");
            using var pending = new NamedPipeClientStream(".", pipeName, PipeDirection.InOut,
                PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);
            using var tcpPending = new TcpClient();
            if (i % 3 == 0)
            {
                using var secondary = new InstanceGate(port, pipeName);
                if (await secondary.ClaimAsync(input, i % 2 == 0)) throw new Exception("右键请求未转交主实例。");
            }
            else if (i % 3 == 2)
            {
                await pending.ConnectAsync(3000);
                await pending.WriteAsync(Encoding.UTF8.GetBytes("\"未完成的请求"));
                await tcpPending.ConnectAsync(IPAddress.Loopback, port);
                await tcpPending.GetStream().WriteAsync(Encoding.UTF8.GetBytes("HE"));
            }
            await primary.DisposeAsync();
        }
        await using var replacement = new InstanceGate(port, pipeName);
        check(await replacement.ClaimAsync(), "连续 100 次在转交、等待连接、读取未完成请求时退出并重启均释放端口及管道");
    }
}
