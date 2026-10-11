param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/floating-ball/verification",
    [switch]$VisualOnly,
    [switch]$Accessibility,
    [switch]$ImportedTheme
)

# 真正的 Explorer OLE 拖放和独立配置验收；仅关闭本次创建的程序及测试文件夹窗口。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
. ([scriptblock]::Create($helpers.Substring(0, $boundary))) $Executable $Output
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class BallTestNative {
    private delegate bool EnumProc(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc callback, IntPtr data);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetClassNameW(IntPtr window, StringBuilder text, int size);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowTextW(IntPtr window, StringBuilder text, int size);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern IntPtr GetWindowLongPtrW(IntPtr window, int index);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll",SetLastError=true)] private static extern bool GetCursorPos(out Point point);
    [DllImport("user32.dll")] private static extern short GetAsyncKeyState(int key);
    public static bool PointerAt(Point point) {Point current;return GetCursorPos(out current)&&current.X==point.X&&current.Y==point.Y;}
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr window, uint message, UIntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] private static extern bool SystemParametersInfoW(uint action,uint parameter,out int value,uint flags);
    [StructLayout(LayoutKind.Sequential)] private struct GuiInfo {public uint Size,Flags;public IntPtr Active,Focus,Capture,Menu,Move,Caret;public int Left,Top,Right,Bottom;}
    [DllImport("user32.dll")] private static extern bool GetGUIThreadInfo(uint thread,ref GuiInfo info);
    public static bool Captured(IntPtr window) {uint process;uint thread=GetWindowThreadProcessId(window,out process);var info=new GuiInfo{Size=(uint)Marshal.SizeOf(typeof(GuiInfo))};return GetGUIThreadInfo(thread,ref info)&&info.Capture==window;}
    public static bool MenuOpen(IntPtr window) {uint process;uint thread=GetWindowThreadProcessId(window,out process);var info=new GuiInfo{Size=(uint)Marshal.SizeOf(typeof(GuiInfo))};return GetGUIThreadInfo(thread,ref info)&&info.Menu==window&&(info.Flags&4)!=0;}
    public static string InputState(IntPtr window) {
        Point point;bool cursor=GetCursorPos(out point);int error=Marshal.GetLastWin32Error();
        uint process;uint thread=GetWindowThreadProcessId(window,out process);var info=new GuiInfo{Size=(uint)Marshal.SizeOf(typeof(GuiInfo))};
        bool gui=GetGUIThreadInfo(thread,ref info);
        return "鼠标 "+cursor+" / 错误 "+error+" / 坐标 "+point.X+","+point.Y+" / 左键按下 "+(GetAsyncKeyState(1)<0)+" / GUI "+gui+" / 标记 "+info.Flags+" / 捕获 "+info.Capture+" / 菜单 "+info.Menu;
    }
    public static bool AnimationsEnabled() { int value;return SystemParametersInfoW(0x1042,0,out value,0)&&value!=0; }
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; public Point(int x,int y) { X=x;Y=y; } }
    public static string Title(IntPtr window) { var text=new StringBuilder(1024);GetWindowTextW(window,text,1024);return text.ToString(); }
    public static string Kind(IntPtr window) {var name=new StringBuilder(256);GetClassNameW(window,name,256);return name+" / PID "+ProcessId(window);}
    public static uint ProcessId(IntPtr window) {uint process;GetWindowThreadProcessId(window,out process);return process;}
    public static IntPtr Popup(uint process,string prefix) {
        IntPtr result=IntPtr.Zero;
        EnumWindows((window,data)=> {
            if(ProcessId(window)!=process)return true;
            var cls=new StringBuilder(256);GetClassNameW(window,cls,256);
            if(cls.ToString().StartsWith(prefix)) {result=window;return false;}
            return true;
        },IntPtr.Zero);
        return result;
    }
    public static IntPtr Find(uint process, bool ball) {
        IntPtr result=IntPtr.Zero;
        EnumWindows((window,data)=> {
            uint id; GetWindowThreadProcessId(window,out id);
            if(id!=process)return true;
            var cls=new StringBuilder(256);GetClassNameW(window,cls,256);
            if(ball ? cls.ToString().StartsWith("NasDiagFloatingBall_") : Title(window).StartsWith("NAS诊断助手 v",StringComparison.Ordinal)) { result=window;return false; }
            return true;
        },IntPtr.Zero);
        return result;
    }
}
// 可选验收临时切换系统设置，完整保留原值；不写入用户配置文件。
public static class BallAccessibilityNative {
    [StructLayout(LayoutKind.Sequential)] private struct Contrast { public uint Size, Flags; public IntPtr Scheme; }
    public sealed class Settings { public uint Flags; public string Scheme; }
    [DllImport("user32.dll", SetLastError=true)] private static extern bool SystemParametersInfoW(uint action,uint parameter,ref Contrast value,uint flags);
    [DllImport("user32.dll", SetLastError=true)] private static extern bool SystemParametersInfoW(uint action,uint parameter,IntPtr value,uint flags);
    [DllImport("user32.dll")] public static extern uint GetSysColor(int index);
    public static Settings ReadContrast() {
        var value=new Contrast { Size=(uint)Marshal.SizeOf(typeof(Contrast)) };
        if(!SystemParametersInfoW(0x42,value.Size,ref value,0))throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error(),"无法读取高对比度设置");
        // 连续查询在当前 Windows 返回同一系统缓存指针；立即复制名称，不释放系统持有的缓冲区。
        return new Settings {Flags=value.Flags,Scheme=Marshal.PtrToStringUni(value.Scheme)};
    }
    public static void SetContrast(Settings saved,bool enabled) {
        var value=new Contrast {Size=(uint)Marshal.SizeOf(typeof(Contrast)),Flags=(saved.Flags & ~0x1001u) | (enabled?1u:0u),Scheme=Marshal.StringToHGlobalUni(saved.Scheme ?? "")};
        try {if(!SystemParametersInfoW(0x43,value.Size,ref value,2))throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error(),"无法切换高对比度设置");}
        finally {Marshal.FreeHGlobal(value.Scheme);}
    }
    public static void SetAnimations(bool enabled) {
        if(!SystemParametersInfoW(0x1043,0,new IntPtr(enabled?1:0),2))throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error(),"无法切换系统动画设置");
    }
}
'@
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('ugreen-ball-' + [guid]::NewGuid().ToString('N'))
$data = Join-Path $testRoot 'data'
$packages = Join-Path $testRoot '日志 包'
$watch = Join-Path $testRoot '形态监控目录'
[void][IO.Directory]::CreateDirectory($data)
[void][IO.Directory]::CreateDirectory($packages)
[void][IO.Directory]::CreateDirectory($watch)
$configPath = Join-Path $data 'config.json'
$initialConfig = @{watch_dirs=@($watch);open_mode='none';close_to_tray=$true;autostart=$false;hotkey_enabled=$false;clean_enabled=$false;update_check=$false}
$importedThemeId = $null
if ($ImportedTheme) {
    # 只使用随本次构建已通过完整解码验收的固定示例包，不接受外部ZIP路径。
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $themeDirectoryId = [guid]::NewGuid().ToString('N')
    $destination = Join-Path $data ('themes/' + $themeDirectoryId)
    [IO.Compression.ZipFile]::ExtractToDirectory((Join-Path (Split-Path $PreviewExe) 'Assets/ThemeKit/full-example.ugtheme'),$destination)
    $importedThemeId = 'package:' + $themeDirectoryId
    $initialConfig.ui_theme = $importedThemeId
}
$initial = $initialConfig | ConvertTo-Json
[IO.File]::WriteAllText($configPath, $initial, (New-Object Text.UTF8Encoding $false))
$fixture = @'
import io, os, sys, tarfile
root=sys.argv[1]
for name in ['日志 A.tgz','日志 B.tar.gz']:
    with tarfile.open(os.path.join(root,name),'w:gz') as archive:
        payload=(b'2026-10-08T12:00:00+08:00 nas host: ordinary diagnostic fixture\n'*120000)
        entry=tarfile.TarInfo('var/log/syslog.log');entry.size=len(payload)
        archive.addfile(entry,io.BytesIO(payload))
with open(os.path.join(root,'坏包.tgz'),'wb') as stream:stream.write(b'not a gzip archive')
with open(os.path.join(root,'无效.txt'),'w') as stream:stream.write('not a diagnostic input')
os.makedirs(os.path.join(root,'已解压日志','var','log'),exist_ok=True)
with open(os.path.join(root,'已解压日志','var','log','messages'),'w') as stream:stream.write('ordinary diagnostic fixture\n')
'@
python -X utf8 -c $fixture $packages
if ($LASTEXITCODE -ne 0) { throw '创建悬浮球测试日志包失败' }
$shell = New-Object -ComObject Shell.Application
$explorer = $null
$background = New-Object System.Windows.Forms.Form
$background.Text = '悬浮球验收背景'
$background.ShowInTaskbar = $false
$background.BackColor = [Drawing.Color]::FromArgb(244, 247, 252)
$background.StartPosition = 'Manual'
$work = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
$background.SetBounds($work.Right-650, $work.Top+100, 600, 400)
$completed = $false
$locked = $null
$script:BallHandle = [IntPtr]::Zero

