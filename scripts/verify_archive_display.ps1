param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/archive-display"
)

# 复用真实显示接口，验收长名称、最小窗口和两个行内按钮；无分析或正式配置写入。
# 缩放和高对比度在异常及正常结束时均恢复，单屏缩放不计为跨显示器验收。
$displaySource = [IO.File]::ReadAllText("$PSScriptRoot/verify_winui_display.ps1")
$boundary = $displaySource.IndexOf("`ntry {")
$prefix = $displaySource.Substring(0,$boundary).Replace('$PSScriptRoot', $PSScriptRoot)
. ([scriptblock]::Create($prefix)) $Executable $Output

function Assert-ArchiveButtons([string]$Context) {
    $list = Find-Id 'TaskList'
    $viewport = $list.Current.BoundingRectangle
    $analyze = (Find-Id 'AnalyzeArchives').Current.BoundingRectangle
    $select = (Find-Id 'SelectionMode').Current.BoundingRectangle
    Assert-Preview ([Math]::Abs($analyze.Width-32*$scale) -le 1 -and [Math]::Abs($analyze.Height-32*$scale) -le 1 -and [Math]::Abs($select.Width-$analyze.Width) -le 1 -and [Math]::Abs($select.Height-$analyze.Height) -le 1 -and [Math]::Abs($select.Top-$analyze.Top) -le 1 -and [Math]::Abs($select.Left-$analyze.Right-8*$scale) -le 1) "$Context 顶部图标按钮等宽等高，间距为 8"
    $buttonType = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::Button)
    foreach ($name in @('diag_EC661JJ36230BF38_2609141322.tgz','客户资料_2026-10-06_DXP4800_完整系统诊断日志包.tgz')) {
        $task = Find-Task $name
        $task.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
        # 高对比度切换后，虚拟化容器的 UIA 可见性可能晚于画面更新；重新取行并等布局稳定。
        $deadline = (Get-Date).AddSeconds(3)
        do {
            Start-Sleep -Milliseconds 100
            $task = Find-Task $name
            $buttons = @($task.FindAll([System.Windows.Automation.TreeScope]::Descendants,$buttonType) | Where-Object { !$_.Current.IsOffscreen })
        } while ($buttons.Count -ne 2 -and (Get-Date) -lt $deadline)
        $archiveButton = Find-TaskPart $task 'ArchiveTask'
        if ($buttons.Count -ne 2) {
            $task.FindAll([System.Windows.Automation.TreeScope]::Descendants,$buttonType) | ForEach-Object {
                Write-Output "$Context 按钮：$($_.Current.Name)，Offscreen=$($_.Current.IsOffscreen)，Bounds=$($_.Current.BoundingRectangle)"
            }
        }
        Assert-Preview ($buttons.Count -eq 2) "$Context 两个行内按钮直接可见：$name"
        foreach ($button in $buttons) {
            $bounds = $button.Current.BoundingRectangle
            Assert-IconButton $button $button.Current.Name $scale
            Assert-Preview ($bounds.Left -ge $viewport.Left-1 -and $bounds.Right -le $viewport.Right+1 -and $bounds.Top -ge $viewport.Top-1 -and $bounds.Bottom -le $viewport.Bottom+1) "$Context 行内图标按钮完整：$($button.Current.Name)"
        }
        $action = (Find-TaskPart $task 'TaskAction').Current.BoundingRectangle
        $archive = $archiveButton.Current.BoundingRectangle
        if ([Math]::Abs($archive.Left-$analyze.Left) -gt 1 -or [Math]::Abs($action.Right-$select.Right) -gt 1) {
            Write-Output "$Context 对齐坐标：分析=$analyze；选择=$select；任务=$action；归档=$archive"
        }
        Assert-Preview ([Math]::Abs($archive.Left-$analyze.Left) -le 1 -and [Math]::Abs($archive.Right-$analyze.Right) -le 1 -and [Math]::Abs($action.Left-$select.Left) -le 1 -and [Math]::Abs($action.Right-$select.Right) -le 1 -and [Math]::Abs($action.Top-$archive.Top) -le 1 -and [Math]::Abs($action.Left-$archive.Right-8*$scale) -le 1) "$Context 归档在前、报告在后，与顶部两列边界对齐：$name"
        $title = (Find-TaskPart $task 'TaskName').Current.BoundingRectangle
        Assert-Preview ($title.Right -lt ($buttons.Current.BoundingRectangle.Left | Measure-Object -Minimum).Minimum) "$Context 长名称不覆盖操作按钮：$name"
        Assert-Preview ($archiveButton.Current.IsEnabled) "$Context 成功任务支持归档"
    }
    Toggle-Element (Find-Id 'SelectionMode')
    Assert-Preview (!(Find-Id 'ArchiveSelection').Current.IsOffscreen) "$Context 批量归档完整可访问"
    Save-Preview "$Context-main"
    Toggle-Element (Find-Id 'SelectionMode')
    [void](Open-Settings)
    Select-Section '目录管理'
    Assert-SettingsFit '目录管理'
    $scroll = (Find-Id 'SettingsScroll').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $add = (Find-Id 'AddWatchFolder').Current.BoundingRectangle
    $scan = (Find-Id 'ScanWatchFolder').Current.BoundingRectangle
    $cleanup = (Find-Id 'CleanupWatchFolder').Current.BoundingRectangle
    $remove = (Find-Id 'RemoveWatchFolder').Current.BoundingRectangle
    Assert-Preview ([Math]::Abs($scan.Width-32*$scale) -le 1 -and [Math]::Abs($cleanup.Width-$scan.Width) -le 1 -and [Math]::Abs($remove.Width-$scan.Width) -le 1 -and [Math]::Abs($cleanup.Left-$scan.Right-8*$scale) -le 1 -and [Math]::Abs($remove.Left-$cleanup.Right-8*$scale) -le 1) "$Context 监控目录图标操作等宽，间距为 8"
    if ($scroll.Current.VerticallyScrollable) { $scroll.SetScrollPercent(-1,90); Start-Sleep -Milliseconds 250 }
    $choose = (Find-Id 'ChooseArchiveDirectory').Current.BoundingRectangle
    $open = (Find-Id 'OpenArchiveDirectory').Current.BoundingRectangle
    $clear = (Find-Id 'ClearArchiveDirectory').Current.BoundingRectangle
    Assert-Preview ([Math]::Abs($choose.Width-$add.Width) -le 1 -and [Math]::Abs($choose.Right-$add.Right) -le 1 -and [Math]::Abs($open.Width-$scan.Width) -le 1 -and [Math]::Abs($clear.Width-$scan.Width) -le 1 -and [Math]::Abs($clear.Right-$remove.Right) -le 1 -and [Math]::Abs($clear.Left-$open.Right-8*$scale) -le 1) "$Context 归档与监控目录图标按钮等宽，右侧边界对齐"
    Save-Preview "$Context-settings"
    Close-Settings
}

