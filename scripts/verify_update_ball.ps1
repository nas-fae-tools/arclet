param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/ticket-comparison-update-test/update-ball"
)

# 显式预览候选，真实鼠标点击只进入预览更新窗口，不联网或安装。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
. ([scriptblock]::Create($helpers.Substring(0,$helpers.IndexOf("`ntry {")))) $Executable $Output
Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class UpdateBallNative {
    private delegate bool EnumProc(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc callback, IntPtr data);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetClassNameW(IntPtr window, StringBuilder text, int size);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowTextW(IntPtr window, StringBuilder text, int size);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window,int command);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    public static IntPtr Find(uint process) {
        IntPtr result=IntPtr.Zero;
        EnumWindows((window,data)=>{
            uint owner;GetWindowThreadProcessId(window,out owner);
            var name=new StringBuilder(256);GetClassNameW(window,name,256);
            if(owner!=process || !name.ToString().StartsWith("NasDiagFloatingBall_"))return true;
            result=window;return false;
        },IntPtr.Zero);
        return result;
    }
    public static string Title(IntPtr window) { var text=new StringBuilder(1024);GetWindowTextW(window,text,1024);return text.ToString(); }
}
'@
function Wait-Update([scriptblock]$Condition,[string]$Message) {
    $deadline=(Get-Date).AddSeconds(12)
    do { if (& $Condition) {Assert-Preview $true $Message;return};Start-Sleep -Milliseconds 100 } while((Get-Date)-lt $deadline)
    throw $Message
}
try {
    foreach($theme in @('light','dark')) {
        Start-Preview "--preview-state=empty --preview-update=available --preview-theme=$theme"
        [void][UpdateBallNative]::ShowWindow($script:MainHandle,0)
        Wait-Update { $script:Ball= [UpdateBallNative]::Find($script:PreviewProcess.Id);[UpdateBallNative]::IsWindowVisible($script:Ball) } "$theme 隐藏工作台后显示更新悬浮球"
        Wait-Update { [UpdateBallNative]::Title($script:Ball).Contains('点击立即更新') } '候选版本使用独立更新形态与点击提示'
        $script:PreviewHandle=$script:Ball
        Start-Sleep -Milliseconds 500
        Save-Preview "update-ball-$theme"
        $rect=New-Object PreviewWindowNative+Rect
        [void][PreviewWindowNative]::GetWindowRect($script:Ball,[ref]$rect)
        [void][PreviewWindowNative]::MovePointer([int](($rect.Left+$rect.Right)/2),[int](($rect.Top+$rect.Bottom)/2))
        [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
        [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
        Wait-Update { (Find-Window '软件更新') -ne [IntPtr]::Zero } '真实点击球体打开独立更新窗口'
        $script:PreviewHandle=Find-Window '软件更新';Switch-Root $script:PreviewHandle
        Wait-Update { (Find-Id 'UpdateStatus').Current.Name.Contains('界面预览不会下载或安装更新') } '球体点击直接进入更新动作，预览明确阻止实际安装'
        Assert-Preview (![UpdateBallNative]::IsWindowVisible($script:MainHandle)) '更新动作不额外打开主窗口'
        Save-Preview "update-ball-click-$theme"
        Stop-Preview
    }
    Start-Preview '--preview-state=tasks --preview-update=available'
    [void][UpdateBallNative]::ShowWindow($script:MainHandle,0)
    Wait-Update { $script:Ball=[UpdateBallNative]::Find($script:PreviewProcess.Id);[UpdateBallNative]::IsWindowVisible($script:Ball) } '任务期间球体显示'
    Assert-Preview (![UpdateBallNative]::Title($script:Ball).Contains('点击立即更新')) '任务业务形态优先于发现更新形态'
    [pscustomobject]@{kind='isolated preview and actual mouse';checks=$script:Checks;screenshots=$script:Screenshots} |
        ConvertTo-Json -Depth 4 | Set-Content (Join-Path $OutputDirectory 'results.json') -Encoding UTF8
} finally { Stop-Preview }