function Wait-Ball([scriptblock]$Condition, [string]$Message, [int]$Seconds = 25) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    do {
        [Windows.Forms.Application]::DoEvents()
        if (& $Condition) { Assert-Preview $true $Message; return }
        Start-Sleep -Milliseconds 80
    } while ((Get-Date) -lt $deadline)
    if ($script:BallHandle -ne [IntPtr]::Zero) {
        $failedRect = Ball-Rect
        $failedCenter = New-Object BallTestNative+Point ([int](($failedRect.Left+$failedRect.Right)/2)),([int](($failedRect.Top+$failedRect.Bottom)/2))
        $failedHit = [BallTestNative]::WindowFromPoint($failedCenter)
        Write-Output "超时诊断：球体中心命中 $([BallTestNative]::Kind($failedHit))；球体 $script:BallHandle；验收背景 $($background.Handle)；状态 $([BallTestNative]::Title($script:BallHandle))"
        Write-Output ([BallTestNative]::InputState($script:BallHandle))
    }
    throw "超时：$Message"
}
function Read-BallConfig {
    # 核心以原子替换保存配置；轮询读取也允许替换，避免验收自身阻止拖动位置落盘。
    $stream = [IO.File]::Open($configPath, [IO.FileMode]::Open, [IO.FileAccess]::Read,
        ([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
    $reader = [IO.StreamReader]::new($stream, [Text.Encoding]::UTF8)
    try { return $reader.ReadToEnd() | ConvertFrom-Json }
    finally { $reader.Dispose() }
}
function Refresh-BallHandle { $script:BallHandle = [BallTestNative]::Find($script:PreviewProcess.Id, $true) }
function Ball-Visible { Refresh-BallHandle; return $script:BallHandle -ne [IntPtr]::Zero -and [BallTestNative]::IsWindowVisible($script:BallHandle) }
function Ball-Rect {
    $rect = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($script:BallHandle, [ref]$rect)
    return $rect
}
function Status-Handle { return [BallTestNative]::Popup($script:PreviewProcess.Id,'NasDiagStatusBubble_') }
function Status-Visible { $handle=Status-Handle; return $handle -ne [IntPtr]::Zero -and [BallTestNative]::IsWindowVisible($handle) }
function Status-Text { return [BallTestNative]::Title((Status-Handle)) }
function Copy-BallScreen([Drawing.Bitmap]$Bitmap,[int]$X,[int]$Y) {
    # 截屏调用偶发返回无效句柄；每次重取资源，只容忍短暂失败，持续失败仍终止验收。
    for ($attempt=0; ; $attempt++) {
        $graphics=[Drawing.Graphics]::FromImage($Bitmap)
        try { $graphics.CopyFromScreen($X,$Y,0,0,$Bitmap.Size); return }
        catch {
            $failure=$_.Exception.GetBaseException()
            if ($failure -isnot [ComponentModel.Win32Exception] -or $failure.NativeErrorCode -ne 6 -or $attempt -ge 5) { throw }
            Write-Warning ('截屏句柄暂时失效，重新获取资源：'+[BallTestNative]::InputState($script:BallHandle))
        } finally { $graphics.Dispose() }
        Start-Sleep -Milliseconds 200
        [Windows.Forms.Application]::DoEvents()
    }
}
function Hover-Status([string]$Text) {
    [void][PreviewWindowNative]::SetWindowPos($background.Handle,$script:BallHandle,0,0,0,0,0x13)
    $rect=Ball-Rect
    [void][PreviewWindowNative]::MovePointer($rect.Right+60,$rect.Bottom+60)
    Start-Sleep -Milliseconds 150
    $center=New-Object BallTestNative+Point ([int](($rect.Left+$rect.Right)/2)),([int](($rect.Top+$rect.Bottom)/2))
    Wait-Ball {
        # 前一次主题切换仍可能分阶段重建验收背景；持续保证鼠标确实悬停在产品窗口上。
        [void][PreviewWindowNative]::SetWindowPos($background.Handle,$script:BallHandle,0,0,0,0,0x13)
        [Windows.Forms.Application]::DoEvents()
        if ([BallTestNative]::WindowFromPoint($center) -ne $script:BallHandle) {return $false}
        [void][PreviewWindowNative]::MovePointer($center.X,$center.Y)
        return (Status-Visible) -and (Status-Text).Contains($Text)
    } "状态气泡汇报：$Text"
    Start-Sleep -Milliseconds 150
}
function Save-Status([string]$Name) {
    Start-Sleep -Milliseconds 150 # 气泡淡入为 100ms，截图记录完成后的实际颜色和文字。
    Assert-Preview (Status-Visible) '状态截图来自本次实际显示的气泡'
    [void][PreviewWindowNative]::SetWindowPos($background.Handle,$script:BallHandle,0,0,0,0,0x13)
    [Windows.Forms.Application]::DoEvents()
    $ball=Ball-Rect; $popup=New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect((Status-Handle),[ref]$popup)
    $left=[Math]::Min($ball.Left,$popup.Left)-12; $top=[Math]::Min($ball.Top,$popup.Top)-12
    $right=[Math]::Max($ball.Right,$popup.Right)+12; $bottom=[Math]::Max($ball.Bottom,$popup.Bottom)+12
    $bitmap=New-Object Drawing.Bitmap ($right-$left),($bottom-$top)
    try {
        Copy-BallScreen $bitmap $left $top
        $path=Join-Path $OutputDirectory "$Name.png"; $bitmap.Save($path,[Drawing.Imaging.ImageFormat]::Png)
        $script:Screenshots.Add($path)
    } finally {$bitmap.Dispose()}
}
function Set-BallTheme([string]$Theme) {
    Show-BallMain; [void](Open-Settings); Select-Section '外观'
    $themeControl = if ($Theme -eq 'softlight' -and $importedThemeId) {'Theme_' + $importedThemeId.Substring(8)} elseif($Theme -eq 'softlight') {'ThemeSoftlight'} elseif($Theme -eq 'obsidian') {'ThemeObsidian'} else {'ThemeSystem'}
    $expected = if ($Theme -eq 'softlight' -and $importedThemeId) {$importedThemeId} else {$Theme}
    if ($themeControl.StartsWith('Theme_')) {
        $scroll = (Find-Id 'SettingsScroll').GetCurrentPattern([Windows.Automation.ScrollPattern]::Pattern)
        if ($scroll.Current.VerticallyScrollable) {$scroll.SetScrollPercent(-1,40); Start-Sleep -Milliseconds 200}
        Toggle-Element (Find-Id $themeControl)
    } else {Toggle-Element (Find-Id $themeControl)}
    Wait-Ball { (Read-BallConfig).ui_theme -eq $expected } "气泡验收切换本实例主题：$expected"
    Close-Settings; Hide-BallMain
    $background.BackColor=if($Theme -eq 'obsidian') {[Drawing.Color]::FromArgb(28,38,53)} else {[Drawing.Color]::FromArgb(244,247,252)}
    [Windows.Forms.Application]::DoEvents()
    [void][PreviewWindowNative]::SetForegroundWindow($background.Handle)
    [void][PreviewWindowNative]::SetWindowPos($background.Handle,$script:BallHandle,0,0,0,0,0x13)
}
function Verify-StatusHover {
    Set-BallTheme 'softlight'
    $rect=Ball-Rect; $x=[int](($rect.Left+$rect.Right)/2); $y=[int](($rect.Top+$rect.Bottom)/2)
    [void][PreviewWindowNative]::MovePointer($rect.Right+60,$rect.Bottom+60); Start-Sleep -Milliseconds 200
    [void][PreviewWindowNative]::SetWindowPos($background.Handle,$script:BallHandle,0,0,0,0,0x13)
    [void][PreviewWindowNative]::MovePointer($x,$y); Start-Sleep -Milliseconds 120
    Assert-Preview (!(Status-Visible)) '短暂停留不会立即弹出状态气泡'
    [void][PreviewWindowNative]::MovePointer($rect.Right+60,$rect.Bottom+60); Start-Sleep -Milliseconds 350
    Assert-Preview (!(Status-Visible)) '离开时取消尚未完成的悬停延迟'
    Hover-Status '就绪 · 监控中'
    $handle=Status-Handle; $popup=New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($handle,[ref]$popup)
    $bounds=New-Object Drawing.Rectangle $popup.Left,$popup.Top,($popup.Right-$popup.Left),($popup.Bottom-$popup.Top)
    $ballBounds=New-Object Drawing.Rectangle $rect.Left,$rect.Top,($rect.Right-$rect.Left),($rect.Bottom-$rect.Top)
    Assert-Preview ($work.Contains($bounds) -and !$bounds.IntersectsWith($ballBounds)) '真实状态气泡位于工作区内且不覆盖球体'
    $styles=[BallTestNative]::GetWindowLongPtrW($handle,-20).ToInt64()
    Assert-Preview (($styles -band 0x080800A8) -eq 0x080800A8) '只读气泡使用分层、鼠标穿透、工具窗口、不激活和置顶样式'
    $point=New-Object BallTestNative+Point ([int](($popup.Left+$popup.Right)/2)),([int](($popup.Top+$popup.Bottom)/2))
    Assert-Preview ([BallTestNative]::WindowFromPoint($point) -ne $handle) '气泡实色中心仍允许鼠标操作下层窗口'
    Assert-Preview ([Windows.Automation.AutomationElement]::FromHandle($handle).Current.Name.Contains('就绪 · 监控中')) '系统辅助功能可读取完整气泡汇报'
    Assert-Preview ([BallTestNative]::ProcessId([BallTestNative]::GetForegroundWindow()) -ne $script:PreviewProcess.Id) '悬停气泡不抢走前台焦点'
    Save-Status '13-status-idle-light'
    [void][PreviewWindowNative]::MovePointer($rect.Right+60,$rect.Bottom+60); Start-Sleep -Milliseconds 35
    [void][PreviewWindowNative]::MovePointer($x,$y); Start-Sleep -Milliseconds 180
    Assert-Preview (Status-Visible) '快速返回从当前渐变恢复气泡'
    Mouse-Down
    try {
        Start-Sleep -Milliseconds 60; Assert-Preview (!(Status-Visible)) '按下球体立即关闭气泡'
        [void][PreviewWindowNative]::MovePointer($x+12,$y); Start-Sleep -Milliseconds 350
        Assert-Preview (!(Status-Visible)) '拖动过程中悬停延迟不会重新弹出气泡'
        [void][PreviewWindowNative]::MovePointer($x,$y); Start-Sleep -Milliseconds 80
    } finally {Mouse-Up}
    Wait-Ball { (Status-Visible) } '拖动结束后按鼠标命中恢复状态气泡'
    [PreviewWindowNative]::mouse_event(8,0,0,0,[UIntPtr]::Zero); [PreviewWindowNative]::mouse_event(16,0,0,0,[UIntPtr]::Zero)
    Start-Sleep -Milliseconds 400; Assert-Preview (!(Status-Visible)) '右键菜单显示期间不弹出状态气泡'
    Send-PreviewKey 0x1B; Start-Sleep -Milliseconds 200
    Set-BallTheme 'obsidian'; Hover-Status '就绪 · 监控中'; Save-Status '13-status-idle-dark'
    if ($Accessibility) {
        $animations=[BallTestNative]::AnimationsEnabled(); $contrast=[BallAccessibilityNative]::ReadContrast()
        try {
            [BallAccessibilityNative]::SetAnimations($false); Wait-BallSurface
            Hover-Status '就绪 · 监控中'; Save-Status '13-status-reduced'
            $current=Ball-Rect
            [void][PreviewWindowNative]::MovePointer($current.Right+60,$current.Bottom+60); Start-Sleep -Milliseconds 40
            Assert-Preview (!(Status-Visible)) '关闭系统动画后状态气泡直接隐藏'
            [BallAccessibilityNative]::SetContrast($contrast,$true); Wait-BallSurface; Start-Sleep -Milliseconds 1500
            Hover-Status '就绪 · 监控中'; Save-Status '13-status-contrast'
            Assert-Preview ([Windows.Automation.AutomationElement]::FromHandle((Status-Handle)).Current.Name.Contains('就绪 · 监控中')) '高对比度保留可读状态与完整辅助功能文本'
        } finally {
            try {[BallAccessibilityNative]::SetContrast($contrast,($contrast.Flags -band 1) -ne 0)}
            finally {[BallAccessibilityNative]::SetAnimations($animations)}
        }
        Wait-BallSurface; Start-Sleep -Milliseconds 650
    }
    Set-BallTheme 'system'
    foreach($position in @(@(($work.Left+8),($work.Top+8)),@(($work.Right-72),($work.Bottom-72)))) {
        Drag-Ball $position[0] $position[1]; Hover-Status '就绪 · 监控中'
        $edgeBall=Ball-Rect; $edgePopup=New-Object PreviewWindowNative+Rect
        [void][PreviewWindowNative]::GetWindowRect((Status-Handle),[ref]$edgePopup)
        $edgeBounds=New-Object Drawing.Rectangle $edgePopup.Left,$edgePopup.Top,($edgePopup.Right-$edgePopup.Left),($edgePopup.Bottom-$edgePopup.Top)
        $toRight=$position[0] -lt ($work.Left+$work.Width/2)
        Assert-Preview ($work.Contains($edgeBounds) -and $(if($toRight) {$edgePopup.Left -ge $edgeBall.Right} else {$edgePopup.Right -le $edgeBall.Left})) '真实屏幕边缘气泡自动换侧并保持完整可见'
    }
    Drag-Ball $rect.Left $rect.Top
    $restore=Ball-Rect; [void][PreviewWindowNative]::MovePointer($restore.Right+60,$restore.Bottom+60)
}
function Verify-InfoNotifications {
    # 用真实右键入口触发无候选包错误，不伪造核心事件，也不加入额外分析任务。
    $empty=Join-Path $testRoot '通知验收空目录'
    [void][IO.Directory]::CreateDirectory($empty)
    $rect=Ball-Rect
    [void][PreviewWindowNative]::MovePointer($rect.Right+60,$rect.Bottom+60)
    $request=Start-Process -FilePath $PreviewExe -ArgumentList "--data-dir `"$data`" --shell-analyze `"$empty`"" -PassThru -WindowStyle Hidden
    Assert-Preview ($request.WaitForExit(5000) -and $request.ExitCode -eq 0) '右键通知请求经现有单实例入口正常转交'
    Wait-Ball { (Status-Visible) -and (Status-Text).Contains('右键分析未执行') } '右键入口失败在悬浮球气泡内自动展示' 3
    $tip=[BallTestNative]::Popup($script:PreviewProcess.Id,'tooltips_class32')
    Assert-Preview (![BallTestNative]::IsWindowVisible($tip)) '通知复用主题气泡而不显示旧操作提示'
    Assert-Preview (![BallTestNative]::IsWindowVisible($script:MainHandle) -and [BallTestNative]::ProcessId([BallTestNative]::GetForegroundWindow()) -ne $script:PreviewProcess.Id) '悬浮球通知保持主窗口隐藏且不抢焦点'
    Save-Status '16-notification-info'
    Wait-Ball { !(Status-Visible) } '通知六秒结束后空闲且鼠标远离时收起气泡' 10
    Show-BallMain; Set-LogExpanded $true
    $log=(Find-Id 'RunLog').GetCurrentPattern([Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
    Assert-Preview ($log.Contains('已交由悬浮球显示提示：右键分析未执行') -and !$log.Contains('已请求系统提示：右键分析未执行')) '悬浮球可用时通知只走球旁气泡'
    [void](Open-Settings); Toggle-Element (Find-Id 'FloatingBallSwitch')
    Wait-Ball { !(Read-BallConfig).floating_ball_enabled } '通知回退验收仅关闭本测试实例悬浮球'
    Close-Settings; Hide-BallMain
    $request=Start-Process -FilePath $PreviewExe -ArgumentList "--data-dir `"$data`" --shell-analyze `"$empty`"" -PassThru -WindowStyle Hidden
    Assert-Preview ($request.WaitForExit(5000) -and $request.ExitCode -eq 0) '关闭悬浮球后通知请求仍正常转交'
    Show-BallMain; Set-LogExpanded $true
    Wait-Ball {
        $log=(Find-Id 'RunLog').GetCurrentPattern([Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
        return $log.Contains('已请求系统提示：右键分析未执行')
    } '关闭悬浮球后回退请求 Windows 系统通知'
    [void](Open-Settings); Toggle-Element (Find-Id 'FloatingBallSwitch')
    Wait-Ball { (Read-BallConfig).floating_ball_enabled } '通知验收恢复本测试实例悬浮球'
    Close-Settings; Set-LogExpanded $false; Hide-BallMain
    Wait-Ball { Ball-Visible } '通知验收结束恢复悬浮球显示'
}
function Save-Ball([string]$Name) {
    # 背景紧邻球体下方且不激活；避免其它窗口改变透明边缘的实际截图。
    [void][PreviewWindowNative]::SetWindowPos($background.Handle,$script:BallHandle,0,0,0,0,0x13)
    [Windows.Forms.Application]::DoEvents()
    $rect = Ball-Rect
    $center = New-Object BallTestNative+Point ([int](($rect.Left+$rect.Right)/2)),([int](($rect.Top+$rect.Bottom)/2))
    Wait-Ball {
        [void][PreviewWindowNative]::SetWindowPos($background.Handle,$script:BallHandle,0,0,0,0,0x13)
        [Windows.Forms.Application]::DoEvents()
        return [BallTestNative]::WindowFromPoint($center) -eq $script:BallHandle
    } '截图时球体未被系统主题遮罩覆盖'
    $bitmap = New-Object Drawing.Bitmap ($rect.Right-$rect.Left+24),($rect.Bottom-$rect.Top+24)
    try {
        Copy-BallScreen $bitmap ($rect.Left-12) ($rect.Top-12)
        $path = Join-Path $OutputDirectory "$Name.png"
        $bitmap.Save($path,[Drawing.Imaging.ImageFormat]::Png)
        $script:Screenshots.Add($path)
    } finally { $bitmap.Dispose() }
}
function Ball-Snapshot([switch]$Receiving) {
    [void][PreviewWindowNative]::SetWindowPos($background.Handle,$script:BallHandle,0,0,0,0,0x13)
    [Windows.Forms.Application]::DoEvents()
    $rect = Ball-Rect
    $center = New-Object BallTestNative+Point ([int](($rect.Left+$rect.Right)/2)),([int](($rect.Top+$rect.Bottom)/2))
    Wait-Ball {
        [void][PreviewWindowNative]::SetWindowPos($background.Handle,$script:BallHandle,0,0,0,0,0x13)
        [Windows.Forms.Application]::DoEvents()
        return [BallTestNative]::WindowFromPoint($center) -eq $script:BallHandle
    } '静态检查时球体未被系统主题遮罩覆盖'
    if ($Receiving) {
        Wait-BallSurface -KeepPointer
        Start-Sleep -Milliseconds 100 # 让新进入的静态形态完成桌面合成。
        Wait-BallSurface -KeepPointer
    }
    $bitmap = New-Object Drawing.Bitmap ($rect.Right-$rect.Left),($rect.Bottom-$rect.Top)
    try { Copy-BallScreen $bitmap $rect.Left $rect.Top }
    catch { $bitmap.Dispose(); throw }
    return $bitmap
}
function Ball-Differs($First,$Second) {
    for ($y=0;$y -lt $First.Height;$y++) {
        for ($x=0;$x -lt $First.Width;$x++) {
            if ($First.GetPixel($x,$y).ToArgb() -ne $Second.GetPixel($x,$y).ToArgb()) { return $true }
        }
    }
    return $false
}
function Wait-BallSurface([switch]$KeepPointer) {
    $rect = Ball-Rect
    $center = New-Object BallTestNative+Point ([int](($rect.Left+$rect.Right)/2)),([int](($rect.Top+$rect.Bottom)/2))
    $x = if($KeepPointer) {$center.X} else {$rect.Right+60}
    $y = if($KeepPointer) {$center.Y} else {$rect.Bottom+60}
    [void][PreviewWindowNative]::MovePointer($x,$y)
    # Windows 主题遮罩会临时触发 DragLeave；WinForms 背景重建后也可能升到球体前面。
    Wait-Ball {
        [void][PreviewWindowNative]::SetWindowPos($background.Handle,$script:BallHandle,0,0,0,0,0x13)
        [Windows.Forms.Application]::DoEvents()
        return [BallTestNative]::WindowFromPoint($center) -eq $script:BallHandle
    } '等待系统主题遮罩结束，球体中心恢复真实命中'
    [void][PreviewWindowNative]::MovePointer($x,$y)
    if ($KeepPointer) {
        Wait-Ball {
            [void][PreviewWindowNative]::SetWindowPos($background.Handle,$script:BallHandle,0,0,0,0,0x13)
            [Windows.Forms.Application]::DoEvents()
            if ([BallTestNative]::WindowFromPoint($center) -ne $script:BallHandle) { return $false }
            # 主题遮罩可能分阶段重建；消失后再次发送真实鼠标移动，触发 OLE DragEnter。
            if (![BallTestNative]::Title($script:BallHandle).Contains('松开加入分析')) {
                [void][PreviewWindowNative]::MovePointer($rect.Right+60,$rect.Bottom+60)
                Start-Sleep -Milliseconds 25
            }
            [void][PreviewWindowNative]::MovePointer($x,$y)
            return [BallTestNative]::Title($script:BallHandle).Contains('松开加入分析')
        } '系统主题切换后重新进入真实接收舱'
    }
}
function Verify-BallAccessibility([string]$Form,[switch]$KeepPointer) {
    if (!$Accessibility) { return }
    $before = Ball-Rect
    if (!$KeepPointer) { [void][PreviewWindowNative]::MovePointer($before.Right+60,$before.Bottom+60) }
    $animations = [BallTestNative]::AnimationsEnabled()
    $contrast = [BallAccessibilityNative]::ReadContrast()
    $reduced = $null; $high = $null
    try {
        [BallAccessibilityNative]::SetAnimations($false)
        Wait-Ball { ![BallTestNative]::AnimationsEnabled() } "$Form：实际关闭 Windows 系统动画"
        Wait-BallSurface -KeepPointer:$KeepPointer
        Start-Sleep -Milliseconds 750
        $reduced = Ball-Snapshot -Receiving:$KeepPointer
        Start-Sleep -Milliseconds 650
        $after = Ball-Snapshot -Receiving:$KeepPointer
        try { Assert-Preview (!(Ball-Differs $reduced $after)) "$Form：减少动画后真实窗口保持静态" }
        finally { $after.Dispose() }
        Save-Ball ("11-$Form-reduced")
        [BallAccessibilityNative]::SetContrast($contrast,$true)
        Wait-Ball { ([BallAccessibilityNative]::ReadContrast().Flags -band 1) -ne 0 } "$Form：实际开启 Windows 高对比度"
        Wait-BallSurface -KeepPointer:$KeepPointer
        Start-Sleep -Milliseconds 1600 # 系统配色与桌面主题通知分阶段完成，再检查球体静态画面。
        $high = Ball-Snapshot -Receiving:$KeepPointer
        if (($contrast.Flags -band 1) -eq 0) { Assert-Preview (Ball-Differs $reduced $high) "$Form：高对比度切换为系统色轮廓" }
        $colors = @(5,13,14,8) | ForEach-Object {
            $rgb = [BallAccessibilityNative]::GetSysColor($_)
            [Drawing.Color]::FromArgb(255,($rgb -band 255),(($rgb -shr 8) -band 255),(($rgb -shr 16) -band 255)).ToArgb()
        }
        $matches = 0
        for ($y=0;$y -lt $high.Height;$y++) { for ($x=0;$x -lt $high.Width;$x++) {
            if ($colors -contains $high.GetPixel($x,$y).ToArgb()) { $matches++ }
        } }
        Assert-Preview ($matches -ge 20) "$Form：实际像素使用当前 Windows 系统颜色"
        Start-Sleep -Milliseconds 500
        $after = Ball-Snapshot -Receiving:$KeepPointer
        try {
            $different = Ball-Differs $high $after
            if ($different) {
                $high.Save((Join-Path $OutputDirectory "12-$Form-before.png"),[Drawing.Imaging.ImageFormat]::Png)
                $after.Save((Join-Path $OutputDirectory "12-$Form-after.png"),[Drawing.Imaging.ImageFormat]::Png)
            }
            Assert-Preview (!$different) "$Form：高对比度真实窗口保持静态"
        }
        finally { $after.Dispose() }
        Save-Ball ("12-$Form-contrast")
    } finally {
        # 即使中途断言失败，也先恢复系统设置，再关闭本次实例。
        try { [BallAccessibilityNative]::SetContrast($contrast,($contrast.Flags -band 1) -ne 0) }
        finally {
            [BallAccessibilityNative]::SetAnimations($animations)
            if ($reduced) { $reduced.Dispose() }
            if ($high) { $high.Dispose() }
        }
    }
    Wait-Ball { [BallTestNative]::AnimationsEnabled() -eq $animations -and ([BallAccessibilityNative]::ReadContrast().Flags -band 1) -eq ($contrast.Flags -band 1) } "$Form：恢复原系统动画与高对比度设置"
    Wait-BallSurface -KeepPointer:$KeepPointer
    Start-Sleep -Milliseconds 650 # 等待各窗口处理系统配色与主题恢复通知。
    if ($KeepPointer) { Wait-BallSurface -KeepPointer }
    $afterPosition = Ball-Rect
    Assert-Preview ($before.Left -eq $afterPosition.Left -and $before.Top -eq $afterPosition.Top) "$Form：切换辅助功能保持悬浮球位置"
}
function Show-BallMain {
    [void][BallTestNative]::PostMessageW($script:MainHandle,0x8001,[UIntPtr]::Zero,[IntPtr]0x202)
    Wait-Ball { [BallTestNative]::IsWindowVisible($script:MainHandle) } '托盘恢复主窗口'
    Switch-Root $script:MainHandle
}
function Hide-BallMain {
    Switch-Root $script:MainHandle
    # 原生关闭消息仍经过产品的关闭设置，不依赖桌面其它窗口的焦点。
    [void][BallTestNative]::PostMessageW($script:MainHandle,0x10,[UIntPtr]::Zero,[IntPtr]::Zero)
    Wait-Ball { ![BallTestNative]::IsWindowVisible($script:MainHandle) } '关闭主窗口隐藏到托盘'
}
function Stop-Preview {
    if (!$script:PreviewProcess -or $script:PreviewProcess.HasExited) { return }
    Show-BallMain
    [void](Open-Settings)
    $name = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty),'关闭窗口时'
    $type = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ControlTypeProperty),([Windows.Automation.ControlType]::ComboBox)
    $combo = $script:Root.FindFirst([Windows.Automation.TreeScope]::Descendants,(New-Object Windows.Automation.AndCondition $name,$type))
    $combo.GetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Select-Section '退出软件'
    $combo.GetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse()
    Wait-Ball { !(Read-BallConfig).close_to_tray } '仅测试配置切换为完全退出'
    Close-Settings
    [void][BallTestNative]::PostMessageW($script:MainHandle,0x10,[UIntPtr]::Zero,[IntPtr]::Zero)
    if (!$script:PreviewProcess.WaitForExit(5000)) { $script:PreviewProcess.Kill(); throw '本测试实例未能正常退出' }
    $restartConfig = Read-BallConfig
    $restartConfig.close_to_tray = $true
    [IO.File]::WriteAllText($configPath, ($restartConfig | ConvertTo-Json -Depth 5), (New-Object Text.UTF8Encoding $false))
}
function Start-BallSilent {
    $script:PreviewProcess = Start-Process -FilePath $PreviewExe -ArgumentList "--silent --data-dir `"$data`"" -PassThru -WindowStyle Hidden
    Wait-Ball { $script:MainHandle = [BallTestNative]::Find($script:PreviewProcess.Id,$false); $script:MainHandle -ne [IntPtr]::Zero } '静默启动创建隐藏主窗口'
    Wait-Ball { Ball-Visible } '旧配置缺少字段时默认显示悬浮球'
    Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('就绪') } '悬浮球显示核心真实就绪状态'
}
function Mouse-Down { [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero) }
function Mouse-Up { [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero) }
function Drag-Ball([int]$X,[int]$Y) {
    Wait-BallSurface
    $rect = Ball-Rect
    $sx = [int](($rect.Left+$rect.Right)/2); $sy = [int](($rect.Top+$rect.Bottom)/2)
    $startPoint = New-Object BallTestNative+Point $sx,$sy
    Wait-Ball {
        [void][PreviewWindowNative]::MovePointer($sx,$sy)
        return [BallTestNative]::PointerAt($startPoint) -and [BallTestNative]::WindowFromPoint($startPoint) -eq $script:BallHandle
    } '拖动起点实际位于本次悬浮球中心'
    Mouse-Down
    Wait-Ball { [BallTestNative]::Captured($script:BallHandle) } '拖动前悬浮球实际获得鼠标捕获'
    for ($step=1; $step -le 12; $step++) {
        [void][PreviewWindowNative]::MovePointer([int]($sx+($X+32-$sx)*$step/12),[int]($sy+($Y+32-$sy)*$step/12))
        Start-Sleep -Milliseconds 30
    }
    Mouse-Up
    $moved = Ball-Rect
    $expectedX = ($moved.Left-$work.Left)/[double][Math]::Max(1,$work.Width-($moved.Right-$moved.Left))
    $expectedY = ($moved.Top-$work.Top)/[double][Math]::Max(1,$work.Height-($moved.Bottom-$moved.Top))
    Wait-Ball {
        $saved = (Read-BallConfig).floating_ball_position
        return $null -ne $saved -and [Math]::Abs($saved.x-$expectedX) -lt 0.001 -and [Math]::Abs($saved.y-$expectedY) -lt 0.001
    } '拖动结束后保存本次悬浮球位置'
}
function Explorer-Item([string]$Name) {
    $root = [Windows.Automation.AutomationElement]::FromHandle([IntPtr]$explorer.HWND)
    $condition = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ControlTypeProperty),([Windows.Automation.ControlType]::ListItem)
    foreach ($item in $root.FindAll([Windows.Automation.TreeScope]::Descendants,$condition)) {
        if ($item.Current.Name -eq $Name -or $item.Current.Name -eq [IO.Path]::GetFileNameWithoutExtension($Name)) { return $item }
    }
    throw "Explorer 未显示测试项：$Name"
}
function Drop-ExplorerItems([string[]]$Names,[string]$Screenshot,[switch]$Cancel) {
    [void][PreviewWindowNative]::SetForegroundWindow([IntPtr]$explorer.HWND)
    Start-Sleep -Milliseconds 200
    Assert-Preview ([BallTestNative]::GetForegroundWindow() -eq [IntPtr]$explorer.HWND) '拖放源 Explorer 已在前台'
    for ($i=0; $i -lt $Names.Length; $i++) {
        $item = $explorer.Document.Folder.ParseName($Names[$i])
        $flags = if ($i -eq 0) { 0x1D } else { 0x09 }
        $explorer.Document.SelectItem($item,$flags)
    }
    Start-Sleep -Milliseconds 250
    $item = Explorer-Item $Names[0]
    $source = $item.Current.BoundingRectangle
    $rect = Ball-Rect
    # 文件名隐藏扩展名后可能只有两个字；从图标开始拖动，避免落在名称后的空白处。
    $sx = [int]($source.Left+12); $sy = [int](($source.Top+$source.Bottom)/2)
    $x = [int](($rect.Left+$rect.Right)/2); $y = [int](($rect.Top+$rect.Bottom)/2)
    [void][PreviewWindowNative]::SetForegroundWindow([IntPtr]$explorer.HWND)
    Wait-Ball { [BallTestNative]::GetForegroundWindow() -eq [IntPtr]$explorer.HWND } '选择文件后重新确认 Explorer 在前台'
    Write-Output "Explorer 拖入 $($Names -join ', ')：($sx,$sy) → ($x,$y)，已选 $($explorer.Document.SelectedItems().Count) 项"
    $explorerRect = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect([IntPtr]$explorer.HWND,[ref]$explorerRect)
    $sourceShot = New-Object Drawing.Bitmap ($explorerRect.Right-$explorerRect.Left),($explorerRect.Bottom-$explorerRect.Top)
    try {
        Copy-BallScreen $sourceShot $explorerRect.Left $explorerRect.Top
        $sourceShot.Save((Join-Path $OutputDirectory 'explorer-source.png'),[Drawing.Imaging.ImageFormat]::Png)
    } finally { $sourceShot.Dispose() }
    [void][PreviewWindowNative]::MovePointer($sx,$sy)
    Start-Sleep -Milliseconds 150
    $sourcePoint = New-Object BallTestNative+Point $sx,$sy
    Assert-Preview ([BallTestNative]::GetForegroundWindow() -eq [IntPtr]$explorer.HWND -and [BallTestNative]::PointerAt($sourcePoint) -and
        [BallTestNative]::ProcessId([BallTestNative]::WindowFromPoint($sourcePoint)) -eq [BallTestNative]::ProcessId([IntPtr]$explorer.HWND)) '拖拽起点实际位于 Explorer；没有被其它桌面操作打断'
    [void][PreviewWindowNative]::SetWindowPos($background.Handle,$script:BallHandle,0,0,0,0,0x13)
    $targetPoint = New-Object BallTestNative+Point $x,$y
    Assert-Preview ([BallTestNative]::WindowFromPoint($targetPoint) -eq $script:BallHandle) '每次拖入前球体中心实际命中接收窗口'
    Mouse-Down
    Start-Sleep -Milliseconds 150
    try {
        for ($step=1; $step -le 20; $step++) {
            [void][PreviewWindowNative]::MovePointer([int]($sx+($x-$sx)*$step/20),[int]($sy+($y-$sy)*$step/20))
            Start-Sleep -Milliseconds 25
        }
        Start-Sleep -Milliseconds 250
        if ($Screenshot) {
            Wait-BallSurface -KeepPointer
            Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('松开加入分析') } '有效 Explorer 拖入展开接收舱'
            Start-Sleep -Milliseconds 300
            $background.BackColor = [Drawing.Color]::FromArgb(244,247,252)
            [Windows.Forms.Application]::DoEvents(); Save-Ball ($Screenshot + '-light')
            $background.BackColor = [Drawing.Color]::FromArgb(28,38,53)
            [Windows.Forms.Application]::DoEvents(); Save-Ball ($Screenshot + '-dark')
            if ($Screenshot -eq '04-drag-hover') {
                if ([BallTestNative]::AnimationsEnabled() -and ![Windows.Forms.SystemInformation]::HighContrast) {
                    $flowStart = Ball-Snapshot -Receiving
                    try {
                        Start-Sleep -Milliseconds 250
                        $flowNext = Ball-Snapshot -Receiving
                        try {
                            $arrowChanged = $false; $bodyChanged = $false
                            $pixelScale = $flowStart.Width / 64.0
                            for ($flowY=0; $flowY -lt $flowStart.Height; $flowY++) { for ($flowX=0; $flowX -lt $flowStart.Width; $flowX++) {
                                if ($flowStart.GetPixel($flowX,$flowY).ToArgb() -eq $flowNext.GetPixel($flowX,$flowY).ToArgb()) { continue }
                                if ($flowX -ge 23*$pixelScale -and $flowX -lt 41*$pixelScale -and $flowY -ge 20*$pixelScale -and $flowY -lt 45*$pixelScale) { $arrowChanged=$true }
                                else { $bodyChanged=$true }
                            } }
                            Assert-Preview ($arrowChanged -and !$bodyChanged) '真实接收舱箭头持续流动，舱体、透明边缘及位置保持稳定'
                        } finally { $flowNext.Dispose() }
                    } finally { $flowStart.Dispose() }
                }
                Verify-BallAccessibility 'receiving' -KeepPointer
                Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('松开加入分析') } '接收舱切换辅助功能后仍保持有效拖放命中'
                [void][PreviewWindowNative]::MovePointer($rect.Right+64,$rect.Bottom+64)
                Wait-Ball { ![BallTestNative]::Title($script:BallHandle).Contains('松开加入分析') } '移出球体后按业务状态恢复'
                [void][PreviewWindowNative]::MovePointer($x,$y)
                Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('松开加入分析') } '快速移回球体重新进入接收舱'
                Save-Ball '04-interrupted-return'
            }
            if ($Screenshot -eq '06-receiving-warning') {
                Assert-Preview ([BallTestNative]::Title($script:BallHandle).Contains('存在告警')) '警戒期间接收舱保留告警标记'
            }
        } else {
            Assert-Preview (![BallTestNative]::Title($script:BallHandle).Contains('松开加入分析')) '无效格式不展开接收舱'
        }
        Assert-Preview (!(Status-Visible)) '实际 Explorer 拖入期间关闭状态气泡，保留操作提示'
        if ($Cancel) {
            Send-PreviewKey 0x1B
            Wait-Ball { ![BallTestNative]::Title($script:BallHandle).Contains('松开加入分析') } '按 Escape 取消真实 Explorer 拖放'
        }
    } finally { Mouse-Up }
    Start-Sleep -Milliseconds 100
    [void][PreviewWindowNative]::MovePointer($rect.Right+24,$rect.Bottom+24)
}

# 真实任务形态通过已存在的扫描和重新分析入口触发，独立检查 Explorer 传输链路。
function Analyze-ScannedPackages {
    Invoke-Element (Find-Id 'ScanWatchFolder')
    Wait-Ball { Find-Id 'ScanCandidateList' } '扫描只展示本次测试包候选清单'
    Invoke-Element (Find-Id 'SelectAllScanCandidates')
    $selection=(Find-Id 'ScanCandidateList').GetCurrentPattern([Windows.Automation.SelectionPattern]::Pattern)
    $count=$selection.Current.GetSelection().Count
    Assert-Preview ($count -gt 0) '明确选择本次候选包后提交分析'
    Invoke-Element (Find-Name "分析所选（$count）")
    Wait-Ball { !(Find-Id 'ScanCandidateList') -and (Find-Id 'SettingsFeedback').Current.Name.Contains("加入 $count 个任务") } '扫描选择已提交真实任务'
}
function Verify-LiveStatus {
    # 足够长的真实日志用于观察一秒耗时刷新；只在本次临时监控目录中创建，不用模拟核心事件。
    $longName='diag_悬停状态汇报_长中文文件名_完整系统诊断日志包.tar.gz'
    $input=Join-Path $watch $longName
    $fixture=@'
import io,sys,tarfile
payload=b'2026-10-08T12:00:00+08:00 nas kernel: nvme0: timeout, aborting\n'*1200000
with tarfile.open(sys.argv[1],'w:gz',compresslevel=1) as archive:
    entry=tarfile.TarInfo('var/log/syslog.log');entry.size=len(payload)
    archive.addfile(entry,io.BytesIO(payload))
'@
    python -X utf8 -c $fixture $input
    if ($LASTEXITCODE -ne 0) {throw '创建实时状态汇报日志包失败'}
    # 前一步坏包已验收；移除本次生成的源文件，避免手动扫描再次触发同一异常通知遮住汇报。
    Remove-Item -LiteralPath (Join-Path $watch 'diag_形态坏包.tgz')
    Show-BallMain; [void](Open-Settings); Select-Section '目录管理'; Analyze-ScannedPackages
    Close-Settings; Hide-BallMain
    $away=Ball-Rect; [void][PreviewWindowNative]::MovePointer($away.Right+60,$away.Bottom+60)
    Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('正在扫描日志') } '真实汇报样本进入日志扫描阶段'
    Wait-Ball { (Status-Visible) -and (Status-Text).Contains("分析：$longName") } '鼠标远离球体时运行气泡自动显示真实日志包名'
    Start-Sleep -Milliseconds 3200
    $firstElapsed=[regex]::Match((Status-Text),'已用 (\d+) 秒')
    Assert-Preview ($firstElapsed.Success -and [int]$firstElapsed.Groups[1].Value -ge 3) '自动气泡持续汇报当前耗时，无需首次悬停触发刷新'
    Assert-Preview ((Status-Text).Contains('排队 1') -and (Status-Text).Contains('监控已暂停')) '真实手动任务运行时汇报等待任务并保留监控暂停标记'
    $elapsed=[regex]::Match((Status-Text),'已用 (?:<1 秒|\d+ 秒|\d+分\d+秒|\d+小时\d+分\d+秒)').Value
    Assert-Preview ($elapsed.Length -gt 0) '真实运行任务显示核心快照与单调时钟补齐的处理耗时'
    Wait-Ball {
        $now=[regex]::Match((Status-Text),'已用 (?:<1 秒|\d+ 秒|\d+分\d+秒|\d+小时\d+分\d+秒)').Value
        return (Status-Visible) -and $now.Length -gt 0 -and $now -ne $elapsed
    } '主窗口隐藏且鼠标远离时气泡中的处理耗时继续增长'
    Assert-Preview ([BallTestNative]::ProcessId([BallTestNative]::GetForegroundWindow()) -ne $script:PreviewProcess.Id) '自动运行气泡不抢前台焦点'
    Set-BallTheme 'softlight'; Hover-Status "分析：$longName"; Save-Status '15-status-running-light'
    Set-BallTheme 'obsidian'; Hover-Status "分析：$longName"; Save-Status '15-status-running-dark'
    $popup=Status-Handle
    Assert-Preview ([Windows.Automation.AutomationElement]::FromHandle($popup).Current.Name.Contains($longName)) '长中文文件名视觉省略，辅助功能仍保留完整真实文件名'
    $report=Join-Path $watch 'diag_悬停状态汇报_长中文文件名_完整系统诊断日志包\report\report.html'
    Wait-Ball { Test-Path -LiteralPath $report } '实时状态汇报测试任务生成真实报告' 180
    Wait-Ball { (Status-Visible) -and (Status-Text).Contains('等待分析 · 1 个任务') -and !(Status-Text).Contains($longName) } '连续任务切换时气泡原位汇报最新队列，不停留在已完成任务'
    Set-BallTheme 'system'
}
function Verify-TaskForms {
    Show-BallMain
    Toggle-Monitor
    Wait-Ball { !(Read-BallConfig).monitor_enabled } '暂停自动监控设置已保存'
    Hide-BallMain
    Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('自动监控已暂停') } '监控暂停显示休眠舱状态'
    Hover-Status '监控已暂停 · 可手动分析'; Save-Status '14-status-paused'
    $hoverRect=Ball-Rect; [void][PreviewWindowNative]::MovePointer($hoverRect.Right+60,$hoverRect.Bottom+60)
    Start-Sleep -Milliseconds 600
    $background.BackColor = [Drawing.Color]::FromArgb(244,247,252)
    [Windows.Forms.Application]::DoEvents(); Save-Ball '08-sleeping-light'
    $background.BackColor = [Drawing.Color]::FromArgb(28,38,53)
    [Windows.Forms.Application]::DoEvents(); Save-Ball '08-sleeping-dark'
    Verify-BallAccessibility 'sleeping'
    Start-Sleep -Milliseconds 800 # 恢复系统主题后，先让悬停姿态的归位反馈完成。
    $resting = Ball-Snapshot
    try {
        Start-Sleep -Milliseconds 500
        $after = Ball-Snapshot
        try {
            $different = Ball-Differs $resting $after
            if ($different) {
                $resting.Save((Join-Path $OutputDirectory '08-static-before.png'),[Drawing.Imaging.ImageFormat]::Png)
                $after.Save((Join-Path $OutputDirectory '08-static-after.png'),[Drawing.Imaging.ImageFormat]::Png)
            }
            Assert-Preview (!$different) '休眠舱保持静态，不随机切换表情'
        }
        finally { $after.Dispose() }
    } finally { $resting.Dispose() }
    $input = Join-Path $watch 'diag_形态任务.tgz'
    $report = Join-Path $watch 'diag_形态任务\report\report.html'
    Copy-Item -LiteralPath (Join-Path $packages '日志 A.tgz') -Destination $input
    Show-BallMain; [void](Open-Settings); Select-Section '目录管理'
    Analyze-ScannedPackages
    Close-Settings; Hide-BallMain
    Wait-Ball { Test-Path -LiteralPath $report } '暂停监控仍可手动扫描并生成真实报告'
    Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('自动监控已暂停') } '手动任务结束恢复休眠舱'
    $previousReportTime = (Get-Item -LiteralPath $report).LastWriteTimeUtc
    Show-BallMain
    $script:locked = [IO.File]::Open($input,[IO.FileMode]::Open,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
    try {
        Show-TaskMenu (Find-Task 'diag_形态任务.tgz')
        Invoke-Element (Find-Name '重新分析')
        Wait-Ball { [bool](Find-Name '等待文件写入') } '共享锁使真实任务保持等待状态'
        Hide-BallMain
        Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('等待分析') } '排队任务优先于监控暂停，显示工作能量球'
        $hoverRect=Ball-Rect; [void][PreviewWindowNative]::MovePointer($hoverRect.Right+60,$hoverRect.Bottom+60)
        Wait-Ball { (Status-Visible) -and (Status-Text).Contains('等待分析 · 1 个任务') } '鼠标远离球体时排队气泡自动显示' 2
        Assert-Preview ((Status-Text).Contains('监控已暂停')) '手动任务排队汇报同时保留监控暂停标记'
        Save-Status '14-status-queued'
        Hover-Status '等待分析 · 1 个任务'
        $hoverRect=Ball-Rect; [void][PreviewWindowNative]::MovePointer($hoverRect.Right+60,$hoverRect.Bottom+60)
        Start-Sleep -Milliseconds 650
        Assert-Preview (Status-Visible) '工作气泡在鼠标移开后保持显示'
        if (!$ImportedTheme) {
            $x=[int](($hoverRect.Left+$hoverRect.Right)/2); $y=[int](($hoverRect.Top+$hoverRect.Bottom)/2)
            [void][PreviewWindowNative]::MovePointer($x,$y); Mouse-Down
            try {
                Start-Sleep -Milliseconds 60; Assert-Preview (!(Status-Visible)) '工作期间按下立即收起状态气泡'
                [void][PreviewWindowNative]::MovePointer($x+12,$y); Start-Sleep -Milliseconds 350
                Assert-Preview (!(Status-Visible)) '任务更新不会让拖动中的工作气泡重新弹出'
                [void][PreviewWindowNative]::MovePointer($x,$y)
            } finally {Mouse-Up}
            [void][PreviewWindowNative]::MovePointer($hoverRect.Right+60,$hoverRect.Bottom+60)
            Wait-Ball { (Status-Visible) } '拖动结束且鼠标远离后自动恢复工作气泡'
            $menuPoint=New-Object BallTestNative+Point $x,$y
            Wait-Ball {
                [void][PreviewWindowNative]::MovePointer($x,$y)
                return [BallTestNative]::PointerAt($menuPoint) -and [BallTestNative]::WindowFromPoint($menuPoint) -eq $script:BallHandle
            } '工作期间右键起点实际命中悬浮球'
            [PreviewWindowNative]::mouse_event(8,0,0,0,[UIntPtr]::Zero); [PreviewWindowNative]::mouse_event(16,0,0,0,[UIntPtr]::Zero)
            Wait-Ball { [BallTestNative]::MenuOpen($script:BallHandle) } '工作期间实际打开悬浮球右键菜单'
            # 原生菜单循环可能再次分发右键消息；复现重复进入，不能提前恢复工作气泡。
            [void][BallTestNative]::PostMessageW($script:BallHandle,0x205,[UIntPtr]::Zero,[IntPtr]::Zero)
            Start-Sleep -Milliseconds 400
            Assert-Preview ([BallTestNative]::MenuOpen($script:BallHandle)) '重复右键消息后原菜单仍在显示'
            Assert-Preview (!(Status-Visible)) '工作期间右键菜单优先于状态气泡'
            Send-PreviewKey 0x1B
            [void][PreviewWindowNative]::MovePointer($hoverRect.Right+60,$hoverRect.Bottom+60)
            Wait-Ball { (Status-Visible) } '菜单关闭且鼠标远离后自动恢复工作气泡'
            $empty=Join-Path $testRoot '通知验收空目录'
            $request=Start-Process -FilePath $PreviewExe -ArgumentList "--data-dir `"$data`" --shell-analyze `"$empty`"" -PassThru -WindowStyle Hidden
            Assert-Preview ($request.WaitForExit(5000) -and $request.ExitCode -eq 0) '工作期间通知请求正常转交'
            Wait-Ball { (Status-Visible) -and (Status-Text).Contains('右键分析未执行') } '工作期间通知优先替换状态气泡内容'
            Save-Status '16-notification-working'
            Wait-Ball { (Status-Visible) -and (Status-Text).Contains('等待分析 · 1 个任务') } '通知结束且鼠标远离后自动恢复工作汇报' 10
        }
        $background.BackColor = [Drawing.Color]::FromArgb(244,247,252)
        [Windows.Forms.Application]::DoEvents(); Save-Ball '09-working-light'
        $background.BackColor = [Drawing.Color]::FromArgb(28,38,53)
        [Windows.Forms.Application]::DoEvents(); Save-Ball '09-working-dark'
        Verify-BallAccessibility 'working'
        Assert-Preview (!(Read-BallConfig).monitor_enabled) '工作形态没有自动恢复已暂停的监控'
        Copy-Item -LiteralPath (Join-Path $packages '坏包.tgz') -Destination (Join-Path $watch 'diag_形态坏包.tgz')
        Show-BallMain; [void](Open-Settings); Select-Section '目录管理'
        Analyze-ScannedPackages
        Close-Settings; Hide-BallMain
        Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('日志包处理异常') } '存在排队任务时异常立即优先显示警戒状态'
        $hoverRect=Ball-Rect; [void][PreviewWindowNative]::MovePointer($hoverRect.Right+60,$hoverRect.Bottom+60)
        Wait-Ball { (Status-Visible) -and (Status-Text).Contains('日志包处理异常') } '警戒形态下有等待任务仍自动显示气泡'
        Assert-Preview ((Status-Text).Contains('等待分析 · 1 个任务')) '异常汇报优先且继续展示等待任务'
        Save-Status '14-status-warning'
        $hoverRect=Ball-Rect; [void][PreviewWindowNative]::MovePointer($hoverRect.Right+60,$hoverRect.Bottom+60)
        Start-Sleep -Milliseconds 600
        $background.BackColor = [Drawing.Color]::FromArgb(244,247,252)
        [Windows.Forms.Application]::DoEvents(); Save-Ball '10-warning-light'
        $background.BackColor = [Drawing.Color]::FromArgb(28,38,53)
        [Windows.Forms.Application]::DoEvents(); Save-Ball '10-warning-dark'
        Verify-BallAccessibility 'warning'
        Show-BallMain; Hide-BallMain
        Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('等待分析') } '解除告警后按实时队列恢复工作形态'
        Wait-Ball { (Status-Visible) -and (Status-Text).Contains('等待分析 · 1 个任务') } '告警解除且鼠标远离后气泡自动恢复最新队列'
        Assert-Preview (!(Status-Text).Contains('日志包处理异常')) '告警解除后气泡不保留旧异常'
        if (!$ImportedTheme) {
            Verify-LiveStatus
            # 最后一个任务仍被文件锁阻塞，先保持悬停再释放，核对完成时直接保留最新空闲汇报。
            Hover-Status '等待分析 · 1 个任务'
        }
    } finally { $script:locked.Dispose(); $script:locked = $null }
    Wait-Ball { (Get-Item -LiteralPath $report).LastWriteTimeUtc -gt $previousReportTime } '解除文件锁后排队任务继续生成报告'
    Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('自动监控已暂停') } '队列结束按当前监控设置恢复休眠舱'
    if (!$ImportedTheme) {
        Assert-Preview ((Status-Visible) -and (Status-Text).Contains('监控已暂停 · 可手动分析')) '全部任务结束且仍悬停时保留最新空闲气泡'
    }
    $hoverRect=Ball-Rect; [void][PreviewWindowNative]::MovePointer($hoverRect.Right+60,$hoverRect.Bottom+60)
    Wait-Ball { !(Status-Visible) } '全部任务结束且鼠标远离后收起自动气泡'
    Hover-Status '监控已暂停 · 可手动分析'
    Assert-Preview (Status-Visible) '任务结束后空闲悬停继续显示最新状态'
    $finalRect = Ball-Rect
    Assert-Preview ($finalRect.Left -eq $savedRect.Left -and $finalRect.Top -eq $savedRect.Top) '工作、警戒及休眠形态均保持桌面位置'
    Show-BallMain; Toggle-Monitor
    Wait-Ball { (Read-BallConfig).monitor_enabled } '验收结束恢复本测试实例自动监控'
    Hide-BallMain
    Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('就绪') } '恢复监控后回到正面机器人'
}

