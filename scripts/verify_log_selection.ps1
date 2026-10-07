param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/log-selection"
)

# 通过真实鼠标、键盘和系统剪贴板验证跨屏选择；只操作本脚本的示例窗口。
# 剪贴板结束后恢复，不输出或保存用户原有剪贴板内容。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
. ([scriptblock]::Create($helpers.Substring(0,$boundary))) $Executable $Output
Add-Type -AssemblyName System.Windows.Forms
$clipboard = [System.Windows.Forms.Clipboard]::GetDataObject()

function Log-Selection {
    $pattern = (Find-Id 'RunLog').GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
    $selection = $pattern.GetSelection()
    if ($selection.Count -eq 0) { return '' }
    return $selection[0].GetText(-1)
}
function Log-Normalize([string]$Text) { return $Text.Replace("`r`n","`n").Replace("`r","`n").TrimEnd("`n") }
function Log-Key([byte]$Key) {
    [PreviewWindowNative]::keybd_event(0x11,0,0,[UIntPtr]::Zero)
    Send-PreviewKey $Key
    [PreviewWindowNative]::keybd_event(0x11,0,2,[UIntPtr]::Zero)
}
function Drag-Log([bool]$Down) {
    $element = Find-Id 'RunLog'
    $rect = $element.Current.BoundingRectangle
    $start = $(if ($Down) { $rect.Top+12 } else { $rect.Bottom-12 })
    $end = $(if ($Down) { $rect.Bottom+24 } else { $rect.Top-24 })
    # 可见鼠标验收期间抬高本窗口，防止其他应用覆盖拖选区域。
    [void][PreviewWindowNative]::SetWindowPos($script:MainHandle,[IntPtr](-1),0,0,0,0,0x13)
    $element.SetFocus()
    [void][PreviewWindowNative]::SetForegroundWindow($script:MainHandle)
    [void][PreviewWindowNative]::MovePointer([int]($rect.Left+70),[int]$start)
    Start-Sleep -Milliseconds 80
    [PreviewWindowNative]::mouse_event(0x02,0,0,0,[UIntPtr]::Zero)
    try {
        [void][PreviewWindowNative]::MovePointer([int]($rect.Left+160),[int]$end)
        Start-Sleep -Milliseconds 2400
    } finally {
        [PreviewWindowNative]::mouse_event(0x04,0,0,0,[UIntPtr]::Zero)
        [void][PreviewWindowNative]::SetWindowPos($script:MainHandle,[IntPtr](-2),0,0,0,0,0x13)
    }
    Start-Sleep -Milliseconds 250
}
function Add-LogFixture {
    Set-MonitorMenu $true
    Invoke-Element (Find-Id 'ToggleMonitor')
    Set-MonitorMenu $false
}

