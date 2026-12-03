param([string]$Executable = "$PSScriptRoot/../dev-data/winui-preview/app/UGREEN-NasDiag.exe", [string]$Output = "$PSScriptRoot/../dev-data/cloud-picker-input")

$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
. ([scriptblock]::Create($helpers.Substring(0,$helpers.IndexOf("`ntry {")))) $Executable $Output
$clipboard = [Windows.Forms.Clipboard]::GetDataObject()
$originalCursor = [Windows.Forms.Cursor]::Position
function Focus-Picker {
    $picker = Find-Window '云端日志'
    if (![PreviewWindowNative]::IsWindowVisible($picker)) { throw '云端日志小窗未打开' }
    Switch-Root $picker
    [void][PreviewWindowNative]::SetForegroundWindow($script:PreviewHandle)
    Start-Sleep -Milliseconds 250
}
function Open-Picker {
    Switch-Root $script:MainHandle
    Invoke-Element (Find-Id 'CloudLogs')
    Focus-Picker
}
function Point-ToBall {
    $ball = [PreviewWindowNative]::FindTopWindow([uint32]$script:PreviewProcess.Id,'','NasDiagFloatingBall_')
    if (![PreviewWindowNative]::IsWindowVisible($ball)) { throw '测试悬浮球未显示' }
    $bounds = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($ball,[ref]$bounds)
    [void][PreviewWindowNative]::MovePointer([int](($bounds.Left+$bounds.Right)/2),[int](($bounds.Top+$bounds.Bottom)/2))
    Start-Sleep -Milliseconds 100
}
function Assert-BackgroundDownload([string]$Source) {
    $deadline = (Get-Date).AddSeconds(3)
    do {
        $pickerClosed = ![PreviewWindowNative]::IsWindowVisible((Find-Window '云端日志'))
        $mainHidden = ![PreviewWindowNative]::IsWindowVisible($script:MainHandle)
        $processRunning = !$script:PreviewProcess.HasExited
        if ($pickerClosed -and $mainHidden -or !$processRunning) { break }
        Start-Sleep -Milliseconds 80
    } while ((Get-Date) -lt $deadline)
    Assert-Preview ($pickerClosed -and $mainHidden -and $processRunning) "$Source 交接后小窗关闭 ($pickerClosed)、主窗隐藏 ($mainHidden)、进程继续运行 ($processRunning)"
}
function Send-PickerKeys([string]$Keys) {
    [void][PreviewWindowNative]::SetForegroundWindow($script:PreviewHandle)
    [Windows.Forms.SendKeys]::SendWait($Keys)
    Start-Sleep -Milliseconds 250
}
function Serial-Editor {
    $editType = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Edit)
    (Find-Id 'CloudSerial').FindFirst([Windows.Automation.TreeScope]::Descendants,$editType)
}
function Serial-Value { (Serial-Editor).GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value }
try {
    Start-Preview "--data-dir `"$(Join-Path $OutputDirectory ([guid]::NewGuid()))`""
    [void](Open-Settings)
    Select-Section '常规'
    Invoke-Element (Find-Id 'CloseMode')
    Toggle-Element (Find-Id 'SettingsCloseMode1')
    Assert-Preview ((Find-Id 'CloseMode').Current.Name -eq '关闭窗口时：退出软件') '测试实例已设置关闭窗口时退出软件'
    Close-Settings
    Open-Picker
    Assert-Preview (!(Find-Id 'CloudLatest') -and !(Find-Id 'CloudQuery') -and !(Find-Name '上传开始日期') -and (Serial-Value) -eq '') '首屏只有空序列号输入框'
    [Windows.Forms.Clipboard]::SetText('  CLOUD-TEST-A  ')
    Start-Sleep -Milliseconds 200
    Send-PickerKeys '^v'
    Assert-Preview ((Serial-Value) -eq 'CLOUD-TEST-A' -and [bool](Find-Id 'CloudLogList')) '自动聚焦后直接粘贴，去除空白并展开结果'
    (Serial-Editor).SetFocus()
    Send-PickerKeys '^a'
    [Windows.Forms.Clipboard]::SetText('CLOUD-TEST-B')
    Start-Sleep -Milliseconds 200
    [Windows.Forms.SendKeys]::SendWait('+{INSERT}')
    $deadline = (Get-Date).AddSeconds(3)
    while (((Serial-Value) -ne 'CLOUD-TEST-B' -or !(Find-Id 'CloudLogList')) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 80 }
    Assert-Preview ((Serial-Value) -eq 'CLOUD-TEST-B' -and [bool](Find-Id 'CloudLogList')) "Shift+Insert 切换设备并查询，输入为 $(Serial-Value)，焦点 $([Windows.Automation.AutomationElement]::FocusedElement.Current.AutomationId)，剪贴板为样本 B $([Windows.Forms.Clipboard]::GetText() -eq 'CLOUD-TEST-B')"
    Toggle-Element (Find-Id 'CloudSelectAll')
    [void][PreviewWindowNative]::PostMessageW($script:PreviewHandle,0x10,[UIntPtr]::Zero,[IntPtr]::Zero)
    Start-Sleep -Milliseconds 250
    Open-Picker
    Assert-Preview ((Serial-Value) -eq 'CLOUD-TEST-B' -and (Find-Id 'CloudDownload').Current.IsEnabled) '手动关闭后恢复序列号、结果和勾选'
    (Serial-Editor).SetFocus()
    Send-PickerKeys '{ENTER}'
    Assert-BackgroundDownload '主窗口入口回车下载最新日志'
    Point-ToBall
    [PreviewWindowNative]::mouse_event(8,0,0,0,[UIntPtr]::Zero)
    [PreviewWindowNative]::mouse_event(16,0,0,0,[UIntPtr]::Zero)
    Start-Sleep -Milliseconds 300
    $menu = [PreviewWindowNative]::FindTopWindow([uint32]$script:PreviewProcess.Id,'','#32768')
    if (![PreviewWindowNative]::IsWindowVisible($menu)) { throw '悬浮球右键菜单未打开' }
    $bounds = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($menu,[ref]$bounds)
    [void][PreviewWindowNative]::MovePointer([int](($bounds.Left+$bounds.Right)/2),[int](($bounds.Top+$bounds.Bottom)/2))
    [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
    [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
    Start-Sleep -Milliseconds 350
    Focus-Picker
    Assert-Preview ((Serial-Value) -eq '' -and !(Find-Id 'CloudLogList') -and !(Find-Name '上传开始日期')) '成功交接后重开为空输入框'
    Send-PickerKeys '{DOWN}'
    Assert-Preview ([bool](Find-Name 'CLOUD-TEST-B')) '历史可找回刚使用的序列号'
    Send-PickerKeys '{DOWN}'
    Send-PickerKeys '{ENTER}'
    Assert-Preview ((Serial-Value) -eq 'CLOUD-TEST-B' -and [bool](Find-Id 'CloudLogList')) '历史首项为上次设备，选中只查询'
    Toggle-Element (Find-Id 'CloudSelectAll')
    Invoke-Element (Find-Id 'CloudDownload')
    Assert-BackgroundDownload '悬浮球入口下载所选'
    Point-ToBall
    [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
    [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
    Start-Sleep -Milliseconds 350
    Assert-Preview ([PreviewWindowNative]::IsWindowVisible($script:MainHandle)) '单击悬浮球恢复主窗口'
    Open-Picker
    Assert-Preview ((Serial-Value) -eq '' -and !(Find-Name '上传开始日期')) '下载所选成功交接后同样清空'
    Send-PickerKeys '^v'
    Send-PickerKeys '^a'
    Send-PickerKeys '{BACKSPACE}'
    Assert-Preview ((Serial-Value) -eq '' -and !(Find-Name '上传开始日期') -and !(Find-Id 'CloudLogList')) '清空序列号后筛选和结果自动收起'
    [void][PreviewWindowNative]::PostMessageW($script:PreviewHandle,0x10,[UIntPtr]::Zero,[IntPtr]::Zero)
    Start-Sleep -Milliseconds 250
    [void](Open-Settings)
    Select-Section '常规'
    Toggle-Element (Find-Id 'FloatingBallSwitch')
    Close-Settings
    Show-TaskMenu (Find-Task 'NAS_003.tgz')
    (Find-Name '同设备日志').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Start-Sleep -Milliseconds 250
    Invoke-Element (Find-Id 'QueryCloudLogs')
    Focus-Picker
    Send-PickerKeys '^v'
    Send-PickerKeys '{ENTER}'
    Assert-BackgroundDownload '任务右键入口在悬浮球关闭时下载'
    $ball = [PreviewWindowNative]::FindTopWindow([uint32]$script:PreviewProcess.Id,'','NasDiagFloatingBall_')
    Assert-Preview (![PreviewWindowNative]::IsWindowVisible($ball)) '后台下载遵循悬浮球关闭设置'
} finally {
    Stop-Preview
    [Windows.Forms.Cursor]::Position = $originalCursor
    $script:Checks | ConvertTo-Json | Set-Content (Join-Path $OutputDirectory 'checks.json') -Encoding utf8
    if ($clipboard) { [Windows.Forms.Clipboard]::SetDataObject($clipboard,$false,10,100) } else { [Windows.Forms.Clipboard]::Clear() }
}
