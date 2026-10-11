param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/settings-minimize"
)

# 真实系统命令验证设置和主窗口一起最小化；只使用隔离配置，不改变显示设置或用户自启。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
. ([scriptblock]::Create($helpers.Substring(0,$boundary))) $Executable $Output
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class SettingsMinimizeNative {
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr window, uint message, UIntPtr command, IntPtr data);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
}
'@
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('ugreen-settings-minimize-' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($testRoot)
[IO.File]::WriteAllText((Join-Path $testRoot 'config.json'), '{"close_to_tray":false,"autostart":false,"hotkey_enabled":false,"update_check":false,"floating_ball_enabled":false}')
function Wait-Minimize([scriptblock]$Condition, [string]$Message) {
    $deadline = (Get-Date).AddSeconds(8)
    do {
        if ($script:PreviewProcess.HasExited) { throw "进程意外退出：$Message" }
        if (& $Condition) { Assert-Preview $true $Message; return }
        Start-Sleep -Milliseconds 100
    } while ((Get-Date) -lt $deadline)
    throw "超时：$Message"
}
function Window-Command([IntPtr]$Handle, [uint64]$Command) {
    [void][SettingsMinimizeNative]::PostMessageW($Handle,0x112,[UIntPtr]::new($Command),[IntPtr]::Zero)
}
try {
    Start-Preview "--data-dir `"$testRoot`""
    $settings = Open-Settings
    Select-Section '常规'
    foreach ($mainMaximized in @($false,$true)) {
        foreach ($settingsMaximized in @($false,$true)) {
            Window-Command $script:MainHandle $(if ($mainMaximized) { 0xF030 } else { 0xF120 })
            Window-Command $settings $(if ($settingsMaximized) { 0xF030 } else { 0xF120 })
            Start-Sleep -Milliseconds 300
            for ($cycle=1; $cycle -le 3; $cycle++) {
                Switch-Root $settings
                # 首次使用真实鼠标点击标题栏，后续覆盖 Alt+Space 等系统菜单的同一命令。
                if (!$mainMaximized -and !$settingsMaximized -and $cycle -eq 1) {
                    $button = Find-Id 'Minimize'
                    $bounds = $button.Current.BoundingRectangle
                    [void][PreviewWindowNative]::SetForegroundWindow($settings)
                    [void][PreviewWindowNative]::SetCursorPos([int]($bounds.Left+$bounds.Width/2),[int]($bounds.Top+$bounds.Height/2))
                    [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
                    [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
                } else { Window-Command $settings 0xF020 }
                Wait-Minimize { [SettingsMinimizeNative]::IsIconic($script:MainHandle) } "组合 $mainMaximized/$settingsMaximized 第 $cycle 次主窗口进入任务栏"
                Assert-Preview (![SettingsMinimizeNative]::IsWindowVisible($settings) -and ![SettingsMinimizeNative]::IsIconic($settings)) '设置隐藏且没有桌面最小化标题条'
                Window-Command $script:MainHandle 0xF120
                Wait-Minimize { ![SettingsMinimizeNative]::IsIconic($script:MainHandle) -and [SettingsMinimizeNative]::IsWindowVisible($settings) } '从任务栏恢复后设置重新显示'
                Assert-Preview ([SettingsMinimizeNative]::IsZoomed($script:MainHandle) -eq $mainMaximized -and [SettingsMinimizeNative]::IsZoomed($settings) -eq $settingsMaximized) '两个窗口分别保留原来的最大化状态'
                Assert-Preview ((Find-Id 'CompletionMode').Current.IsEnabled) '恢复后设置控件仍可操作'
            }
        }
    }
    Save-Preview 'restored-settings'
    Close-Settings
    Stop-Preview
    @{status='passed';checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();test_directory=$testRoot} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'settings-minimize-results.json') -Encoding UTF8
    Write-Output "设置最小化验收通过：$($script:Checks.Count) 项，12 次真实窗口收起/恢复。"
} catch {
    $failure = $_
    @{status='failed';error=$failure.Exception.Message;checks=$script:Checks.ToArray();test_directory=$testRoot} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'settings-minimize-results.json') -Encoding UTF8
    throw $failure
} finally { Stop-Preview }
