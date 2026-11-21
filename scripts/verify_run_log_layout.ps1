param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/log-layout"
)

# 复用预览隔离、UIA 和截图工具；不启动核心或修改系统显示设置。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
. ([scriptblock]::Create($helpers.Substring(0,$boundary))) $Executable $Output
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;
public static class LogWindowSampling {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    public static Task<Rect[]> Start(IntPtr hwnd) {
        // 独立线程每毫秒采样外框，避免 UIA 查询耗时掩盖标题和内容分别触发的两次缩窗。
        var ready = new ManualResetEventSlim();
        var task = Task.Run(() => {
            var samples = new List<Rect>();
            var watch = System.Diagnostics.Stopwatch.StartNew();
            do {
                Rect rect;
                GetWindowRect(hwnd, out rect);
                if (samples.Count == 0 || !samples[samples.Count - 1].Equals(rect)) samples.Add(rect);
                ready.Set();
                Thread.Sleep(1);
            } while (watch.ElapsedMilliseconds < 650);
            return samples.ToArray();
        });
        ready.Wait();
        return task;
    }
}
'@

function Verify-LogToggle([bool]$Expanded, [string]$Label, [switch]$Mouse) {
    $listBefore = (Find-Id 'TaskList').Current.BoundingRectangle
    $panelBefore = (Find-Id 'RunLogPanel').Current.BoundingRectangle
    $sampling = [LogWindowSampling]::Start($script:MainHandle)
    $pattern = (Find-Id 'RunLogPanel').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
    if ($Mouse) {
        $scale = $script:PreviewDpi / 96.0
        [void][PreviewWindowNative]::MovePointer([int]($panelBefore.Left+50*$scale),[int]($panelBefore.Top+16*$scale))
        [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
        [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
    } elseif ($Expanded) { $pattern.Expand() } else { $pattern.Collapse() }
    $samples = $sampling.GetAwaiter().GetResult()
    $samples | ConvertTo-Json | Set-Content (Join-Path $Output "$Label-window.json") -Encoding UTF8
    Assert-Preview ($samples.Count -eq 2) "$Label 外框仅调整一次，不分段跳动（实际变化 $($samples.Count-1) 次）"
    $first = $samples[0]
    $last = $samples[-1]
    Assert-Preview (@($samples | Where-Object { $_.Left -ne $first.Left -or $_.Top -ne $first.Top -or $_.Right -ne $first.Right }).Count -eq 0) "$Label 仅伸缩窗口底边"
    $listAfter = (Find-Id 'TaskList').Current.BoundingRectangle
    $panelAfter = (Find-Id 'RunLogPanel').Current.BoundingRectangle
    Assert-Preview ([Math]::Abs($listBefore.Height-$listAfter.Height) -le 1 -and $listBefore.Top -eq $listAfter.Top) "$Label 保持任务列表位置和高度"
    Assert-Preview ([Math]::Abs(($last.Bottom-$first.Bottom)-($panelAfter.Height-$panelBefore.Height)) -le 1) "$Label 窗口高度与日志面板变化一致"
    $toggle = Find-Id 'LogAutoScroll'
    Assert-Preview (($toggle -and !$toggle.Current.IsOffscreen) -eq $Expanded) "$Label 自动滚动开关按展开状态显示"
}

try {
    foreach ($theme in @('light','dark')) {
        Start-Preview "--preview-theme=$theme"
        $origin = New-Object PreviewWindowNative+Rect
        [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$origin)
        foreach ($cycle in 1..3) {
            Verify-LogToggle $true "$theme-$cycle-expand" -Mouse:($cycle -eq 3)
            Verify-LogToggle $false "$theme-$cycle-collapse" -Mouse:($cycle -eq 3)
            $rect = New-Object PreviewWindowNative+Rect
            [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$rect)
            Assert-Preview ($rect.Equals($origin)) "$theme 第 $cycle 次收起恢复原始外框"
        }
        # 在收起动画尚未结束时重新展开，核对取消和重入不会累计窗口高度。
        $pattern = (Find-Id 'RunLogPanel').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
        foreach ($cycle in 1..3) {
            $pattern.Expand()
            Start-Sleep -Milliseconds 50
            $pattern.Collapse()
            Start-Sleep -Milliseconds 50
        }
        Start-Sleep -Milliseconds 650
        $rect = New-Object PreviewWindowNative+Rect
        [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$rect)
        Assert-Preview ($rect.Equals($origin)) "$theme 快速切换后尺寸和位置无漂移"
        Set-LogExpanded $true
        $toggle = (Find-Id 'LogAutoScroll').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
        $toggle.Toggle()
        Assert-Preview ($toggle.Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off) "$theme 自动滚动开关可关闭"
        $toggle.Toggle()
        Assert-Preview ($toggle.Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) "$theme 自动滚动开关可重新开启"
        $text = (Find-Id 'RunLog').GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
        $text.DocumentRange.Select()
        Assert-Preview ($text.GetSelection()[0].GetText(-1).Contains('NAS_003.tgz')) "$theme 日志仍支持原生文本选择"
        Save-Preview "$theme-expanded"
        Stop-Preview
    }
    $script:Checks | ConvertTo-Json | Set-Content (Join-Path $Output 'results.json') -Encoding UTF8
    Write-Output "运行日志布局验收通过：$($script:Checks.Count) 项"
} finally { Stop-Preview }
