using System.Diagnostics;
using System.Text.Json;
using System.Text.Json.Nodes;
using Ugreen.Desktop;

// 显式命令才运行真实服务验收；原包只读，所有产物与故障注入均在指定的新隔离目录。
internal static class MobileRecoveryLiveTests
{
    public static async Task RunAsync(string original, string core, string directory)
    {
        directory = Path.GetFullPath(directory);
        if (Directory.Exists(directory)) throw new IOException("验收目录必须是新的独立目录。");
        var root = Path.Combine(directory, "files"); var data = Path.Combine(directory, "core");
        Directory.CreateDirectory(root); Directory.CreateDirectory(data);
        File.WriteAllText(Path.Combine(data, "config.json"), JsonSerializer.Serialize(new { watch_dirs = new[] { root }, monitor_enabled = false, open_mode = "none" }));
        var source = Path.Combine(root, Path.GetFileName(original));
        File.Copy(original, source);
        var stem = Path.Combine(root, Path.GetFileNameWithoutExtension(source) + "-decoded");
        var archive = stem + ".zip";
        File.WriteAllText(archive, "old local identity fixture"); Directory.CreateDirectory(stem);
        var log = new ProAdminLog("isolated-ios-recovery", "X48002J56V00ED21", Path.GetFileName(original), "client", "IOS", "IOS_CLIENT_LOG", "");
        var history = new ProAdminDownloadHistory(directory);
        history.Remember(new CloudTransfer { Serial = log.Sn, Directory = root, Log = log, LocalPath = source,
            DecodeId = "retired-isolated-result", DecodedArchive = archive, DecodedDirectory = stem, Stage = CloudTransferStage.Failed });
        var preparations = 0; var registrations = 0;
        await using (var pipe = new Pipe(core, data))
        {
            await pipe.Request("initialize");
            await pipe.Request("client_artifacts", new { source, result_archive = archive, output = stem, platform = "iOS", pending = false });
            // 保留唯一隔离副本避免 NTFS 立即复用 ID；正式用户文件没有修改。
            File.Move(source, source + ".previous"); File.Copy(original, source);
            File.Delete(archive); Directory.Delete(stem);
            using var client = new ProAdminClient();
            await using var queue = new CloudTransferQueue(client, new(), history, p => p == root, (_, _) => throw new Exception("移动端不能进入 NAS 分析"),
                activity: async (_, enabled) => { await pipe.Request("client_activity", new { root, enabled }); },
                prepare: async job => {
                    preparations++;
                    var reply = await pipe.Request("client_artifacts", new { mode = "begin", source = job.LocalPath, platform = "iOS" });
                    if (!reply.GetProperty("reset_decode").GetBoolean()) throw new Exception("同名新原包未退役旧编号");
                    return new(true, reply.GetProperty("result_archive").GetString()!, reply.GetProperty("output").GetString()!);
                },
                register: _ => { registrations++; throw new IOException("隔离注入：最终登记暂不可用"); });
            var last = "";
            queue.Changed += () => { var status = queue.Jobs.LastOrDefault()?.Status ?? ""; if (last != status) { last = status; Console.WriteLine(status); } };
            var job = queue.Jobs.Single(); queue.Retry(job); await queue.Completion;
            if (!job.RegistrationPending || job.Status != "已解密 · 待登记" || !Directory.Exists(job.DecodedDirectory))
                throw new IOException("真实解密或隔离登记故障恢复未达到预期：" + job.Error + " / " + job.Warning);
        }
        await using (var pipe = new Pipe(core, data))
        {
            await pipe.Request("initialize");
            using var client = new ProAdminClient();
            await using var resumed = new CloudTransferQueue(client, new(), new(directory), p => p == root, (_, _) => Task.CompletedTask,
                activity: async (_, enabled) => { await pipe.Request("client_activity", new { root, enabled }); },
                prepare: _ => throw new Exception("补登记不得重新开始解密"),
                register: async job => {
                    registrations++;
                    await pipe.Request("client_artifacts", new { source = job.LocalPath, result_archive = job.DecodedArchive, output = job.DecodedDirectory, platform = "iOS", pending = false });
                });
            var job = resumed.Jobs.Single(); resumed.Retry(job); await resumed.Completion;
            if (job.Stage != CloudTransferStage.Done || job.RegistrationPending || preparations != 1 || registrations != 2)
                throw new IOException("核心重启后的补登记失败：" + job.Error + " / " + job.Warning);
            var files = Directory.GetFiles(job.DecodedDirectory, "*", SearchOption.AllDirectories);
            var result = new { status = job.Status, retainedOriginal = File.Exists(original), isolatedSource = File.Exists(source),
                resultArchive = File.Exists(job.DecodedArchive), extractedFiles = files.Length, preparations, registrations,
                sourceIdentityRebound = true, registrationFailure = "isolated injection", resumeWithoutUpload = true };
            if (files.Length == 0) throw new IOException("解密结果目录为空。");
            File.WriteAllText(Path.Combine(directory, "verification.json"), JsonSerializer.Serialize(result, new JsonSerializerOptions { WriteIndented = true }));
            Console.WriteLine(JsonSerializer.Serialize(result));
        }
    }

    private sealed class Pipe : IAsyncDisposable
    {
        private readonly Process _process;
        private readonly Task _errors;
        private int _sequence;
        public Pipe(string executable, string data)
        {
            var start = new ProcessStartInfo(executable) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardInput = true,
                RedirectStandardOutput = true, RedirectStandardError = true, StandardInputEncoding = new System.Text.UTF8Encoding(false), StandardOutputEncoding = System.Text.Encoding.UTF8 };
            start.ArgumentList.Add("--core-service"); start.ArgumentList.Add("--data-dir"); start.ArgumentList.Add(data);
            _process = Process.Start(start) ?? throw new IOException("无法启动隔离核心。");
            _errors = _process.StandardError.ReadToEndAsync();
        }
        public async Task<JsonElement> Request(string method, object? arguments = null)
        {
            var request = arguments == null ? new JsonObject() : JsonSerializer.SerializeToNode(arguments)!.AsObject();
            var id = (++_sequence).ToString(); request["id"] = id; request["method"] = method;
            await _process.StandardInput.WriteLineAsync(request.ToJsonString()); await _process.StandardInput.FlushAsync();
            while (await _process.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(30)) is { } line)
            {
                using var json = JsonDocument.Parse(line);
                if (!json.RootElement.TryGetProperty("id", out var replyId) || replyId.GetString() != id) continue;
                if (json.RootElement.TryGetProperty("error", out var error)) throw new IOException(error.GetString());
                return json.RootElement.GetProperty("data").Clone();
            }
            throw new IOException("隔离核心已退出。");
        }
        public async ValueTask DisposeAsync()
        {
            try { if (!_process.HasExited) await Request("shutdown"); }
            finally
            {
                _process.StandardInput.Close();
                try { await _process.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(10)); }
                catch (TimeoutException) { _process.Kill(true); await _process.WaitForExitAsync(); }
                await _errors; _process.Dispose();
            }
        }
    }
}
