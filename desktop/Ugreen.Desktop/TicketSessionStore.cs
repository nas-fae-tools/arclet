using System.Security.Cryptography;
using System.Text.Json;

namespace Ugreen.Desktop;

/// <summary>
/// 令牌只保存到当前数据目录，使用当前 Windows 用户的 DPAPI 加密；密码从不进入持久层。
/// 不指定机器级保护，其他 Windows 用户不能解密；先写临时文件再替换，失败不破坏旧文件。
/// </summary>
internal sealed class TicketSessionStore(string dataDirectory)
{
    private readonly string _path = Path.Combine(Path.GetFullPath(dataDirectory), "ticket-session.dat");
    public TicketSession? Read()
    {
        if (!File.Exists(_path)) return null;
        var bytes = WindowsSessionProtection.Protect(File.ReadAllBytes(_path), false);
        try
        {
            var session = JsonSerializer.Deserialize<TicketSession>(bytes);
            if (session is not { Token.Length: > 0, User.Id.Length: > 0, User.Username.Length: > 0 })
                throw new IOException("保存的工单会话不完整，请重新登录。");
            return session;
        }
        finally { CryptographicOperations.ZeroMemory(bytes); }
    }
    public void Save(TicketSession session)
    {
        var plain = JsonSerializer.SerializeToUtf8Bytes(session);
        byte[] encrypted;
        try { encrypted = WindowsSessionProtection.Protect(plain, true); }
        finally { CryptographicOperations.ZeroMemory(plain); }
        Directory.CreateDirectory(Path.GetDirectoryName(_path)!);
        var temporary = _path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try { File.WriteAllBytes(temporary, encrypted); File.Move(temporary, _path, true); }
        finally { if (File.Exists(temporary)) File.Delete(temporary); }
    }
    public void Clear() => File.Delete(_path);

}
