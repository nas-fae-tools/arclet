using System.Net;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using Ugreen.Desktop;

/// <summary>网络回归使用注入响应及回环 HTTP 清单服务，不接触发布服务器；下载仅写隔离目录。</summary>
internal static class UpdateTests
{
    internal static async Task RunAsync(string directory, string? installer)
    {
        const string source = "https://updates.example.test/nasdiag/";
        void Check(bool condition, string message) { if (!condition) throw new Exception(message); Console.WriteLine(message); }
        static UpdateManifest Manifest(string version, byte[] data) => new(version, version + $"/UGREEN-NasDiag-{version}-Setup.exe", data.Length, Convert.ToHexString(SHA256.HashData(data)), "测试更新说明");
        static HttpResponseMessage Json(UpdateManifest manifest) => new(HttpStatusCode.OK) { Content = new StringContent(JsonSerializer.Serialize(manifest), Encoding.UTF8, "application/json") };
        var newer = Manifest("1.0.10", [1,2,3]);
        // 发布后必须验收指定的最终清单，不能把服务器上的另一个有效版本当作同步成功。
        var unexpected = newer with { Notes = "服务器仍在提供另一份说明" };
        using (var client = new UpdateClient(source, "0.0.0", new Handler(_ => Json(unexpected))))
        {
            try { await ReleaseVerification.VerifyAsync(client, newer, Path.Combine(directory, "publication-mismatch")); throw new Exception("验收接受了另一份清单"); }
            catch (IOException error) when (error.Message.Contains("清单不一致")) { Check(true, "发布验收拒绝同版本不同内容的实际清单，且不下载错误安装包"); }
            Check(!Directory.Exists(Path.Combine(directory, "publication-mismatch")), "清单不匹配时不创建下载目录");
        }
        using (var client = new UpdateClient(source,"1.0.9",new Handler(_=>Json(newer))))
        { await client.CheckAsync(); Check(client.Available?.Version=="1.0.10","更新按数字版本比较，不误用字符串排序"); }
        using (var client = new UpdateClient(source,"1.0.10",new Handler(_=>Json(newer))))
        { await client.CheckAsync(); Check(client.Available==null,"相同版本不提示更新或降级"); }
        using (var client = new UpdateClient(current:"1.0.0",handler:new Handler(_=>throw new Exception("未配置来源不应联网"))))
        { await client.CheckAsync(); Check(client.Status=="尚未配置更新服务"&&!client.Busy&&client.Available==null,"默认客户端未配置地址时不联网并提示配置状态"); }
        foreach (var blank in new[] { "", "   ", "\t\r\n" })
        {
            using var client = new UpdateClient(blank,"1.0.0",new Handler(_=>throw new Exception("空白来源不应联网")));
            await client.CheckAsync();
            Check(client.Status=="尚未配置更新服务"&&!client.Busy&&client.Available==null,"空白 NAS 配置不联网且不提示已是最新版");
        }
        foreach (var invalid in new[] {
            newer with { Package="../UGREEN-NasDiag-1.0.10-Setup.exe" },
            newer with { Package="https://other.test/UGREEN-NasDiag-1.0.10-Setup.exe" },
            newer with { Package="%2e%2e/UGREEN-NasDiag-1.0.10-Setup.exe" },
            newer with { Version="1.0.10-beta" }, newer with { Sha256="invalid" }, newer with { Size=0 } })
        {
            using var client = new UpdateClient(source,"1.0.0",new Handler(_=>Json(invalid)));
            try { await client.CheckAsync(); throw new Exception("接受了不安全清单"); } catch(IOException) { }
        }
        Check(true,"拒绝目录逃逸、外部地址、预发布版本及无效清单");
        using (var client = new UpdateClient(source,"1.0.0",new Handler(_=> {
            var response=new HttpResponseMessage(HttpStatusCode.Redirect);response.Headers.Location=new Uri("https://other.test/latest.json");return response;
        })))
        { try {await client.CheckAsync();throw new Exception("接受外部重定向");}catch(IOException){Check(true,"拒绝更新目录之外的重定向");} }
        foreach (var invalid in new[]{"https://name:password@updates.example.test/nasdiag/","https://updates.example.test/nasdiag/?token=value"})
        { try {using var client=new UpdateClient(invalid);throw new Exception("接受凭据地址");}catch(IOException){} }
        Check(true,"更新源拒绝内置凭据及 Token");
        foreach (var invalid in new[]{"http://nas.lan/nasdiag","ftp://nas.lan/nasdiag/"})
        { try {using var client=new UpdateClient([new UpdateSource(invalid,"局域网")]);throw new Exception("接受无效地址");}catch(IOException){} }
        Check(true,"更新源要求绝对 http/https 目录并以斜杠结尾");

        // 局域网源走明文 HTTP，签名是唯一的信任锚：无签名拒绝，签名不符拒绝，签名通过才可用。
        var (testKey,sign)=TestSigner();
        using (var client=new UpdateClient([new UpdateSource("http://nas.lan.test/nasdiag/","局域网")],"1.0.0",new Handler(_=>Json(newer)),testKey))
        { try {await client.CheckAsync();throw new Exception("接受无签名明文来源");}catch(IOException){Check(true,"局域网明文来源缺少签名时拒绝");} }
        var signedLan=newer with { Sig=sign(newer) };
        using (var client = UpdateClient.FromStore("", "1.0.0", new Handler(_ => throw new Exception("停用商店不得联网"))))
        { await client.CheckAsync(); Check(client.Status == "尚未配置工具商店", "清空商店后不发起请求"); }
        var storeRequests = new List<string>();
        HttpResponseMessage StoreResponse(HttpRequestMessage request, bool mismatch = false)
        {
            var path = request.RequestUri!.PathAndQuery;
            storeRequests.Add(path);
            if (path == "/prefix/api/updates/v1/nasdiag/latest?platform=windows&arch=x64")
                return new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent(JsonSerializer.Serialize(new {
                    app_id = "nasdiag", version = newer.Version, platform = "windows", arch = "x64",
                    installer = new { name = Path.GetFileName(newer.Package), url = "./" + newer.Package, size = newer.Size, sha256 = mismatch ? new string('0', 64) : newer.Sha256 },
                    verification = new { type = "ecdsa-p256-sha256", files = new[] { new { name = "latest.json", url = "./" + newer.Version + "/latest.json" } } }
                }), Encoding.UTF8, "application/json") };
            Check(path == "/prefix/api/updates/v1/nasdiag/1.0.10/latest.json", "商店原始签名清单固定到同一版本和反代子路径");
            return Json(signedLan);
        }
        using (var client = UpdateClient.FromStore("http://store.test/prefix", "1.0.0", new Handler(request => StoreResponse(request)), testKey))
        { await client.CheckAsync(); Check(client.Available?.Version == newer.Version && client.AvailableSourceLabel == "工具商店" && storeRequests.Count == 2, "商店发现与原始签名验证成功，无旧 LAN 请求"); }
        using (var client = UpdateClient.FromStore("https://store.test/prefix", "1.0.0", new Handler(request => StoreResponse(request, true)), testKey))
        { try { await client.CheckAsync(); throw new Exception("接受元数据摘要不符"); } catch (IOException) { Check(true, "商店响应不能覆盖签名清单中的安装包摘要"); } }
        var failureRequests = 0;
        using (var client = UpdateClient.FromStore("http://store.test", "1.0.0", new Handler(_ => { failureRequests++; return new HttpResponseMessage(HttpStatusCode.ServiceUnavailable); })))
        { try { await client.CheckAsync(); throw new Exception("商店失败应提示"); } catch (IOException) { Check(failureRequests == 1, "商店不可达时只访问配置的商店，不回退其它来源"); } }
        using (var client=new UpdateClient("  http://nas.lan.test/nasdiag/\r\n","1.0.0",new Handler(request=>
        {
            Check(request.RequestUri!.AbsoluteUri=="http://nas.lan.test/nasdiag/latest.json","仅请求配置中的 NAS 清单地址");
            return Json(signedLan);
        }),testKey))
        { await client.CheckAsync(); Check(client.Available?.Version=="1.0.10"&&client.AvailableSourceLabel=="局域网","局域网签名清单可用并标注命中来源"); }
        // 用真实回环连接补充配置地址的网络链路；只读取签名清单，不下载安装包。
        using (var port = new System.Net.Sockets.TcpListener(IPAddress.Loopback, 0))
        {
            port.Start();
            var endpoint = (IPEndPoint)port.LocalEndpoint;
            using var client = new UpdateClient($"http://127.0.0.1:{endpoint.Port}/nasdiag/", "1.0.9", publicKey:testKey);
            var responseTask = Task.Run(async () =>
            {
                using var peer = await port.AcceptTcpClientAsync();
                using var stream = peer.GetStream();
                using var reader = new StreamReader(stream, leaveOpen:true);
                var request = await reader.ReadLineAsync();
                while (await reader.ReadLineAsync() is { Length: > 0 }) { }
                var body = JsonSerializer.SerializeToUtf8Bytes(signedLan);
                await stream.WriteAsync(Encoding.ASCII.GetBytes($"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {body.Length}\r\nConnection: close\r\n\r\n"));
                await stream.WriteAsync(body);
                return request;
            });
            await client.CheckAsync();
            Check(await responseTask.WaitAsync(TimeSpan.FromSeconds(5)) == "GET /nasdiag/latest.json HTTP/1.1" && client.Available?.Version == "1.0.10",
                "真实本地更新目录经过生产客户端验签并检测新版，不下载安装包");
        }
        using (var client=new UpdateClient([new UpdateSource("http://nas.lan.test/nasdiag/","局域网")],"1.0.0",new Handler(_=>Json(signedLan with { Size=signedLan.Size+1 })),testKey))
        { try {await client.CheckAsync();throw new Exception("接受篡改清单");}catch(IOException){Check(true,"签名覆盖清单字段，改动即拒绝");} }
        // 其它密钥签的清单（内容合法但签名不是发布者）在 HTTPS 源同样必须拒绝。
        var foreignKey=ECDsa.Create(ECCurve.NamedCurves.nistP256);
        var foreign=newer with { Sig=Convert.ToBase64String(foreignKey.SignData(UpdateClient.CanonicalPayload(newer),HashAlgorithmName.SHA256)) };
        using (var client=new UpdateClient([new UpdateSource("https://updates.example.test/nasdiag/","HTTPS")],"1.0.0",new Handler(_=>Json(foreign)),testKey))
        { try {await client.CheckAsync();throw new Exception("接受他人签名的清单");}catch(IOException){Check(true,"带签名就必须验通过，HTTPS 源同样适用");} }