try {
    Start-BallSilent
    $testedDpi = [PreviewWindowNative]::GetDpiForWindow($script:BallHandle)
    Assert-Preview (![BallTestNative]::IsWindowVisible($script:MainHandle)) '静默启动悬浮球不显示主窗口'
    $styles = [BallTestNative]::GetWindowLongPtrW($script:BallHandle,-20).ToInt64()
    Assert-Preview (($styles -band 0x08080088) -eq 0x08080088) '透明、置顶、工具窗口和不激活样式已设置'
    $background.Show(); [Windows.Forms.Application]::DoEvents()
    [void][PreviewWindowNative]::SetForegroundWindow($background.Handle)
    Drag-Ball ($work.Right-280) ($work.Top+190)
    # 只检查本应用是否抢焦点，桌面其它应用主动切换前台不归因于悬浮球。
    Assert-Preview (![BallTestNative]::IsWindowVisible($script:MainHandle) -and [BallTestNative]::ProcessId([BallTestNative]::GetForegroundWindow()) -ne $script:PreviewProcess.Id) '拖动不误触点击，不激活主窗口或抢走前台'
    $savedRect = Ball-Rect
    Assert-Preview ([Math]::Abs($savedRect.Left-($work.Right-280)) -le 1 -and [Math]::Abs($savedRect.Top-($work.Top+190)) -le 1) '真实鼠标拖动到指定桌面位置'
    [void][PreviewWindowNative]::MovePointer($savedRect.Right+60,$savedRect.Bottom+60)
    Start-Sleep -Milliseconds 850
    $corner = New-Object BallTestNative+Point ($savedRect.Left+1),($savedRect.Top+1)
    Assert-Preview ([BallTestNative]::WindowFromPoint($corner) -ne $script:BallHandle) '完全透明角落允许操作下方窗口'
    Save-Ball '01-idle-light'
    $background.BackColor = [Drawing.Color]::FromArgb(28,38,53)
    [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 150
    Save-Ball '02-idle-dark'
    $idle = Ball-Snapshot
    try {
        [void][PreviewWindowNative]::MovePointer($savedRect.Left+18,$savedRect.Top+32)
        Start-Sleep -Milliseconds 250
        $hover = Ball-Snapshot
        try { Assert-Preview (Ball-Differs $idle $hover) '真实鼠标悬停改变 3D 表情和姿态' }
        finally { $hover.Dispose() }
        Save-Ball '02-hover-greeting'
        [void][PreviewWindowNative]::MovePointer($savedRect.Left+46,$savedRect.Top+32)
        Start-Sleep -Milliseconds 450
        Save-Ball '02-hover-follow'
        Assert-Preview ([BallTestNative]::ProcessId([BallTestNative]::GetForegroundWindow()) -ne $script:PreviewProcess.Id) '悬停反馈不激活本应用窗口'
    } finally { $idle.Dispose() }
    [void][PreviewWindowNative]::MovePointer($savedRect.Right+60,$savedRect.Bottom+60)
    Start-Sleep -Milliseconds 900
    if ([BallTestNative]::AnimationsEnabled() -and ![Windows.Forms.SystemInformation]::HighContrast) {
        $resting = Ball-Snapshot
        try {
            Wait-Ball {
                $frame = Ball-Snapshot
                try { return Ball-Differs $resting $frame } finally { $frame.Dispose() }
            } '真实空闲窗口随机出现动作或表情'
            Save-Ball '02-random-action'
        } finally { $resting.Dispose() }
    }
    $afterMotion = Ball-Rect
    Assert-Preview ($afterMotion.Left -eq $savedRect.Left -and $afterMotion.Top -eq $savedRect.Top) '悬停和随机动作不改变桌面位置'
    # 主题包路线集中验证素材、形态和拖放；气泡专项路线仍由默认模式完整覆盖。
    if (!$ImportedTheme) { Verify-InfoNotifications; Verify-StatusHover }
    Verify-BallAccessibility 'idle'
    $clickRect = Ball-Rect
    $center = New-Object BallTestNative+Point ([int](($clickRect.Left+$clickRect.Right)/2)),([int](($clickRect.Top+$clickRect.Bottom)/2))
    [void][PreviewWindowNative]::MovePointer($center.X,$center.Y)
    Start-Sleep -Milliseconds 150
    Wait-Ball {
        # WinForms 背景在恢复主题后可能重新置顶，点击前再次放回球体下方。
        [void][PreviewWindowNative]::SetWindowPos($background.Handle,$script:BallHandle,0,0,0,0,0x13)
        [void][PreviewWindowNative]::MovePointer($center.X,$center.Y)
        return [BallTestNative]::PointerAt($center) -and [BallTestNative]::WindowFromPoint($center) -eq $script:BallHandle
    } '机器人中心原生命中悬浮球'
    Mouse-Down
    Wait-Ball { [BallTestNative]::Captured($script:BallHandle) } '鼠标按下后悬浮球实际获得捕获'
    Mouse-Up
    Wait-Ball { [BallTestNative]::IsWindowVisible($script:MainHandle) -and !(Ball-Visible) } '单击恢复主窗口并收起悬浮球'
    Switch-Root $script:MainHandle
    [void](Open-Settings)
    Assert-Preview ((Find-Id 'FloatingBallSwitch').GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq 'On') '常规设置显示默认开启的悬浮球开关'
    Save-Preview '03-settings'
    Toggle-Element (Find-Id 'FloatingBallSwitch')
    Wait-Ball { !(Read-BallConfig).floating_ball_enabled } '关闭开关持久化'
    Close-Settings; Hide-BallMain
    Assert-Preview (!(Ball-Visible)) '关闭开关后隐藏主窗口不再显示悬浮球'
    Show-BallMain; [void](Open-Settings)
    Toggle-Element (Find-Id 'FloatingBallSwitch')
    Wait-Ball { (Read-BallConfig).floating_ball_enabled } '常规设置重新开启悬浮球'
    Close-Settings; Hide-BallMain
    Wait-Ball { Ball-Visible } '重新开启后随隐藏显示'
    Stop-Preview
    Start-BallSilent
    $restored = Ball-Rect
    Assert-Preview ([Math]::Abs($savedRect.Left-$restored.Left) -le 1 -and [Math]::Abs($savedRect.Top-$restored.Top) -le 1) '重启恢复显示器和位置'
    Verify-TaskForms
    Stop-Preview; Start-BallSilent
    if (!$VisualOnly) {
        $shell.Open($packages)
        Wait-Ball {
            foreach ($candidate in $shell.Windows()) {
                try { if ($candidate.Document.Folder.Self.Path -eq $packages) { $script:explorer=$candidate; return $true } } catch { }
            }
            return $false
        } '打开仅包含测试文件的 Explorer 窗口'
        [void][PreviewWindowNative]::SetWindowPos([IntPtr]$explorer.HWND,[IntPtr]::Zero,$work.Left+60,$work.Top+80,780,430,0x14)
        $dropLock = $null
        try {
            # 文件锁让短样本稳定保留在真实等待队列，避免截图速度决定是否能看到入队反馈。
            if (!$ImportedTheme) { $dropLock=[IO.File]::Open((Join-Path $packages '日志 A.tgz'),[IO.FileMode]::Open,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None) }
            Drop-ExplorerItems @('日志 A.tgz','日志 B.tar.gz') '04-drag-hover'
            if (!$ImportedTheme) {
                Wait-Ball { (Status-Visible) -and ((Status-Text).Contains('分析：') -or (Status-Text).Contains('等待分析')) } 'Explorer 松开入队后无需悬停即显示真实任务状态' 3
                $tip=[BallTestNative]::Popup($script:PreviewProcess.Id,'tooltips_class32')
                Assert-Preview (![BallTestNative]::IsWindowVisible($tip)) '入队成功不会用六秒操作提示遮住工作气泡'
                Save-Status '16-status-drop-working'
            }
        } finally { if ($dropLock) { $dropLock.Dispose() } }
        Wait-Ball { (Test-Path -LiteralPath (Join-Path $packages '日志 A\report\report.html')) -and (Test-Path -LiteralPath (Join-Path $packages '日志 B\report\report.html')) } '真实 Explorer 多日志包拖入生成两个报告'
        Assert-Preview (![BallTestNative]::IsWindowVisible($script:MainHandle)) '拖入和分析完成保持主窗口隐藏'
        Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('就绪') } '分析完成恢复就绪状态'
        Wait-Ball { !(Status-Visible) } 'Explorer 批次完成且鼠标远离后自动收起状态气泡'
        $noticeRect=Ball-Rect
        [void][PreviewWindowNative]::MovePointer([int](($noticeRect.Left+$noticeRect.Right)/2),[int](($noticeRect.Top+$noticeRect.Bottom)/2))
        Wait-Ball { (Status-Visible) -and (Status-Text).Contains('就绪 · 监控中') } '批次结束后空闲悬停继续显示当前状态'
        Show-BallMain; Toggle-Monitor
        Wait-Ball { !(Read-BallConfig).monitor_enabled } 'Explorer 手动任务前暂停自动监控'
        Hide-BallMain
        Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('自动监控已暂停') } '暂停期间拖入前显示休眠舱'
        Drop-ExplorerItems @('已解压日志') '05-directory-hover'
        Wait-Ball { Test-Path -LiteralPath (Join-Path $packages '已解压日志\report\report.html') } '拖入已解压日志目录直接分析'
        Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('自动监控已暂停') } '暂停期间 Explorer 手动分析结束恢复休眠舱'
        Assert-Preview (!(Read-BallConfig).monitor_enabled) '手动拖入不会自动恢复监控'
        Show-BallMain; Toggle-Monitor
        Wait-Ball { (Read-BallConfig).monitor_enabled } '手动拖入验收后恢复本实例监控'
        Hide-BallMain
        Drop-ExplorerItems @('无效.txt') ''
        Assert-Preview (!(Test-Path -LiteralPath (Join-Path $packages '无效\report\report.html'))) '无效格式不进入分析'
        Drop-ExplorerItems @('坏包.tgz') '06-bad-hover'
        Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('日志包处理异常') } '坏包共享托盘告警状态'
        if (!$ImportedTheme) {
            $tip=[BallTestNative]::Popup($script:PreviewProcess.Id,'tooltips_class32')
            Wait-Ball { (Status-Visible) -and (Status-Text).Contains('坏包.tgz') } '坏包通知在悬浮球气泡内自动显示'
            Assert-Preview (![BallTestNative]::IsWindowVisible($tip)) '坏包通知复用状态气泡而不显示旧操作提示'
            Save-Status '16-notification-error'
        }
        Save-Ball '06-warning'
        Assert-Preview (![BallTestNative]::IsWindowVisible($script:MainHandle)) '异常提示不显示主窗口或抢焦点'
        $firstReport = Join-Path $packages '日志 A\report\report.html'
        $firstReportTime = (Get-Item -LiteralPath $firstReport).LastWriteTimeUtc
        Drop-ExplorerItems @('日志 A.tgz') '06-receiving-warning' -Cancel
        Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('日志包处理异常') } '取消接收后恢复最新警戒状态'
        Assert-Preview ((Get-Item -LiteralPath $firstReport).LastWriteTimeUtc -eq $firstReportTime) '取消拖入未重新生成已有报告'
        Save-Ball '06-warning-restored'
        Show-BallMain
        Switch-Root $script:MainHandle
        foreach ($draggedName in @('日志 A.tgz','日志 B.tar.gz','已解压日志','坏包.tgz')) {
            Assert-Preview ([bool](Find-Task $draggedName)) "真实拖入任务可操作：$draggedName"
        }
        # 形态验收已留下自己的历史，按本次拖入目录核对，避免将历史条数当成新任务数。
        $dragPrefix = [IO.Path]::GetFullPath($packages) + [IO.Path]::DirectorySeparatorChar
        Wait-Ball {
            $records = Get-Content -LiteralPath (Join-Path $data 'processed.json') -Raw -Encoding UTF8 | ConvertFrom-Json
            return @($records.PSObject.Properties | Where-Object {$_.Name.StartsWith($dragPrefix,[StringComparison]::OrdinalIgnoreCase)}).Count -eq 4
        } '有效拖入共四个任务，无效文件未入队'
        Save-Preview '07-analyzed-tasks'
        Hide-BallMain
        Wait-Ball { [BallTestNative]::Title($script:BallHandle).Contains('就绪') } '主动打开窗口解除共享坏包告警'
    }
    $second = Start-Process -FilePath $PreviewExe -ArgumentList "--data-dir `"$data`"" -PassThru -WindowStyle Hidden
    Assert-Preview ($second.WaitForExit(10000)) '重复启动复用已有进程'
    Wait-Ball { [BallTestNative]::IsWindowVisible($script:MainHandle) -and !(Ball-Visible) } '重复启动恢复主窗口并收起球体'
    Hide-BallMain
    Stop-Preview
    Assert-Preview ([BallTestNative]::Find($script:PreviewProcess.Id,$true) -eq [IntPtr]::Zero) '正常退出销毁悬浮窗口'
    Assert-Preview ((Status-Handle) -eq [IntPtr]::Zero) '正常退出同时销毁状态气泡窗口'
    $completed = $true
} catch {
    Write-Output $_.ScriptStackTrace
    if ($script:BallHandle -ne [IntPtr]::Zero) { try { Save-Ball 'failure' } catch { } }
    if ($script:PreviewProcess -and !$script:PreviewProcess.HasExited) {
        try {
            Show-BallMain
            Set-LogExpanded $true
            Write-Output (Find-Id 'RunLog').GetCurrentPattern([Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
        } catch { Write-Output $_.Exception.Message }
    }
    throw
} finally {
    Mouse-Up
    if ($script:locked) { $script:locked.Dispose(); $script:locked = $null }
    if ($explorer) {
        try { $explorer.Quit() }
        catch { $completed = $false; Write-Output ("关闭本次 Explorer 测试窗口失败：" + $_.Exception.Message) }
    }
    $background.Close(); $background.Dispose()
    try { Stop-Preview } catch {
        $completed = $false
        Write-Output $_.Exception.Message
        if ($script:PreviewProcess -and !$script:PreviewProcess.HasExited) { $script:PreviewProcess.Kill() }
    }
    $photoRows = foreach($entry in @('就绪|01-idle','工作|09-working','监控暂停|08-sleeping','异常提醒|10-warning','接收舱|04-drag-hover')) {
        $label,$name = $entry.Split('|')
        $lightName = if($name -eq '01-idle') {'01-idle-light.png'} else {$name+'-light.png'}
        $darkName = if($name -eq '01-idle') {'02-idle-dark.png'} else {$name+'-dark.png'}
        $lightPath = Join-Path $OutputDirectory $lightName
        $darkPath = Join-Path $OutputDirectory $darkName
        # 只引用本次实际捕获的照片，防止旧截图被误作已通过的验收证据。
        if(!$script:Screenshots.Contains($lightPath) -or !$script:Screenshots.Contains($darkPath)) {continue}
        $lightImage=[Convert]::ToBase64String([IO.File]::ReadAllBytes($lightPath))
        $darkImage=[Convert]::ToBase64String([IO.File]::ReadAllBytes($darkPath))
        "<tr><th>$label</th><td><img src='data:image/png;base64,$lightImage'></td><td><img src='data:image/png;base64,$darkImage'></td></tr>"
    }
    $accessRows = foreach($entry in @('就绪|idle','工作|working','监控暂停|sleeping','异常提醒|warning','接收舱|receiving')) {
        $label,$name = $entry.Split('|')
        $reducedPath = Join-Path $OutputDirectory "11-$name-reduced.png"
        $contrastPath = Join-Path $OutputDirectory "12-$name-contrast.png"
        if(!$script:Screenshots.Contains($reducedPath) -or !$script:Screenshots.Contains($contrastPath)) {continue}
        $reducedImage = [Convert]::ToBase64String([IO.File]::ReadAllBytes($reducedPath))
        $contrastImage = [Convert]::ToBase64String([IO.File]::ReadAllBytes($contrastPath))
        "<tr><th>$label</th><td><img src='data:image/png;base64,$reducedImage'></td><td><img src='data:image/png;base64,$contrastImage'></td></tr>"
    }
    $accessTable = if($accessRows) {"<h2>系统辅助功能实拍</h2><table><thead><tr><th>形态</th><th>减少动画</th><th>高对比度</th></tr></thead><tbody>$($accessRows -join '')</tbody></table>"} else {''}
    $statusPhotos = foreach($entry in @('浅色主题|13-status-idle-light','深色主题|13-status-idle-dark','正在分析 · 浅色主题|15-status-running-light','正在分析 · 深色主题|15-status-running-dark','拖入后自动工作汇报|16-status-drop-working','右键入口通知|16-notification-info','工作期间通知|16-notification-working','坏包错误通知|16-notification-error','监控暂停|14-status-paused','手动任务排队|14-status-queued','异常与排队|14-status-warning','减少动画|13-status-reduced','高对比度|13-status-contrast')) {
        $label,$name=$entry.Split('|'); $path=Join-Path $OutputDirectory "$name.png"
        if (!$script:Screenshots.Contains($path)) {continue}
        $encoded=[Convert]::ToBase64String([IO.File]::ReadAllBytes($path))
        "<figure><figcaption>$label</figcaption><img src='data:image/png;base64,$encoded'></figure>"
    }
    $statusPage=@"
<!doctype html><html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>工作与悬停状态气泡实拍</title>
<style>body{max-width:860px;margin:40px auto;padding:20px;font:15px system-ui,'Microsoft YaHei UI',sans-serif;color:#26364c;background:#f4f7fc}p{line-height:1.7;color:#617087}.photos{display:grid;grid-template-columns:repeat(auto-fit,minmax(360px,1fr));gap:16px}figure{margin:0;padding:20px 12px;border-radius:16px;background:white}figcaption{margin-bottom:16px}img{display:block;max-width:100%;margin:auto}</style>
<h1>悬浮球 · 工作与悬停状态气泡</h1><p>真实原生窗口截图，球体保持 64 逻辑像素。本次桌面 DPI：$testedDpi。浅深主题通过本测试实例的设置切换；照片按原始大小显示。</p><div class="photos">$($statusPhotos -join '')</div></html>
"@
    [IO.File]::WriteAllText((Join-Path $OutputDirectory 'status-bubble-64px.html'),$statusPage)
    $galleryPage = @"
<!doctype html><html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>悬浮球64px实拍</title>
<style>body{max-width:640px;margin:40px auto;padding:20px;font:15px system-ui,'Microsoft YaHei UI',sans-serif;color:#26364c;background:#f4f7fc}p{line-height:1.7;color:#617087}table{border-collapse:collapse;width:100%;background:white;border-radius:16px}th,td{padding:14px;text-align:center}tbody th{text-align:left}img{display:block;margin:auto}</style>
<h1>悬浮球 · 64px真实窗口</h1><p>本次桌面 DPI：$testedDpi。球体为64逻辑像素，照片包含四边各12px留白，按原始大小显示。</p>
<table><thead><tr><th>形态</th><th>浅色背景</th><th>深色背景</th></tr></thead><tbody>$($photoRows -join '')</tbody></table>
$accessTable
<p>接收舱照片只在本次实际拖放进入接收状态后出现。完整拖入链路的通过情况见同目录 floating-ball-results.json。</p></html>
"@
    [IO.File]::WriteAllText((Join-Path $OutputDirectory 'actual-64px.html'),$galleryPage)
    @{completed=$completed;visual_only=[bool]$VisualOnly;imported_theme=[bool]$ImportedTheme;theme_id=$importedThemeId;accessibility_verified=($completed -and $Accessibility);explorer_verified=($completed -and !$VisualOnly);checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();test_directory=$testRoot;dpi=$testedDpi;
      limits=@('当前桌面的真实 DPI 已验证；150%/200% 位置换算另有单元测试，实际混合缩放跨屏仍需设备验证','本脚本不修改自启、更新源或用户数据')} |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $OutputDirectory 'floating-ball-results.json') -Encoding UTF8
    Write-Output "悬浮球实际窗口验收：$($script:Checks.Count) 项，完成：$completed。"
}
