param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/ticket-comparison-update-test/ui"
)

# 复用原生 UIA 与截图工具；运行配置使用本次独立目录，更新窗口仅用显式预览材料。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
. ([scriptblock]::Create($helpers.Substring(0, $boundary))) $Executable $Output
function Wait-Check([scriptblock]$Condition, [string]$Message) {
    $until = (Get-Date).AddSeconds(12)
    do { if (& $Condition) { Assert-Preview $true $Message; return }; Start-Sleep -Milliseconds 100 } while ((Get-Date) -lt $until)
    throw $Message
}
function Select-Comparison([string]$Name) {
    Set-SettingsChoice 'TicketComparisonMode' $Name
    Wait-Check { (Find-Id 'TicketComparisonMode').Current.Name -eq "接待比较范围：$Name" -and (Find-Id 'TicketComparisonMode').Current.IsEnabled } '比较选择已保存'
    Scroll-TicketOptions
}

function Scroll-TicketOptions {
    $scroll = (Find-Id 'SettingsScroll').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    if ($scroll.Current.VerticallyScrollable) { $scroll.SetScrollPercent(-1,100) }
    Start-Sleep -Milliseconds 200
}
function Assert-TicketLayout([string]$Name) {
    $label = (Find-Id 'TicketComparisonLabel').Current.BoundingRectangle
    $combo = (Find-Id 'TicketComparisonMode').Current.BoundingRectangle
    $increase = (Find-Id 'TicketGapIncreaseGlyph').Current.BoundingRectangle
    $window = $script:Root.Current.BoundingRectangle
    Assert-Preview ([Math]::Abs(($label.Top+$label.Height/2)-($combo.Top+$combo.Height/2)) -lt 2) "$Name 比较标签与选择器垂直居中"
    $edge=(Find-Id 'TicketResumeReminder').Current.BoundingRectangle.Right
    Assert-Preview ([Math]::Abs($increase.Right-$edge) -lt 2) "$Name 加号可见边缘与开关对齐"
    Assert-Preview ($window.Height -le 360) "$Name 展开排除后保持原窗口高度"
    $first = (Find-Id 'ExcludeA1').Current.BoundingRectangle
    $last = (Find-Id 'ExcludeB').Current.BoundingRectangle
    Assert-Preview ([Math]::Abs($first.Top-$last.Top) -lt 2 -and $first.Left -ge $window.Left -and $last.Right -le $window.Right) "$Name 五个班次同排完整显示"
}
function Ticket-GapEditor {
    return (Find-Id 'TicketGap')
}
function Set-TicketGap([string]$Value) {
    $editor = Ticket-GapEditor
    $editor.SetFocus()
    $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Value)
}
function Open-Tickets {
    Switch-Root $script:MainHandle; $script:PreviewHandle=$script:MainHandle
    Invoke-Element (Find-Id 'OpenSettings')
    Wait-Check { (Find-Window '设置') -ne [IntPtr]::Zero } '打开独立设置窗口'
    $script:PreviewHandle=Find-Window '设置'; Switch-Root $script:PreviewHandle
    (Find-Id 'TicketSection').GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Wait-Check { $null -ne (Find-Id 'TicketComparisonMode') } '工单页提供比较范围'
    Scroll-TicketOptions
}
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('ugreen-installer-'+[guid]::NewGuid().ToString('N'))
$data = Join-Path $testRoot 'data'
[void][IO.Directory]::CreateDirectory($data)
$configPath = Join-Path $data 'config.json'
$initial = @{watch_dirs=@();close_to_tray=$false;monitor_enabled=$false;autostart=$false;hotkey_enabled=$false;update_check=$false;tool_store_url='';open_mode='none'} | ConvertTo-Json
[IO.File]::WriteAllText($configPath,$initial,(New-Object Text.UTF8Encoding $false))
try {
    Start-Preview "--data-dir `"$data`" --installer-test-root `"$testRoot`""
    Open-Tickets
    Assert-Preview ((Find-Id 'TicketComparisonMode').Current.Name -eq '接待比较范围：仅同班次') '旧配置默认仅同班次'
    Assert-Preview ($null -eq (Find-Id 'TicketSave') -and $null -eq (Find-Id 'TicketComparisonStatus')) '阈值无需保存按钮，比较人数不单独占行'
    Invoke-Element (Find-Id 'TicketLogin')
    Wait-Check { $null -ne (Find-Id 'TicketAccountFeedback') -and (Find-Id 'TicketAccountFeedback').Current.Name.Contains('请输入工单账号和密码') } '未填账号密码在表单内提示，不请求远端'
    Assert-Preview ($null -eq (Find-Id 'TicketStatus')) '登录失败不恢复多余标题行'
    Set-TicketGap '12'
    Wait-Check { (Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json).ticket_reminder_gap -eq 12 } '键盘输入不失焦即自动保存'
    Invoke-Element (Find-Id 'TicketGapIncrease')
    Wait-Check { (Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json).ticket_reminder_gap -eq 13 } '内嵌增加按钮立即保存'
    Invoke-Element (Find-Id 'TicketGapDecrease')
    Wait-Check { (Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json).ticket_reminder_gap -eq 12 } '内嵌减少按钮立即保存'
    $plusBounds=(Find-Id 'TicketGapIncrease').Current.BoundingRectangle
    [void][PreviewWindowNative]::SetForegroundWindow($script:PreviewHandle)
    [void][PreviewWindowNative]::MovePointer([int]($plusBounds.Right-2),[int]($plusBounds.Top+$plusBounds.Height/2))
    Start-Sleep -Milliseconds 150
    [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
    [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
    Wait-Check { (Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json).ticket_reminder_gap -eq 13 } '光学对齐后加号最右侧点击区域仍有效'
    Invoke-Element (Find-Id 'TicketGapDecrease')
    Wait-Check { (Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json).ticket_reminder_gap -eq 12 } '真实鼠标增减后恢复阈值'
    (Ticket-GapEditor).SetFocus()
    [System.Windows.Forms.SendKeys]::SendWait('{UP}')
    Wait-Check { (Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json).ticket_reminder_gap -eq 13 } '键盘上键立即增加并保存'
    (Ticket-GapEditor).SetFocus()
    Start-Sleep -Milliseconds 100
    [System.Windows.Forms.SendKeys]::SendWait('{DOWN}')
    Wait-Check { (Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json).ticket_reminder_gap -eq 12 } '键盘下键立即减少并保存'
    Set-TicketGap '0'
    Wait-Check { !(Find-Id 'TicketGapDecrease').Current.IsEnabled } '最小值禁用减少按钮'
    [System.Windows.Forms.SendKeys]::SendWait('{DOWN}')
    Assert-Preview ((Ticket-GapEditor).GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -eq '0') '键盘不能减至负数'
    Wait-Check { (Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json).ticket_reminder_gap -eq 0 } '零值关闭设置立即保存'
    Set-TicketGap '13'; Set-TicketGap '14'; Set-TicketGap '15'
    Wait-Check { (Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json).ticket_reminder_gap -eq 15 } '连续输入保存最后值'
    foreach ($invalid in @('', '-1', '1.5', 'abc', '101')) {
        Set-TicketGap $invalid
        Start-Sleep -Milliseconds 400
        Assert-Preview ((Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json).ticket_reminder_gap -eq 15) "非法输入 $invalid 不写入配置"
        (Find-Id 'TicketComparisonMode').SetFocus()
        Wait-Check { (Ticket-GapEditor).GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -eq '15' } '非法输入失焦恢复成功值'
    }
    Set-TicketGap '100'
    Wait-Check { (Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json).ticket_reminder_gap -eq 100 } '阈值上限100可自动保存'
    Assert-Preview (!(Find-Id 'TicketGapIncrease').Current.IsEnabled) '最大值禁用增加按钮'
    [System.Windows.Forms.SendKeys]::SendWait('{UP}')
    Assert-Preview ((Ticket-GapEditor).GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -eq '100') '键盘不能超过上限100'
    Save-Preview 'gap-maximum'
    Set-TicketGap '4'
    # 300ms 到期前关闭，最后有效值仍须保存。
    $script:Root.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    Wait-Check { (Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json).ticket_reminder_gap -eq 4 } '关闭设置前提交最后有效输入'
    Open-Tickets
    Assert-Preview ((Ticket-GapEditor).GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -eq '4') '重新打开恢复已保存阈值'
    Select-Comparison '自定义排除'
    Wait-Check { (Get-Content -LiteralPath $configPath -Raw|ConvertFrom-Json).ticket_comparison_mode -eq 'exclude_shifts' } '比较模式通过真实核心立即保存'
    foreach($id in @('ExcludeA1','ExcludeA')) {
        (Find-Id $id).GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
        Wait-Check { (Find-Id $id).Current.IsEnabled } "排除按钮 $id 保存后恢复可用"
    }
    Wait-Check { @((Get-Content -LiteralPath $configPath -Raw|ConvertFrom-Json).ticket_excluded_shifts).Count -eq 2 } '多班次排除已保存'
    Scroll-TicketOptions
    Assert-TicketLayout '正常窗口'
    Save-Preview 'comparison-settings'
    [void][PreviewWindowNative]::SetWindowPos($script:PreviewHandle,[IntPtr]::Zero,0,0,420,350,0x0006)
    Start-Sleep -Milliseconds 300
    Scroll-TicketOptions
    Assert-TicketLayout '窄窗口'
    Save-Preview 'comparison-narrow'
    Select-Comparison '全部在线'
    Assert-Preview ($null -eq (Find-Id 'ExcludeA')) '非自定义模式隐藏排除按钮'
    Select-Comparison '自定义排除'
    Assert-Preview ((Find-Id 'ExcludeA').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) '切换模式保留排除选择'
    # 只阻塞本次测试目录中的配置路径，验证前端和核心保存失败共同回滚。
    $saved = [IO.File]::ReadAllText($configPath)
    Remove-Item -LiteralPath $configPath
    [void][IO.Directory]::CreateDirectory($configPath)
    try {
        Set-TicketGap '9'
        Wait-Check { $null -ne (Find-Id 'TicketFeedback') -and (Find-Id 'TicketFeedback').Current.Name.Contains('保存阈值失败') } '阈值自动保存失败显示原因'
        Wait-Check { (Ticket-GapEditor).GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -eq '4' } '阈值自动保存失败回滚'
        (Find-Id 'ExcludeC').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
        Wait-Check { (Find-Id 'TicketFeedback').Current.Name.Length -gt 0 } '保存失败在工单页显示错误'
        Save-Preview 'comparison-rollback'
        Wait-Check { $null -ne (Find-Id 'ExcludeC') -and (Find-Id 'ExcludeC').Current.IsEnabled } '保存失败后排除按钮恢复可用'
        Assert-Preview ((Find-Id 'ExcludeC').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off) '排除保存失败恢复原勾选'
    } finally { [IO.Directory]::Delete($configPath); [IO.File]::WriteAllText($configPath,$saved) }
    Set-TicketGap '0'
    Stop-Preview
    Wait-Check { (Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json).ticket_reminder_gap -eq 0 } '退出应用等待最后一次阈值保存'
    Start-Preview "--data-dir `"$data`" --installer-test-root `"$testRoot`""
    Open-Tickets
    Assert-Preview ((Ticket-GapEditor).GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -eq '0') '重启保持零值关闭状态'
    Assert-Preview ((Find-Id 'ExcludeA1').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) '重启后恢复比较模式和排除班次'
    Stop-Preview
    Start-Preview '--preview-state=empty --preview-page=tickets --preview-theme=dark'
    $script:PreviewHandle=Find-Window '设置'; Switch-Root $script:PreviewHandle
    Scroll-TicketOptions
    Select-Comparison '自定义排除'
    (Find-Id 'ExcludeB1').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    Scroll-TicketOptions
    Assert-TicketLayout '深色窗口'
    Save-Preview 'comparison-dark'
    Stop-Preview
    foreach($theme in @('light','dark')) {
        Start-Preview "--preview-state=empty --preview-page=update --preview-theme=$theme"
        $script:PreviewHandle=Find-Window '设置'; Switch-Root $script:PreviewHandle
        Invoke-Element (Find-Id 'CheckUpdate')
        Wait-Check { (Find-Window '软件更新') -ne [IntPtr]::Zero } "$theme 独立更新窗口打开"
        $script:PreviewHandle=Find-Window '软件更新'; Switch-Root $script:PreviewHandle
        $candidate = [version]((Find-Id 'UpdateVersion').Current.Name.Replace('发现新版本 ', ''))
        $current = [version]([Diagnostics.FileVersionInfo]::GetVersionInfo($Executable).ProductVersion)
        Assert-Preview ($candidate -gt $current) '更新窗口包含高于当前版本的新版'
        Assert-Preview ((Find-Id 'UpdateNotes').Current.Name.Contains('班次')) '更新窗口完整展示说明'
        Assert-Preview ($null -ne (Find-Id 'StartUpdate') -and $null -ne (Find-Id 'UpdateLater')) '提供立即更新与稍后'
        Save-Preview "update-$theme"
        [void][PreviewWindowNative]::SetWindowPos($script:PreviewHandle,[IntPtr]::Zero,0,0,420,420,0x0006)
        Start-Sleep -Milliseconds 250
        Save-Preview "update-$theme-narrow"
        Invoke-Element (Find-Id 'UpdateLater')
        Wait-Check { (Find-Window '软件更新') -eq [IntPtr]::Zero } '稍后关闭窗口'
        $script:PreviewHandle=Find-Window '设置'; Switch-Root $script:PreviewHandle
        Invoke-Element (Find-Id 'CheckUpdate')
        Wait-Check { (Find-Window '软件更新') -ne [IntPtr]::Zero } '手动检查可以重新打开更新窗口'
        Stop-Preview
    }
    [pscustomobject]@{kind='isolated runtime settings and preview update window';checks=$script:Checks;screenshots=$script:Screenshots;data=$data} |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $OutputDirectory 'results.json') -Encoding UTF8
} finally { Stop-Preview }