        // 通用多源校验只使用显式传入的测试地址，生产入口仅传配置中的 NAS 源。
        const string lanUrl="http://nas.lan.test/nasdiag/";
        var singleSourceRequests=0;
        using (var client=new UpdateClient(lanUrl,"1.0.0",new AsyncHandler(async (_,token)=>
        {
            singleSourceRequests++;
            await Task.Delay(Timeout.Infinite,token);
            throw new Exception("挂起的请求应由取消结束");
        })) { SourceCheckTimeout=TimeSpan.FromMilliseconds(100) })
        {
            try {await client.CheckAsync();throw new Exception("单 NAS 源超时未结束");}catch(IOException){}
            Check(singleSourceRequests==1&&!client.Busy&&client.Available==null&&client.Status.Contains("请求超时"),"单 NAS 源超时恢复状态且不请求其它来源");
        }
        using (var client=new UpdateClient(lanUrl,"1.0.0",new AsyncHandler(async (_,token)=>
        {
            await Task.Delay(Timeout.Infinite,token);
            throw new Exception("挂起的请求应由取消结束");
        })))
        {
            using var cancel=new CancellationTokenSource(TimeSpan.FromMilliseconds(100));
            try {await client.CheckAsync(cancel.Token);throw new Exception("取消检查未生效");}catch(IOException){}
            Check(!client.Busy&&client.Available==null&&client.Status.Contains("已取消"),"取消 NAS 检查释放操作状态且不留下更新结果");
        }
        var higher=Manifest("1.0.11",[7,8,9]) with { Sig=string.Empty };
        higher=higher with { Sig=sign(higher) };
        UpdateSource[] both=[new UpdateSource(lanUrl,"局域网"),new UpdateSource(source,"HTTPS")];
        // 新身份使用独立字段与固定公钥；旧签名仍可用，双签名不能互相掩盖错误。
        var (testKeyV2,signV2)=TestSigner();
        var signedV2=newer with { SigV2=signV2(newer) };
        using (var client=new UpdateClient(both,"1.0.0",new Handler(_=>Json(signedV2)),testKey,testKeyV2))
        { await client.CheckAsync(); Check(client.Available==signedV2&&client.AvailableSourceLabel=="局域网","新身份清单在双源有效且同版本优先局域网"); }
        var dualSigned=signedLan with { SigV2=signV2(signedLan) };
        using (var client=new UpdateClient(both,"1.0.0",new Handler(_=>Json(dualSigned)),testKey,testKeyV2))
        { await client.CheckAsync(); Check(client.Available==dualSigned,"两个签名分别通过对应身份校验"); }
        foreach (var invalid in new[] {
            signedV2 with { Notes="篡改内容" }, signedV2 with { SigV2=sign(newer) },
            signedV2 with { Sig="invalid" }, signedLan with { SigV2="invalid" } })
        {
            foreach (var endpoint in both)
            {
                using var client=new UpdateClient([endpoint],"1.0.0",new Handler(_=>Json(invalid)),testKey,testKeyV2);
                try { await client.CheckAsync(); throw new Exception("新旧签名身份被混用或错误签名被忽略"); }
                catch(IOException) { }
            }
        }
        Check(true,"HTTPS 和 LAN 均拒绝新签名篡改、身份错配及任一无效签名");
        using (var client=new UpdateClient(both,"1.0.0",new Handler(r=>r.RequestUri!.Host=="nas.lan.test"?Json(higher):Json(newer)),testKey))
        { await client.CheckAsync(); Check(client.Available?.Version=="1.0.11"&&client.AvailableSourceLabel=="局域网","双源取版本最高并标注命中来源"); }
        using (var client=new UpdateClient(both,"1.0.0",new Handler(_=>Json(signedLan)),testKey))
        { await client.CheckAsync(); Check(client.Available?.Version=="1.0.10"&&client.AvailableSourceLabel=="局域网","同版本优先局域网，省公网流量"); }
        using (var client=new UpdateClient(both,"1.0.0",new Handler(r=>r.RequestUri!.Host=="nas.lan.test"?new(HttpStatusCode.Forbidden):Json(newer)),testKey))
        { await client.CheckAsync(); Check(client.Available?.Version=="1.0.10"&&client.AvailableSourceLabel=="HTTPS","首个来源不可用时仅尝试另一个显式来源"); }
        using (var client=new UpdateClient(both,"1.0.0",new Handler(_=>new(HttpStatusCode.Forbidden)),testKey))
        { try {await client.CheckAsync();throw new Exception("所有来源失败仍提示可更新");}catch(IOException){Check(true,"所有来源都失败时给出中文原因");} }
        foreach (var handler in new[] {
            new Handler(_=>new(HttpStatusCode.Forbidden)),
            new Handler(_=>new(HttpStatusCode.OK){Content=new StringContent("{")}),
            new Handler(_=>throw new HttpRequestException("模拟网络连接失败")) })
        {
            using var client=new UpdateClient(source,"1.0.0",handler);
            try {await client.CheckAsync();throw new Exception("无效响应仍提示可安装");}catch(IOException){}
            Check(!client.Busy&&client.Available==null&&client.Status.StartsWith("检查更新失败：")&&!client.Status.Contains("检查更新失败：检查更新失败："),"网络或清单失败只显示一次失败前缀并恢复检查状态");
        }

