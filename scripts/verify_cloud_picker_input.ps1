param([string]$Executable = "$PSScriptRoot/../dev-data/winui-preview/app/UGREEN-NasDiag.exe", [string]$Output = "$PSScriptRoot/../dev-data/cloud-picker-input")

$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
. ([scriptblock]::Create($helpers.Substring(0,$helpers.IndexOf("`ntry {")))) $Executable $Output
$clipboard = [Windows.Forms.Clipboard]::GetDataObject()
$originalCursor = [Windows.Forms.Cursor]::Position
function Open-Picker {
    Switch-Root $script:MainHandle
    Invoke-Element (Find-Id 'CloudLogs')
    Switch-Root (Find-Window '云端日志')
    [void][PreviewWindowNative]::SetForegroundWindow($script:PreviewHandle)
    Start-Sleep -Milliseconds 250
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
    Open-Picker
    Assert-Preview (!(Find-Id 'CloudLatest') -and !(Find-Id 'CloudQuery') -and !(Find-Name '上传开始日期') -and (Serial-Value) -eq '') '首屏只有空序列号输入框'
    [Windows.Forms.Clipboard]::SetText('  CLOUD-TEST-A  ')
    Send-PickerKeys '^v'
    Assert-Preview ((Serial-Value) -eq 'CLOUD-TEST-A' -and [bool](Find-Id 'CloudLogList')) '自动聚焦后直接粘贴，去除空白并展开结果'
    (Serial-Editor).SetFocus()
    Send-PickerKeys '^a'
    [Windows.Forms.Clipboard]::SetText('CLOUD-TEST-B')
    [Windows.Forms.SendKeys]::SendWait('+{INSERT}')
    $deadline = (Get-Date).AddSeconds(3)
    while (((Serial-Value) -ne 'CLOUD-TEST-B' -or !(Find-Id 'CloudLogList')) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 80 }
    Assert-Preview ((Serial-Value) -eq 'CLOUD-TEST-B' -and [bool](Find-Id 'CloudLogList')) "Shift+Insert 切换设备并查询，输入为 $(Serial-Value)，焦点 $([Windows.Automation.AutomationElement]::FocusedElement.Current.AutomationId)，剪贴板为样本 B $([Windows.Forms.Clipboard]::GetText() -eq 'CLOUD-TEST-B')"
    Toggle-Element (Find-Id 'CloudSelectAll')
    [void][PreviewWindowNative]::PostMessageW($script:PreviewHandle,0x10,[UIntPtr]::Zero,[IntPtr]::Zero)
    Start-Sleep -Milliseconds 250
    Open-Picker
    Assert-Preview ((Serial-Value) -eq 'CLOUD-TEST-B' -and (Find-Id 'CloudDownload').Current.IsEnabled) '手动关闭后恢复序列号、结果和勾选'
    Send-PickerKeys '{ENTER}'
    Assert-Preview ((Find-Window '云端日志') -eq [IntPtr]::Zero) '展开列表时输入框回车仍交接最新日志并关闭'
    Open-Picker
    Assert-Preview ((Serial-Value) -eq '' -and !(Find-Id 'CloudLogList') -and !(Find-Name '上传开始日期')) '成功交接后重开为空输入框'
    Send-PickerKeys '{DOWN}'
    Assert-Preview ([bool](Find-Name 'CLOUD-TEST-B')) '历史可找回刚使用的序列号'
    Send-PickerKeys '{DOWN}'
    Send-PickerKeys '{ENTER}'
    Assert-Preview ((Serial-Value) -eq 'CLOUD-TEST-B' -and [bool](Find-Id 'CloudLogList')) '历史首项为上次设备，选中只查询'
    Toggle-Element (Find-Id 'CloudSelectAll')
    Invoke-Element (Find-Id 'CloudDownload')
    Open-Picker
    Assert-Preview ((Serial-Value) -eq '' -and !(Find-Name '上传开始日期')) '下载所选成功交接后同样清空'
    Send-PickerKeys '^v'
    Send-PickerKeys '^a'
    Send-PickerKeys '{BACKSPACE}'
    Assert-Preview ((Serial-Value) -eq '' -and !(Find-Name '上传开始日期') -and !(Find-Id 'CloudLogList')) '清空序列号后筛选和结果自动收起'
} finally {
    Stop-Preview
    [Windows.Forms.Cursor]::Position = $originalCursor
    $script:Checks | ConvertTo-Json | Set-Content (Join-Path $OutputDirectory 'checks.json') -Encoding utf8
    if ($clipboard) { [Windows.Forms.Clipboard]::SetDataObject($clipboard,$false,10,100) } else { [Windows.Forms.Clipboard]::Clear() }
}