try {
    Start-Preview '--preview-theme light'
    Set-LogExpanded $true
    foreach ($i in 1..12) { Add-LogFixture }
    $log = Find-Id 'RunLog'
    $text = $log.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
    $full = $text.DocumentRange.GetText(-1)
    $scroll = Get-LogScroll
    $auto = Find-Id 'LogAutoScroll'
    Assert-Preview ($auto.Current.BoundingRectangle.Bottom -le $log.Current.BoundingRectangle.Top -and $auto.Current.BoundingRectangle.Top -lt (Find-Id 'RunLogPanel').Current.BoundingRectangle.Top+40) '自动滚动位于日志标题行，不占内容行'
    Assert-Preview $scroll.Current.VerticallyScrollable '只读日志使用原生滚动区域'
    Save-Preview '01-header'

    # 真正点击标题里的开关，不能触发父级展开/收起。
    $rect = $auto.Current.BoundingRectangle
    [void][PreviewWindowNative]::MovePointer([int]($rect.Left+$rect.Width/2),[int]($rect.Top+$rect.Height/2))
    [PreviewWindowNative]::mouse_event(0x02,0,0,0,[UIntPtr]::Zero)
    [PreviewWindowNative]::mouse_event(0x04,0,0,0,[UIntPtr]::Zero)
    Start-Sleep -Milliseconds 250
    Assert-Preview ($auto.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off -and (Find-Id 'RunLogPanel').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Current.ExpandCollapseState -eq [System.Windows.Automation.ExpandCollapseState]::Expanded) '点击标题开关只切换跟随，不收起日志'
    Toggle-Element $auto
    $scroll.SetScrollPercent(-1,0)
    Drag-Log $true
    Save-Preview '02-drag-down'
    Write-Output "向下拖选：滚动 $($scroll.Current.VerticalScrollPercent)，选择 $((Log-Selection).Length) 字符。"
    Assert-Preview ($scroll.Current.VerticalScrollPercent -gt 25 -and (Log-Selection).Length -gt 100) '向下拖出边缘自动滚动并扩展文本选择'
    $selected = Log-Selection
    Log-Key 0x43
    Assert-Preview ((Log-Normalize ([System.Windows.Forms.Clipboard]::GetText())) -eq (Log-Normalize $selected)) 'Ctrl+C 完整复制跨屏选择内容'

    $scroll.SetScrollPercent(-1,100)
    Start-Sleep -Milliseconds 250
    Drag-Log $false
    Save-Preview '03-drag-up'
    Write-Output "向上拖选：滚动 $($scroll.Current.VerticalScrollPercent)，选择 $((Log-Selection).Length) 字符。"
    Assert-Preview ($scroll.Current.VerticalScrollPercent -lt 75 -and (Log-Selection).Length -gt 100) '向上拖出边缘自动滚动并扩展文本选择'
    $selected = Log-Selection
    Log-Key 0x43
    Assert-Preview ((Log-Normalize ([System.Windows.Forms.Clipboard]::GetText())) -eq (Log-Normalize $selected)) '向上跨屏选择同样完整复制'
    $position = $scroll.Current.VerticalScrollPercent
    Add-LogFixture
    Assert-Preview ((Log-Selection) -eq $selected -and [Math]::Abs($scroll.Current.VerticalScrollPercent-$position) -lt 5) '选中时新增日志保留选择和阅读位置，暂缓自动跟随'

    $log.SetFocus()
    Log-Key 0x41
    Log-Key 0x43
    $updated = $text.DocumentRange.GetText(-1)
    Assert-Preview ((Log-Normalize ([System.Windows.Forms.Clipboard]::GetText())) -eq (Log-Normalize $updated) -and $updated.Length -gt $full.Length) 'Ctrl+A 和 Ctrl+C 可复制完整日志，包括选择期间新增内容'
    Send-PreviewKey 0x58
    Assert-Preview ($text.DocumentRange.GetText(-1) -eq $updated) '日志保持只读，键盘不能改写内容'
    $caret = $text.DocumentRange.Clone()
    $caret.MoveEndpointByRange([System.Windows.Automation.Text.TextPatternRangeEndpoint]::End,$caret,[System.Windows.Automation.Text.TextPatternRangeEndpoint]::Start)
    $caret.Select()
    Add-LogFixture
    Assert-Preview ($scroll.Current.VerticalScrollPercent -gt 99 -and (Log-Selection).Length -eq 0) '清除选择后恢复跟随最新日志'
    Start-Preview '--preview-theme dark'
    Set-LogExpanded $true
    Save-Preview '04-dark-header'
    $completed = $true
} finally {
    try {
        if ($clipboard) { [System.Windows.Forms.Clipboard]::SetDataObject($clipboard,$true) }
        else { [System.Windows.Forms.Clipboard]::Clear() }
    } catch { Write-Output '未能恢复剪贴板，测试日志内容仍在剪贴板中。' }
    @{status=$(if ($completed) {'passed'} else {'incomplete'});checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray()} |
        ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'log-selection-results.json') -Encoding UTF8
    Stop-Preview
    Write-Output "日志选择验收 $($script:Checks.Count) 项。"
}
