param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/themes"
)

# 沿用真实外观验收工具和原生文件选择器，仅写本次独立数据目录。
$appearanceSource = [IO.File]::ReadAllText("$PSScriptRoot/verify_winui_appearance.ps1")
$prefix = $appearanceSource.Substring(0,$appearanceSource.IndexOf("`ntry {")).Replace('$PSScriptRoot',$PSScriptRoot)
. ([scriptblock]::Create($prefix)) $Executable $Output
Add-Type -AssemblyName System.IO.Compression.FileSystem
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.Windows.Forms
$ballSource = [IO.File]::ReadAllText("$PSScriptRoot/verify_floating_ball.ps1")
$accessibilityCode = [regex]::Match($ballSource,"(?s)public static class BallAccessibilityNative.*?(?=\r?\n'@)").Value
Add-Type ('using System; using System.Runtime.InteropServices; ' + $accessibilityCode)
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ThemeCaptureNative {
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int command);
}
'@
$data = Join-Path $OutputDirectory ('data-' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($data)
$config = Join-Path $data 'config.json'
$backup = Join-Path $data 'config-backup.json'
$kit = Join-Path (Split-Path $PreviewExe) 'Assets/ThemeKit'
$initial = @{watch_dirs=@();ui_theme='obsidian';close_to_tray=$false;autostart=$false;hotkey_enabled=$false;clean_enabled=$false;update_check=$false;ui_background_transparency=80}
[IO.File]::WriteAllText($config,($initial | ConvertTo-Json),[Text.UTF8Encoding]::new($false))
function Read-ThemeConfig { Get-Content -LiteralPath $config -Raw -Encoding UTF8 | ConvertFrom-Json }
function Theme-Card([string]$Id) {
    Scroll-Appearance $true
    $card = Find-Id ('Theme_' + $Id.Substring(8))
    if ($card.Current.IsOffscreen) {
        $scroll = (Find-Id 'SettingsScroll').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
        $scroll.SetScrollPercent(-1,40); Start-Sleep -Milliseconds 200
    }
    return $card
}
function Theme-Delete([string]$Id) {
    [void](Theme-Card $Id)
    return Find-Id ('DeleteTheme_' + $Id.Substring(8))
}
function Set-Transparency([int]$Value) {
    Scroll-Appearance $true
    (Find-Id 'BackgroundTransparency').GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern).SetValue($Value)
}
function Check-Pixel([string]$Name, [int]$X, [int]$Y, [Drawing.Color]$Expected) {
    Save-Preview $Name
    $bitmap = [Drawing.Bitmap]::new((Join-Path $OutputDirectory ($Name+'.png')))
    try {
        $actual = $bitmap.GetPixel($X,$Y)
        Assert-Preview ([Math]::Abs($actual.R-$Expected.R)+[Math]::Abs($actual.G-$Expected.G)+[Math]::Abs($actual.B-$Expected.B) -le 8) "$Name 图片层实拍RGB符合透明度端点 ($($actual.R),$($actual.G),$($actual.B))"
    } finally { $bitmap.Dispose() }
}
$clipboard = [Windows.Forms.Clipboard]::GetDataObject()
$completed = $false
try {
    Start-Preview "--data-dir `"$data`""
    $settingsHandle = Open-Settings; Select-Section '外观'
    Wait-Appearance { (Find-Id 'ImportTheme').Current.IsEnabled } '主题导入等待核心就绪'
    Select-BackgroundFile (Join-Path $kit 'full-example.ugtheme') 'ImportTheme'
    Wait-Appearance { (Find-Id 'SettingsFeedback').Current.Name -like '*已导入*' } '真实选择器完整主题包导入成功'
    Assert-Preview ((Read-ThemeConfig).ui_theme -eq 'obsidian') '导入只添加卡片，不自动应用'
    $directory = @(Get-ChildItem -LiteralPath (Join-Path $data 'themes') -Directory | Where-Object {$_.Name -match '^[a-f0-9]{32}$'})[0]
    $packageId = 'package:' + $directory.Name
    (Theme-Delete $packageId).SetFocus(); Send-PreviewKey 0x20
    Wait-Appearance { [bool](Find-Name '删除主题？') } '深色外观下键盘打开主题删除确认'
    Assert-Preview ((Read-ThemeConfig).ui_theme -eq 'obsidian') '点击删除按钮不会应用主题'
    Wait-Appearance { [Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq '取消' } '主题删除确认默认聚焦取消'
    Save-Preview 'theme-delete-dark-confirm'
    Send-PreviewKey 0x1B
    Wait-Appearance { (Find-Id ('DeleteTheme_' + $packageId.Substring(8))).Current.HasKeyboardFocus } 'Esc取消删除并恢复按钮焦点'
    Assert-Preview (Test-Path -LiteralPath $directory.FullName) '取消删除保留主题目录'
    Toggle-Element (Theme-Card $packageId)
    Wait-Appearance { (Read-ThemeConfig).ui_theme -eq $packageId } '点击导入卡片实际保存程序主题ID'
    Assert-Preview ((Theme-Card $packageId).GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) '导入卡片正确选中'
    Scroll-Appearance $false; Save-Preview 'imported-theme-card'
    [void][ThemeCaptureNative]::ShowWindow($settingsHandle,0)
    Switch-Root $script:MainHandle; Save-Preview 'imported-theme-main'
    Check-Pixel 'package-accent-button' 226 270 ([Drawing.Color]::FromArgb(176,59,103))
    [void][ThemeCaptureNative]::ShowWindow($settingsHandle,4); Switch-Root $settingsHandle

    # 纯色图片使两窗口端点的实际像素可验证，不以配置成功代替视觉同步。
    $background = Join-Path $data '端点背景.png'
    $image = [Drawing.Bitmap]::new(16,16); $graphics = [Drawing.Graphics]::FromImage($image)
    $blue = [Drawing.Color]::FromArgb(34,80,210)
    $graphics.Clear($blue); $image.Save($background,[Drawing.Imaging.ImageFormat]::Png); $graphics.Dispose(); $image.Dispose()
    Select-BackgroundFile $background
    Wait-Appearance { [bool](Read-ThemeConfig).ui_background } '自定义背景在导入主题中保存'
    $custom = (Read-ThemeConfig).ui_background
    foreach ($value in @(0,100,37)) {
        Set-Transparency $value
        Wait-Appearance { (Read-ThemeConfig).ui_background_transparency -eq $value } "透明度整数保存：$value"
        if ($value -in @(0,100)) {
            $expected = if($value -eq 0) {$blue} else {[Drawing.Color]::FromArgb(252,247,248)}
            Check-Pixel "settings-transparency-$value" 8 180 $expected
            [void][ThemeCaptureNative]::ShowWindow($settingsHandle,0)
            Switch-Root $script:MainHandle; Check-Pixel "main-transparency-$value" 24 180 $expected
            [void][ThemeCaptureNative]::ShowWindow($settingsHandle,4); Switch-Root $settingsHandle
        }
    }
    $range = (Find-Id 'BackgroundTransparency').GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern)
    for ($i=40;$i -lt 61;$i++) {$range.SetValue($i)}
    Wait-Appearance { (Read-ThemeConfig).ui_background_transparency -eq 60 } '连续操作保留最后一次透明度'
    Move-Item -LiteralPath $config -Destination $backup
    [void][IO.Directory]::CreateDirectory($config)
    Set-Transparency 23
    Wait-Appearance { (Find-Id 'SettingsFeedback').Current.Name -like '*保存设置失败*' } '透明度保存失败显示原因'
    Assert-Preview ((Find-Id 'BackgroundTransparency').GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern).Current.Value -eq 60) '透明度保存失败恢复原值'
    Remove-Item -LiteralPath $config -Force; Move-Item -LiteralPath $backup -Destination $config
    Scroll-Appearance $false; Toggle-Element (Find-Id 'ThemeStarry')
    Wait-Appearance { (Read-ThemeConfig).ui_theme -eq 'starry' } '自定义背景下切到内置主题'
    Assert-Preview ((Read-ThemeConfig).ui_background -eq $custom) '主题切换保留自定义图片'
    Toggle-Element (Theme-Card $packageId)
    Wait-Appearance { (Read-ThemeConfig).ui_theme -eq $packageId } '恢复导入主题'
    Scroll-Appearance $true; Invoke-Element (Find-Id 'ResetBackground')
    Wait-Appearance { ![bool](Read-ThemeConfig).ui_background } '恢复主题背景清除自定义覆盖'
    Assert-Preview (!(Test-Path -LiteralPath (Join-Path $data $custom))) '恢复主题背景清理应用副本，保留原图'
    Save-Preview 'package-background-restored'

    Select-BackgroundFile (Join-Path $kit 'full-example.ugtheme') 'ImportTheme'
    Wait-Appearance { [bool](Find-Name '替换主题？') } '重复主题出现替换确认'
    Invoke-Element (Find-Name '取消')
    Wait-Appearance { (Find-Id 'ImportTheme').Current.IsEnabled } '取消后导入入口恢复'
    Assert-Preview ((Read-ThemeConfig).ui_theme -eq $packageId) '取消替换保留原主题选择'
    Select-BackgroundFile (Join-Path $kit 'full-example.ugtheme') 'ImportTheme'
    Wait-Appearance { [bool](Find-Name '替换主题？') } '再次重复导入可替换'
    Invoke-Element (Find-Name '替换')
    Wait-Appearance { (Find-Id 'SettingsFeedback').Current.Name -like '*已导入*' } '确认替换完成'
    Assert-Preview (@(Get-ChildItem -LiteralPath (Join-Path $data 'themes') -Directory | Where-Object {$_.Name -match '^[a-f0-9]{32}$'}).Count -eq 1) '替换沿用原程序目录ID'

    # 最小AI主题按总提示词生成严格JSON；没有图片生成能力时按教程省略背景。
    $ai = Join-Path $data 'ai-minimal.zip'
    $zip = [IO.Compression.ZipFile]::Open($ai,[IO.Compression.ZipArchiveMode]::Create)
    try {
        $entry = $zip.CreateEntry('theme.json'); $stream = $entry.Open()
        $bytes = [Text.Encoding]::UTF8.GetBytes('{"schema_version":1,"id":"ai-mint-desktop","name":"AI 雨后薄荷","mode":"light","colors":{"accent":"#167D74","background":"#F2F8F5"}}')
        $stream.Write($bytes,0,$bytes.Length); $stream.Dispose()
    } finally { $zip.Dispose() }
    Select-BackgroundFile $ai 'ImportTheme'
    Wait-Appearance { (Find-Id 'SettingsFeedback').Current.Name -like '*已导入*' } '按AI教程生成最小配色ZIP并实际导入'
    $aiDirectory = @(Get-ChildItem -LiteralPath (Join-Path $data 'themes') -Directory | Where-Object {$_.Name -match '^[a-f0-9]{32}$' -and $_.Name -ne $directory.Name})[0]
    $aiId = 'package:' + $aiDirectory.Name
    Toggle-Element (Theme-Card $aiId)
    Wait-Appearance { (Read-ThemeConfig).ui_theme -eq $aiId } 'AI配色卡片可应用，缺省素材保留操作'
    [void][ThemeCaptureNative]::ShowWindow($settingsHandle,0)
    Switch-Root $script:MainHandle; Check-Pixel 'ai-palette-main' 24 180 ([Drawing.Color]::FromArgb(242,248,245))
    [void][ThemeCaptureNative]::ShowWindow($settingsHandle,4); Switch-Root $settingsHandle
    Toggle-Element (Theme-Card $packageId)
    Wait-Appearance { (Read-ThemeConfig).ui_theme -eq $packageId } '最小包与完整包可互相切换'
    Scroll-Appearance $false; Invoke-Element (Find-Id 'AiThemeButton'); Start-Sleep -Milliseconds 200
    Assert-Preview ([bool](Find-Id 'CopyThemePrompt') -and [bool](Find-Id 'OpenThemeGuide') -and [bool](Find-Id 'SaveThemeTemplate')) 'AI浮层只有三个制作操作'
    Save-Preview 'ai-theme-flyout'
    [Windows.Forms.Clipboard]::SetText('theme-test sentinel')
    Invoke-Element (Find-Id 'CopyThemePrompt')
    Wait-Appearance { (Find-Id 'SettingsFeedback').Current.Name -eq '提示词已复制' } '复制提示词显示成功反馈'
    Assert-Preview ((Get-Clipboard -Raw) -eq [IO.File]::ReadAllText((Join-Path $kit 'prompt.txt'))) '复制完整离线总提示词'
    Send-PreviewKey 0x1B; Start-Sleep -Milliseconds 250
    Assert-Preview ((Find-Id 'AiThemeButton').Current.HasKeyboardFocus) 'AI浮层Esc关闭并恢复入口焦点'
    Invoke-Element (Find-Id 'AiThemeButton'); Start-Sleep -Milliseconds 200
    $rectangle = (Find-Id 'ThemeSystem').Current.BoundingRectangle
    [void][PreviewWindowNative]::MovePointer([int]$rectangle.Left+20,[int]$rectangle.Top+20)
    [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero); [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
    Start-Sleep -Milliseconds 250
    Assert-Preview ((Find-Id 'AiThemeButton').Current.HasKeyboardFocus) 'AI浮层外部点击关闭并恢复入口焦点'
    Invoke-Element (Find-Id 'AiThemeButton'); Start-Sleep -Milliseconds 200
    $savedTemplate = Join-Path $data 'saved-template.zip'
    Select-BackgroundFile $savedTemplate 'SaveThemeTemplate'
    Wait-Appearance { Test-Path -LiteralPath $savedTemplate } '原生保存选择器输出离线模板'
    Assert-Preview ([Convert]::ToBase64String([IO.File]::ReadAllBytes($savedTemplate)) -eq [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $kit 'template.zip')))) '保存模板内容完整'
    Assert-Preview ([IO.File]::ReadAllText((Join-Path $kit 'guide.html')).Contains('确定风格') -and [IO.File]::ReadAllText((Join-Path $kit 'guide.html')).Contains('22帧')) '离线教程包含入门流程和进阶素材方法'
    Invoke-Element (Find-Id 'AiThemeButton'); Start-Sleep -Milliseconds 200
    Invoke-Element (Find-Id 'OpenThemeGuide')
    $guideWindow = $null
    Wait-Appearance {
        $script:guideWindow = [Windows.Automation.AutomationElement]::RootElement.FindAll([Windows.Automation.TreeScope]::Children,[Windows.Automation.Condition]::TrueCondition) |
            Where-Object {$_.Current.Name.StartsWith('AI 制作主题')} | Select-Object -First 1
        return [bool]$script:guideWindow
    } '查看教程实际打开离线页面'
    Switch-Root ([IntPtr]$script:guideWindow.Current.NativeWindowHandle)
    # 只关闭本次打开的教程标签，保留其它浏览器标签。
    [PreviewWindowNative]::keybd_event(0x11,0,0,[UIntPtr]::Zero)
    try { Send-PreviewKey 0x57 }
    finally { [PreviewWindowNative]::keybd_event(0x11,0,2,[UIntPtr]::Zero) }
    Switch-Root $settingsHandle
    Send-PreviewKey 0x1B
    $contrast = [BallAccessibilityNative]::ReadContrast()
    try {
        [BallAccessibilityNative]::SetContrast($contrast,$true)
        Wait-Appearance { (Find-Id 'BackgroundStatus').Current.Name -like '*高对比度*' } '导入主题高对比度使用系统外观'
        Assert-Preview (!(Find-Id 'BackgroundTransparency').Current.IsEnabled -and (Read-ThemeConfig).ui_theme -eq $packageId) '高对比度保留选择并暂停图片透明度编辑'
        Save-Preview 'package-high-contrast-settings'
        [void][ThemeCaptureNative]::ShowWindow($settingsHandle,0)
        Switch-Root $script:MainHandle; Save-Preview 'package-high-contrast-main'
        [void][ThemeCaptureNative]::ShowWindow($settingsHandle,4); Switch-Root $settingsHandle
        Invoke-Element (Theme-Delete $aiId)
        Wait-Appearance { [bool](Find-Name '删除主题？') } '高对比度下主题删除确认可访问'
        Save-Preview 'theme-delete-high-contrast-confirm'
        Invoke-Element (Find-Name '删除')
        Wait-Appearance { !(Find-Id ('Theme_' + $aiId.Substring(8))) -and !(Test-Path -LiteralPath $aiDirectory.FullName) } '删除非当前主题移除目录和卡片'
        Assert-Preview ((Read-ThemeConfig).ui_theme -eq $packageId) '删除非当前主题保留当前主题'
        Wait-Appearance { (Find-Id ('Theme_' + $packageId.Substring(8))).Current.HasKeyboardFocus } '删除后焦点转到相邻主题'
    } finally { [BallAccessibilityNative]::SetContrast($contrast,($contrast.Flags -band 1) -ne 0) }
    Wait-Appearance { (Find-Id 'BackgroundStatus').Current.Name -notlike '*高对比度*' } '退出高对比度恢复导入主题'

    # 当前主题删除先保存默认选择，失败不能删除；目录锁失败后保持已经保存的默认选择。
    Select-BackgroundFile $background
    Wait-Appearance { [bool](Read-ThemeConfig).ui_background } '删除验收准备独立自定义背景'
    $deleteBackground = (Read-ThemeConfig).ui_background
    Set-Transparency 61
    Wait-Appearance { (Read-ThemeConfig).ui_background_transparency -eq 61 } '删除验收透明度保存'
    Move-Item -LiteralPath $config -Destination $backup
    [void][IO.Directory]::CreateDirectory($config)
    Invoke-Element (Theme-Delete $packageId)
    Wait-Appearance { [bool](Find-Name '删除主题？') } '当前主题删除显示确认'
    $deleteName = (Get-Content -LiteralPath (Join-Path $directory.FullName 'theme.json') -Raw -Encoding UTF8 | ConvertFrom-Json).name
    $deleteContent = ('删除“{0}”？原始主题包会保留，可再次导入。' -f $deleteName) + "`n" + '删除后切回“默认 · 跟随系统”，保留自定义背景和透明度。'
    Assert-Preview ([bool](Find-Name $deleteContent)) '当前主题确认显示名称、默认回退及背景保留说明'
    Save-Preview 'theme-delete-current-confirm'
    Invoke-Element (Find-Name '删除')
    Wait-Appearance { (Find-Id 'SettingsFeedback').Current.Name -like '*删除主题失败*' } '当前主题配置保存失败停止删除'
    Assert-Preview ((Test-Path -LiteralPath $directory.FullName) -and (Theme-Card $packageId).GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [Windows.Automation.ToggleState]::On) '保存失败保留当前主题目录和选中态'
    Remove-Item -LiteralPath $config -Force; Move-Item -LiteralPath $backup -Destination $config
    $themeLock = [IO.File]::Open((Join-Path $directory.FullName 'theme.json'),[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
    try {
        Invoke-Element (Theme-Delete $packageId)
        Wait-Appearance { [bool](Find-Name '删除主题？') } '目录占用验收打开确认'
        Invoke-Element (Find-Name '删除')
        Wait-Appearance { (Find-Id 'SettingsFeedback').Current.Name -like '*主题未删除，当前已使用默认主题*' } '目录移动失败明确说明已切回默认'
        Assert-Preview ((Read-ThemeConfig).ui_theme -eq 'system' -and (Test-Path -LiteralPath $directory.FullName) -and [bool](Theme-Card $packageId)) '目录移动失败保留完整主题卡片'
    } finally { $themeLock.Dispose() }
    Toggle-Element (Theme-Card $packageId)
    Wait-Appearance { (Read-ThemeConfig).ui_theme -eq $packageId } '移动失败后原主题仍可应用'
    Invoke-Element (Theme-Delete $packageId)
    Wait-Appearance { [bool](Find-Name '删除主题？') } '关闭设置验收打开确认'
    Close-Settings
    $settingsHandle = Open-Settings; Select-Section '外观'
    Wait-Appearance { (Find-Id 'ImportTheme').Current.IsEnabled } '关闭设置取消确认并释放外观任务'
    Assert-Preview ((Read-ThemeConfig).ui_theme -eq $packageId -and (Test-Path -LiteralPath $directory.FullName)) '关闭设置不删除主题'
    Invoke-Element (Theme-Delete $packageId)
    Wait-Appearance { [bool](Find-Name '删除主题？') } '退出验收打开确认'
    Switch-Root $script:MainHandle
    $script:Root.GetCurrentPattern([Windows.Automation.WindowPattern]::Pattern).Close()
    Assert-Preview ($script:PreviewProcess.WaitForExit(10000)) '确认期间退出取消删除并等待外观任务结束'
    Assert-Preview ((Read-ThemeConfig).ui_theme -eq $packageId -and (Test-Path -LiteralPath $directory.FullName)) '确认期间退出保留主题及配置'
    Start-Preview "--data-dir `"$data`""
    $settingsHandle = Open-Settings; Select-Section '外观'
    Wait-Appearance { (Find-Id 'ImportTheme').Current.IsEnabled } '重启后可以继续删除主题'
    Invoke-Element (Theme-Delete $packageId)
    Wait-Appearance { [bool](Find-Name '删除主题？') } '再次确认删除当前主题'
    Invoke-Element (Find-Name '删除')
    Wait-Appearance { (Find-Id 'SettingsFeedback').Current.Name -eq '主题已删除，当前使用默认主题' } '当前主题完整删除并显示默认外观反馈'
    Assert-Preview ((Read-ThemeConfig).ui_theme -eq 'system' -and !(Test-Path -LiteralPath $directory.FullName) -and !(Find-Id ('Theme_' + $packageId.Substring(8)))) '当前主题删除后配置目录和卡片一致'
    Assert-Preview ((Read-ThemeConfig).ui_background -eq $deleteBackground -and (Read-ThemeConfig).ui_background_transparency -eq 61 -and (Test-Path -LiteralPath (Join-Path $data $deleteBackground))) '删除当前主题保留自定义背景副本与透明度'
    Assert-Preview ((Test-Path -LiteralPath (Join-Path $kit 'full-example.ugtheme')) -and (Test-Path -LiteralPath $background)) '删除不触碰原主题包及原背景'
    Wait-Appearance { (Find-Id 'ImportTheme').Current.HasKeyboardFocus } '最后一个导入主题删除后焦点回到导入入口'
    Scroll-Appearance $false; Save-Preview 'theme-delete-default-settings'
    [void][ThemeCaptureNative]::ShowWindow($settingsHandle,0)
    Switch-Root $script:MainHandle; Save-Preview 'theme-delete-default-main'
    [void][ThemeCaptureNative]::ShowWindow($settingsHandle,4); Switch-Root $settingsHandle
    Close-Settings; Stop-Preview
    Start-Preview "--data-dir `"$data`""
    $settingsHandle = Open-Settings; Select-Section '外观'
    Wait-Appearance { (Find-Id 'ImportTheme').Current.IsEnabled } '删除后重启等待就绪'
    Assert-Preview ((Read-ThemeConfig).ui_theme -eq 'system' -and !(Find-Id ('Theme_' + $packageId.Substring(8)))) '删除后重启不恢复旧主题卡片'
    Select-BackgroundFile (Join-Path $kit 'full-example.ugtheme') 'ImportTheme'
    Wait-Appearance { (Find-Id 'SettingsFeedback').Current.Name -like '*已导入*' } '删除后同一作者主题可以再次导入'
    $directory = @(Get-ChildItem -LiteralPath (Join-Path $data 'themes') -Directory | Where-Object {$_.Name -match '^[a-f0-9]{32}$'})[0]
    $packageId = 'package:' + $directory.Name
    Toggle-Element (Theme-Card $packageId)
    Wait-Appearance { (Read-ThemeConfig).ui_theme -eq $packageId } '重新导入的主题可以应用'
    Scroll-Appearance $true; Invoke-Element (Find-Id 'ResetBackground')
    Wait-Appearance { ![bool](Read-ThemeConfig).ui_background } '删除验收结束恢复包内背景'

    # 设置最后值后立即关闭程序，覆盖300ms尚未到期的退出提交。
    Set-Transparency 73
    Switch-Root $script:MainHandle
    $script:Root.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    Assert-Preview ($script:PreviewProcess.WaitForExit(10000)) '退出等待最后透明度保存与资源释放'
    Assert-Preview ((Read-ThemeConfig).ui_background_transparency -eq 73) '退出前提交最新透明度'
    Start-Preview "--data-dir `"$data`""
    $settingsHandle = Open-Settings; Select-Section '外观'; Scroll-Appearance $true
    Wait-Appearance { (Find-Id 'BackgroundTransparency').GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern).Current.Value -eq 73 } '重启恢复透明度'
    Assert-Preview ((Read-ThemeConfig).ui_theme -eq $packageId) '重启恢复导入主题选择'
    # 在300ms提交之前中断本次实例的核心，验证进入配置事务前的失败也会回退预览。
    $themeCore = @(Get-CimInstance Win32_Process -Filter "Name='ugreen-diag-core.exe'" | Where-Object {$_.ParentProcessId -eq $script:PreviewProcess.Id})
    Assert-Preview ($themeCore.Count -eq 1) '透明度中断验收只定位本次实例的核心'
    (Find-Id 'BackgroundTransparency').GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern).SetValue(19)
    Stop-Process -Id $themeCore[0].ProcessId -Force
    Wait-Appearance { (Find-Id 'SettingsFeedback').Current.Name -like '*保存设置失败*' } '透明度延迟提交前核心中断显示保存失败'
    Assert-Preview ((Find-Id 'BackgroundTransparency').GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern).Current.Value -eq 73) '核心中断时透明度预览恢复最后成功值'
    Assert-Preview ((Read-ThemeConfig).ui_background_transparency -eq 73) '核心中断保留已保存透明度'
    Close-Settings; Stop-Preview
    # 损坏两个独立素材，重启触发回退；配置中的主题选择保留。
    [IO.File]::WriteAllText((Join-Path $directory.FullName 'assets/icons/settings.png'),'broken')
    Remove-Item -LiteralPath (Join-Path $directory.FullName 'assets/background.png')
    Start-Preview "--data-dir `"$data`""
    $settingsHandle = Open-Settings; Select-Section '外观'; Scroll-Appearance $true
    Wait-Appearance { (Find-Id 'BackgroundStatus').Current.Name -like '*无法读取*' } '背景素材失效显示回退原因'
    Assert-Preview ((Read-ThemeConfig).ui_theme -eq $packageId) '素材失效保留原主题选择'
    Save-Preview 'invalid-package-assets-fallback'
    Close-Settings; Stop-Preview
    Remove-Item -LiteralPath (Join-Path $directory.FullName 'theme.json')
    Start-Preview "--data-dir `"$data`""
    $settingsHandle = Open-Settings; Select-Section '外观'; Scroll-Appearance $true
    Wait-Appearance { (Find-Id 'BackgroundStatus').Current.Name -like '*主题已失效*' } '清单失效回退系统外观并提示'
    Assert-Preview ((Read-ThemeConfig).ui_theme -eq $packageId) '整个主题失效仍保留用户配置'
    $completed = $true
} finally {
    Stop-Preview
    if ($clipboard) {[Windows.Forms.Clipboard]::SetDataObject($clipboard,$true)}
    if (Test-Path -LiteralPath $backup) {
        if (Test-Path -LiteralPath $config -PathType Container) {Remove-Item -LiteralPath $config -Force}
        Move-Item -LiteralPath $backup -Destination $config
    }
    @{checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();completed=$completed;data=$data} |
        ConvertTo-Json -Depth 4 | Set-Content (Join-Path $OutputDirectory 'theme-results.json') -Encoding UTF8
    Write-Output "主题验收 $($script:Checks.Count) 项。"
}
