param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/cloud-picker-login",
    [switch]$AllScales
)

$source = [IO.File]::ReadAllText("$PSScriptRoot/verify_winui_display.ps1")
. ([scriptblock]::Create($source.Substring(0,$source.IndexOf("`ntry {")).Replace('$PSScriptRoot',$PSScriptRoot))) $Executable $Output
$originalCursor = [Windows.Forms.Cursor]::Position
$clipboard = [Windows.Forms.Clipboard]::GetDataObject()
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('ugreen-installer-'+[guid]::NewGuid().ToString('N'))
$data = Join-Path $testRoot 'data'
[void][IO.Directory]::CreateDirectory($data)
[IO.File]::WriteAllText((Join-Path $data 'config.json'),'{"close_to_tray":false,"monitor_enabled":false,"autostart":false,"hotkey_enabled":false,"update_check":false,"tool_store_url":""}')
function Close-TestWindow([IntPtr]$Handle) {
    [void][PreviewWindowNative]::PostMessageW($Handle,0x10,[UIntPtr]::Zero,[IntPtr]::Zero)
    Start-Sleep -Milliseconds 350
}
try {
    Start-Preview "--data-dir `"$data`" --installer-test-root `"$testRoot`""
    Invoke-Element (Find-Id 'CloudLogs')
    $picker = Find-Window '云端日志'
    Switch-Root $picker
    Assert-Preview (!(Find-Id 'CloudLoginLink') -and !(Find-Name '上传开始日期')) '空输入时只显示输入框'
    [Windows.Forms.Clipboard]::SetText('CLOUD-AUTH-TEST')
    [Windows.Forms.SendKeys]::SendWait('^v')
    Start-Sleep -Milliseconds 500
    $scales = if ($AllScales) { 100,125,150,200 } else { [DisplayAcceptance]::Percent($originalDpi) }
    foreach ($percent in $scales) {
        if ($AllScales) {
            try { [DisplayAcceptance]::Scale($percent) }
            catch [NotSupportedException] { $untested.Add("显示器不支持 $percent% 缩放"); continue }
            Start-Sleep -Milliseconds 900
        }
        Assert-Preview ([PreviewWindowNative]::GetDpiForWindow($picker) -eq $percent*96/100) "$percent% 实际 DPI"
        $filter = (Find-Name '上传开始日期').Current.BoundingRectangle
        $prompt = (Find-Id 'CloudLoginPrompt').Current.BoundingRectangle
        $link = Find-Id 'CloudLoginLink'
        Assert-Preview ($link -and $link.Current.IsKeyboardFocusable -and !$link.Current.IsOffscreen -and !$filter.IsEmpty -and !$prompt.IsEmpty -and $prompt.Top -ge $filter.Bottom -and [Math]::Abs($prompt.Left-$filter.Left) -le 1) "$percent% 筛选下方左对齐，登录链接可见且可聚焦"
    }
    [void][PreviewWindowNative]::SetForegroundWindow($picker)
    $focusId = [Windows.Automation.AutomationElement]::FocusedElement.Current.AutomationId
    for ($tabs = 0; $focusId -ne 'CloudLoginLink' -and $tabs -lt 16; $tabs++) {
        [Windows.Forms.SendKeys]::SendWait('{TAB}')
        Start-Sleep -Milliseconds 100
        $focusId = [Windows.Automation.AutomationElement]::FocusedElement.Current.AutomationId
    }
    Assert-Preview ($focusId -eq 'CloudLoginLink') 'Tab 可聚焦到登录链接'
    [Windows.Forms.SendKeys]::SendWait('{ENTER}')
    $deadline = (Get-Date).AddSeconds(5)
    do { Start-Sleep -Milliseconds 150; $login = Find-Window '登录管理平台' } while ($login -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline)
    Assert-Preview ($login -ne [IntPtr]::Zero -and (Find-Window '设置') -eq [IntPtr]::Zero) "回车直接打开授权窗口（焦点 $focusId）"
    Invoke-Element (Find-Id 'CloudLoginLink')
    Assert-Preview ((Find-Window '登录管理平台') -eq $login) '重复登录激活原授权窗口'
    $settings = Open-Settings
    Close-TestWindow $settings
    Assert-Preview ((Find-Window '登录管理平台') -eq $login) '关闭设置后授权窗口仍然打开'
    Close-TestWindow $login
    Switch-Root $picker
    $edit = (Find-Id 'CloudSerial').FindFirst([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Edit))
    $serial = $edit.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value
    Assert-Preview ($serial -eq 'CLOUD-AUTH-TEST' -and [bool](Find-Id 'CloudLoginLink')) '取消后保留序列号和登录入口'
    Invoke-Element (Find-Id 'CloudLoginLink')
    Assert-Preview ((Find-Window '登录管理平台') -ne [IntPtr]::Zero) '原地重试可再次打开授权窗口'
    Close-TestWindow $picker
    Assert-Preview ((Find-Window '登录管理平台') -eq [IntPtr]::Zero) '关闭发起授权的小窗后取消授权'
} finally {
    try { Stop-Preview } finally {
        if ($AllScales) { [DisplayAcceptance]::RestoreDpi($originalDpi) }
        [Windows.Forms.Cursor]::Position = $originalCursor
        if ($clipboard) { [Windows.Forms.Clipboard]::SetDataObject($clipboard,$false,10,100) } else { [Windows.Forms.Clipboard]::Clear() }
        @{checks=$script:Checks.ToArray();untested=$untested.ToArray()} | ConvertTo-Json | Set-Content (Join-Path $OutputDirectory 'checks.json') -Encoding utf8
        if ($AllScales -and [DisplayAcceptance]::ReadDpi().Current -ne $originalDpi.Current) { throw '请检查显示器缩放是否已恢复。' }
    }
}
