param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/installation/display",
    [switch]$ReadOnly
)

# 实际修改主显示器缩放和会话高对比度，结束及异常时恢复原值。
# 使用示例数据验证布局，不执行分析或修改正式配置。只有此验收脚本调用显示设置接口。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
. ([scriptblock]::Create($helpers.Substring(0,$boundary))) $Executable $Output
Add-Type -AssemblyName System.Windows.Forms
Add-Type -ReferencedAssemblies System,System.Windows.Forms,System.Drawing -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Windows.Forms;
public static class DisplayAcceptance {
    [StructLayout(LayoutKind.Sequential)] public struct Header { public uint Type, Size, Low; public int High; public uint Id; }
    [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)] private struct SourceName { public Header Header; [MarshalAs(UnmanagedType.ByValTStr,SizeConst=32)] public string Name; }
    [StructLayout(LayoutKind.Sequential)] public struct DpiInfo { public Header Header; public int Min, Current, Max; }
    [StructLayout(LayoutKind.Sequential)] private struct DpiSet { public Header Header; public int Value; }
    [StructLayout(LayoutKind.Sequential)] private struct ContrastInfo { public uint Size, Flags; public IntPtr Scheme; }
    [DllImport("user32.dll")] private static extern int GetDisplayConfigBufferSizes(uint flags,out uint paths,out uint modes);
    [DllImport("user32.dll")] private static extern int QueryDisplayConfig(uint flags,ref uint paths,IntPtr path,ref uint modes,IntPtr mode,IntPtr topology);
    [DllImport("user32.dll",EntryPoint="DisplayConfigGetDeviceInfo")] private static extern int GetName(ref SourceName value);
    [DllImport("user32.dll",EntryPoint="DisplayConfigGetDeviceInfo")] private static extern int GetDpi(ref DpiInfo value);
    [DllImport("user32.dll",EntryPoint="DisplayConfigSetDeviceInfo")] private static extern int SetDpi(ref DpiSet value);
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)] private static extern bool SystemParametersInfo(uint action,uint parameter,ref ContrastInfo value,uint flags);
    private static Header Source() {
        uint paths,modes; var code=GetDisplayConfigBufferSizes(2,out paths,out modes); if(code!=0)throw new Win32Exception(code);
        var path=Marshal.AllocHGlobal((int)paths*72);var mode=Marshal.AllocHGlobal((int)modes*64);
        try {
            code=QueryDisplayConfig(2,ref paths,path,ref modes,mode,IntPtr.Zero);if(code!=0)throw new Win32Exception(code);
            for(int i=0;i<paths;i++) {
                var offset=IntPtr.Add(path,i*72);
                var header=new Header { Low=(uint)Marshal.ReadInt32(offset),High=Marshal.ReadInt32(offset,4),Id=(uint)Marshal.ReadInt32(offset,8) };
                var name=new SourceName { Header=header };name.Header.Type=1;name.Header.Size=(uint)Marshal.SizeOf(typeof(SourceName));
                if(GetName(ref name)==0 && name.Name==Screen.PrimaryScreen.DeviceName)return header;
            }
            throw new InvalidOperationException("没有找到主显示器，显示设置未更改。");
        } finally {Marshal.FreeHGlobal(path);Marshal.FreeHGlobal(mode);}
    }
    public static DpiInfo ReadDpi() {
        var info=new DpiInfo { Header=Source() };info.Header.Type=unchecked((uint)-3);info.Header.Size=(uint)Marshal.SizeOf(typeof(DpiInfo));
        var code=GetDpi(ref info);if(code!=0)throw new Win32Exception(code,"无法读取显示器缩放。");return info;
    }
    private static readonly int[] Scales={100,125,150,175,200,225,250,300,350,400,450,500};
    public static int Percent(DpiInfo info) {return Scales[info.Current-info.Min];}
    public static void RestoreDpi(DpiInfo info) {
        var value=new DpiSet {Header=info.Header,Value=info.Current};value.Header.Type=unchecked((uint)-4);value.Header.Size=(uint)Marshal.SizeOf(typeof(DpiSet));
        var code=SetDpi(ref value);if(code!=0)throw new Win32Exception(code,"无法恢复显示器缩放。");
    }
    public static void Scale(int percent) {
        var info=ReadDpi();var index=Array.IndexOf(Scales,percent);var relative=index+info.Min;
        if(index<0 || relative<info.Min || relative>info.Max)throw new NotSupportedException("显示器不支持目标缩放。");
        info.Current=relative;RestoreDpi(info);
    }
    public static uint ContrastFlags() { var value=new ContrastInfo {Size=(uint)Marshal.SizeOf(typeof(ContrastInfo))};if(!SystemParametersInfo(0x42,value.Size,ref value,0))throw new Win32Exception();return value.Flags; }
    public static string ContrastScheme() { var value=new ContrastInfo {Size=(uint)Marshal.SizeOf(typeof(ContrastInfo))};if(!SystemParametersInfo(0x42,value.Size,ref value,0))throw new Win32Exception();return Marshal.PtrToStringUni(value.Scheme); }
    public static void Contrast(uint flags,string scheme) {
        var pointer=scheme==null?IntPtr.Zero:Marshal.StringToHGlobalUni(scheme);
        try {var value=new ContrastInfo {Size=(uint)Marshal.SizeOf(typeof(ContrastInfo)),Flags=flags,Scheme=pointer};if(!SystemParametersInfo(0x43,value.Size,ref value,2))throw new Win32Exception();}
        finally {if(pointer!=IntPtr.Zero)Marshal.FreeHGlobal(pointer);}
    }
}
'@
$originalDpi = [DisplayAcceptance]::ReadDpi()
$originalContrast = [DisplayAcceptance]::ContrastFlags()
$originalScheme = [DisplayAcceptance]::ContrastScheme()
if ($ReadOnly) {
    [pscustomobject]@{Percent=[DisplayAcceptance]::Percent($originalDpi);Relative=$originalDpi.Current;Min=$originalDpi.Min;Max=$originalDpi.Max;ContrastFlags=$originalContrast;Scheme=$originalScheme}
    return
}
$completed = $false
$untested = New-Object 'System.Collections.Generic.List[string]'
function Assert-CaptionAlignment([string]$Context) {
    $settings = (Find-Id 'OpenSettings').Current.BoundingRectangle
    # 独立设置窗口是主窗口的 owned window，UIA Descendants 也可能枚举其系统按钮。
    # 只比较主标题栏范围内的最小化，避免动态 DPI 时把设置按钮位置当成主窗口的位置。
    $titleBar = (Find-Id 'MainTitleBar').Current.BoundingRectangle
    $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::AutomationIdProperty),'Minimize'
    $minimizes = $script:Root.FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition)
    $minimize = @($minimizes | ForEach-Object { $_.Current.BoundingRectangle } | Where-Object { !$_.IsEmpty -and $_.Top -ge $titleBar.Top - 1 -and $_.Bottom -le $titleBar.Bottom + 1 })[0]
    Assert-Preview ([bool]$minimize) "$Context 找到主标题栏系统最小化按钮"
    if ([Math]::Abs($settings.Right - $minimize.Left) -gt 1 -or [Math]::Abs($settings.Top + $settings.Height/2 - $minimize.Top - $minimize.Height/2) -gt 1) {
        Write-Output "标题栏位置：设置 $settings；最小化 $minimize"
        Save-Preview 'caption-alignment-failure'
    }
    Assert-Preview ([Math]::Abs($settings.Right - $minimize.Left) -le 1 -and [Math]::Abs($settings.Top + $settings.Height/2 - $minimize.Top - $minimize.Height/2) -le 1) "$Context 设置紧邻最小化且垂直对齐"
}
function Click-CaptionSettings([string]$Context) {
    # 用真实鼠标核对移动后的按钮命中区域，避免 UIA Invoke 绕过原生标题栏拖动判断。
    $bounds = (Find-Id 'OpenSettings').Current.BoundingRectangle
    [void][PreviewWindowNative]::SetForegroundWindow($script:MainHandle)
    [void][PreviewWindowNative]::MovePointer([int]($bounds.Left + $bounds.Width/2),[int]($bounds.Top + $bounds.Height/2))
    [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
    [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
    $deadline = (Get-Date).AddSeconds(3)
    do { $handle = Find-Window '设置'; if ($handle -eq [IntPtr]::Zero) { Start-Sleep -Milliseconds 100 } } while ($handle -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline)
    Assert-Preview ($handle -ne [IntPtr]::Zero -and $handle -ne $script:MainHandle) "$Context 标题栏设置支持实际鼠标点击"
}
function Assert-DurationFit([string]$Context) {
    foreach ($name in @('NAS_001.tgz','NAS_002.tgz')) {
        $task = Find-Task $name
        $duration = Find-TaskPart $task 'TaskDuration'
        $time = Find-TaskPart $task 'TaskTime'
        $stage = Find-TaskPart $task 'TaskStatus'
        Assert-Preview (!$duration.Current.IsOffscreen -and $duration.Current.BoundingRectangle.Left -gt $time.Current.BoundingRectangle.Right -and
            $duration.Current.BoundingRectangle.Right -le (Find-TaskPart $task 'ArchiveTask').Current.BoundingRectangle.Left -and
            (!$stage -or $stage.Current.IsOffscreen -or $stage.Current.BoundingRectangle.Right -lt $time.Current.BoundingRectangle.Left)) "$Context 时间、阶段及耗时不重叠：$name"
    }
}
try {
    foreach ($percent in @(100,150,200)) {
        try { [DisplayAcceptance]::Scale($percent) } catch [NotSupportedException] { $untested.Add("$percent% 显示器不支持，未实测"); continue }
        Start-Sleep -Milliseconds 800
        Start-Preview '--preview-theme=light'
        Assert-Preview ([PreviewWindowNative]::GetDpiForWindow($script:MainHandle) -eq ($percent * 96 / 100)) "真实窗口 DPI 与 $percent% 缩放一致"
        $rect = New-Object PreviewWindowNative+Rect
        [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$rect)
        Assert-Preview (($rect.Right-$rect.Left) -eq (600*$percent/100) -and ($rect.Bottom-$rect.Top) -eq (360*$percent/100)) "$percent% 主窗口按逻辑尺寸缩放"
        Assert-Preview ((Find-Id 'MainTitleBar').Current.BoundingRectangle.Height -eq (32*$percent/100)) "$percent% 主标题栏保持 32 逻辑像素高度"
        Assert-Preview (!(Find-Id 'SettingsButton').Current.IsOffscreen -and !(Find-Name '分析…').Current.IsOffscreen) "$percent% 主操作和标题栏设置可访问"
        Assert-CaptionAlignment "$percent%"
        Assert-DurationFit "$percent%"
        Verify-FailureTooltip '日志包不完整或已损坏，请重新下载。' "failure-tooltip-$percent"
        Save-Preview "main-$percent"
        Set-LogExpanded $true
        Assert-Preview (!(Find-Name '统一运行日志').Current.IsOffscreen) "$percent% 运行日志展开可见"
        Set-LogExpanded $false
        Click-CaptionSettings "$percent%"
        [void](Open-Settings)
        foreach ($section in @('常规','目录管理','快捷键','关于与更新')) { Select-Section $section; Assert-SettingsFit $section }
        Verify-SettingsChoices "choices-$percent"
        Save-Preview "settings-$percent"
        Close-Settings
        Stop-Preview
    }
    # 同一窗口存活期间切换真实 DPI，验证原生尺寸变更与日志逻辑高度。
    # 这是单屏动态缩放验证，不能记为不同显示器之间移动通过。
    [DisplayAcceptance]::Scale(100)
    Start-Preview '--preview-theme=light'
    Set-LogExpanded $true
    $settingsHandle = Open-Settings
    Switch-Root $script:MainHandle
    [DisplayAcceptance]::Scale(150)
    Start-Sleep -Milliseconds 1000
    Assert-Preview ([PreviewWindowNative]::GetDpiForWindow($script:MainHandle) -eq 144) '存活主窗口实际响应 100% 到 150% DPI 变化'
    Invoke-Element (Find-Id 'OpenSettings')
    Switch-Root $settingsHandle
    $settingsRect = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($settingsHandle,[ref]$settingsRect)
    Assert-Preview ([PreviewWindowNative]::GetDpiForWindow($settingsHandle) -eq 144 -and $settingsRect.Right-$settingsRect.Left -eq 870 -and $settingsRect.Bottom-$settingsRect.Top -eq 525) '已有设置窗口重开只换算一次逻辑尺寸'
    foreach ($section in @('常规','目录管理','快捷键','关于与更新')) { Select-Section $section; Assert-SettingsFit $section }
    Save-Preview 'settings-live-150'
    $settingsPattern = $script:Root.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern)
    $settingsPattern.SetWindowVisualState([System.Windows.Automation.WindowVisualState]::Maximized)
    Start-Sleep -Milliseconds 350
    foreach ($section in @('常规','目录管理','快捷键','关于与更新')) { Select-Section $section; Assert-SettingsFit $section }
    Select-Section '常规'
    $viewport = (Find-Id 'SettingsScroll').Current.BoundingRectangle
    Assert-Preview ((Find-Name '开机启动').Current.BoundingRectangle.Left - $viewport.Left -lt 24) '设置扩大后内容仍从视口左边起始，消除居中偏移'
    Save-Preview 'settings-maximized-150'
    $settingsPattern.SetWindowVisualState([System.Windows.Automation.WindowVisualState]::Normal)
    Start-Sleep -Milliseconds 250
    Close-Settings
    Assert-CaptionAlignment '动态 150%'
    $expandedRect = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$expandedRect)
    Set-LogExpanded $false
    $collapsedRect = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$collapsedRect)
    Assert-Preview ($collapsedRect.Bottom-$collapsedRect.Top -eq 540 -and $collapsedRect.Left -eq $expandedRect.Left -and $collapsedRect.Top -eq $expandedRect.Top) 'DPI 变化后日志收起恢复 360 逻辑高度且不抬高窗口'
    Save-Preview 'main-live-150-collapsed'
    Stop-Preview
    [DisplayAcceptance]::Scale(100)
    [DisplayAcceptance]::Contrast(($originalContrast -bor 1),$originalScheme)
    Start-Sleep -Seconds 1
    Assert-Preview (([DisplayAcceptance]::ContrastFlags() -band 1) -ne 0) '系统高对比度已实际启用'
    Start-Preview '--preview-theme=default'
    Assert-CaptionAlignment '高对比度'
    Assert-DurationFit '高对比度'
    Verify-FailureTooltip '日志包不完整或已损坏，请重新下载。' 'failure-tooltip-high-contrast'
    Save-Preview 'main-high-contrast'
    Click-CaptionSettings '高对比度'
    [void](Open-Settings)
    foreach ($section in @('常规','目录管理','快捷键','关于与更新')) { Select-Section $section; Assert-SettingsFit $section }
    Verify-SettingsChoices 'choices-high-contrast'
    Save-Preview 'settings-high-contrast'
    Invoke-Element (Find-Id 'OpenHelp')
    Assert-Preview ([bool](Find-Id 'CloseUsageHelp') -and !(Find-Id 'CloseUsageHelp').Current.IsOffscreen) '高对比度使用说明及关闭按钮可访问'
    Save-Preview 'usage-help-high-contrast'
    Invoke-Element (Find-Id 'CloseUsageHelp')
    Assert-Preview ((Find-Id 'OpenHelp').Current.HasKeyboardFocus) '高对比度关闭说明后焦点返回入口'
    Close-Settings
    $completed = $true
} catch {
    try { Save-Preview 'display-failure' } catch { Write-Output '无法截取显示验收失败的界面' }
    throw
} finally {
    Stop-Preview
    [DisplayAcceptance]::Contrast($originalContrast,$originalScheme)
    [DisplayAcceptance]::RestoreDpi($originalDpi)
    $restored = ([DisplayAcceptance]::ContrastFlags() -eq $originalContrast) -and ([DisplayAcceptance]::ReadDpi().Current -eq $originalDpi.Current)
    if (!$restored) { throw '显示设置未恢复，请检查缩放和高对比度设置。' }
    $untested.Add('跨显示器未实测；单屏动态缩放不计为跨屏通过')
    @{checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();completed=$completed;restored=$restored;original_percent=[DisplayAcceptance]::Percent($originalDpi);untested=$untested.ToArray()} |
        ConvertTo-Json -Depth 4 | Set-Content (Join-Path $OutputDirectory 'display-results.json') -Encoding UTF8
    Write-Output "显示验收 $($script:Checks.Count) 项；系统设置已恢复。"
}
