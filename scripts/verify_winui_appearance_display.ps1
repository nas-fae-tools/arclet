param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/appearance-display"
)

# 复用已有显示设置接口；只运行示例界面，始终恢复缩放。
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

try {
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
    Close-Settings
    $completed = $true
} catch {
    try { Save-Preview 'appearance-display-failure' } catch { Write-Output '无法截取显示验收失败的界面' }
    throw
} finally {
    Stop-Preview
    [DisplayAcceptance]::RestoreDpi($originalDpi)
    $restored = ([DisplayAcceptance]::ReadDpi().Current -eq $originalDpi.Current)
    if (!$restored) { throw '显示设置未恢复，请检查缩放设置。' }
    $untested.Add('跨显示器未实测；单屏动态缩放不计为跨屏通过')
    @{checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();completed=$completed;restored=$restored;untested=$untested.ToArray()} |
        ConvertTo-Json -Depth 4 | Set-Content (Join-Path $OutputDirectory 'appearance-display-results.json') -Encoding UTF8
    Write-Output "外观显示验收 $($script:Checks.Count) 项；系统设置已恢复。"
}
