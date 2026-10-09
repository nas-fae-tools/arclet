param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/shell-analysis/verification"
)

# 核心和数据归属本次临时目录。真实 Explorer 使用随机测试动词，不覆盖正式菜单或默认关联。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
. ([scriptblock]::Create($helpers.Substring(0, $boundary))) $Executable $Output
if (Get-NetTCPConnection -LocalPort 53217 -State Listen -ErrorAction SilentlyContinue) {
    throw '单实例端口正在被其它程序使用，请保留现有实例，等其退出后再运行本验收。'
}
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class ShellTestNative {
    [StructLayout(LayoutKind.Sequential)] private struct Rect { public int Left,Top,Right,Bottom; }
    private delegate bool EnumProc(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc callback, IntPtr data);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowTextW(IntPtr window, StringBuilder text, int length);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetClassNameW(IntPtr window, StringBuilder text, int length);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr window, uint message, UIntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra);
    [DllImport("user32.dll")] private static extern IntPtr SendMessageW(IntPtr window,uint message,IntPtr first,IntPtr second);
    [DllImport("user32.dll")] private static extern int GetMenuItemCount(IntPtr menu);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] private static extern int GetMenuStringW(IntPtr menu,uint item,StringBuilder text,int length,uint flags);
    [DllImport("user32.dll")] private static extern bool GetMenuItemRect(IntPtr window,IntPtr menu,uint item,out Rect rect);
    [DllImport("shell32.dll")] public static extern void SHChangeNotify(uint eventId, uint flags, IntPtr first, IntPtr second);
    public static IntPtr Find(uint process) {
        IntPtr found=IntPtr.Zero;
        EnumWindows((window,data)=> {
            uint id;GetWindowThreadProcessId(window,out id);var text=new StringBuilder(256);GetWindowTextW(window,text,256);
            var name=new StringBuilder(256);GetClassNameW(window,name,256);
            if(id==process && text.ToString()=="NAS诊断助手" && name.ToString()!="#32770") { found=window;return false; } return true;
        },IntPtr.Zero);return found;
    }
    public static IntPtr[] MenuWindows(IntPtr explorer) {
        uint owner;GetWindowThreadProcessId(explorer,out owner);
        var classic=new System.Collections.Generic.List<IntPtr>();
        var modern=new System.Collections.Generic.List<IntPtr>();
        EnumWindows((window,data)=> { var name=new StringBuilder(256);GetClassNameW(window,name,256);
            uint id;GetWindowThreadProcessId(window,out id);
            // “显示更多选项”的传统弹窗可由另一个 Explorer 进程承载；不能只按文件夹窗口 PID 查找。
            if(IsWindowVisible(window)) {
                if(name.ToString()=="#32768") classic.Add(window);
                else if(id==owner && name.ToString().Contains("PopupWindow")) modern.Add(window);
            } return true;
        },IntPtr.Zero);return classic.Count>0?classic.ToArray():modern.ToArray();
    }
    // 传统菜单在本机未暴露 UIA 子项；使用原生 HMENU 读取显示文本与屏幕坐标，再真实点击。
    public static int[] FindClassicItem(IntPtr explorer,string name) {
        foreach(var window in MenuWindows(explorer)) {
            var menu=SendMessageW(window,0x01E1,IntPtr.Zero,IntPtr.Zero); // MN_GETHMENU
            for(uint i=0;i<GetMenuItemCount(menu);i++) {
                var text=new StringBuilder(512);GetMenuStringW(menu,i,text,512,0x400);
                if(text.ToString().Replace("&","")==name && GetMenuItemRect(IntPtr.Zero,menu,i,out var rect))
                    return new[]{rect.Left,rect.Top,rect.Right,rect.Bottom};
            }
        } return null;
    }
}
'@
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('ugreen-shell-' + [guid]::NewGuid().ToString('N'))
$data = Join-Path $testRoot 'data'
$packages = Join-Path $testRoot '日志 包目录'
$empty = Join-Path $testRoot '空目录'
foreach ($path in @($data, $packages, $empty)) { [void][IO.Directory]::CreateDirectory($path) }
$configPath = Join-Path $data 'config.json'
@{watch_dirs=@();open_mode='none';close_to_tray=$false;autostart=$false;hotkey_enabled=$false;clean_enabled=$false;
  update_check=$false;monitor_enabled=$false;floating_ball_enabled=$false} | ConvertTo-Json | Set-Content -LiteralPath $configPath -Encoding UTF8