try {
    [DisplayAcceptance]::Contrast(($originalContrast -band (-bnot 1)),$originalScheme)
    foreach ($percent in @(100,150,200)) {
        try { [DisplayAcceptance]::Scale($percent) } catch [NotSupportedException] { $untested.Add("$percent% 显示器不支持，未实测"); continue }
        Start-Sleep -Milliseconds 800
        Start-Preview '--preview-state names --preview-width 560'
        $scale = $percent/100
        Assert-Preview ([PreviewWindowNative]::GetDpiForWindow($script:MainHandle) -eq $percent*96/100) "$percent% 使用真实窗口 DPI"
        [void][PreviewWindowNative]::SetWindowPos($script:MainHandle,[IntPtr]::Zero,0,0,[int](560*$scale),[int](400*$scale),0x0040)
        Start-Sleep -Milliseconds 350
        Assert-ArchiveButtons "archive-$percent"
        Stop-Preview
    }
    [DisplayAcceptance]::Scale(150)
    $scale = 1.5
    Start-Preview '--preview-state names --preview-width 560'
    [DisplayAcceptance]::Contrast(($originalContrast -bor 1),$originalScheme)
    Start-Sleep -Milliseconds 700
    Assert-Preview (([DisplayAcceptance]::ContrastFlags() -band 1) -ne 0) '实际开启高对比度'
    Assert-ArchiveButtons 'archive-high-contrast'
    $completed = $true
} catch {
    try { Save-Preview 'archive-display-failure' } catch { }
    throw
} finally {
    Stop-Preview
    [DisplayAcceptance]::Contrast($originalContrast,$originalScheme)
    [DisplayAcceptance]::RestoreDpi($originalDpi)
    $restored = [DisplayAcceptance]::ContrastFlags() -eq $originalContrast -and [DisplayAcceptance]::ReadDpi().Current -eq $originalDpi.Current
    if (!$restored) { throw '显示设置未恢复，请核对缩放和高对比度。' }
    $untested.Add('跨显示器及 Windows 10 未实测')
    @{checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();completed=$completed;restored=$restored;untested=$untested.ToArray()} |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $OutputDirectory 'archive-display-results.json') -Encoding UTF8
    Write-Output "归档显示验收 $($script:Checks.Count) 项；系统设置已恢复。"
}
