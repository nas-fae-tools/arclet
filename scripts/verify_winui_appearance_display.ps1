param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/appearance-display"
)

# 复用已有显示设置接口；只运行示例界面，始终恢复缩放及高对比度。
$displaySource = [IO.File]::ReadAllText("$PSScriptRoot/verify_winui_display.ps1")
$boundary = $displaySource.IndexOf("`ntry {")
# 动态脚本没有自己的 PSScriptRoot；将嵌套辅助脚本路径固定为本目录。
$displayPrefix = $displaySource.Substring(0,$boundary).Replace('$PSScriptRoot', $PSScriptRoot)
. ([scriptblock]::Create($displayPrefix)) $Executable $Output

function Assert-AppearanceFit([string]$Context) {
    $scroll = Find-Id 'SettingsScroll'
    $viewport = $scroll.Current.BoundingRectangle
    $pattern = $scroll.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    Assert-Preview (!$pattern.Current.HorizontallyScrollable) "$Context 外观无需水平滚动"
    if ($pattern.Current.VerticallyScrollable) { $pattern.SetScrollPercent(-1,0); Start-Sleep -Milliseconds 200 }
    foreach ($id in @('ThemeSystem','ThemeObsidian','ThemeSoftlight','ThemeStarry')) {
        $element = Find-Id $id
        $bounds = $element.Current.BoundingRectangle
        Assert-Preview (!$element.Current.IsOffscreen -and $bounds.Left -ge $viewport.Left-1 -and $bounds.Right -le $viewport.Right+1 -and $bounds.Top -ge $viewport.Top-1 -and $bounds.Bottom -le $viewport.Bottom+1) "$Context 主题卡片完整可访问：$id"
    }
    Save-Preview "$Context-settings"
    if ($pattern.Current.VerticallyScrollable) { $pattern.SetScrollPercent(-1,100); Start-Sleep -Milliseconds 200 }
    foreach ($id in @('ChooseBackground','ResetBackground')) {
        $element = Find-Id $id
        $bounds = $element.Current.BoundingRectangle
        Assert-Preview (!$element.Current.IsOffscreen -and $bounds.Left -ge $viewport.Left-1 -and $bounds.Right -le $viewport.Right+1 -and $bounds.Bottom -le $viewport.Bottom+1) "$Context 背景操作完整可访问：$id"
    }
    Save-Preview "$Context-background"
}
function Wait-Contrast([bool]$Enabled) {
    $deadline = (Get-Date).AddSeconds(15)
    do {
        $active = (Find-Id 'BackgroundStatus').Current.Name -like '*高对比度模式*'
        if ($active -eq $Enabled) { Assert-Preview $true "现有窗口响应高对比度：$Enabled"; return }
        Start-Sleep -Milliseconds 150
    } while ((Get-Date) -lt $deadline)
    throw '现有外观窗口未响应高对比度变化'
}
try {
    [DisplayAcceptance]::Contrast(($originalContrast -band (-bnot 1)),$originalScheme)
    foreach ($percent in @(100,150,200)) {
        try { [DisplayAcceptance]::Scale($percent) } catch [NotSupportedException] { $untested.Add("$percent% 显示器不支持，未实测"); continue }
        Start-Sleep -Milliseconds 800
        foreach ($style in @('obsidian','softlight','starry')) {
            Start-Preview "--preview-style=$style"
            Assert-Preview ([PreviewWindowNative]::GetDpiForWindow($script:MainHandle) -eq ($percent*96/100)) "$style 真实 DPI 为 $percent%"
            Assert-Preview ((Task-Count) -eq 5) "$percent% $style 任务列表保留五项"
            Assert-CaptionAlignment "$percent% $style"
            Save-Preview "$style-$percent-main"
            [void](Open-Settings)
            Select-Section '外观'
            Assert-AppearanceFit "$style-$percent"
            Close-Settings
            Stop-Preview
        }
    }
    # 同一窗口存活期间更改缩放，覆盖图片缩小解码后的重新适配。
    [DisplayAcceptance]::Scale(100)
    Start-Preview '--preview-style=starry'
    [void](Open-Settings)
    Select-Section '外观'
    [DisplayAcceptance]::Scale(150)
    Start-Sleep -Milliseconds 1000
    Assert-Preview ([PreviewWindowNative]::GetDpiForWindow($script:MainHandle) -eq 144 -and [PreviewWindowNative]::GetDpiForWindow($script:PreviewHandle) -eq 144) '两个存活窗口均响应实际 DPI 变化'
    Assert-AppearanceFit 'live-starry-150'
    [DisplayAcceptance]::Contrast(($originalContrast -bor 1),$originalScheme)
    Assert-Preview (([DisplayAcceptance]::ContrastFlags() -band 1) -ne 0) '系统高对比度实际开启'
    Wait-Contrast $true
    foreach ($id in @('ThemeObsidian','ThemeSoftlight','ThemeStarry')) {
        $scroll = (Find-Id 'SettingsScroll').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
        if ($scroll.Current.VerticallyScrollable) { $scroll.SetScrollPercent(-1,0) }
        Toggle-Element (Find-Id $id)
        Assert-Preview ((Find-Id $id).GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) "高对比度保留主题选择：$id"
        Assert-AppearanceFit "contrast-$id"
        Close-Settings
        Save-Preview "contrast-$id-main"
        [void](Open-Settings)
        Select-Section '外观'
    }
    [DisplayAcceptance]::Contrast(($originalContrast -band (-bnot 1)),$originalScheme)
    Wait-Contrast $false
    Assert-Preview ((Find-Id 'ThemeStarry').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) '退出高对比度恢复原主题选择'
    Assert-AppearanceFit 'restored-starry'
    Close-Settings
    Save-Preview 'restored-starry-main'
    $completed = $true
} catch {
    try { Save-Preview 'appearance-display-failure' } catch { Write-Output '无法截取显示验收失败的界面' }
    throw
} finally {
    Stop-Preview
    [DisplayAcceptance]::Contrast($originalContrast,$originalScheme)
    [DisplayAcceptance]::RestoreDpi($originalDpi)
    $restored = ([DisplayAcceptance]::ContrastFlags() -eq $originalContrast) -and ([DisplayAcceptance]::ReadDpi().Current -eq $originalDpi.Current)
    if (!$restored) { throw '显示设置未恢复，请检查缩放和高对比度设置。' }
    $untested.Add('跨显示器未实测；单屏动态缩放不计为跨屏通过')
    @{checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();completed=$completed;restored=$restored;untested=$untested.ToArray()} |
        ConvertTo-Json -Depth 4 | Set-Content (Join-Path $OutputDirectory 'appearance-display-results.json') -Encoding UTF8
    Write-Output "外观显示验收 $($script:Checks.Count) 项；系统设置已恢复。"
}