$fixture = @'
import io, tarfile, os, sys
root=sys.argv[1]
for name in ['冷启动 中文.tgz','连续 中文.tar.gz','资源管理器 中文.tgz','窗口可见.tgz','diag_目录日志.tgz','diag_临时.tgz.temp','普通容器包.tgz','格式.TGZ','格式.TAR.GZ','格式.tgz.download.temp']:
    with tarfile.open(os.path.join(root,name),'w:gz') as archive:
        content=b'2026-10-09 ordinary diagnostic log\n'
        info=tarfile.TarInfo('logs/messages');info.size=len(content);archive.addfile(info,io.BytesIO(content))
open(os.path.join(root,'普通.txt'),'w').write('fixture')
open(os.path.join(root,'损坏日志.tgz'),'wb').write(b'bad gzip')
os.makedirs(os.path.join(root,'子目录'))
os.makedirs(os.path.join(root,'另一个目录'))
with tarfile.open(os.path.join(root,'子目录','diag_递归日志.tgz'),'w:gz') as archive:
    content=b'ordinary diagnostic log\n';info=tarfile.TarInfo('logs/messages');info.size=len(content);archive.addfile(info,io.BytesIO(content))
'@
& "$PSScriptRoot/../envs/tgz-build/Scripts/python.exe" -c $fixture $packages
if ($LASTEXITCODE -ne 0) { throw '创建右键验收日志包失败。' }
$shell = New-Object -ComObject Shell.Application
$explorer = $null
$menuRegistered = $false
$verb = 'NasDiag.Verify.' + [guid]::NewGuid().ToString('N')
$completed = $false

