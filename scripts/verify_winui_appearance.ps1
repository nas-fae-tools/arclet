param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/appearance",
    [switch]$SkipRuntime,
    [switch]$RuntimeOnly
)

# 复用真实窗口的 UIA 与截图工具，只操作示例界面和隔离数据目录。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
. ([scriptblock]::Create($helpers.Substring(0,$boundary))) $Executable $Output
$completed = $false

function Wait-Appearance([scriptblock]$Condition, [string]$Message) {
    $deadline = (Get-Date).AddSeconds(15)
    do {
        if (& $Condition) { Assert-Preview $true $Message; return }
        Start-Sleep -Milliseconds 150
    } while ((Get-Date) -lt $deadline)
    throw "超时：$Message"
}
function Scroll-Appearance([bool]$Bottom) {
    $scroll = (Find-Id 'SettingsScroll').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    if ($scroll.Current.VerticallyScrollable) { $scroll.SetScrollPercent(-1, $(if ($Bottom) {100} else {0})); Start-Sleep -Milliseconds 200 }
}
function Select-BackgroundFile([string]$Path, [string]$Button = 'ChooseBackground') {
    Scroll-Appearance ($Button -eq 'ChooseBackground')
    $settingsHandle = $script:PreviewHandle
    [void][PreviewWindowNative]::SetForegroundWindow($settingsHandle)
    (Find-Id $Button).SetFocus()
    Send-PreviewKey 0x20
    $dialog = $null
    $deadline = (Get-Date).AddSeconds(10)
    do {
        $processCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ProcessIdProperty),$script:PreviewProcess.Id
        $roots = [System.Windows.Automation.AutomationElement]::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children,$processCondition)
        # 系统选择器可能作为 owned window 挂在设置窗口下，不能只查桌面顶层。
        $windows = @($roots | ForEach-Object { $_; $_.FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition) })
        foreach ($window in $windows) {
            if ($window.Current.Name -in @('打开','Open','保存','Save As') -or $window.Current.ClassName -eq '#32770') {
                $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::AutomationIdProperty),'1148'
                $filename = $window.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
                if (!$filename) {
                    $saveCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::AutomationIdProperty),'1001'
                    $filename = $window.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$saveCondition)
                }
                if ($filename) { $dialog = $window; break }
            }
        }
        if (!$dialog) { Start-Sleep -Milliseconds 150 }
    } while (!$dialog -and (Get-Date) -lt $deadline)
    if (!$dialog) {
        Save-Preview 'background-picker-failure'
        Write-Output ((Find-Id 'SettingsFeedback').Current.Name)
        foreach ($window in $windows) {
            if ($window.Current.Name -in @('打开','Open') -or $window.Current.ClassName -eq '#32770') {
                Write-Output "$($window.Current.Name) | $($window.Current.ClassName) | $($window.Current.ProcessId)"
                $editCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::Edit)
                $window.FindAll([System.Windows.Automation.TreeScope]::Descendants,$editCondition) | ForEach-Object { Write-Output "$($_.Current.AutomationId) | $($_.Current.Name)" }
            }
        }
        throw '未找到背景图片的原生文件选择窗口'
    }
    $editCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::Edit)
    $edit = $filename.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$editCondition)
    if (!$edit) { $edit = $filename }
    $edit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Path)
    Switch-Root ([IntPtr]$dialog.Current.NativeWindowHandle)
    [void][PreviewWindowNative]::SetForegroundWindow($script:PreviewHandle)
    $edit.SetFocus()
    Send-PreviewKey 0x0D
    Start-Sleep -Milliseconds 350
    Switch-Root $settingsHandle
}
function Test-RuntimeAppearance {
    Stop-Preview
    $data = Join-Path $OutputDirectory ('runtime-' + [guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($data)
    $config = Join-Path $data 'config.json'
    $backup = Join-Path $data 'config-backup.json'
    $original = Join-Path $data '原始背景.png'
    $moved = Join-Path $data '移动后的背景.png'
    $bad = Join-Path $data '损坏背景.png'
    Copy-Item -LiteralPath (Join-Path (Split-Path $PreviewExe) 'Assets/Themes/softlight.png') -Destination $original
    [IO.File]::WriteAllText($bad,'not an image')
    [IO.File]::WriteAllText($config,(@{watch_dirs=@();ui_theme='obsidian';close_to_tray=$false;autostart=$false;hotkey_enabled=$false;clean_enabled=$false;update_check=$false} | ConvertTo-Json),[Text.UTF8Encoding]::new($false))
    function Read-AppearanceConfig { Get-Content -LiteralPath $config -Raw -Encoding UTF8 | ConvertFrom-Json }
    try {
        Start-Preview "--data-dir `"$data`""
        [void](Open-Settings)
        Select-Section '外观'
        Wait-Appearance { (Find-Id 'ThemeObsidian').Current.IsEnabled } '正式外观设置等待核心就绪'
        foreach ($id in @('ThemeSoftlight','ThemeStarry','ThemeObsidian')) {
            Toggle-Element (Find-Id $id)
            $expected = @{ThemeSoftlight='softlight';ThemeStarry='starry';ThemeObsidian='obsidian'}[$id]
            Wait-Appearance { (Read-AppearanceConfig).ui_theme -eq $expected } "主题真实保存：$expected"
        }
        Select-BackgroundFile $original
        Wait-Appearance { [bool](Read-AppearanceConfig).ui_background } '原生选择器导入图片并保存相对路径'
        $relative = (Read-AppearanceConfig).ui_background
        $copy = Join-Path $data $relative
        Assert-Preview ((Test-Path -LiteralPath $original) -and (Test-Path -LiteralPath $copy)) '原图和背景副本均保留'
        Scroll-Appearance $false
        Toggle-Element (Find-Id 'ThemeStarry')
        Wait-Appearance { (Read-AppearanceConfig).ui_theme -eq 'starry' } '自定义背景下真实切换主题'
        Assert-Preview ((Read-AppearanceConfig).ui_background -eq $relative) '切换主题保留自定义背景'
        Select-BackgroundFile $bad
        Wait-Appearance { (Find-Id 'SettingsFeedback').Current.Name -like '*无法导入背景图片*' } '损坏图片显示中文错误'
        Assert-Preview ((Read-AppearanceConfig).ui_background -eq $relative -and [IO.Directory]::GetFiles((Join-Path $data 'backgrounds')).Count -eq 1) '损坏图片保留原设置且不留下新副本'
        # 用隔离目录中的同名文件夹阻止配置替换，复现真实保存失败。
        Move-Item -LiteralPath $config -Destination $backup
        [void][IO.Directory]::CreateDirectory($config)
        Select-BackgroundFile $original
        Wait-Appearance { (Find-Id 'SettingsFeedback').Current.Name -like '*保存设置失败*' } '背景保存失败显示中文原因'
        Assert-Preview ((Test-Path -LiteralPath $copy) -and [IO.Directory]::GetFiles((Join-Path $data 'backgrounds')).Count -eq 1) '保存失败保留旧背景并清理候选副本'
        Save-Preview 'runtime-save-failure'
        Remove-Item -LiteralPath $config -Force
        Move-Item -LiteralPath $backup -Destination $config
        Scroll-Appearance $true
        Save-Preview 'runtime-custom-background'
        Close-Settings
        Stop-Preview
        Move-Item -LiteralPath $original -Destination $moved
        Start-Preview "--data-dir `"$data`""
        [void](Open-Settings)
        Select-Section '外观'
        Wait-Appearance { (Find-Id 'ThemeStarry').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On } '重启恢复已保存主题'
        Scroll-Appearance $true
        Wait-Appearance { (Find-Id 'BackgroundStatus').Current.Name -like '*自定义背景*' } '移走原图后重启仍使用背景副本'
        Save-Preview 'runtime-restored'
        Invoke-Element (Find-Id 'ResetBackground')
        Wait-Appearance { ![bool](Read-AppearanceConfig).ui_background } '恢复主题背景真实保存'
        Assert-Preview (!(Test-Path -LiteralPath $copy) -and (Test-Path -LiteralPath $moved)) '恢复背景只删除应用副本'
        Select-BackgroundFile $moved
        Wait-Appearance { [bool](Read-AppearanceConfig).ui_background } '再次导入背景'
        $relative = (Read-AppearanceConfig).ui_background
        Close-Settings
        Stop-Preview
        Remove-Item -LiteralPath (Join-Path $data $relative)
        Start-Preview "--data-dir `"$data`""
        [void](Open-Settings)
        Select-Section '外观'
        Scroll-Appearance $true
        Wait-Appearance { (Find-Id 'BackgroundStatus').Current.Name -like '*已使用主题默认背景*' } '背景副本缺失时回退到当前主题默认图'
        Save-Preview 'runtime-missing-background'
        Assert-Preview ((Read-AppearanceConfig).ui_theme -eq 'starry') '背景加载失败保留用户主题选择'
        Close-Settings
    } finally {
        Stop-Preview
        if (Test-Path -LiteralPath $backup) {
            if (Test-Path -LiteralPath $config -PathType Container) { Remove-Item -LiteralPath $config -Force }
            Move-Item -LiteralPath $backup -Destination $config
        }
    }
}
try {
    if ($RuntimeOnly) { Test-RuntimeAppearance; $completed = $true; return }
    foreach ($style in @('obsidian','softlight','starry')) {
        Start-Preview "--preview-style=$style"
        Assert-Preview ((Task-Count) -eq 5) "$style 保留示例任务"
        Save-Preview "$style-main"
        [void](Open-Settings)
        Select-Section '外观'
        $id = @{obsidian='ThemeObsidian';softlight='ThemeSoftlight';starry='ThemeStarry'}[$style]
        Assert-Preview ((Find-Id $id).GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) "$style 在外观页正确选中"
        Save-Preview "$style-settings"
        $scroll = (Find-Id 'SettingsScroll').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
        Assert-Preview (!$scroll.Current.HorizontallyScrollable) "$style 外观页无需水平滚动"
        if ($scroll.Current.VerticallyScrollable) { $scroll.SetScrollPercent(-1,100); Start-Sleep -Milliseconds 200 }
        Assert-Preview (!(Find-Id 'ChooseBackground').Current.IsOffscreen) "$style 图片选择可通过滚动访问"
        Save-Preview "$style-background"
        Close-Settings
        Set-LogExpanded $true
        Save-Preview "$style-log"
        Stop-Preview
    }
    Start-Preview '--preview-style=obsidian'
    [void](Open-Settings)
    Select-Section '外观'
    foreach ($id in @('ThemeStarry','ThemeSoftlight','ThemeSystem','ThemeObsidian')) {
        Toggle-Element (Find-Id $id)
        Assert-Preview ((Find-Id $id).GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) "实时主题切换：$id"
        $selected = @(@('ThemeSystem','ThemeObsidian','ThemeSoftlight','ThemeStarry') | Where-Object {
            (Find-Id $_).GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On
        })
        Assert-Preview ($selected.Count -eq 1) "$id 与其它主题互斥"
        Toggle-Element (Find-Id $id)
        Assert-Preview ((Find-Id $id).GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) "$id 再次操作保持选中"
        Close-Settings
        Save-Preview "live-$id-main"
        [void](Open-Settings)
        Select-Section '外观'
    }
    Close-Settings
    [void](Open-Settings)
    Select-Section '外观'
    Assert-Preview ((Find-Id 'ThemeObsidian').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) '设置重开保留主题'
    Close-Settings
    Save-Preview 'theme-switch-main'
    if (!$SkipRuntime) { Test-RuntimeAppearance }
    $completed = $true
} finally {
    Stop-Preview
    @{checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();completed=$completed} |
        ConvertTo-Json -Depth 4 | Set-Content (Join-Path $OutputDirectory 'appearance-results.json') -Encoding UTF8
    Write-Output "外观验收 $($script:Checks.Count) 项。"
}
