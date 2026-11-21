param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/settings-minimize"
)

# 真实系统命令验证两个窗口独立最小化；只使用隔离配置，不改变显示设置或用户自启。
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
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int command);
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
    Select-Section '关于与更新'
    Invoke-Element (Find-Id 'EditUpdateSource')
    $draft = 'http://127.0.0.1:1/unsaved/'
    (Find-Id 'UpdateSource').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($draft)
    foreach ($mainMaximized in @($false,$true)) {
        foreach ($settingsMaximized in @($false,$true)) {
            Window-Command $script:MainHandle $(if ($mainMaximized) { 0xF030 } else { 0xF120 })
            Window-Command $settings $(if ($settingsMaximized) { 0xF030 } else { 0xF120 })
            Start-Sleep -Milliseconds 300
            for ($cycle=1; $cycle -le 3; $cycle++) {
                $target = if ($cycle -eq 2) { $settings } else { $script:MainHandle }
                $other = if ($target -eq $settings) { $script:MainHandle } else { $settings }
                Switch-Root $target
                # 普通窗口覆盖两个标题栏的真实点击，最大化组合继续覆盖系统菜单命令。
                if (!$mainMaximized -and !$settingsMaximized -and $cycle -le 2) {
                    $button = Find-Id 'Minimize'
                    $bounds = $button.Current.BoundingRectangle
                    [void][PreviewWindowNative]::SetForegroundWindow($target)
                    [void][PreviewWindowNative]::SetCursorPos([int]($bounds.Left+$bounds.Width/2),[int]($bounds.Top+$bounds.Height/2))
                    [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
                    [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
                } else { Window-Command $target 0xF020 }
                Wait-Minimize { [SettingsMinimizeNative]::IsIconic($target) } "组合 $mainMaximized/$settingsMaximized 第 $cycle 次目标窗口独立最小化"
                Assert-Preview (![SettingsMinimizeNative]::IsIconic($other) -and [SettingsMinimizeNative]::IsWindowVisible($other)) '另一个窗口保持显示，不联动最小化'
                Window-Command $target 0xF120
                Wait-Minimize { ![SettingsMinimizeNative]::IsIconic($target) -and [SettingsMinimizeNative]::IsWindowVisible($settings) } '目标窗口可独立恢复'
                Assert-Preview ([SettingsMinimizeNative]::IsZoomed($script:MainHandle) -eq $mainMaximized -and [SettingsMinimizeNative]::IsZoomed($settings) -eq $settingsMaximized) '两个窗口分别保留原来的最大化状态'
                Switch-Root $settings
                $editor = Find-Id 'UpdateSource'
                Assert-Preview ($editor.Current.IsEnabled -and $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -eq $draft) '独立收起与恢复保留未保存草稿且可编辑'
            }
        }
    }
    Window-Command $settings 0xF120
    Select-Section '常规'
    Set-SettingsChoice 'CloseMode' '隐藏到托盘'
    Wait-Minimize { (Get-Content -LiteralPath (Join-Path $testRoot 'config.json') -Raw | ConvertFrom-Json).close_to_tray } '隔离配置切换关闭到托盘'
    Window-Command $script:MainHandle 0xF060
    Wait-Minimize { ![SettingsMinimizeNative]::IsWindowVisible($script:MainHandle) } '主窗口关闭到托盘'
    Assert-Preview ([SettingsMinimizeNative]::IsWindowVisible($settings) -and ![SettingsMinimizeNative]::IsIconic($settings)) '主窗口隐藏到托盘不隐藏设置'
    [void][SettingsMinimizeNative]::ShowWindow($script:MainHandle,9)
    $closeMode.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Start-Sleep -Milliseconds 200
    (Find-Name '退出软件').GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Wait-Minimize { !(Get-Content -LiteralPath (Join-Path $testRoot 'config.json') -Raw | ConvertFrom-Json).close_to_tray } '恢复隔离配置为关闭退出'
    Save-Preview 'restored-settings'
    Close-Settings
    Stop-Preview
    @{status='passed';checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();test_directory=$testRoot} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'settings-minimize-results.json') -Encoding UTF8
    Write-Output "设置最小化验收通过：$($script:Checks.Count) 项，12 次真实窗口独立收起/恢复。"
} catch {
    $failure = $_
    @{status='failed';error=$failure.Exception.Message;checks=$script:Checks.ToArray();test_directory=$testRoot} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'settings-minimize-results.json') -Encoding UTF8
    throw $failure
} finally { Stop-Preview }