function Wait-Shell([scriptblock]$Condition, [string]$Message) {
    $deadline = (Get-Date).AddSeconds(25)
    do { if (& $Condition) { Assert-Preview $true $Message; return }; Start-Sleep -Milliseconds 100 } while ((Get-Date) -lt $deadline)
    throw "超时：$Message"
}
function Start-ShellInput([string]$Path) {
    Start-Process -FilePath $PreviewExe -ArgumentList "--data-dir `"$data`" --shell-analyze `"$Path`"" -PassThru -WindowStyle Hidden
}
function Submit-ShellInput([string]$Path) {
    $child = Start-ShellInput $Path
    if (!$child.WaitForExit(10000)) { $child.Kill(); throw "右键请求转交未完成：$Path" }
    if ($child.ExitCode -ne 0) { throw "右键请求转交失败：$Path" }
}
function Show-ShellMain {
    $child = Start-Process -FilePath $PreviewExe -ArgumentList "--data-dir `"$data`"" -PassThru -WindowStyle Hidden
    if (!$child.WaitForExit(10000)) { throw '普通启动未转交到现有实例。' }
    Wait-Shell { [ShellTestNative]::IsWindowVisible($script:MainHandle) } '普通启动仍能唤起原窗口'
    Switch-Root $script:MainHandle
    Start-Sleep -Milliseconds 350
}
function Feedback-Contains([string]$Text) {
    $feedback = Find-Id 'PreviewFeedback'
    return $feedback -and $feedback.Current.Name.Contains($Text)
}
function Find-ShellMenu {
    [ShellTestNative]::FindClassicItem([IntPtr]$explorer.HWND,'用 NAS诊断助手分析（隔离验收）')
}
function Find-ExplorerMenuItem([string]$Name) {
    foreach ($handle in [ShellTestNative]::MenuWindows([IntPtr]$explorer.HWND)) {
        $root = [Windows.Automation.AutomationElement]::FromHandle($handle)
        foreach ($item in $root.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)) {
            if ($item.Current.ControlType -eq [Windows.Automation.ControlType]::MenuItem -and
                !$item.Current.IsOffscreen -and $item.Current.Name.StartsWith($Name)) { return $item }
        }
    }
    return $null
}
function Open-ShellMenu([string[]]$Names) {
    Send-PreviewKey 0x1B
    [PreviewWindowNative]::keybd_event(0x12,0,0,[UIntPtr]::Zero)
    try { [void][PreviewWindowNative]::SetForegroundWindow([IntPtr]$explorer.HWND) }
    finally { [PreviewWindowNative]::keybd_event(0x12,0,2,[UIntPtr]::Zero) }
    for ($i=0; $i -lt $Names.Length; $i++) {
        $item = $explorer.Document.Folder.ParseName($Names[$i])
        $explorer.Document.SelectItem($item, $(if ($i -eq 0) { 0x1D } else { 0x09 }))
    }
    Start-Sleep -Milliseconds 250
    $root = [Windows.Automation.AutomationElement]::FromHandle([IntPtr]$explorer.HWND)
    $condition = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ControlTypeProperty),([Windows.Automation.ControlType]::ListItem)
    $selected = $null
    foreach ($candidate in $root.FindAll([Windows.Automation.TreeScope]::Descendants, $condition)) {
        if ($candidate.Current.Name -in @($Names[0], [IO.Path]::GetFileNameWithoutExtension($Names[0]))) { $selected=$candidate; break }
    }
    if (!$selected) { throw "未找到资源管理器测试项：$($Names[0])" }
    if ($selected -and $selected.Current.IsKeyboardFocusable) { $selected.SetFocus() }
    Assert-Preview ([ShellTestNative]::GetForegroundWindow() -eq [IntPtr]$explorer.HWND) '测试 Explorer 已取得前台，菜单输入不会发送给其它窗口'
    Assert-Preview ($explorer.Document.SelectedItems().Count -eq $Names.Length) '资源管理器准确选择本次测试项'
    $rect = $selected.Current.BoundingRectangle
    [void][PreviewWindowNative]::MovePointer([int]($rect.Left+([Math]::Min(90,$rect.Width)/2)),[int](($rect.Top+$rect.Bottom)/2))
    [ShellTestNative]::mouse_event(8,0,0,0,[UIntPtr]::Zero)
    [ShellTestNative]::mouse_event(16,0,0,0,[UIntPtr]::Zero)
    Start-Sleep -Milliseconds 400
    $more = Find-ExplorerMenuItem '显示更多选项'
    if (!$more) { $more = Find-ExplorerMenuItem '更多选项' }
    if ($more) { $more.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke(); Start-Sleep -Milliseconds 400 }
}

function Set-TestShellMenu([string]$Action) {
    # MSIX 开发工具的子进程可能继承隔离注册表。通过当前用户的 WMI 进程创建服务启动，
    # 才能验收 Explorer 实际读取的 HKCU；不提升权限，也不改正式动词。
    $scriptPath = Join-Path $testRoot 'registry.ps1'
    $resultPath = Join-Path $testRoot 'registry-result.json'
    if (!(Test-Path -LiteralPath $scriptPath)) {
        @'
param($Verb,$Executable,$Data,$Result,$Action)
$ErrorActionPreference='Stop'
try {
    $command='"'+$Executable+'" --data-dir "'+$Data+'" --shell-analyze "%1"'
    foreach($entry in @(
        @{Class='AllFilesystemObjects';Filter='System.FileName:~>".tgz" OR System.FileName:~>".tar.gz" OR (System.FileName:~=".tgz" AND System.FileName:~>".temp")'},@{Class='Directory'})) {
        $path='Software\Classes\'+$entry.Class+'\shell\'+$Verb
        if($Action -eq 'register') {
            $key=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($path)
            $key.SetValue('','用 NAS诊断助手分析（隔离验收）');$key.SetValue('Icon','"'+$Executable+'",0')
            $key.SetValue('MultiSelectModel','Single');if($entry.Filter){$key.SetValue('AppliesTo',$entry.Filter)}
            $target=$key.CreateSubKey('command');$target.SetValue('',$command);$target.Dispose();$key.Dispose()
        } else {
            $target=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($path+'\command')
            $owned=$target -and $target.GetValue('') -eq $command;if($target){$target.Dispose()}
            if($owned){[Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($path)}
        }
    }
    Add-Type 'using System;using System.Runtime.InteropServices;public class RegistryNotify{[DllImport("shell32.dll")]public static extern void SHChangeNotify(uint e,uint f,IntPtr a,IntPtr b);}'
    [RegistryNotify]::SHChangeNotify(0x08000000,0x1000,[IntPtr]::Zero,[IntPtr]::Zero)
    @{ok=$true}|ConvertTo-Json|Set-Content -LiteralPath $Result
} catch {@{ok=$false;error=$_.Exception.Message}|ConvertTo-Json|Set-Content -LiteralPath $Result}
'@ | Set-Content -LiteralPath $scriptPath -Encoding utf8
    }
    if (Test-Path -LiteralPath $resultPath) { Remove-Item -LiteralPath $resultPath }
    $command = '"{0}" -NoProfile -File "{1}" "{2}" "{3}" "{4}" "{5}" "{6}"' -f
        (Join-Path $PSHOME 'pwsh.exe'),$scriptPath,$verb,$PreviewExe,$data,$resultPath,$Action
    $started = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine=$command}
    if ($started.ReturnValue -ne 0) { throw "独立菜单验收进程启动失败：$($started.ReturnValue)" }
    Wait-Shell { Test-Path -LiteralPath $resultPath } "实际 HKCU 菜单操作完成：$Action"
    $result = Get-Content -LiteralPath $resultPath -Raw | ConvertFrom-Json
    if (!$result.ok) { throw "实际菜单注册表操作失败：$($result.error)" }
}

try {
    $foreground = [ShellTestNative]::GetForegroundWindow()
    $script:PreviewProcess = Start-ShellInput (Join-Path $packages '冷启动 中文.tgz')
    Wait-Shell { $script:MainHandle = [ShellTestNative]::Find($script:PreviewProcess.Id); $script:MainHandle -ne [IntPtr]::Zero } '右键冷启动建立后台主实例'
    Submit-ShellInput (Join-Path $packages '连续 中文.tar.gz')
    Wait-Shell { (Test-Path -LiteralPath (Join-Path $packages '冷启动 中文/report/report.html')) -and
                 (Test-Path -LiteralPath (Join-Path $packages '连续 中文/report/report.html')) } '冷启动连续单选请求均生成报告'
    Assert-Preview (![ShellTestNative]::IsWindowVisible($script:MainHandle) -and [ShellTestNative]::GetForegroundWindow() -eq $foreground) '后台启动、转交和完成均不显示窗口或抢焦点'
    Submit-ShellInput $packages
    Wait-Shell { (Test-Path -LiteralPath (Join-Path $packages 'diag_目录日志/report/report.html')) -and
                 (Test-Path -LiteralPath (Join-Path $packages 'diag_临时/report/report.html')) -and
                 (Test-Path -LiteralPath (Join-Path $packages '子目录/diag_递归日志/report/report.html')) } '右键文件夹递归发现子目录、diag_ 日志包及 TGZ.TEMP 格式'
    Assert-Preview (!(Test-Path -LiteralPath (Join-Path $packages '普通容器包/report/report.html'))) '目录扫描沿用现有 diag_ 文件名限制'
    Show-ShellMain
    $visibleForeground = [ShellTestNative]::GetForegroundWindow()
    Submit-ShellInput (Join-Path $packages '窗口可见.tgz')
    Wait-Shell { Test-Path -LiteralPath (Join-Path $packages '窗口可见/report/report.html') } '窗口已显示时转交任务仍生成报告'
    Assert-Preview ([ShellTestNative]::IsWindowVisible($script:MainHandle) -and [ShellTestNative]::GetForegroundWindow() -eq $visibleForeground) "右键转交保留已显示窗口与前台状态（前台 $visibleForeground → $([ShellTestNative]::GetForegroundWindow())，主窗口 $script:MainHandle）"
    Submit-ShellInput $empty
    Wait-Shell { Feedback-Contains '未找到文件名包含 diag_' } '空目录反馈明确中文原因'
    Submit-ShellInput (Join-Path $packages '已移动.tgz')
    Wait-Shell { Feedback-Contains '路径不存在或已被移动' } '输入失效反馈明确中文原因'
    Save-Preview '01-input-failure'

    # 真实菜单的测试命令额外指定隔离数据目录；产品命令引用已由桌面及安装测试覆盖。
    $menuRegistered = $true
    Set-TestShellMenu 'register'
    [ShellTestNative]::PostMessageW($script:MainHandle,0x10,[UIntPtr]::Zero,[IntPtr]::Zero) | Out-Null
    Wait-Shell { $script:PreviewProcess.HasExited } '测试主实例正常退出后从真实 Explorer 冷启动'
    $shell.Open($packages)
    Wait-Shell {
        foreach ($candidate in $shell.Windows()) {
            try { if ($candidate.Document.Folder.Self.Path -eq $packages) { $script:explorer=$candidate; return $true } } catch { }
        }; return $false
    } '打开隔离日志包的资源管理器窗口'
    Open-ShellMenu @('资源管理器 中文.tgz')
    $captureRect = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect([IntPtr]$explorer.HWND,[ref]$captureRect)
    $capture = New-Object Drawing.Bitmap ($captureRect.Right-$captureRect.Left),($captureRect.Bottom-$captureRect.Top)
    $graphics = [Drawing.Graphics]::FromImage($capture)
    try { $graphics.CopyFromScreen($captureRect.Left,$captureRect.Top,0,0,$capture.Size); $capture.Save((Join-Path $OutputDirectory 'explorer-menu.png')) }
    finally { $graphics.Dispose(); $capture.Dispose() }
    Wait-Shell { Find-ShellMenu } '真实资源管理器单选菜单显示右键分析入口'
    $menu = Find-ShellMenu
    [void][PreviewWindowNative]::MovePointer([int](($menu[0]+$menu[2])/2),[int](($menu[1]+$menu[3])/2))
    [ShellTestNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
    [ShellTestNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
    Wait-Shell { Test-Path -LiteralPath (Join-Path $packages '资源管理器 中文/report/report.html') } '点击真实资源管理器菜单后台生成报告'
    $processes = @(Get-CimInstance Win32_Process -Filter "Name='UGREEN-NasDiag.exe'" | Where-Object { $_.ExecutablePath -eq $PreviewExe -and $_.CommandLine.Contains($data) })
    Assert-Preview ($processes.Count -eq 1) '实际菜单启动只保留一个主实例'
    $script:PreviewProcess = Get-Process -Id $processes[0].ProcessId
    $script:MainHandle = [ShellTestNative]::Find($script:PreviewProcess.Id)
    Assert-Preview (![ShellTestNative]::IsWindowVisible($script:MainHandle) -and [ShellTestNative]::GetForegroundWindow() -eq [IntPtr]$explorer.HWND) '实际菜单冷启动保持 Explorer 前台及主窗口隐藏'
    foreach($name in @('格式.TGZ','格式.TAR.GZ','格式.tgz.download.temp','子目录')) {
        Open-ShellMenu @($name)
        Assert-Preview ([bool](Find-ShellMenu)) "实际资源管理器单选显示受支持格式或文件夹：$name"
        Send-PreviewKey 0x1B
    }
    Open-ShellMenu @('资源管理器 中文.tgz','连续 中文.tar.gz')
    Assert-Preview (!(Find-ShellMenu)) '实际资源管理器多选隐藏菜单入口'
    Send-PreviewKey 0x1B
    foreach($selection in @(@('子目录','另一个目录'),@('子目录','资源管理器 中文.tgz'))) {
        Open-ShellMenu $selection
        Assert-Preview (!(Find-ShellMenu)) '实际资源管理器多选文件夹及混选隐藏菜单入口'
        Send-PreviewKey 0x1B
    }
    Open-ShellMenu @('普通.txt')
    Assert-Preview (!(Find-ShellMenu)) '实际资源管理器普通文件隐藏菜单入口'
    Send-PreviewKey 0x1B

    Show-ShellMain
    Submit-ShellInput (Join-Path $packages '损坏日志.tgz')
    Wait-Shell { Feedback-Contains '日志包分析失败' } '后台分析损坏包显示中文失败原因并请求普通托盘提示'
    Set-LogExpanded $true
    Assert-Preview ((Find-Name '统一运行日志').GetCurrentPattern([Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains('日志包分析失败')) '右键任务处理失败写入统一运行日志'
    $core = Get-CimInstance Win32_Process -Filter "Name='ugreen-diag-core.exe'" | Where-Object { $_.ParentProcessId -eq $script:PreviewProcess.Id }
    Stop-Process -Id $core.ProcessId
    Wait-Shell { Find-Id 'RecoverService' } '仅停止本测试核心后显示恢复服务入口'
    Submit-ShellInput (Join-Path $packages '冷启动 中文.tgz')
    Wait-Shell { Feedback-Contains '分析服务尚未就绪' } '服务失败时右键请求明确拒绝并提示恢复'
    Save-Preview '02-service-failure'
    Assert-Preview ((Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json).open_mode -eq 'none') '右键分析保持用户完成后设置'
    $completed = $true
}
finally {
    if ($menuRegistered) { Set-TestShellMenu 'remove' }
    if ($explorer) { $explorer.Quit() }
    if ($script:PreviewProcess -and !$script:PreviewProcess.HasExited) {
        [ShellTestNative]::PostMessageW($script:MainHandle,0x10,[UIntPtr]::Zero,[IntPtr]::Zero) | Out-Null
        if (!$script:PreviewProcess.WaitForExit(5000)) { $script:PreviewProcess.Kill() }
    }
    @{completed=$completed;checks=$script:Checks.ToArray();test_directory=$testRoot;screenshots=$script:Screenshots.ToArray();windows_build=[Environment]::OSVersion.Version.ToString()} |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $OutputDirectory 'shell-analysis-results.json') -Encoding UTF8
    Write-Output "右键分析实际窗口验收：$($script:Checks.Count) 项，完成：$completed。"
}