        // 真实本地安装包使测试同时覆盖 PE 版本检查，不用伪造一个只有文件名的可执行文件。
        var version="1.0.0";
        byte[] data=[1,2,3,4];
        if(installer!=null)
        {
            var info=System.Diagnostics.FileVersionInfo.GetVersionInfo(installer);
            version=$"{info.FileMajorPart}.{info.FileMinorPart}.{info.FileBuildPart}";
            data=await File.ReadAllBytesAsync(installer);
        }
        var manifest=Manifest(version,data);
        HttpResponseMessage Response(HttpRequestMessage request) => request.RequestUri!.AbsolutePath.EndsWith("latest.json") ? Json(manifest) : new(HttpStatusCode.OK){Content=new ByteArrayContent(data)};
        if(installer!=null)
        {
            var v2Package=manifest with { SigV2=signV2(manifest) };
            using var v2Client=new UpdateClient(lanUrl,"0.0.0",new Handler(r=>
                r.RequestUri!.AbsolutePath.EndsWith("latest.json") ? Json(v2Package) :
                new(HttpStatusCode.OK){Content=new ByteArrayContent(data)}),testKey,testKeyV2);
            await v2Client.CheckAsync();
            var v2Downloaded=await v2Client.DownloadAsync(Path.Combine(directory,"v2-download"),CancellationToken.None);
            Check(v2Client.AvailableSourceLabel=="局域网"&&File.Exists(v2Downloaded)&&v2Client.Progress==100,
                "新身份通过生产客户端的签名、整包长度、SHA-256 和真实 PE 校验");
            using var client=new UpdateClient(source,"0.0.0",new Handler(Response));
            await client.CheckAsync();
            var downloaded=await client.DownloadAsync(Path.Combine(directory,"download"),CancellationToken.None);
            Check(File.Exists(downloaded)&&!File.Exists(downloaded+".part")&&client.Progress==100,"真实安装包下载校验及临时文件完成后替换通过");
            using var publicationClient = new UpdateClient(source, "0.0.0", new Handler(Response));
            await ReleaseVerification.VerifyAsync(publicationClient, manifest, Path.Combine(directory, "publication"));
            Check(publicationClient.Progress == 100, "发布验收通过生产客户端下载真实安装包并完成 PE 校验");
            try {UpdateClient.VerifyInstaller(downloaded,"999.0.0");throw new Exception("接受错误安装包版本");}catch(IOException){Check(true,"拒绝与清单版本不同的真实安装包");}
            // 改动包尾字节保持长度及 PE 版本不变，只有对下载内容的校验才能识别损坏。
            var damaged=(byte[])data.Clone(); damaged[^1]^=1;
            using var damagedClient=new UpdateClient(source,"0.0.0",new Handler(request=>request.RequestUri!.AbsolutePath.EndsWith("latest.json")?Json(manifest):new(HttpStatusCode.OK){Content=new ByteArrayContent(damaged)}));
            await damagedClient.CheckAsync();
            var damagedFolder=Path.Combine(directory,"same-length-corruption");
            try {await damagedClient.DownloadAsync(damagedFolder,CancellationToken.None);throw new Exception("接受同长度损坏包");}catch(IOException){}
            Check(!Directory.EnumerateFiles(damagedFolder).Any(),"同长度且版本信息正确的损坏安装包仍被 SHA-256 拒绝");
            // 显式传入多个测试来源时，同版本安装包的下载仍受长度、签名与 SHA-256 约束。
            var signedPackage=manifest with { Sig=sign(manifest) };
            using var fallbackClient=new UpdateClient(both,"0.0.0",new Handler(request=>request.RequestUri!.Host=="nas.lan.test"
                ?(request.RequestUri.AbsolutePath.EndsWith("latest.json")?Json(signedPackage):new(HttpStatusCode.Forbidden))
                :(request.RequestUri.AbsolutePath.EndsWith("latest.json")?Json(signedPackage):new(HttpStatusCode.OK){Content=new ByteArrayContent(data)})),testKey);
            await fallbackClient.CheckAsync();
            Check(fallbackClient.AvailableSourceLabel=="局域网","下载回落测试先命中有效签名局域网清单");
            var fallbackPath=await fallbackClient.DownloadAsync(Path.Combine(directory,"fallback"),CancellationToken.None);
            Check(File.Exists(fallbackPath)&&fallbackClient.Status.Contains("HTTPS"),"首个来源下载失败只尝试另一个显式来源并标注标签");
        }
        // 每源独立限时；用户取消仍停止整个操作。
        using (var timed=new UpdateClient(both,"0.0.0",new AsyncHandler(async (r,t)=>
        {
            if(r.RequestUri!.Host=="nas.lan.test") await Task.Delay(Timeout.Infinite,t);
            return Json(manifest);
        }),testKey) { SourceCheckTimeout=TimeSpan.FromMilliseconds(100) })
        {
            await timed.CheckAsync();
            Check(timed.AvailableSourceLabel=="HTTPS","首个来源清单超时不耗尽其它显式来源的额度");
        }
        if(installer!=null)
        {
            var signed=manifest with { Sig=sign(manifest) };
            using var timed=new UpdateClient(both,"0.0.0",new Handler(r=>
                r.RequestUri!.AbsolutePath.EndsWith("latest.json") ? Json(signed) :
                r.RequestUri.Host=="nas.lan.test" ? new(HttpStatusCode.OK){Content=new StreamContent(new WaitingStream())} :
                new(HttpStatusCode.OK){Content=new ByteArrayContent(data)}),testKey)
                { SourceDownloadTimeout=TimeSpan.FromSeconds(3) };
            await timed.CheckAsync();
            var path=await timed.DownloadAsync(Path.Combine(directory,"download-timeout"),CancellationToken.None);
            Check(File.Exists(path)&&timed.Status.Contains("HTTPS"),"首个来源包挂起后限时尝试其它显式来源");
        }
        var httpPackageRequests=0;
        using (var unsigned=new UpdateClient(both,"0.0.0",new Handler(r=>
        {
            var isLan=r.RequestUri!.Host=="nas.lan.test";
            if(r.RequestUri.AbsolutePath.EndsWith("latest.json")) return isLan ? new(HttpStatusCode.NotFound) : Json(manifest);
            if(isLan) httpPackageRequests++;
            return new(HttpStatusCode.Forbidden);
        })))
        {
            await unsigned.CheckAsync();
            try {await unsigned.DownloadAsync(Path.Combine(directory,"unsigned-http-fallback"),CancellationToken.None);throw new Exception("不应成功下载");}catch(IOException){}
            Check(httpPackageRequests==0,"无签名 HTTPS 清单不能用于明文局域网下载");
        }
        var wrong=manifest with { Sha256=new string('0',64) };
        using (var client=new UpdateClient(source,"0.0.0",new Handler(request=>request.RequestUri!.AbsolutePath.EndsWith("latest.json")?Json(wrong):new(HttpStatusCode.OK){Content=new ByteArrayContent(data)})))
        {
            await client.CheckAsync();
            var folder=Path.Combine(directory,"corrupt");
            try {await client.DownloadAsync(folder,CancellationToken.None);throw new Exception("校验失败仍允许安装");}catch(IOException){}
            Check(!Directory.EnumerateFiles(folder).Any(),"下载校验失败删除临时文件，保留正常安装包");
        }
        using (var client=new UpdateClient(source,"0.0.0",new Handler(request=>request.RequestUri!.AbsolutePath.EndsWith("latest.json")?Json(manifest):new(HttpStatusCode.OK){Content=new ByteArrayContent(data[..(data.Length/2)])})))
        {
            await client.CheckAsync();
            try {await client.DownloadAsync(Path.Combine(directory,"truncated"),CancellationToken.None);throw new Exception("接受截断包");}catch(IOException){Check(true,"拒绝截断下载");}
        }
        using (var client=new UpdateClient(source,"0.0.0",new Handler(request=>request.RequestUri!.AbsolutePath.EndsWith("latest.json")?Json(manifest):new(HttpStatusCode.OK){Content=new StreamContent(new WaitingStream())})))
        {
            await client.CheckAsync(); using var cancel=new CancellationTokenSource(TimeSpan.FromMilliseconds(100));
            var folder=Path.Combine(directory,"cancelled");
            try {await client.DownloadAsync(folder,cancel.Token);throw new Exception("取消未生效");}catch(OperationCanceledException){}
            Check(!client.Busy&&!Directory.EnumerateFiles(folder).Any(),"取消下载释放操作状态并删除临时文件");
        }
        // 可选端到端联调：本机起一个真实的局域网更新源（见 deploy/updates-lan/README.md），
        // 用**内置公钥**校验真实签名清单并下载真实安装包；CI 不设该变量时跳过。
        if(Environment.GetEnvironmentVariable("NASDIAG_LAN_E2E") is { Length: > 0 } lanSource && installer!=null)
        {
            using var client=new UpdateClient([new UpdateSource(lanSource,"局域网")],"0.0.0",null);
            await client.CheckAsync();
            Check(client.Available?.Version==version&&client.AvailableSourceLabel=="局域网","局域网源用内置公钥验签后发现新版本");
            var path=await client.DownloadAsync(Path.Combine(directory,"lan-e2e"),CancellationToken.None);
            Check(File.Exists(path)&&client.Progress==100,"局域网源下载真实安装包并通过长度、SHA-256、签名与 PE 校验");
        }
    }
    /// <summary>测试用签名者：生成临时 P-256 密钥并返回公钥（注入客户端）与签名函数。</summary>
    private static (string PublicKey, Func<UpdateManifest, string> Sign) TestSigner()
    {
        var key = ECDsa.Create(ECCurve.NamedCurves.nistP256);
        var publicKey = Convert.ToBase64String(key.ExportSubjectPublicKeyInfo());
        return (publicKey, manifest => Convert.ToBase64String(key.SignData(UpdateClient.CanonicalPayload(manifest), HashAlgorithmName.SHA256)));
    }
    private sealed class Handler(Func<HttpRequestMessage,HttpResponseMessage> respond) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request,CancellationToken cancellationToken)=>Task.FromResult(respond(request));
    }
    private sealed class AsyncHandler(Func<HttpRequestMessage,CancellationToken,Task<HttpResponseMessage>> respond) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request,CancellationToken token)=>respond(request,token);
    }
    private sealed class WaitingStream : Stream
    {
        public override bool CanRead=>true; public override bool CanSeek=>false; public override bool CanWrite=>false;
        public override long Length=>throw new NotSupportedException();public override long Position{get=>0;set=>throw new NotSupportedException();}
        public override async ValueTask<int> ReadAsync(Memory<byte> buffer,CancellationToken token=default){await Task.Delay(Timeout.Infinite,token);return 0;}
        public override int Read(byte[] buffer,int offset,int count)=>throw new NotSupportedException();
        public override void Flush()=>throw new NotSupportedException(); public override long Seek(long offset,SeekOrigin origin)=>throw new NotSupportedException();
        public override void SetLength(long value)=>throw new NotSupportedException();public override void Write(byte[] buffer,int offset,int count)=>throw new NotSupportedException();
    }
}
