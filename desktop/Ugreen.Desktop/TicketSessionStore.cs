using System.Runtime.InteropServices;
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
        var bytes = Protect(File.ReadAllBytes(_path), false);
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
        try { encrypted = Protect(plain, true); }
        finally { CryptographicOperations.ZeroMemory(plain); }
        Directory.CreateDirectory(Path.GetDirectoryName(_path)!);
        var temporary = _path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try { File.WriteAllBytes(temporary, encrypted); File.Move(temporary, _path, true); }
        finally { if (File.Exists(temporary)) File.Delete(temporary); }
    }
    public void Clear() => File.Delete(_path);

    [StructLayout(LayoutKind.Sequential)] private struct DataBlob { public int Length; public nint Data; }
    private static byte[] Protect(byte[] bytes, bool encrypt)
    {
        var input = new DataBlob { Length = bytes.Length, Data = Marshal.AllocHGlobal(bytes.Length) };
        var output = new DataBlob();
        try
        {
            Marshal.Copy(bytes, 0, input.Data, bytes.Length);
            var ok = encrypt ? CryptProtectData(ref input, null, 0, 0, 0, 1, out output) : CryptUnprotectData(ref input, 0, 0, 0, 0, 1, out output);
            if (!ok) throw new IOException("无法读写加密工单会话，请检查当前 Windows 用户与数据目录权限。", new System.ComponentModel.Win32Exception());
            var result = new byte[output.Length];
            Marshal.Copy(output.Data, result, 0, result.Length);
            return result;
        }
        finally
        {
            // DPAPI 原生缓冲区也可能含解密令牌，释放前覆盖。
            for (var i = 0; i < input.Length; i++) Marshal.WriteByte(input.Data, i, 0);
            Marshal.FreeHGlobal(input.Data);
            if (output.Data != 0) { for (var i = 0; i < output.Length; i++) Marshal.WriteByte(output.Data, i, 0); LocalFree(output.Data); }
        }
    }
    [DllImport("crypt32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)] private static extern bool CryptProtectData(ref DataBlob input, string? description, nint entropy, nint reserved, nint prompt, uint flags, out DataBlob output);
    [DllImport("crypt32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)] private static extern bool CryptUnprotectData(ref DataBlob input, nint description, nint entropy, nint reserved, nint prompt, uint flags, out DataBlob output);
    [DllImport("kernel32.dll")] private static extern nint LocalFree(nint memory);
}
