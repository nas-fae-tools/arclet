using System.Security.Cryptography;
using System.Text;

namespace Ugreen.Desktop;

/// <summary>只保存已验证的令牌，不保存密码、下载地址或日志内容；诊断导出白名单不包含本文件。</summary>
internal sealed class ProAdminSessionStore(string dataDirectory)
{
    private readonly string _path = Path.Combine(Path.GetFullPath(dataDirectory), "proadmin-session.dat");
    public string? Read()
    {
        if (!File.Exists(_path)) return null;
        var bytes = WindowsSessionProtection.Protect(File.ReadAllBytes(_path), false);
        try { return Encoding.UTF8.GetString(bytes); }
        finally { CryptographicOperations.ZeroMemory(bytes); }
    }
    public void Save(string token)
    {
        var bytes = Encoding.UTF8.GetBytes(token);
        byte[] encrypted;
        try { encrypted = WindowsSessionProtection.Protect(bytes, true); }
        finally { CryptographicOperations.ZeroMemory(bytes); }
        Directory.CreateDirectory(Path.GetDirectoryName(_path)!);
        var temporary = _path + $".{Guid.NewGuid():N}.tmp";
        try { File.WriteAllBytes(temporary, encrypted); File.Move(temporary, _path, true); }
        finally { if (File.Exists(temporary)) File.Delete(temporary); }
    }
    public void Clear() => File.Delete(_path);
}
