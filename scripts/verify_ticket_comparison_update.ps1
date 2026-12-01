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
    $save = (Find-Id 'TicketSave').Current.BoundingRectangle
    $window = $script:Root.Current.BoundingRectangle
    Assert-Preview ([Math]::Abs(($label.Top+$label.Height/2)-($combo.Top+$combo.Height/2)) -lt 2) "$Name 比较标签与选择器垂直居中"
    Assert-Preview ([Math]::Abs($combo.Right-$save.Right) -lt 2) "$Name 选择器与保存按钮右侧对齐"
    Assert-Preview ($window.Height -le 360) "$Name 展开排除后保持原窗口高度"
    $first = (Find-Id 'ExcludeA1').Current.BoundingRectangle
    $last = (Find-Id 'ExcludeB').Current.BoundingRectangle
    Assert-Preview ([Math]::Abs($first.Top-$last.Top) -lt 2 -and $first.Left -ge $window.Left -and $last.Right -le $window.Right) "$Name 五个班次同排完整显示"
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
$data = Join-Path $OutputDirectory ('data-'+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($data)
$configPath = Join-Path $data 'config.json'
$initial = @{watch_dirs=@();close_to_tray=$false;monitor_enabled=$false;autostart=$false;hotkey_enabled=$false;update_check=$false;tool_store_url='';open_mode='none'} | ConvertTo-Json
[IO.File]::WriteAllText($configPath,$initial,(New-Object Text.UTF8Encoding $false))
try {
    Start-Preview "--data-dir `"$data`""
    Open-Tickets
    Assert-Preview ((Find-Id 'TicketComparisonMode').Current.Name -eq '接待比较范围：仅同班次') '旧配置默认仅同班次'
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
        (Find-Id 'ExcludeC').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
        Wait-Check { (Find-Id 'TicketFeedback').Current.Name.Length -gt 0 } '保存失败在工单页显示错误'
        Save-Preview 'comparison-rollback'
        Wait-Check { $null -ne (Find-Id 'ExcludeC') -and (Find-Id 'ExcludeC').Current.IsEnabled } '保存失败后排除按钮恢复可用'
        Assert-Preview ((Find-Id 'ExcludeC').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off) '排除保存失败恢复原勾选'
    } finally { [IO.Directory]::Delete($configPath); [IO.File]::WriteAllText($configPath,$saved) }
    Stop-Preview
    Start-Preview "--data-dir `"$data`""
    Open-Tickets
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
