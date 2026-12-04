param(
    [string]$PreviewExe = "$PSScriptRoot/../dev-data/winui-preview/app/UGREEN-NasDiag.exe",
    [string]$OutputDirectory = "$PSScriptRoot/../dev-data/winui-preview/screenshots",
    [switch]$NamesOnly,
    [switch]$SettingsChoicesOnly
)

# 在交互式 Windows 桌面上验证真实 WinUI 控件；截图只截取预览窗口。
# 预览不接入核心，因此不会分析文件、清理目录或更改正式配置和系统快捷键。
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class PreviewWindowNative {
    private delegate bool EnumProc(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc callback, IntPtr data);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowTextW(IntPtr window, System.Text.StringBuilder text, int size);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetClassNameW(IntPtr window, System.Text.StringBuilder text, int size);
    public static IntPtr FindTopWindow(uint process, string prefix) { return FindTopWindow(process,prefix,"WinUIDesktopWin32WindowClass"); }
    public static IntPtr FindTopWindow(uint process, string prefix, string classPrefix) {
        IntPtr found=IntPtr.Zero;
        EnumWindows((window,data)=>{
            uint owner; GetWindowThreadProcessId(window,out owner);
            if(owner!=process)return true;
            var windowClass=new System.Text.StringBuilder(256); GetClassNameW(window,windowClass,256);
            if(!windowClass.ToString().StartsWith(classPrefix,StringComparison.Ordinal))return true;
            var title=new System.Text.StringBuilder(512); GetWindowTextW(window,title,512);
            if(!title.ToString().StartsWith(prefix,StringComparison.Ordinal))return true;
            found=window;return false;
        },IntPtr.Zero);
        return found;
    }
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct MouseInput { public int X, Y; public uint Data, Flags, Time; public UIntPtr Extra; }
    [StructLayout(LayoutKind.Sequential)] public struct Input { public uint Type; public MouseInput Mouse; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hwnd, int attr, out Rect rect, int size);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd, uint message, UIntPtr command, IntPtr data);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] private static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll", SetLastError=true)] private static extern uint SendInput(uint count, ref Input input, int size);
    // 使用虚拟桌面坐标发送真实移动输入，避免只定位光标时 WinUI 不产生完整的进入/离开事件。
    public static bool MovePointer(int x, int y) {
        var input = new Input { Mouse = new MouseInput {
            X = (int)Math.Round((x - GetSystemMetrics(76)) * 65535.0 / (GetSystemMetrics(78) - 1)),
            Y = (int)Math.Round((y - GetSystemMetrics(77)) * 65535.0 / (GetSystemMetrics(79) - 1)), Flags = 0xC001
        }};
        return SendInput(1, ref input, Marshal.SizeOf(typeof(Input))) == 1;
    }
}
'@
[void][PreviewWindowNative]::SetThreadDpiAwarenessContext([IntPtr](-4))
$PreviewExe = [IO.Path]::GetFullPath($PreviewExe)
$OutputDirectory = [IO.Path]::GetFullPath($OutputDirectory)
[void][IO.Directory]::CreateDirectory($OutputDirectory)
$script:Checks = New-Object 'System.Collections.Generic.List[string]'
$script:PreviewProcess = $null
$script:Root = $null
$script:PreviewHandle = [IntPtr]::Zero
$script:MainHandle = [IntPtr]::Zero
$script:Screenshots = New-Object 'System.Collections.Generic.List[string]'
$script:NameEvidence = New-Object 'System.Collections.Generic.List[object]'
# 专项结果单独保存，不覆盖默认完整验收记录；两种入口调用同一名称验收。
$resultName = if ($SettingsChoicesOnly) { '../validation-settings-choices.json' } elseif ($NamesOnly) { '../validation-names.json' } else { '../validation.json' }

function Assert-Preview([bool]$Condition, [string]$Message) {
    if (!$Condition) { throw $Message }
    $script:Checks.Add($Message)
}

function Stop-Preview {
    if ($script:PreviewProcess -and !$script:PreviewProcess.HasExited) {
        # 隐藏到球体后 UIA 可能不再暴露 WindowPattern；向本测试的主窗口正常投递关闭，避免清理异常掩盖原始失败。
        [void][PreviewWindowNative]::PostMessageW($script:MainHandle,0x10,[UIntPtr]::Zero,[IntPtr]::Zero)
        if (!$script:PreviewProcess.WaitForExit(5000)) { $script:PreviewProcess.Kill() }
    }
}

function Start-Preview([string]$Arguments) {
    Stop-Preview
    # 无控制台辅助进程；预览窗口需要显示，才能验收真实布局和截取画面。
    $script:PreviewProcess = Start-Process -FilePath $PreviewExe -ArgumentList $Arguments -PassThru
    $deadline = (Get-Date).AddSeconds(15)
    do {
        Start-Sleep -Milliseconds 150
        $script:PreviewProcess.Refresh()
        if ($script:PreviewProcess.HasExited) { throw "WinUI 预览启动失败：$Arguments" }
        $script:PreviewHandle = Find-Window 'NAS诊断助手'
    } while ($script:PreviewHandle -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline)
    if ($script:PreviewHandle -eq [IntPtr]::Zero) { throw '没有找到 WinUI 预览窗口' }
    $script:MainHandle = $script:PreviewHandle
    $script:PreviewDpi = [PreviewWindowNative]::GetDpiForWindow($script:MainHandle)
    Switch-Root $script:MainHandle
    [void][PreviewWindowNative]::SetForegroundWindow($script:PreviewHandle)
    Start-Sleep -Milliseconds 500
    $startRect = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$startRect)
    [void][PreviewWindowNative]::MovePointer($startRect.Left+300,$startRect.Top+24)
    Start-Sleep -Milliseconds 150
}

function Find-Id([string]$Id) {
    $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::AutomationIdProperty),$Id
    return $script:Root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}

function Find-Name([string]$Name) {
    $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty),$Name
    return $script:Root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}

function Get-LogScroll {
    # 原生 RichEditBox 将内部滚动区放在 Raw 视图，避免重复暴露文本内容。
    $walker = [System.Windows.Automation.TreeWalker]::RawViewWalker
    $child = $walker.GetFirstChild((Find-Id 'RunLog'))
    while ($child) {
        if ($child.Current.AutomationId -eq 'RunLogScroll') {
            return $child.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
        }
        $child = $walker.GetNextSibling($child)
    }
    throw '未找到运行日志的原生滚动区域'
}

function Invoke-Element($Element) {
    if (!$Element) { throw '未找到需要操作的控件' }
    # UIA Invoke 本身不激活窗口；先恢复操作窗口的焦点，才能检查弹窗默认焦点。
    [void][PreviewWindowNative]::SetForegroundWindow($script:PreviewHandle)
    if ($Element.Current.IsKeyboardFocusable) { $Element.SetFocus() }
    $pattern = $Element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
    $pattern.Invoke()
    Start-Sleep -Milliseconds 350
}

function Select-Section([string]$Name) {
    $element = Find-Name $Name
    if (!$element) { throw "未找到设置分类：$Name" }
    $pattern = $element.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)
    $pattern.Select()
    Start-Sleep -Milliseconds 350
}

function Save-Preview([string]$Name, $PopupBounds = $null) {
    [void][PreviewWindowNative]::SetForegroundWindow($script:PreviewHandle)
    # 临时抬高预览窗口，防止前台权限被其他应用占用时截到别的应用。
    [void][PreviewWindowNative]::SetWindowPos($script:PreviewHandle,[IntPtr](-1),0,0,0,0,0x13)
    Start-Sleep -Milliseconds 250
    $rect = New-Object PreviewWindowNative+Rect
    if ([PreviewWindowNative]::DwmGetWindowAttribute($script:PreviewHandle,9,[ref]$rect,16) -ne 0) {
        [void][PreviewWindowNative]::GetWindowRect($script:PreviewHandle,[ref]$rect)
    }
    # 原生提示可超出应用窗口，截图同时包含提示边界，避免证据图裁掉长原因。
    if ($PopupBounds) {
        $rect.Left = [Math]::Min($rect.Left,[int][Math]::Floor($PopupBounds.Left))
        $rect.Top = [Math]::Min($rect.Top,[int][Math]::Floor($PopupBounds.Top))
        $rect.Right = [Math]::Max($rect.Right,[int][Math]::Ceiling($PopupBounds.Right))
        $rect.Bottom = [Math]::Max($rect.Bottom,[int][Math]::Ceiling($PopupBounds.Bottom))
    }
    $bitmap = New-Object System.Drawing.Bitmap ($rect.Right-$rect.Left),($rect.Bottom-$rect.Top)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    try {
        $graphics.CopyFromScreen($rect.Left,$rect.Top,0,0,$bitmap.Size)
        $path = Join-Path $OutputDirectory "$Name.png"
        $bitmap.Save($path,[System.Drawing.Imaging.ImageFormat]::Png)
        $script:Screenshots.Add($path)
    } finally {
        $graphics.Dispose(); $bitmap.Dispose()
        [void][PreviewWindowNative]::SetWindowPos($script:PreviewHandle,[IntPtr](-2),0,0,0,0,0x13)
    }
}

function Find-Window([string]$Prefix) {
    # 只选择 WinUI 顶层 HWND；球体和人数标记也使用相同标题前缀，不能误隐藏或关闭它们。
    return [PreviewWindowNative]::FindTopWindow([uint32]$script:PreviewProcess.Id,$Prefix)
}
function Switch-Root([IntPtr]$Handle) {
    $script:PreviewHandle = $Handle
    $script:Root = [System.Windows.Automation.AutomationElement]::FromHandle($Handle)
}
function Open-Settings {
    Switch-Root $script:MainHandle
    Invoke-Element (Find-Id 'OpenSettings')
    $deadline = (Get-Date).AddSeconds(10)
    do {
        $handle = Find-Window '设置'
        if ($handle -eq [IntPtr]::Zero) { Start-Sleep -Milliseconds 100 }
    } while ($handle -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline)
    Assert-Preview ($handle -ne [IntPtr]::Zero -and $handle -ne $script:MainHandle) '设置使用独立窗口'
    Switch-Root $handle
    $deadline = (Get-Date).AddSeconds(3)
    do {
        Start-Sleep -Milliseconds 100
        $sections = Find-Id 'SettingsSections'
    } while (!$sections -and (Get-Date) -lt $deadline)
    Start-Sleep -Milliseconds 250
    return $handle
}
function Close-Settings {
    $script:Root.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    Start-Sleep -Milliseconds 250
    Switch-Root $script:MainHandle
}
function Toggle-Element($Element) {
    if (!$Element) { throw '未找到需要切换的控件' }
    $isSelectionMode = $Element.Current.AutomationId -eq 'SelectionMode'
    $wasSelected = $isSelectionMode -and $Element.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On
    $Element.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    if ($isSelectionMode) {
        # 等待实际控件与批量栏同时完成切换，固定延时可能采到原生弹窗关闭期间的旧树。
        $deadline = (Get-Date).AddSeconds(3)
        do {
            $mode = Find-Id 'SelectionMode'
            if ($mode) {
                $selected = $mode.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On
                if ($selected -ne $wasSelected -and [bool](Find-Id 'SelectAllTasks') -eq $selected) { break }
            }
            Start-Sleep -Milliseconds 50
        } while ((Get-Date) -lt $deadline)
    }
    Start-Sleep -Milliseconds 250
}
# 只读检查清理确认窗，不按“清理”；核心脚本也复用同一组可见性断言。
function Verify-CleanupLayout([string]$Scenario, [bool]$CheckLongList = $false) {
    $details = Find-Id 'CleanupDetails'
    $expand = $details.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
    if ($expand.Current.ExpandCollapseState -eq [System.Windows.Automation.ExpandCollapseState]::Expanded) {
        $expand.Collapse()
        Start-Sleep -Milliseconds 300
    }
    $body = Find-Id 'CleanupDialogBody'
    $bodyScroll = $null
    [void]$body.TryGetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern,[ref]$bodyScroll)
    if ($bodyScroll -and $bodyScroll.Current.VerticallyScrollable) { $bodyScroll.SetScrollPercent(-1,100) }
    $beforeBody = $body.Current.BoundingRectangle
    $beforeConfirm = (Find-Id 'CleanupConfirm').Current.BoundingRectangle
    $beforeCancel = (Find-Id 'CleanupCancel').Current.BoundingRectangle
    $beforeWindow = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($script:PreviewHandle,[ref]$beforeWindow)
    $expand.Expand()
    # 等展开动画及正文定位完成，不能把零高度或离屏列表当作“未超过高度上限”。
    $deadline = (Get-Date).AddSeconds(3)
    do {
        Start-Sleep -Milliseconds 100
        $list = Find-Id 'CleanupDetailList'
        $viewport = $body.Current.BoundingRectangle
        $listBounds = if ($list) { $list.Current.BoundingRectangle } else { [System.Windows.Rect]::Empty }
    } while ((!$list -or $list.Current.IsOffscreen -or $listBounds.Height -le 0 -or $listBounds.Top -lt $viewport.Top-1 -or $listBounds.Bottom -gt $viewport.Bottom+1) -and (Get-Date) -lt $deadline)
    $scale = [PreviewWindowNative]::GetDpiForWindow($script:PreviewHandle)/96.0
    Assert-Preview ($list -and !$list.Current.IsOffscreen -and $listBounds.Height -gt 0 -and $listBounds.Height -le 200*$scale+1 -and $listBounds.Top -ge $viewport.Top-1 -and $listBounds.Bottom -le $viewport.Bottom+1) "明细有真实可见视口且位于正文内：$Scenario"
    $itemCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::ListItem)
    $first = $list.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$itemCondition)
    Assert-Preview ($first -and !$first.Current.IsOffscreen -and $first.Current.BoundingRectangle.Height -gt 0 -and $first.Current.BoundingRectangle.Top -ge $viewport.Top-1 -and $first.Current.BoundingRectangle.Top -lt $viewport.Bottom) "展开后首行进入正文视口：$Scenario"
    $confirm = Find-Id 'CleanupConfirm'
    $cancel = Find-Id 'CleanupCancel'
    $confirmBounds = $confirm.Current.BoundingRectangle
    $cancelBounds = $cancel.Current.BoundingRectangle
    $afterWindow = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($script:PreviewHandle,[ref]$afterWindow)
    Assert-Preview (!$confirm.Current.IsOffscreen -and !$cancel.Current.IsOffscreen -and $confirmBounds.Height -gt 0 -and $cancelBounds.Height -gt 0 -and $viewport.Bottom -le $confirmBounds.Top+1 -and $confirmBounds.Bottom -le $afterWindow.Bottom -and $cancelBounds.Bottom -le $afterWindow.Bottom) "按钮区完整可见且不与正文重叠：$Scenario"
    Assert-Preview ([Math]::Abs($viewport.Left-$beforeBody.Left) -le 1 -and [Math]::Abs($viewport.Width-$beforeBody.Width) -le 1 -and [Math]::Abs($confirmBounds.Left-$beforeConfirm.Left) -le 1 -and [Math]::Abs($cancelBounds.Right-$beforeCancel.Right) -le 1) "收起和展开的正文宽度及按钮左右边缘稳定：$Scenario"
    Assert-Preview ($afterWindow.Left -eq $beforeWindow.Left -and $afterWindow.Top -eq $beforeWindow.Top -and $afterWindow.Right -eq $beforeWindow.Right -and $afterWindow.Bottom -eq $beforeWindow.Bottom) "展开明细不调整设置窗口外框：$Scenario"
    $identity = $list.GetRuntimeId() -join ','
    $listScroll = $null
    [void]$list.TryGetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern,[ref]$listScroll)
    if ($CheckLongList) {
        Assert-Preview ($listScroll -and $listScroll.Current.VerticallyScrollable) "数百条明细保持独立列表滚动：$Scenario"
        $listScroll.SetScrollPercent(-1,100)
        Start-Sleep -Milliseconds 250
        Assert-Preview ($listScroll.Current.VerticalScrollPercent -ge 99) "明细可以滚动到末尾：$Scenario"
        $lastCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty),'解压结果'
        $lastLabels = $list.FindAll([System.Windows.Automation.TreeScope]::Descendants,$lastCondition)
        $lastVisible = @($lastLabels | Where-Object { !$_.Current.IsOffscreen -and $_.Current.BoundingRectangle.Height -gt 0 })
        Assert-Preview ($lastVisible.Count -gt 0) "末尾的解压结果明细确实可见：$Scenario"
    }
    $savedPercent = if ($listScroll) { $listScroll.Current.VerticalScrollPercent } else { -1 }
    # 回到标题再收起；再次展开必须复用列表并保留其内部滚动位置。
    if ($bodyScroll -and $bodyScroll.Current.VerticallyScrollable) { $bodyScroll.SetScrollPercent(-1,0) }
    $expand.Collapse()
    Start-Sleep -Milliseconds 300
    Assert-Preview (!$details.Current.IsOffscreen -and $details.Current.BoundingRectangle.Height -gt 0) "收起后展开按钮仍可见：$Scenario"
    $expand.Expand()
    Start-Sleep -Milliseconds 350
    Assert-Preview (((Find-Id 'CleanupDetailList').GetRuntimeId() -join ',') -eq $identity -and (!$listScroll -or [Math]::Abs($listScroll.Current.VerticalScrollPercent-$savedPercent) -le 1)) "重复展开复用明细集合并保留列表滚动位置：$Scenario"
    if ($listScroll -and $listScroll.Current.VerticallyScrollable) { $listScroll.SetScrollPercent(-1,0) }
}

function Assert-SettingsFit([string]$Section) {
    $scroll = Find-Id 'SettingsScroll'
    $viewport = $scroll.Current.BoundingRectangle
    $sections = Find-Id 'SettingsSections'
    Assert-Preview (!$sections.Current.IsOffscreen -and $sections.Current.BoundingRectangle.Bottom -le $viewport.Top -and !(Find-Id 'OpenHelp')) "分类导航独占顶部：$Section"
    if ($Section -eq '常规') {
        $scale = [PreviewWindowNative]::GetDpiForWindow($script:PreviewHandle) / 96.0
        $previousCenter = $null
        foreach ($name in @('开机启动','悬浮球','关闭窗口时','完成后','列表顺序')) {
            $control = Find-Name $name
            $bounds = $control.Current.BoundingRectangle
            $center = $bounds.Top + $bounds.Height / 2
            $compact = $null -eq $previousCenter -or [Math]::Abs($center-$previousCenter-40*$scale) -le 1
            Assert-Preview (!$control.Current.IsOffscreen -and $bounds.Top -ge $viewport.Top -and $bounds.Bottom -le $viewport.Bottom -and $compact) "常规设置完整显示，相邻项中心间距40：$name"
            $previousCenter = $center
        }
        Assert-Preview (!(Find-Id 'RecentCount')) '常规设置不再显示最近记录数量'
    }
    if ($Section -eq '关于与更新') {
        $pattern = $scroll.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
        Assert-Preview (!$pattern.Current.HorizontallyScrollable) '更新设置无需水平滚动'
        if ($pattern.Current.VerticallyScrollable) { $pattern.SetScrollPercent(-1,0); Start-Sleep -Milliseconds 200 }
        $editorCollapsed = !(Find-Id 'UpdateSource') -or (Find-Id 'UpdateSource').Current.IsOffscreen
        if ($editorCollapsed) { Invoke-Element (Find-Id 'EditUpdateSource') }
        $ids = @('CheckUpdate','EditUpdateSource','UpdateCheckEnabled','ExportDiagnostics','UpdateSource','SaveUpdateSource')
        foreach ($id in $ids) {
            $element = Find-Id $id
            for ($percent = 0; $percent -le 100; $percent += 25) {
                if ($pattern.Current.VerticallyScrollable) { $pattern.SetScrollPercent(-1,$percent); Start-Sleep -Milliseconds 150 }
                $bounds = $element.Current.BoundingRectangle
                if (!$element.Current.IsOffscreen -and $bounds.Top -ge $viewport.Top-1 -and $bounds.Bottom -le $viewport.Bottom+1) { break }
            }
            Assert-Preview (!$element.Current.IsOffscreen -and $bounds.Left -ge $viewport.Left-1 -and $bounds.Right -le $viewport.Right+1 -and $bounds.Top -ge $viewport.Top-1 -and $bounds.Bottom -le $viewport.Bottom+1) "更新设置完整可访问：$id"
        }
        if ($pattern.Current.VerticallyScrollable) { $pattern.SetScrollPercent(-1,0) }
        if ($editorCollapsed) { Invoke-Element (Find-Id 'EditUpdateSource') }
        return
    }
    if ($Section -eq '目录管理') {
        # 合并页按视口纵向滚动，分别检查目录操作和底部清理设置，不能把正常滚动内容判为裁切。
        $pattern = $scroll.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
        Assert-Preview (!$pattern.Current.HorizontallyScrollable) '目录管理设置无需水平滚动'
        if ($pattern.Current.VerticallyScrollable) { $pattern.SetScrollPercent(-1,0); Start-Sleep -Milliseconds 200 }
        foreach ($id in @('AddWatchFolder','ScanWatchFolder','CleanupWatchFolder','RemoveWatchFolder')) {
            $element = Find-Id $id
            $bounds = $element.Current.BoundingRectangle
            Assert-Preview (!$element.Current.IsOffscreen -and $bounds.Left -ge $viewport.Left-1 -and $bounds.Right -le $viewport.Right+1) "目录操作在视口内：$id"
        }
        if ($pattern.Current.VerticallyScrollable) { $pattern.SetScrollPercent(-1,100); Start-Sleep -Milliseconds 200 }
        Assert-Preview (!(Find-Id 'RetentionDays').Current.IsOffscreen -and !(Find-Name '自动清理').Current.IsOffscreen) '滚动后可访问自动清理及保留天数'
        # 未设置归档目录时，路径行及打开/移除操作应收起，只保留添加入口。
        $archiveActions = @('ChooseArchiveDirectory')
        if ((Find-Id 'ChooseArchiveDirectory').Current.Name -eq '更换归档文件夹') {
            $archiveActions += @('OpenArchiveDirectory','ClearArchiveDirectory')
        } else {
            foreach ($id in @('OpenArchiveDirectory','ClearArchiveDirectory')) {
                $element = Find-Id $id
                Assert-Preview (!$element -or $element.Current.IsOffscreen) "未配置归档目录时隐藏路径操作：$id"
            }
        }
        foreach ($id in $archiveActions) {
            $element = Find-Id $id
            # 完全离屏控件的边界可能为空；分段滚动检查，不能假定底部清理项与归档按钮同时可见。
            foreach ($percent in @(0,25,50,75,100)) {
                if (!$pattern.Current.VerticallyScrollable) { break }
                $pattern.SetScrollPercent(-1,$percent)
                Start-Sleep -Milliseconds 200
                $bounds = $element.Current.BoundingRectangle
                if (!$element.Current.IsOffscreen -and $bounds.Top -ge $viewport.Top-1 -and $bounds.Bottom -le $viewport.Bottom+1) { break }
            }
            $bounds = $element.Current.BoundingRectangle
            Assert-Preview (!$element.Current.IsOffscreen -and $bounds.Left -ge $viewport.Left-1 -and $bounds.Right -le $viewport.Right+1 -and $bounds.Top -ge $viewport.Top-1 -and $bounds.Bottom -le $viewport.Bottom+1) "监控与归档在同一页，归档操作完整可访问：$id"
        }
        if ($pattern.Current.VerticallyScrollable) { $pattern.SetScrollPercent(-1,0); Start-Sleep -Milliseconds 200 }
        return
    }
    $clipped = @($scroll.FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition) | Where-Object {
        if ($_.Current.ControlType -notin @([System.Windows.Automation.ControlType]::Button,[System.Windows.Automation.ControlType]::ComboBox,[System.Windows.Automation.ControlType]::CheckBox)) { return $false }
        # 原生滚动条模板的翻页按钮可能暂留在 UIA 树中；它们不是设置项，裁切检查只覆盖实际字段和操作。
        $parent = [System.Windows.Automation.TreeWalker]::ControlViewWalker.GetParent($_)
        while ($parent -and $parent.Current.AutomationId -ne 'SettingsScroll') {
            if ($parent.Current.ControlType -eq [System.Windows.Automation.ControlType]::ScrollBar) { return $false }
            $parent = [System.Windows.Automation.TreeWalker]::ControlViewWalker.GetParent($parent)
        }
        $bounds = $_.Current.BoundingRectangle
        # UIA 返回被裁剪后的边界，需额外确认快捷键应用按钮仍保留原生命中宽度。
        if ($Section -eq '快捷键' -and $_.Current.Name -eq '应用' -and $bounds.Width -lt 40*([PreviewWindowNative]::GetDpiForWindow($script:PreviewHandle)/96.0)-1) { return $true }
        return $_.Current.IsOffscreen -or $bounds.Left -lt $viewport.Left-1 -or $bounds.Right -gt $viewport.Right+1 -or $bounds.Top -lt $viewport.Top-1 -or $bounds.Bottom -gt $viewport.Bottom+1
    })
    Assert-Preview ($clipped.Count -eq 0) "$Section 设置项完整显示，无裁切：$($clipped.Current.Name -join ',')"
}
function Set-LogExpanded([bool]$Expanded) {
    $pattern = (Find-Id 'RunLogPanel').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
    if ($Expanded) { $pattern.Expand() } else { $pattern.Collapse() }
    Start-Sleep -Milliseconds 350
}
function Set-MonitorMenu([bool]$Expanded) {
    $pattern = (Find-Id 'MonitorStatus').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
    if ($Expanded) { $pattern.Expand() } else { $pattern.Collapse() }
    Start-Sleep -Milliseconds 250
}
function Set-CompletionMenu {
    Set-MonitorMenu $true
    # 菜单动画与 UIA 树异步更新；等待子菜单实际可见，再读取其操作模式。
    $deadline = (Get-Date).AddSeconds(2)
    do {
        $options = Find-Id 'CompletionOptions'
        if (!$options -or $options.Current.IsOffscreen) { Start-Sleep -Milliseconds 50 }
    } while ((!$options -or $options.Current.IsOffscreen) -and (Get-Date) -lt $deadline)
    if (!$options -or $options.Current.IsOffscreen) { throw '监控菜单打开后未显示完成后选项' }
    $options.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Start-Sleep -Milliseconds 250
}
function Assert-Completion([string]$Id) {
    $selected = @(@('CompletionNone','CompletionReport','CompletionFolder','CompletionBoth') | Where-Object {
        (Find-Id $_).GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On
    })
    Assert-Preview ($selected.Count -eq 1 -and $selected[0] -eq $Id) "完成后菜单互斥选择：$Id"
}
function Set-SettingsChoice([string]$Id, [string]$Name) {
    Invoke-Element (Find-Id $Id)
    Toggle-Element (Find-Name $Name)
}
function Set-CompletionSetting([string]$Name) {
    Set-SettingsChoice 'CompletionMode' $Name
}
function Assert-SettingsChoice([string]$Id, [string]$Label, [string]$Expected) {
    $button = Find-Id $Id
    Assert-Preview ($button.Current.Name -eq "${Label}：$Expected") "设置按钮当前值：$Id = $Expected"
    Invoke-Element $button
    $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::AutomationIdProperty),("Settings${Id}0")
    $first = $script:Root.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
    $menu = [System.Windows.Automation.TreeWalker]::ControlViewWalker.GetParent($first)
    $selected = @($menu.FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.Condition]::TrueCondition) | Where-Object {
        $_.Current.AutomationId -like "Settings${Id}*" -and $_.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On
    })
    Assert-Preview ($selected.Count -eq 1 -and $selected[0].Current.Name -eq $Expected) "设置单选菜单唯一选中且与按钮一致：$Id"
    Send-PreviewKey 0x1B
    Assert-Preview ($button.Current.HasKeyboardFocus) "Esc关闭菜单后焦点返回：$Id"
}
function Verify-SettingsChoices([string]$Context) {
    $initial = $script:Root.Current.BoundingRectangle
    $scale = [PreviewWindowNative]::GetDpiForWindow($script:PreviewHandle)/96.0
    foreach ($choice in @(
        @{Id='CloseMode'; Label='关闭窗口时'; Section='常规'},
        @{Id='CompletionMode'; Label='完成后'; Section='常规'},
        @{Id='SortOrder'; Label='列表顺序'; Section='常规'},
        @{Id='ShortcutAction'; Label='快捷键触发后'; Section='快捷键'}
    )) {
        Select-Section $choice.Section
        $shortcutWasOff = $choice.Id -eq 'ShortcutAction' -and (Find-Name '启用快捷键').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off
        if ($shortcutWasOff) { Toggle-Element (Find-Name '启用快捷键') }
        $button = Find-Id $choice.Id
        $original = $button.Current.Name.Substring($choice.Label.Length+1)
        # 两种标准键盘入口都打开原生菜单，不依赖 ComboBox 的 SelectionPattern。
        [void][PreviewWindowNative]::SetForegroundWindow($script:PreviewHandle)
        $button.SetFocus()
        Send-PreviewKey 0x0D
        Assert-Preview ([bool](Find-Id "Settings$($choice.Id)0")) "$Context Enter打开：$($choice.Id)"
        Send-PreviewKey 0x1B
        $button.SetFocus()
        Send-PreviewKey 0x20
        $first = Find-Id "Settings$($choice.Id)0"
        Assert-Preview ([bool]$first) "$Context Space打开：$($choice.Id)"
        $menu = [System.Windows.Automation.TreeWalker]::ControlViewWalker.GetParent($first)
        $bounds = $menu.Current.BoundingRectangle
        $target = $button.Current.BoundingRectangle
        $window = $script:Root.Current.BoundingRectangle
        Assert-Preview ($bounds.Width -ge 180*$scale-1 -and $bounds.Left -ge $window.Left-1 -and $bounds.Right -le $window.Right+1 -and [Math]::Abs($bounds.Right-$target.Right) -le 12*$scale) "$Context 菜单最小宽180、右对齐且未越出窗口：$($choice.Id)"
        Save-Preview "$Context-$($choice.Id)-expanded"
        $keyboardExpected = (Find-Id "Settings$($choice.Id)1").Current.Name
        # 方向键移动后 Enter 提交，随后检查按钮与唯一选中项，再恢复原值。
        Send-PreviewKey 0x24
        Send-PreviewKey 0x28
        Send-PreviewKey 0x0D
        $expected = (Find-Id $choice.Id).Current.Name.Substring($choice.Label.Length+1)
        Assert-Preview ($expected -eq $keyboardExpected) "$Context 键盘提交保留当前值：$($choice.Id)"
        Assert-SettingsChoice $choice.Id $choice.Label $expected
        Invoke-Element (Find-Id $choice.Id)
        $itemBounds = (Find-Name $original).Current.BoundingRectangle
        [void][PreviewWindowNative]::MovePointer([int]($itemBounds.Left+$itemBounds.Width/2),[int]($itemBounds.Top+$itemBounds.Height/2))
        [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
        [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
        Start-Sleep -Milliseconds 250
        Assert-SettingsChoice $choice.Id $choice.Label $original
        if ($shortcutWasOff) { Toggle-Element (Find-Name '启用快捷键') }
        $after = $script:Root.Current.BoundingRectangle
        Assert-Preview ($after.Equals($initial) -and (Find-Id $choice.Id).Current.BoundingRectangle.Equals($target)) "$Context 展开收起不改变窗口或行对齐：$($choice.Id)"
    }
    Select-Section '常规'
}
function Verify-CompletionSync {
    foreach ($completion in @(
        @{Id='CompletionNone'; Text='不自动打开'}, @{Id='CompletionReport'; Text='打开报告'},
        @{Id='CompletionFolder'; Text='打开文件夹'}, @{Id='CompletionBoth'; Text='打开报告和文件夹'}
    )) {
        Set-CompletionMenu
        Toggle-Element (Find-Id $completion.Id)
        Set-MonitorMenu $false
        $null = Open-Settings
        Select-Section '常规'
        Assert-SettingsChoice 'CompletionMode' '完成后' $completion.Text
        Close-Settings
    }
    foreach ($completion in @(
        @{Id='CompletionBoth'; Text='打开报告和文件夹'}, @{Id='CompletionNone'; Text='不自动打开'},
        @{Id='CompletionFolder'; Text='打开文件夹'}, @{Id='CompletionReport'; Text='打开报告'}
    )) {
        $null = Open-Settings
        Set-CompletionSetting $completion.Text
        Close-Settings
        Set-CompletionMenu
        Assert-Completion $completion.Id
        Assert-Preview ((Find-Id 'CompletionOptions').Current.Name -eq "完成后：$($completion.Text)") '设置修改同步监控菜单摘要'
        Set-MonitorMenu $false
    }
}
function Toggle-Monitor {
    Set-MonitorMenu $true
    Invoke-Element (Find-Id 'ToggleMonitor')
}
function Send-PreviewKey([byte]$Key) {
    [PreviewWindowNative]::keybd_event($Key,0,0,[UIntPtr]::Zero)
    [PreviewWindowNative]::keybd_event($Key,0,2,[UIntPtr]::Zero)
    Start-Sleep -Milliseconds 250
}
function Show-TaskMenu($Task) {
    [void][PreviewWindowNative]::SetForegroundWindow($script:MainHandle)
    $Task.SetFocus()
    [PreviewWindowNative]::keybd_event(0x10,0,0,[UIntPtr]::Zero)
    Send-PreviewKey 0x79
    [PreviewWindowNative]::keybd_event(0x10,0,2,[UIntPtr]::Zero)
    Start-Sleep -Milliseconds 250
}
function Find-Task([string]$Name) {
    $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty),$Name
    $items = (Find-Id 'TaskList').FindAll([System.Windows.Automation.TreeScope]::Children,[System.Windows.Automation.Condition]::TrueCondition)
    foreach ($item in $items) {
        if ($item.Current.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and
            ($item.Current.Name.StartsWith($Name) -or $item.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition))) { return $item }
    }
    throw "未找到任务：$Name"
}
function Task-Count {
    $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::ListItem)
    return (Find-Id 'TaskList').FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition).Count
}
function Find-TaskPart($Task, [string]$Id) {
    $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::AutomationIdProperty),$Id
    $part = $Task.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
    if ($Id -in @('TaskStatus','TaskStateIndicator') -and (!$part -or $part.Current.IsOffscreen)) {
        $plainId = if ($Id -eq 'TaskStatus') { 'TaskPlainStatus' } else { 'TaskPlainStateIndicator' }
        $plain = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::AutomationIdProperty),$plainId
        return $Task.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$plain)
    }
    return $part
}
function Assert-IconButton($Button, [string]$Name, [double]$Scale = 1, [double]$Width = 32) {
    Assert-Preview ($Button -and $Button.Current.Name -eq $Name) "图标按钮保留明确的读屏名称：$Name"
    $bounds = $Button.Current.BoundingRectangle
    Assert-Preview ([Math]::Abs($bounds.Width-$Width*$Scale) -le 1 -and [Math]::Abs($bounds.Height-32*$Scale) -le 1) "图标按钮命中区域为 ${Width}×32：$Name"
    $textType = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::Text)
    $texts = @($Button.FindAll([System.Windows.Automation.TreeScope]::Descendants,$textType) | Where-Object { $_.Current.IsControlElement -and !$_.Current.IsOffscreen })
    Assert-Preview ($texts.Count -eq 0) "图标按钮不显示文字或重复读屏内容：$Name"
}
function Find-RawPart($Element, [string]$Id) {
    # 进度环不重复参与读屏；在 Raw 视图核对其实际显示及尺寸。
    if ($Element.Current.AutomationId -eq $Id) { return $Element }
    $walker = [System.Windows.Automation.TreeWalker]::RawViewWalker
    $child = $walker.GetFirstChild($Element)
    while ($child) {
        $found = Find-RawPart $child $Id
        if ($found) { return $found }
        $child = $walker.GetNextSibling($child)
    }
}
function Assert-TaskIcon($Task, [string]$Status) {
    # 连续创建窗口时原生列表可能继承焦点滚动；先让目标行完整进入视口再检查图形。
    $Task.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
    Start-Sleep -Milliseconds 150
    $icon = Find-TaskPart $Task 'TaskInputIcon'
    $name = Find-TaskPart $Task 'TaskName'
    Assert-Preview ($icon -and !$icon.Current.IsOffscreen -and $icon.Current.Name -eq $Status) "文件图标可访问的状态准确：$($Task.Current.Name) / $Status"
    $bounds = $icon.Current.BoundingRectangle
    $indicator = Find-TaskPart $Task 'TaskStateIndicator'
    if ($Status -notin @('已完成','未命中规则','等待分析')) {
        $statusText = Find-TaskPart $Task 'TaskStatus'
        Assert-Preview ($indicator -and !$indicator.Current.IsOffscreen -and $indicator.Current.BoundingRectangle.Width -eq 12 -and $indicator.Current.BoundingRectangle.Height -eq 12 -and $indicator.Current.BoundingRectangle.Left -ge $name.Current.BoundingRectangle.Left -and $indicator.Current.BoundingRectangle.Right -lt $statusText.Current.BoundingRectangle.Left -and $indicator.Current.BoundingRectangle.Top -ge $name.Current.BoundingRectangle.Bottom) "状态图形在辅助行文字前，文件图标无覆盖：$Status"
    } else {
        Assert-Preview (!$indicator -or $indicator.Current.IsOffscreen) "普通完成或等待项不显示多余状态图形：$Status"
    }
    # 文件图标固定 24×24，状态图形在第二行文字前，二者没有重叠。
    Assert-Preview ($bounds.Width -eq 24 -and $bounds.Height -eq 24 -and $bounds.Right -lt $name.Current.BoundingRectangle.Left) "文件图标完整显示，不遮挡文件名：$($Task.Current.Name)"
}

function Verify-FailureTooltip([string]$ErrorText, [string]$Screenshot, [bool]$Multiline = $false) {
    $failed = Find-Task 'NAS_003.tgz'
    $name = Find-TaskPart $failed 'TaskName'
    $status = Find-TaskPart $failed 'TaskStatus'
    $indicator = Find-TaskPart $failed 'TaskStateIndicator'
    $action = Find-Name '删除 NAS_003.tgz'
    $archive = Find-TaskPart $failed 'ArchiveTask'
    Assert-Preview (!$archive -or $archive.Current.IsOffscreen) '失败任务不显示归档按钮'
    (Find-Id 'SelectionMode').SetFocus()
    Assert-Preview ($status.Current.HelpText -eq $ErrorText -and $indicator.Current.HelpText -eq $ErrorText) '失败状态文字及图标向读屏提供相同的完整原因'
    Assert-Preview ([Math]::Abs($failed.Current.BoundingRectangle.Height - (Find-Task 'NAS_001.tgz').Current.BoundingRectangle.Height) -le 1) '失败任务与普通任务等高，不另占错误行'
    $origin = $failed.Current.BoundingRectangle
    $nameBounds = $name.Current.BoundingRectangle
    foreach ($part in @($status,$indicator)) {
        $suffix = if ($part -eq $status) { 'text' } else { 'icon' }
        Verify-Tooltip $part $ErrorText "$Screenshot-$suffix" {
            param($tip)
            $scale = [PreviewWindowNative]::GetDpiForWindow($script:MainHandle) / 96.0
            $bounds = $tip.Current.BoundingRectangle
            Assert-Preview ($bounds.Width -le 360*$scale+1) '失败提示宽度不超过 360 DIP'
            $area = [System.Windows.Forms.Screen]::FromHandle($script:MainHandle).WorkingArea
            Assert-Preview ($bounds.Left -ge $area.Left -and $bounds.Top -ge $area.Top -and $bounds.Right -le $area.Right -and $bounds.Bottom -le $area.Bottom) '原生失败提示完整位于屏幕工作区'
            Assert-Preview ($bounds.Bottom -le $nameBounds.Top -or $bounds.Top -ge $nameBounds.Bottom -or $bounds.Right -le $nameBounds.Left -or $bounds.Left -ge $nameBounds.Right) '悬停失败原因不会遮住当前文件名'
            $reason = Find-RawPart $tip 'TaskStatusHint'
            # WinUI 复用提示正文后 TextPattern.DocumentRange 可能为空；直接读取正文的无障碍文本并检查换行尺寸。
            Assert-Preview ($reason -and $reason.Current.Name -eq $ErrorText) '悬停正文完整保留原因，不做省略'
            if ($Multiline) { Assert-Preview ($reason.Current.BoundingRectangle.Height -gt 20*$scale) '长失败原因自动换行显示' }
            # 原生行容器悬停动画的 UIA 边界可能取整相差 1 物理像素；名称仍须保持精确位置。
            $rowBounds = $failed.Current.BoundingRectangle
            $stable = [Math]::Abs($rowBounds.Left-$origin.Left) -le 1 -and [Math]::Abs($rowBounds.Top-$origin.Top) -le 1 -and
                [Math]::Abs($rowBounds.Width-$origin.Width) -le 1 -and [Math]::Abs($rowBounds.Height-$origin.Height) -le 1 -and
                $name.Current.BoundingRectangle -eq $nameBounds -and !$action.Current.IsOffscreen -and $action.Current.IsEnabled
            if (!$stable) { Write-Output "失败行：前=$origin，后=$($failed.Current.BoundingRectangle)；名称：前=$nameBounds，后=$($name.Current.BoundingRectangle)；删除：离屏=$($action.Current.IsOffscreen)，可用=$($action.Current.IsEnabled)" }
            Assert-Preview $stable '显示原因不改变任务布局，删除按钮保持可用'
        }
        $tip = Find-Id 'TaskStatusToolTip'
        Assert-Preview (!$tip -or $tip.Current.IsOffscreen) '移出失败状态后原生提示自动关闭'
    }
    $failed.SetFocus()
    Assert-Preview ($status.Current.HelpText -eq $ErrorText -and $name.Current.BoundingRectangle -eq $nameBounds) '键盘聚焦失败任务时原因可读，文件名保持原布局'
    (Find-Id 'SelectionMode').SetFocus()
}

function Verify-Tooltip($Element, [string]$ExpectedText, [string]$Screenshot, [scriptblock]$Inspect) {
    # 从控件外连续移动进入，验证图标按钮、文件名及失败状态的原生完整内容提示。
    [void][PreviewWindowNative]::SetWindowPos($script:PreviewHandle,[IntPtr](-1),0,0,0,0,0x13)
    [void][PreviewWindowNative]::SetForegroundWindow($script:PreviewHandle)
    $bounds = $Element.Current.BoundingRectangle
    $hoverX = [int]($bounds.Left + [Math]::Min(180,$bounds.Width - 10))
    $hoverY = [int]($bounds.Top + $bounds.Height / 2)
    if (![PreviewWindowNative]::MovePointer($hoverX,$hoverY - 55)) { throw '鼠标移动输入失败，无法验证悬停提示。' }
    Start-Sleep -Milliseconds 200
    for ($offset = -35; $offset -lt 0; $offset += 5) {
        if (![PreviewWindowNative]::MovePointer($hoverX,$hoverY + $offset)) { throw '鼠标移动输入失败，无法验证悬停提示。' }
        Start-Sleep -Milliseconds 80
    }
    if (![PreviewWindowNative]::MovePointer($hoverX,$hoverY)) { throw '鼠标移动输入失败，无法验证悬停提示。' }
    $tooltipType = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::ToolTip)
    $tooltipName = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty),$ExpectedText
    $tooltipCondition = New-Object System.Windows.Automation.AndCondition $tooltipType,$tooltipName
    $deadline = (Get-Date).AddSeconds(4)
    do {
        Start-Sleep -Milliseconds 150
        $tip = $script:Root.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$tooltipCondition)
    } while (!$tip -and (Get-Date) -lt $deadline)
    Assert-Preview ($tip -and !$tip.Current.IsOffscreen -and $tip.Current.Name -eq $ExpectedText) "原生悬停提示显示完整内容：$Screenshot"
    if ($Inspect) { & $Inspect $tip }
    Save-Preview $Screenshot $tip.Current.BoundingRectangle
    # 移出后等待原生提示收起；不能发送 Escape，否则会退出多选。
    $mainRect = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($script:PreviewHandle,[ref]$mainRect)
    [void][PreviewWindowNative]::MovePointer([int](($mainRect.Left + $mainRect.Right) / 2),$mainRect.Top + 24)
    Start-Sleep -Milliseconds 350
}

function Verify-FolderHelp([string]$Kind, [string]$Text, [string]$Screenshot) {
    $scroll = Find-Id 'SettingsScroll'
    $pattern = $scroll.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $help = Find-Id ($Kind + 'FolderHelp')
    foreach ($percent in @(0,25,50,75,100)) {
        if (!$pattern.Current.VerticallyScrollable) { break }
        $pattern.SetScrollPercent(-1,$percent)
        Start-Sleep -Milliseconds 200
        $bounds = $help.Current.BoundingRectangle
        if (!$help.Current.IsOffscreen -and $bounds.Top -ge $scroll.Current.BoundingRectangle.Top -and $bounds.Bottom -le $scroll.Current.BoundingRectangle.Bottom) { break }
    }
    $label = (Find-Id ($Kind + 'FolderLabel')).Current.BoundingRectangle
    $bounds = $help.Current.BoundingRectangle
    Assert-Preview (!$help.Current.IsOffscreen -and $bounds.Left -ge $label.Right -and $bounds.Top -le $label.Top -and $bounds.Bottom -le $label.Bottom+1) "$Kind 说明角标紧邻字段，不增加文字行"
    Assert-Preview ($help.Current.HelpText -eq $Text -and $help.Current.IsKeyboardFocusable) "$Kind 说明保留完整读屏内容和键盘入口"
    Verify-Tooltip $help $Text ($Screenshot + '-hover')
    $help.SetFocus()
    Send-PreviewKey 0x20
    $content = Find-Id ($Kind + 'FolderHelpContent')
    Assert-Preview ($content -and !$content.Current.IsOffscreen -and $content.Current.Name -eq $Text) "$Kind 说明角标支持空格展开完整说明"
    Save-Preview $Screenshot
    Send-PreviewKey 0x1B
    Assert-Preview (!(Find-Id ($Kind + 'FolderHelpContent')) -and [System.Windows.Automation.AutomationElement]::FocusedElement.Current.AutomationId -eq ($Kind + 'FolderHelp')) "$Kind 说明支持 Escape 关闭并恢复角标焦点"
    if ($pattern.Current.VerticallyScrollable) { $pattern.SetScrollPercent(-1,0); Start-Sleep -Milliseconds 200 }
}

function Assert-FullTaskName([string]$Expected, [string]$Scenario) {
    $task = Find-Task $Expected
    $task.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
    Start-Sleep -Milliseconds 200
    $title = Find-TaskPart $task 'TaskName'
    Assert-Preview ($title.Current.Name -eq $Expected) "$Scenario 读屏保留完整原名：$Expected"
    $bounds = $title.Current.BoundingRectangle
    $viewport = (Find-Id 'TaskList').Current.BoundingRectangle
    $archive = Find-TaskPart $task 'ArchiveTask'
    Assert-Preview ($archive -and !$archive.Current.IsOffscreen -and (Find-TaskPart $task 'TaskTime') -and !(Find-TaskPart $task 'TaskTime').Current.IsOffscreen -and (Find-TaskPart $task 'TaskDuration') -and !(Find-TaskPart $task 'TaskDuration').Current.IsOffscreen) "$Scenario 归档槽、时间与耗时完整可见：$Expected"
    Assert-Preview (!$title.Current.IsOffscreen -and $bounds.Width -gt 0 -and $bounds.Left -ge $viewport.Left-1 -and $bounds.Right -lt $archive.Current.BoundingRectangle.Left -and $bounds.Top -ge $viewport.Top-1 -and $bounds.Bottom -le $viewport.Bottom+1) "$Scenario 单行名称位于视口内且不覆盖操作：$Expected"
    if ((Find-TaskPart $task 'TaskInputIcon').Current.Name -in @('已完成','未命中规则')) {
        $action = Find-TaskPart $task 'TaskAction'
        Assert-Preview ($action -and !$action.Current.IsOffscreen -and $action.Current.IsEnabled) "$Scenario 报告按钮仍完整可用：$Expected"
    }
    $scale = [PreviewWindowNative]::GetDpiForWindow($script:MainHandle) / 96.0
    # 标题允许省略，不再要求每个字符有可见边界；完整原名由名称提示和复制入口提供。
    Assert-Preview ($bounds.Height -gt 0 -and $bounds.Height -le 28*$scale) "$Scenario 名称保持一行：$Expected"
    $lineTops = New-Object 'System.Collections.Generic.HashSet[double]'
    [void]$lineTops.Add([Math]::Round($bounds.Top,1))
    foreach ($id in @('ArchiveTask','TaskAction','DeleteTask')) {
        $button = Find-TaskPart $task $id
        if (!$button -or $button.Current.IsOffscreen) { continue }
        $buttonBounds = $button.Current.BoundingRectangle
        Assert-IconButton $button $button.Current.Name
        Assert-Preview ($buttonBounds.Left -ge $bounds.Right -and $buttonBounds.Right -le $task.Current.BoundingRectangle.Right+1 -and $buttonBounds.Top -ge $viewport.Top-1 -and $buttonBounds.Bottom -le $viewport.Bottom+1) "$Scenario 按钮未被名称遮挡且完整可见：$id / $Expected"
    }
    foreach ($id in @('TaskTime','TaskDuration','TaskStatus')) {
        $metadata = Find-TaskPart $task $id
        if (!$metadata -or $metadata.Current.IsOffscreen) { continue }
        Assert-Preview ($metadata.Current.BoundingRectangle.Top -ge $bounds.Bottom -and $metadata.Current.BoundingRectangle.Right -lt $archive.Current.BoundingRectangle.Left) "$Scenario 状态时间保留辅助行与操作空间：$id / $Expected"
    }
    $script:NameEvidence.Add([ordered]@{
        scenario=$Scenario; name=$Expected; text=$title.Current.Name; characters=$Expected.Length
        bounds=@($bounds.Left,$bounds.Top,$bounds.Width,$bounds.Height)
        lineCount=1; lineTops=@($lineTops | Sort-Object)
    })
}

function Verify-TaskNames {
    $standardName = 'diag_EC661JJ36230BF38_2609141322.tgz'
    $extendedName = 'diag_EC661JJ36230BF38_2609141345_完整诊断日志包.tgz'
    $unknownName = '客户资料_2026-10-06_DXP4800_完整系统诊断日志包.tgz'
    $generatingName = 'diag_EC661JJ36230BF38_2609141400.tgz'
    $directoryName = 'diag_EC661JJ36230BF38_2609141415_已解压完整诊断日志目录'
    $historyName = 'diag_EC661JJ36230BF38_2609141430_历史已解压完整诊断日志目录'
    $cases = @($standardName,$extendedName,$unknownName,$generatingName,$directoryName,$historyName)
    Start-Preview '--preview-theme light --preview-state names --preview-width 900 --preview-height 600'
    foreach ($name in $cases) {
        Assert-FullTaskName $name '宽窗口'
        Assert-Preview ($script:NameEvidence[$script:NameEvidence.Count-1].lineCount -eq 1) "宽窗口利用可用名称列，不按示例宽度提前换行：$name"
        Save-Preview ("filenames-wide-" + [Array]::IndexOf($cases,$name))
    }
    $extendedTask = Find-Task $extendedName
    $extendedTask.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
    Start-Sleep -Milliseconds 200
    Verify-Tooltip (Find-TaskPart $extendedTask 'TaskName') $extendedName 'filename-hover'
    Show-TaskMenu $extendedTask
    (Find-Name '删除文件').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Start-Sleep -Milliseconds 200
    Invoke-Element (Find-Id 'DeleteBoth')
    Assert-Preview ((Find-Id 'DeleteName').GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1) -eq $extendedName) '删除确认仍显示真实完整文件名'
    Save-Preview 'delete-long-name'
    Invoke-Element (Find-Name '取消')
    Start-Preview '--preview-theme light --preview-state names'
    foreach ($name in $cases) {
        Assert-FullTaskName $name '默认窗口'
        Save-Preview ("filenames-default-" + [Array]::IndexOf($cases,$name))
        if ($name -eq $extendedName) { Save-Preview 'filenames' }
    }
    Start-Preview '--preview-theme light --preview-state names --preview-width 560 --preview-height 500'
    Toggle-Element (Find-Id 'SelectionMode')
    [void][PreviewWindowNative]::SetWindowPos($script:MainHandle,[IntPtr]::Zero,0,0,534,500,0x16)
    Start-Sleep -Milliseconds 300
    foreach ($name in $cases) {
        Assert-FullTaskName $name '窄窗口多选'
        Save-Preview ("filenames-small-" + [Array]::IndexOf($cases,$name))
    }
    $generatingTask = Find-Task $generatingName
    $generatingTask.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
    Start-Sleep -Milliseconds 200
    $generatingTitle = Find-TaskPart $generatingTask 'TaskName'
    Assert-Preview (!(Find-TaskPart $generatingTask 'TaskStatus').Current.IsOffscreen) '名称单行省略后真实处理阶段仍可见'
    $narrowDuration = Find-TaskPart $generatingTask 'TaskDuration'
    $narrowTime = Find-TaskPart $generatingTask 'TaskTime'
    $narrowArchive = Find-TaskPart $generatingTask 'ArchiveTask'
    Assert-Preview (!$narrowDuration.Current.IsOffscreen -and $narrowDuration.Current.BoundingRectangle.Left -gt $narrowTime.Current.BoundingRectangle.Right -and $narrowDuration.Current.BoundingRectangle.Right -lt $narrowArchive.Current.BoundingRectangle.Left) '窄窗口多选优先省略阶段，保留耗时与操作空间'
    Save-Preview 'filenames-small'
    $nameBounds = $generatingTitle.Current.BoundingRectangle
    Start-Sleep -Milliseconds 800
    Assert-Preview ($generatingTitle.Current.Name -eq $generatingName -and $generatingTitle.Current.BoundingRectangle -eq $nameBounds) '完整名称保持静态，没有滚动动画'
}

try {
    if ($SettingsChoicesOnly) {
        foreach ($theme in @('light','dark')) {
            Start-Preview "--preview-theme=$theme"
            [void](Open-Settings)
            Assert-SettingsFit '常规'
            Verify-SettingsChoices "choices-$theme"
            $bounds = New-Object PreviewWindowNative+Rect
            [void][PreviewWindowNative]::GetWindowRect($script:PreviewHandle,[ref]$bounds)
            $scale = [PreviewWindowNative]::GetDpiForWindow($script:PreviewHandle)/96.0
            [void][PreviewWindowNative]::SetWindowPos($script:PreviewHandle,[IntPtr]::Zero,$bounds.Left,$bounds.Top,[int](420*$scale),[int](350*$scale),0x14)
            Start-Sleep -Milliseconds 300
            Verify-SettingsChoices "choices-$theme-narrow"
            Close-Settings
            if ($theme -eq 'light') { Verify-CompletionSync }
            Stop-Preview
        }
    }
    if (!$SettingsChoicesOnly) {
    if (!$NamesOnly) {
    Start-Preview '--preview-theme light'
    Assert-Preview ([bool](Find-Id 'TaskList')) '真实 WinUI 任务列表已加载'
    Assert-Preview ($script:Root.Current.Name.EndsWith(' · 界面预览') -and [bool](Find-Name $script:Root.Current.Name)) '可见标题栏明确标注预览身份'
    Assert-Preview (!(Find-Id 'PreviewFeedback') -or (Find-Id 'PreviewFeedback').Current.IsOffscreen) '空闲预览不显示底部反馈栏'
    $rect = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$rect)
    Assert-Preview (($rect.Right-$rect.Left) -eq 600 -and ($rect.Bottom-$rect.Top) -eq 360) '主窗口默认外框为 600×360（100% DPI）'
    Assert-Preview ((Find-Id 'MainTitleBar').Current.BoundingRectangle.Height -eq 32) '主标题栏使用 32 像素紧凑高度'
    $toolbarBounds = (Find-Id 'MainCommandBar').Current.BoundingRectangle
    Assert-Preview ($toolbarBounds.Height -eq 32 -and [Math]::Abs($toolbarBounds.Top - (Find-Id 'MainTitleBar').Current.BoundingRectangle.Bottom) -le 1 -and (Find-Id 'MonitorStatus').Current.BoundingRectangle.Height -eq 32) '32 像素工具栏紧接标题栏，监控按钮无额外上下留白'
    Assert-Preview ((Task-Count) -eq 5) '显示本次 5 个示例任务'
    Assert-Preview ((Find-Id 'MonitorStatus').Current.Name -eq '自动监控：监控中 · 2 个文件夹') '主窗口状态菜单显示监控已启用'
    Assert-Preview (!(Find-Id 'SelectAllTasks') -and !(Find-Id 'CleanupSelection')) '普通浏览不显示复选框和批量删除工具栏'
    $completed = Find-Task 'NAS_001.tgz'
    $nameCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty),'NAS_001.tgz'
    $name = $completed.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$nameCondition)
    $time = Find-Name '14:20'
    Assert-Preview ($time.Current.BoundingRectangle.Top -ge $name.Current.BoundingRectangle.Bottom) '任务时间显示在名称下方'
    $statusCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::AutomationIdProperty),'TaskStatus'
    $status = $completed.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$statusCondition)
    Assert-Preview (!$status -or $status.Current.IsOffscreen) '普通完成项省略重复的已完成文字'
    Assert-Preview ([Math]::Abs($time.Current.BoundingRectangle.Left - $name.Current.BoundingRectangle.Left) -le 1) '普通完成项的时间与文件名左对齐，不残留状态段间距'
    $runningTask = Find-Task 'NAS_002.tgz'
    $runningName = Find-TaskPart $runningTask 'TaskName'
    $runningStatus = Find-TaskPart $runningTask 'TaskStatus'
    $runningTime = Find-TaskPart $runningTask 'TaskTime'
    Assert-Preview ($runningStatus.Current.Name -eq '正在解压' -and $runningStatus.Current.BoundingRectangle.Top -ge $runningName.Current.BoundingRectangle.Bottom -and [Math]::Abs($runningStatus.Current.BoundingRectangle.Left - $runningName.Current.BoundingRectangle.Left - 20) -le 1 -and $runningTime.Current.BoundingRectangle.Left -gt $runningStatus.Current.BoundingRectangle.Right -and [Math]::Abs($runningTime.Current.BoundingRectangle.Top - $runningStatus.Current.BoundingRectangle.Top) -le 1) '真实阶段与时间位于同一辅助信息行，文件名独占主行'
    $duration = Find-TaskPart $completed 'TaskDuration'
    Assert-Preview ($duration.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1) -eq '耗时 22.7 秒' -and $duration.Current.Name.Contains('处理次数：1')) '完成耗时文案及精确提示可访问'
    $runningDuration = Find-TaskPart $runningTask 'TaskDuration'
    Assert-Preview ($runningDuration.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).StartsWith('已用 ') -and $runningDuration.Current.BoundingRectangle.Left -gt $runningTime.Current.BoundingRectangle.Right) '处理中已用时间与时间同排且不重叠'
    $waitingDuration = Find-TaskPart (Find-Task 'NAS_004.tar.gz') 'TaskDuration'
    Assert-Preview (!$waitingDuration -or $waitingDuration.Current.IsOffscreen) '等待分析隐藏耗时，不计入排队时间'
    $longStatusWidth = (Find-TaskPart (Find-Task 'diag_EC661JJ36230BF38_2609141322.tgz') 'TaskStatus').Current.BoundingRectangle.Width
    foreach ($iconCase in @(
        @{Name='NAS_002.tgz'; Status='正在解压'}, @{Name='NAS_004.tar.gz'; Status='等待分析'},
        @{Name='NAS_001.tgz'; Status='已完成'}, @{Name='NAS_003.tgz'; Status='分析失败'},
        @{Name='diag_EC661JJ36230BF38_2609141322.tgz'; Status='未命中规则'}
    )) { Assert-TaskIcon (Find-Task $iconCase.Name) $iconCase.Status }
    Assert-Preview ([Math]::Abs((Find-Id 'RunLogPanel').Current.BoundingRectangle.Top - (Find-Id 'TaskList').Current.BoundingRectangle.Bottom - 8) -le 1 -and !(Find-Id 'SelectAllTasks')) '普通模式完全收起批量栏及占用间距'
    Assert-Preview ((Find-Id 'RunLogPanel').Current.BoundingRectangle.Height -eq 32) '收起日志仅占 32 像素高度，保留紧凑原生入口'
    $itemType = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::ListItem)
    $taskViewport = Find-Id 'TaskList'
    $taskScroll = $taskViewport.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    if ($taskScroll.Current.VerticallyScrollable) { $taskScroll.SetScrollPercent(-1,0) }
    Start-Sleep -Milliseconds 200
    $taskRows = $taskViewport.FindAll([System.Windows.Automation.TreeScope]::Children,$itemType)
    foreach ($row in @($taskRows)[0..3]) {
        Assert-Preview (!$row.Current.IsOffscreen -and $row.Current.BoundingRectangle.Height -eq 44 -and $row.Current.BoundingRectangle.Bottom -le $taskViewport.Current.BoundingRectangle.Bottom) '600×360 默认窗口完整显示前四个任务且保持行高'
    }
    $lastTask = $taskRows[4]
    $lastTask.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
    Start-Sleep -Milliseconds 200
    Assert-Preview (!$lastTask.Current.IsOffscreen -and $lastTask.Current.BoundingRectangle.Height -eq 44 -and $lastTask.Current.BoundingRectangle.Bottom -le $taskViewport.Current.BoundingRectangle.Bottom) '第五个任务可完整访问，空间不足时支持滚动'
    if ($taskScroll.Current.VerticallyScrollable) { $taskScroll.SetScrollPercent(-1,0) }
    Start-Sleep -Milliseconds 200
    Save-Preview 'main-light'
    $failedTask = Find-Task 'NAS_003.tgz'
    $commands = Find-Id 'MainCommandBar'
    # 焦点切换后 UIA 树会异步更新，等待原生分析按钮重新可访问。
    $deadline = (Get-Date).AddSeconds(2)
    do {
        $analyze = Find-Id 'AnalyzeArchives'
        if (!$analyze -or $analyze.Current.Name -ne '分析…') { Start-Sleep -Milliseconds 100 }
    } while ((!$analyze -or $analyze.Current.Name -ne '分析…') -and (Get-Date) -lt $deadline)
    Assert-Preview ($commands -and $analyze.Current.Name -eq '分析…') '原生命令栏提供简洁的分析入口'
    $monitor = Find-Id 'MonitorStatus'
    $settings = Find-Id 'OpenSettings'
    $selectMode = Find-Id 'SelectionMode'
    Assert-Preview ($analyze.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button -and $selectMode.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button) 'Fluent 按钮组提供单一分析按钮与切换按钮'
    Assert-Preview ($analyze.Current.BoundingRectangle.Width -eq 32 -and $selectMode.Current.BoundingRectangle.Width -eq 32 -and $analyze.Current.BoundingRectangle.Height -eq 32 -and $selectMode.Current.BoundingRectangle.Height -eq 32 -and [Math]::Abs($analyze.Current.BoundingRectangle.Top - $selectMode.Current.BoundingRectangle.Top) -le 1 -and [Math]::Abs($selectMode.Current.BoundingRectangle.Left - $analyze.Current.BoundingRectangle.Right - 8) -le 1) '分析与选择等宽等高对齐，按钮间距为 8'
    Assert-IconButton $analyze '分析…'
    Assert-IconButton $selectMode '选择'
    Verify-Tooltip $analyze '分析日志包…' 'icon-analyze-tooltip'
    Verify-Tooltip $selectMode '选择多个任务' 'icon-selection-tooltip'
    Assert-Preview ([Math]::Abs($monitor.Current.BoundingRectangle.Top - $analyze.Current.BoundingRectangle.Top) -le 8 -and $monitor.Current.BoundingRectangle.Right -lt $analyze.Current.BoundingRectangle.Left -and $analyze.Current.BoundingRectangle.Right -le $selectMode.Current.BoundingRectangle.Left) '监控、分析和选择共用一行且不重叠'
    $selectMode.SetFocus()
    Send-PreviewKey 0x20
    Assert-Preview ([bool](Find-Id 'SelectAllTasks') -and $selectMode.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) '原生选择按钮支持空格开启多选'
    Send-PreviewKey 0x20
    Assert-Preview (!(Find-Id 'SelectAllTasks') -and $selectMode.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off) '原生选择按钮支持空格返回普通浏览'
    $analyze.SetFocus()
    Send-PreviewKey 0x09
    Assert-Preview ([System.Windows.Automation.AutomationElement]::FocusedElement.Current.AutomationId -eq 'SelectionMode') 'Tab 可从分析图标进入选择图标'
    Assert-Preview (!$settings.Current.IsOffscreen -and $settings.Current.BoundingRectangle.Bottom -le $analyze.Current.BoundingRectangle.Top -and $settings.Current.BoundingRectangle.Right -lt $rect.Right) '设置齿轮位于标题栏交互区'
    $minimize = Find-Id 'Minimize'
    Assert-Preview ($minimize -and [Math]::Abs($settings.Current.BoundingRectangle.Right - $minimize.Current.BoundingRectangle.Left) -le 1 -and [Math]::Abs($settings.Current.BoundingRectangle.Top + $settings.Current.BoundingRectangle.Height/2 - $minimize.Current.BoundingRectangle.Top - $minimize.Current.BoundingRectangle.Height/2) -le 1) '设置紧邻最小化且与系统按钮垂直对齐'
    # 实际鼠标拖动标题栏空白区；恢复窗口位置，避免后续截图与布局检查受影响。
    $textCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::Text)
    $caption = (Find-Id 'MainTitleBar').FindFirst([System.Windows.Automation.TreeScope]::Descendants,$textCondition).Current.BoundingRectangle
    [void][PreviewWindowNative]::SetWindowPos($script:MainHandle,[IntPtr](-1),0,0,0,0,0x13)
    [void][PreviewWindowNative]::MovePointer([int]($caption.Right + 32),[int]($caption.Top + $caption.Height/2))
    Start-Sleep -Milliseconds 100
    [PreviewWindowNative]::mouse_event(0x02,0,0,0,[UIntPtr]::Zero)
    Start-Sleep -Milliseconds 100
    [void][PreviewWindowNative]::MovePointer([int]($caption.Right + 64),[int]($caption.Top + $caption.Height/2 + 24))
    Start-Sleep -Milliseconds 100
    [PreviewWindowNative]::mouse_event(0x04,0,0,0,[UIntPtr]::Zero)
    Start-Sleep -Milliseconds 250
    $dragged = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$dragged)
    if ($dragged.Left -le $rect.Left -or $dragged.Top -le $rect.Top -or $dragged.Right-$dragged.Left -ne $rect.Right-$rect.Left -or $dragged.Bottom-$dragged.Top -ne $rect.Bottom-$rect.Top) {
        Write-Output "标题栏拖动检查：原位置 $($rect.Left),$($rect.Top),$($rect.Right),$($rect.Bottom)；新位置 $($dragged.Left),$($dragged.Top),$($dragged.Right),$($dragged.Bottom)"
    }
    Assert-Preview ($dragged.Left -gt $rect.Left -and $dragged.Top -gt $rect.Top -and $dragged.Right-$dragged.Left -eq $rect.Right-$rect.Left -and $dragged.Bottom-$dragged.Top -eq $rect.Bottom-$rect.Top) '标题栏空白区域支持原生拖动且保持窗口尺寸'
    [void][PreviewWindowNative]::SetWindowPos($script:MainHandle,[IntPtr]::Zero,$rect.Left,$rect.Top,0,0,0x15)
    [void][PreviewWindowNative]::SetWindowPos($script:MainHandle,[IntPtr](-2),0,0,0,0,0x13)
    Start-Sleep -Milliseconds 250
    Assert-Preview (!(Find-Id 'MoreButton')) '宽度足够时不显示多余的更多按钮'
    Assert-Preview ($analyze.Current.BoundingRectangle.Top -ge (Find-Id 'MainTitleBar').Current.BoundingRectangle.Bottom) '分析操作移至标题栏下方'
    Assert-Preview (!(Find-Id 'AnalyzeDirectory')) '单一分析入口不再拆分文件与文件夹选项'
    Save-Preview 'analysis-button'
    Set-MonitorMenu $true
    Assert-Preview ([bool](Find-Id 'ToggleMonitor') -and [bool](Find-Id 'ScanMonitor') -and [bool](Find-Id 'MonitorSettings')) '监控菜单提供暂停、扫描和文件夹管理'
    Assert-Preview ((Find-Id 'ToggleMonitor').Current.BoundingRectangle.Top -ge (Find-Id 'MonitorStatus').Current.BoundingRectangle.Bottom -and (Find-Id 'MonitorSettings').Current.BoundingRectangle.Bottom -lt (Find-Id 'TaskList').Current.BoundingRectangle.Bottom) '监控菜单向下展开且完整显示在窗口内'
    Save-Preview 'monitor-menu'
    Set-CompletionMenu
    Assert-Completion 'CompletionReport'
    Save-Preview 'completion-options'
    Set-MonitorMenu $false
    Verify-CompletionSync
    Set-MonitorMenu $true
    Invoke-Element (Find-Id 'ScanMonitor')
    Assert-Preview ([bool](Find-Name '预览不会扫描或分析文件')) '立即扫描演示不读取实际文件'
    Invoke-Element (Find-Id 'DismissFeedback')
    Assert-Preview (!(Find-Id 'PreviewFeedback') -or (Find-Id 'PreviewFeedback').Current.IsOffscreen) '普通反馈可手动关闭且不留空行'

    Set-MonitorMenu $true
    Invoke-Element (Find-Id 'MonitorSettings')
    Switch-Root (Find-Window '设置')
    Assert-Preview ([bool](Find-Id 'AddWatchFolder')) '监控菜单直接打开独立的文件夹设置'
    Close-Settings
    $taskList = Find-Id 'TaskList'
    $listId = $taskList.GetRuntimeId() -join ','
    $height = $taskList.Current.BoundingRectangle.Height
    (Find-Task 'NAS_001.tgz').GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Start-Sleep -Milliseconds 200
    Assert-Preview ((Find-Id 'TaskList').Current.BoundingRectangle.Height -eq $height) '选中任务不展开详情或改变列表高度'
    Show-TaskMenu (Find-Task 'NAS_001.tgz')
    Assert-Preview ([bool](Find-Name '打开解压目录') -and [bool](Find-Name '重新分析') -and [bool](Find-Name '从列表移除') -and [bool](Find-Name '删除文件') -and [bool](Find-Name '同设备日志') -and [bool](Find-Name '复制')) '成功任务可通过原生键盘菜单访问结果、设备、复制与文件操作'
    Save-Preview 'task-menu'
    Send-PreviewKey 0x1B
    $completed = Find-Task 'NAS_001.tgz'
    $buttonCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::Button)
    $buttons = $completed.FindAll([System.Windows.Automation.TreeScope]::Descendants,$buttonCondition)
    Assert-Preview ($buttons.Count -eq 2 -and @($buttons | Where-Object { $_.Current.Name -eq '打开报告 NAS_001.tgz' }).Count -eq 1 -and (Find-TaskPart $completed 'ArchiveTask').Current.IsEnabled) '成功任务并列显示打开报告和归档操作'
    Assert-IconButton (Find-TaskPart $completed 'TaskAction') '打开报告 NAS_001.tgz'
    Assert-IconButton (Find-TaskPart $completed 'ArchiveTask') '归档… NAS_001.tgz'
    $archiveBounds = (Find-TaskPart $completed 'ArchiveTask').Current.BoundingRectangle
    $reportBounds = (Find-TaskPart $completed 'TaskAction').Current.BoundingRectangle
    Assert-Preview ([Math]::Abs($reportBounds.Left-$archiveBounds.Right-8) -le 1) '归档位于打开报告之前，图标间距为 8'
    Verify-Tooltip (Find-TaskPart $completed 'TaskAction') '打开报告' 'icon-report-tooltip'
    Verify-Tooltip (Find-TaskPart $completed 'ArchiveTask') "归档原包…`n仅归档原包，解压目录和报告保留原位置" 'icon-archive-tooltip'
    $busyArchive = Find-TaskPart (Find-Task 'NAS_002.tgz') 'ArchiveTask'
    Assert-Preview (!$busyArchive.Current.IsEnabled -and $busyArchive.Current.HelpText.Contains('任务结束后才能归档原包。')) '活动任务的归档图标禁用并保留原因'
    Verify-Tooltip $busyArchive "归档原包…`n任务结束后才能归档原包。" 'icon-disabled-archive-tooltip'
    Assert-Preview ((Find-Id 'RunLogPanel').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Current.ExpandCollapseState -eq [System.Windows.Automation.ExpandCollapseState]::Collapsed) '统一日志默认收起'
    $logOrigin = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$logOrigin)
    Set-LogExpanded $true
    Assert-Preview ([bool](Find-Name '统一运行日志')) '运行日志在底部向下展开'
    Assert-Preview ((Find-Name '统一运行日志').Current.BoundingRectangle.Top -gt (Find-Id 'TaskList').Current.BoundingRectangle.Bottom) '统一日志位于列表下方'
    Assert-Preview ((Find-Id 'TaskList').Current.BoundingRectangle.Height -eq $height) '展开日志时保持任务列表高度'
    Save-Preview 'main-log'
    $logPattern = (Find-Name '统一运行日志').GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
    $logPattern.DocumentRange.Select()
    Assert-Preview ($logPattern.GetSelection().Count -eq 1 -and $logPattern.GetSelection()[0].GetText(-1).Contains('NAS_003.tgz')) '阅读式日志支持系统文本选择'
    # 完成选择验收后清除选择，让后续自动跟随检查处于普通阅读状态。
    $caret = $logPattern.DocumentRange.Clone()
    $caret.MoveEndpointByRange([System.Windows.Automation.Text.TextPatternRangeEndpoint]::End,$caret,[System.Windows.Automation.Text.TextPatternRangeEndpoint]::Start)
    $caret.Select()
    Assert-Preview (!(Find-Id 'CopyLogButton')) '日志面板不提供复制按钮'
    (Find-Id 'RunLogPanel').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse()
    $logStayedInPlace = $true
    $collapseSamples = @()
    $stableSamples = 0
    $previousBottom = $null
    foreach ($sample in 1..6) {
        Start-Sleep -Milliseconds 50
        $logRect = New-Object PreviewWindowNative+Rect
        [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$logRect)
        $listHeight = (Find-Id 'TaskList').Current.BoundingRectangle.Height
        $afterRect = New-Object PreviewWindowNative+Rect
        [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$afterRect)
        $stable = $logRect.Bottom -eq $afterRect.Bottom -and $logRect.Right -eq $afterRect.Right
        $layoutSettled = $stable -and $logRect.Bottom -eq $previousBottom
        $collapseSamples += [ordered]@{sample=$sample;top=$logRect.Top;left=$logRect.Left;window_height=$logRect.Bottom-$logRect.Top;list_height=$listHeight;expected_list_height=$height;stable_window=$stable;stable_layout=$layoutSettled}
        $logStayedInPlace = $logStayedInPlace -and $logRect.Top -eq $logOrigin.Top -and $logRect.Left -eq $logOrigin.Left -and $afterRect.Top -eq $logOrigin.Top -and $afterRect.Left -eq $logOrigin.Left
        # 原生缩窗早于 XAML 下一次布局；尺寸刚变化后的首组 UIA 采样也可能仍是上一帧。
        # 连续两组窗口尺寸相同后再断言列表高度，仍要求至少三组稳定布局及最终窗口高度通过。
        if ($layoutSettled) { $stableSamples++; $logStayedInPlace = $logStayedInPlace -and [Math]::Abs($listHeight - $height) -le 1 }
        $previousBottom = $afterRect.Bottom
    }
    if (!$logStayedInPlace) { $collapseSamples | ConvertTo-Json -Depth 3 | Set-Content (Join-Path $OutputDirectory 'collapse-failure.json') -Encoding UTF8 }
    Assert-Preview ($logStayedInPlace -and $stableSamples -ge 3) '收起日志动画期间窗口顶边与任务列表保持原位，不提前压缩列表'
    [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$rect)
    Assert-Preview (($rect.Bottom-$rect.Top) -eq 360) '收起日志后恢复窗口高度'
    foreach ($cycle in 1..3) {
        Set-LogExpanded $true
        Set-LogExpanded $false
        [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$rect)
        Assert-Preview ($rect.Top -eq $logOrigin.Top -and $rect.Left -eq $logOrigin.Left -and $rect.Bottom -eq $logOrigin.Bottom -and $rect.Right -eq $logOrigin.Right) "连续展开收起日志不产生窗口位置或尺寸漂移：$cycle"
    }
    $selectionId = (Find-Task 'NAS_001.tgz').GetRuntimeId() -join ','
    $settingsHandle = Open-Settings
    $settingsBounds = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($settingsHandle,[ref]$settingsBounds)
    Assert-Preview ($settingsBounds.Right-$settingsBounds.Left -eq 580 -and $settingsBounds.Bottom-$settingsBounds.Top -eq 350) '设置窗口紧凑为 580×350（100% DPI）'
    Assert-Preview ([bool](Find-Name '开机启动')) '常规设置已显示'
    Assert-SettingsFit '常规'
    Verify-SettingsChoices 'settings-choice'
    Save-Preview 'settings-general'
    Toggle-Element (Find-Id 'AutostartSwitch')
    Select-Section '目录管理'
    Assert-Preview ([bool](Find-Id 'AddWatchFolder')) '文件夹管理位于目录管理设置'
    Assert-SettingsFit '目录管理'
    Save-Preview 'settings-monitor'
    Assert-Preview (!(Find-Id 'MonitorEmptyState') -or (Find-Id 'MonitorEmptyState').Current.IsOffscreen) '已有监控文件夹时隐藏未添加状态'
    $left = (Find-Name '自动分析').Current.BoundingRectangle.Left
    Assert-Preview ([Math]::Abs((Find-Id 'MonitorFolderLabel').Current.BoundingRectangle.Left-$left) -le 1 -and [Math]::Abs((Find-Id 'ArchiveFolderLabel').Current.BoundingRectangle.Left-$left) -le 1) '目录分组标题与设置文字共用左对齐线'
    Assert-Preview ([Math]::Abs((Find-Id 'AddWatchFolder').Current.BoundingRectangle.Right-(Find-Id 'RemoveWatchFolder').Current.BoundingRectangle.Right) -le 1 -and [Math]::Abs((Find-Id 'ChooseArchiveDirectory').Current.BoundingRectangle.Right-(Find-Id 'ClearArchiveDirectory').Current.BoundingRectangle.Right) -le 1) '目录添加与行内操作共用右对齐线'

    Verify-FolderHelp 'Monitor' '仅识别文件名含 diag_ 的日志包；移除文件夹不会删除文件。' 'monitor-folder-help'
    Verify-FolderHelp 'Archive' '添加文件夹，手动归档原包，保留解压目录和报告。归档与监控文件夹需相互独立；移除设置不会删除文件。' 'archive-folder-help'
    foreach ($button in @(
        @{Id='AddWatchFolder'; Name='添加监控文件夹'}, @{Id='ScanWatchFolder'; Name='扫描监控文件夹'},
        @{Id='CleanupWatchFolder'; Name='清理监控文件夹'}, @{Id='RemoveWatchFolder'; Name='移除监控文件夹'},
        @{Id='ChooseArchiveDirectory'; Name='更换归档文件夹'}, @{Id='OpenArchiveDirectory'; Name='打开归档文件夹'},
        @{Id='ClearArchiveDirectory'; Name='移除归档文件夹'}
    )) {
        $scroll = (Find-Id 'SettingsScroll').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
        foreach ($percent in @(0,25,50,75,100)) {
            if (!$scroll.Current.VerticallyScrollable) { break }
            $scroll.SetScrollPercent(-1,$percent)
            Start-Sleep -Milliseconds 100
            $element = Find-Id $button.Id
            $bounds = $element.Current.BoundingRectangle
            $viewport = (Find-Id 'SettingsScroll').Current.BoundingRectangle
            # UIA 会返回裁剪后的边界；仅 1 像素可见时 IsOffscreen 也为 false，需核对完整尺寸。
            if (!$element.Current.IsOffscreen -and [Math]::Abs($bounds.Width-32) -le 1 -and [Math]::Abs($bounds.Height-32) -le 1 -and $bounds.Top -ge $viewport.Top -and $bounds.Bottom -le $viewport.Bottom) { break }
        }
        Assert-IconButton (Find-Id $button.Id) $button.Name
    }
    if ($scroll.Current.VerticallyScrollable) { $scroll.SetScrollPercent(-1,0); Start-Sleep -Milliseconds 200 }
    Verify-Tooltip (Find-Id 'ScanWatchFolder') '扫描此文件夹中的已有日志包…' 'folder-scan-tooltip'
    Verify-Tooltip (Find-Id 'RemoveWatchFolder') '移除监控文件夹（保留文件）' 'folder-remove-tooltip'
    Toggle-Element (Find-Id 'MonitorEnabled')
    Assert-Preview ((Find-Id 'AddWatchFolder').Current.IsEnabled -and (Find-Id 'ScanWatchFolder').Current.IsEnabled -and (Find-Id 'CleanupWatchFolder').Current.IsEnabled) '暂停监控仍可管理目录、扫描和清理'
    Switch-Root $script:MainHandle
    Assert-Preview ((Find-Id 'MonitorStatus').Current.Name -eq '自动监控：已暂停 · 2 个文件夹') '独立设置与主窗口监控状态同步'
    Set-CompletionMenu
    Assert-Preview ((Find-Id 'CompletionOptions').Current.IsEnabled -and (Find-Id 'CompletionReport').Current.IsEnabled) '暂停监控仍可设置手动分析的完成后行为'
    Set-MonitorMenu $false
    Toggle-Monitor
    Switch-Root $settingsHandle
    Assert-Preview ((Find-Id 'MonitorEnabled').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On -and (Find-Id 'AddWatchFolder').Current.IsEnabled) '主窗口菜单同步启用设置和文件夹参数'
    Switch-Root $script:MainHandle
    Toggle-Monitor
    Invoke-Element (Find-Id 'OpenSettings')
    Assert-Preview ((Find-Window '设置') -eq $settingsHandle) '重复打开设置复用已有窗口'
    Switch-Root $settingsHandle
    Select-Section '目录管理'
    Toggle-Element (Find-Id 'MonitorEnabled')
    Select-Section '快捷键'
    Assert-Preview (!(Find-Id 'ShortcutKey').Current.IsEnabled) '关闭快捷键时参数置灰'
    Assert-SettingsFit '快捷键'
    Save-Preview 'settings-shortcut'
    Select-Section '目录管理'
    Assert-Preview (!(Find-Id 'RetentionDays').Current.IsEnabled) '关闭自动清理时保留天数置灰'
    Assert-SettingsFit '目录管理'
    Save-Preview 'settings-cleanup'
    Invoke-Element (Find-Id 'CleanupWatchFolder')
    Assert-Preview ([System.Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq '取消') '目录结果和对应源包清理默认焦点为取消'
    Assert-Preview (!(Find-Name '同时删除源日志包')) 'WinUI 不再展示旧源包清理设置'
    Assert-Preview ((Find-Id 'CleanupPackages').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On -and (Find-Id 'CleanupResults').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) '两个非空类别默认勾选'
    Assert-Preview (!(Find-Id 'CleanupDetailList')) '清理明细默认收起且不创建列表'
    Toggle-Element (Find-Id 'CleanupPackages')
    Toggle-Element (Find-Id 'CleanupResults')
    Assert-Preview (!(Find-Name '清理 0 项').Current.IsEnabled) '取消两个类别后不能提交'
    Toggle-Element (Find-Id 'CleanupResults')
    Assert-Preview ((Find-Name '清理 1 项').Current.IsEnabled) '只选结果可独立提交'
    Verify-CleanupLayout '默认窗口、长路径和471条明细' $true
    $cleanupWindow = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($script:PreviewHandle,[ref]$cleanupWindow)
    $cleanupScale = [PreviewWindowNative]::GetDpiForWindow($script:PreviewHandle)/96.0
    foreach ($size in @(@{Width=480;Height=350;Name='最小窗口'},@{Width=840;Height=720;Name='较大窗口'})) {
        [void][PreviewWindowNative]::SetWindowPos($script:PreviewHandle,[IntPtr]::Zero,0,0,[int]($size.Width*$cleanupScale),[int]($size.Height*$cleanupScale),0x16)
        Start-Sleep -Milliseconds 350
        Verify-CleanupLayout $size.Name $true
        Assert-Preview ((Find-Name '清理 1 项').Current.IsEnabled) '调整窗口不改变清理类别和确认数量'
    }
    [void][PreviewWindowNative]::SetWindowPos($script:PreviewHandle,[IntPtr]::Zero,$cleanupWindow.Left,$cleanupWindow.Top,($cleanupWindow.Right-$cleanupWindow.Left),($cleanupWindow.Bottom-$cleanupWindow.Top),0x14)
    Start-Sleep -Milliseconds 350
    Save-Preview 'cleanup-confirm'
    Invoke-Element (Find-Name '取消')
    Select-Section '关于与更新'
    Assert-Preview ([bool](Find-Id 'CheckUpdate') -and [bool](Find-Id 'EditUpdateSource') -and (!(Find-Id 'UpdateSource') -or (Find-Id 'UpdateSource').Current.IsOffscreen)) '关于与更新提供地址编辑入口，默认收起输入框'
    Invoke-Element (Find-Id 'EditUpdateSource')
    Assert-SettingsFit '关于与更新'
    (Find-Id 'UpdateSource').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('http://127.0.0.1:1/nasdiag/')
    Invoke-Element (Find-Id 'SaveUpdateSource')
    Assert-Preview ((Find-Id 'UpdateStatus').Current.Name -eq '界面预览不会连接更新服务') '地址保存预览不联网'
    Assert-Preview (!(Find-Id 'UpdateSource') -or (Find-Id 'UpdateSource').Current.IsOffscreen) '预览保存成功后输入框收起'
    Invoke-Element (Find-Id 'CheckUpdate')
    Assert-Preview ((Find-Id 'UpdateStatus').Current.Name -eq '界面预览不会连接更新服务') '更新预览不联网'
    Assert-SettingsFit '关于与更新'
    Save-Preview 'settings-update'
    Close-Settings
    Assert-Preview (((Find-Id 'TaskList').GetRuntimeId() -join ',') -eq $listId) '打开关闭设置不重建任务列表'
    $selection = (Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
    Assert-Preview ($selection.Count -eq 1 -and ($selection[0].GetRuntimeId() -join ',') -eq $selectionId) '设置往返保留选中任务'
    $null = Open-Settings
    Assert-Preview ((Find-Id 'AutostartSwitch').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) '重开设置保留本次编辑'
    Close-Settings
    $failed = Find-Task 'NAS_003.tgz'
    $buttonCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::Button)
    $buttons = $failed.FindAll([System.Windows.Automation.TreeScope]::Descendants,$buttonCondition)
    $splitCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::SplitButton)
    $deleteButtons = $failed.FindAll([System.Windows.Automation.TreeScope]::Descendants,$splitCondition)
    Assert-Preview ($buttons.Count -eq 1 -and [bool](Find-Name '删除 NAS_003.tgz') -and !(Find-TaskPart $failed 'ArchiveTask') -and $deleteButtons.Count -eq 0) '损坏日志包只提供普通删除按钮，没有归档或删除下拉'
    $reportButton = Find-TaskPart (Find-Task 'NAS_001.tgz') 'TaskAction'
    Assert-Preview ($buttons[0].Current.BoundingRectangle.Height -eq 32 -and $reportButton.Current.BoundingRectangle.Height -eq 32 -and $buttons[0].Current.BoundingRectangle.Width -eq 32 -and $reportButton.Current.BoundingRectangle.Width -eq 32 -and [Math]::Abs($buttons[0].Current.BoundingRectangle.Right - $reportButton.Current.BoundingRectangle.Right) -le 1) '删除与打开报告使用统一的尺寸与右侧对齐'
    Assert-IconButton (Find-TaskPart $failed 'DeleteTask') '删除 NAS_003.tgz'
    Assert-Preview ((Find-TaskPart $failed 'DeleteTask').Current.HelpText -eq '删除源日志包、解压文件夹及报告') '删除图标说明实际删除范围'
    Verify-Tooltip (Find-TaskPart $failed 'DeleteTask') '删除源日志包、解压文件夹及报告' 'icon-delete-tooltip'
    Assert-Preview (!(Find-Name '删除 NAS_002.tgz')) '正在处理的任务不显示删除操作'
    Show-TaskMenu $failed
    Assert-Preview ([bool](Find-Name '复制失败原因') -and [bool](Find-Name '删除…') -and !(Find-Name '归档原包…') -and !(Find-Name '从列表移除') -and !(Find-Name '重试分析') -and !(Find-Name '删除文件')) '失败任务可复制原因，文件操作只提供普通删除'
    Send-PreviewKey 0x1B
    (Find-Name '删除 NAS_003.tgz').SetFocus()
    Send-PreviewKey 0x0D
    Assert-Preview ((Find-Id 'DeleteScope').Current.Name -eq '删除源日志包、解压文件夹及报告。') '删除主按钮默认同时删除源日志包和解压文件夹'
    Assert-Preview ((Find-Id 'DeleteName').Current.Name -eq 'NAS_003.tgz' -and [bool](Find-Name '删除文件？')) '单项删除直接显示真实文件名与简洁标题'
    Assert-Preview ([System.Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq '删除') '单项删除默认焦点为删除'
    Save-Preview 'delete-failed'
    Assert-Preview (!(Find-Name '查看路径') -and !(Find-Id 'DeletePaths').Current.IsOffscreen) '删除路径默认直接可见，无折叠入口'
    Assert-Preview ((Find-Id 'DeletePaths').Current.Name.Contains('NAS_003.tgz') -and (Find-Id 'DeletePaths').Current.Name.EndsWith('NAS_003')) '两个范围同时显示源包和目录'
    Save-Preview 'delete-files'
    Send-PreviewKey 0x1B
    Assert-Preview ((Task-Count) -eq 5 -and !(Find-Id 'DeleteScope')) 'Escape 取消删除并保留列表'
    foreach ($range in @(
        @{Id='DeleteBoth'; Text='删除源日志包、解压文件夹及报告。'; Paths="D:\诊断包\NAS_001.tgz`nD:\诊断包\NAS_001"; Shot='delete-both'},
        @{Id='DeleteOutput'; Text='删除解压文件夹及报告，保留源包。'; Paths='D:\诊断包\NAS_001'; Shot='delete-output'},
        @{Id='DeleteSource'; Text='仅删除源日志包。'; Paths='D:\诊断包\NAS_001.tgz'; Shot='delete-source'}
    )) {
        Show-TaskMenu (Find-Task 'NAS_001.tgz')
        (Find-Name '删除文件').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
        Start-Sleep -Milliseconds 250
        Assert-Preview ([bool](Find-Id 'DeleteSource') -and [bool](Find-Id 'DeleteOutput') -and [bool](Find-Id 'DeleteBoth')) '成功任务的删除子菜单提供三种文件范围'
        Assert-Preview ((Find-Id 'DeleteOutput').Current.BoundingRectangle.Right -le (Find-Id 'Close').Current.BoundingRectangle.Right -and !(Find-Id 'DeleteOutput').Current.IsOffscreen) '删除范围菜单完整显示在窗口内'
        if ($range.Id -eq 'DeleteBoth') { Save-Preview 'delete-options' }
        Invoke-Element (Find-Id $range.Id)
        Assert-Preview ((Find-Id 'DeleteScope').Current.Name -eq $range.Text -and [System.Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq '删除') "下拉范围进入原生确认并默认聚焦删除：$($range.Id)"
        Assert-Preview (!(Find-Id 'DeletePaths').Current.IsOffscreen) "删除范围路径直接展示：$($range.Id)"
        Assert-Preview ((Find-Id 'DeletePaths').Current.Name -eq $range.Paths) "确认路径与所选范围一致：$($range.Id)"
        Save-Preview $range.Shot
        Invoke-Element (Find-Name '取消')
    }
    Invoke-Element (Find-Name '删除 NAS_003.tgz')
    Assert-Preview ((Find-Id 'DeleteScope').Current.Name -eq '删除源日志包、解压文件夹及报告。') '其他任务选择删除范围不改变损坏日志包删除两者的默认行为'
    Invoke-Element (Find-Name '取消')
    Toggle-Element (Find-Id 'SelectionMode')
    Assert-Preview ([bool](Find-Id 'SelectAllTasks') -and [bool](Find-Id 'CleanupSelection') -and (Find-Id 'SelectionMode').Current.Name -eq '选择' -and (Find-Id 'SelectionMode').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) '原生选择切换按钮显示全选和批量操作'
    Assert-Preview ((Find-Id 'TaskList').Current.BoundingRectangle.Height -lt $height) '批量栏只在多选时占用空间'
    Toggle-Element (Find-Id 'SelectAllTasks')
    $selected = (Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
    Assert-Preview ($selected.Count -eq 5) '全选覆盖本次任务'
    Assert-IconButton (Find-Id 'ArchiveSelection') '归档所选原包'
    Assert-IconButton (Find-Id 'RemoveSelection') '移除任务'
    Assert-IconButton (Find-Id 'CleanupSelection') '删除文件…' 1 56
    $archiveBounds = (Find-Id 'ArchiveSelection').Current.BoundingRectangle
    $removeBounds = (Find-Id 'RemoveSelection').Current.BoundingRectangle
    $deleteBounds = (Find-Id 'CleanupSelection').Current.BoundingRectangle
    Assert-Preview ([Math]::Abs($removeBounds.Left-$archiveBounds.Right-8) -le 1 -and [Math]::Abs($deleteBounds.Left-$removeBounds.Right-8) -le 1) '批量操作按归档、移除、删除排序，图标间距为 8'
    Verify-Tooltip (Find-Id 'ArchiveSelection') '归档所选原包…' 'batch-archive-tooltip'
    Verify-Tooltip (Find-Id 'RemoveSelection') '移除所选任务（保留文件）' 'batch-remove-tooltip'
    Verify-Tooltip (Find-Id 'CleanupSelection') '删除源日志包、解压文件夹及报告' 'batch-delete-tooltip'
    (Find-Id 'ArchiveSelection').SetFocus()
    Send-PreviewKey 0x20
    Assert-Preview ([bool](Find-Name '归档原包（预览）') -and [System.Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq '取消') '批量归档图标支持空格，确认默认聚焦取消'
    Send-PreviewKey 0x1B
    Save-Preview 'tasks-selected'
    Invoke-Element (Find-Id 'CleanupSelection')
    Assert-Preview ([bool](Find-Name '删除 3 项任务的文件？') -and [bool](Find-Name '已跳过 2 项。')) '批量删除显示准确数量，并排除活动任务'
    Assert-Preview ((Find-Id 'DeleteScope').Current.Name -eq '删除源日志包、解压文件夹及报告。') '批量删除主按钮也默认删除两者'
    Assert-Preview ([System.Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq '删除' -and !(Find-Id 'DeletePaths').Current.IsOffscreen -and !(Find-Name '查看路径')) '批量删除默认聚焦删除并直接显示路径清单'
    Invoke-Element (Find-Name '取消')
    (Find-Id 'CleanupSelection').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Start-Sleep -Milliseconds 200
    Invoke-Element (Find-Id 'DeleteOutput')
    Assert-Preview ((Find-Id 'DeleteScope').Current.Name -eq '删除解压文件夹及报告，保留源包。') '批量删除下拉可单独选择解压文件夹'
    Invoke-Element (Find-Name '取消')
    Invoke-Element (Find-Id 'CleanupSelection')
    Save-Preview 'cleanup-selection'
    Send-PreviewKey 0x0D
    Assert-Preview ((Task-Count) -eq 2) '默认删除焦点支持 Enter 确认，仅移除可删除的示例任务'
    Assert-Preview (!(Find-Id 'CleanupSelection').Current.IsEnabled -and !(Find-Id 'RemoveSelection').Current.IsEnabled) '剩余活动任务无法清理或移除'
    Toggle-Element (Find-Id 'SelectionMode')
    # 删除结果会显示单行反馈；关闭后再与空闲列表高度比较。
    Assert-Preview ([bool](Find-Id 'DismissFeedback')) '删除结果保留可关闭的操作反馈'
    Invoke-Element (Find-Id 'DismissFeedback')
    Assert-Preview (!(Find-Id 'SelectAllTasks') -and !(Find-Id 'CleanupSelection') -and (Find-Id 'TaskList').Current.BoundingRectangle.Height -eq $height) '退出选择后收起整条批量栏并恢复列表空间'
    Set-LogExpanded $true
    $log = (Find-Name '统一运行日志').GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
    Assert-Preview ($log.Contains('NAS_003.tgz') -and $log.Contains('源日志包和解压文件夹')) '移除任务后统一日志保留记录和范围'
    $logScroll = Get-LogScroll
    Assert-Preview ($logScroll.Current.VerticallyScrollable) '新增日志可在阅读面板内滚动'
    Assert-Preview ((Find-Id 'LogAutoScroll').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) '日志默认开启自动滚动，无复制按钮'
    Toggle-Element (Find-Id 'LogAutoScroll')
    $logScroll.SetScrollPercent(-1,0)
    Set-MonitorMenu $true
    Invoke-Element (Find-Id 'ScanMonitor')
    Assert-Preview ($logScroll.Current.VerticalScrollPercent -lt 1) '关闭自动滚动后示例日志不抢阅读位置'
    Set-LogExpanded $false
    Set-LogExpanded $true
    Assert-Preview ((Find-Id 'LogAutoScroll').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off -and $logScroll.Current.VerticalScrollPercent -lt 1) '日志折叠保留阅读位置和开关选择'
    Toggle-Element (Find-Id 'LogAutoScroll')
    Start-Sleep -Milliseconds 250
    Assert-Preview ($logScroll.Current.VerticalScrollPercent -gt 99) '重新开启自动滚动定位末尾'
    Save-Preview 'running-log-auto-scroll'
    $logScroll.Scroll([System.Windows.Automation.ScrollAmount]::NoAmount,[System.Windows.Automation.ScrollAmount]::LargeIncrement)
    Start-Preview '--preview-theme light'
    Toggle-Element (Find-Id 'SelectionMode')
    Toggle-Element (Find-Id 'SelectAllTasks')
    Invoke-Element (Find-Id 'RemoveSelection')
    Assert-Preview ((Task-Count) -eq 3 -and [bool](Find-Task 'NAS_003.tgz')) '移除记录保留活动任务和仅支持删除的失败任务'
    Set-LogExpanded $true
    $log = (Find-Name '统一运行日志').GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
    Assert-Preview ($log.Contains('源日志包、解压文件夹和报告保留') -and !$log.Contains('范围：')) '移除任务与文件删除使用不同操作和日志'
    Save-Preview 'tasks-removed'
    (Find-Id 'SelectionMode').SetFocus()
    Send-PreviewKey 0x1B
    Assert-Preview (!(Find-Id 'SelectAllTasks') -and (Find-Id 'SelectionMode').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off) '选择按钮获得焦点时 Escape 也可退出多选'
    Start-Preview '--preview-theme light'
    Verify-FailureTooltip '日志包不完整或已损坏，请重新下载。' 'failure-tooltip-light'
    Verify-Tooltip (Find-TaskPart (Find-Task 'NAS_002.tgz') 'TaskStatus') '正在解压' 'running-tooltip-after-failure'
    foreach ($scenario in @(
        @{ State='error'; Shot='task-error'; Text='分析失败' },
        @{ State='missing'; Shot='report-missing'; Text='报告不存在，可重新分析。'; Status='报告不存在' },
        @{ State='updated'; Shot='report-updated'; Text='报告已更新，当前文件不再属于本次任务。'; Status='报告已更新' },
        @{ State='cleaned'; Shot='report-cleaned'; Text='报告已随解压文件夹清理，可重新分析。'; Status='报告已清理' },
        @{ State='uncertain'; Shot='report-uncertain'; Text='报告归属无法确认，请重新分析。'; Status='报告需确认' },
        @{ State='empty'; Shot='first-use'; Text='选择或拖入日志包' },
        @{ State='interrupted'; Shot='core-interrupted'; Text='分析服务已停止' }
    )) {
        Start-Preview "--preview-theme light --preview-state $($scenario.State)"
        Assert-Preview ([bool](Find-Name $scenario.Text)) "状态可访问：$($scenario.State)"
        if ($scenario.Status) { Assert-TaskIcon (Find-Task 'NAS_001.tgz') $scenario.Status }
        Save-Preview $scenario.Shot
        if ($scenario.State -eq 'missing') {
            Assert-IconButton (Find-TaskPart (Find-Task 'NAS_001.tgz') 'TaskAction') '重新分析 NAS_001.tgz'
            Verify-Tooltip (Find-TaskPart (Find-Task 'NAS_001.tgz') 'TaskAction') '重新分析' 'icon-reanalyze-tooltip'
            Invoke-Element (Find-TaskPart (Find-Task 'NAS_001.tgz') 'TaskAction')
            Assert-TaskIcon (Find-Task 'NAS_001.tgz') '等待分析'
            Assert-Preview ((Find-TaskPart (Find-Task 'NAS_001.tgz') 'TaskStatus').Current.Name -eq '等待分析') '重新分析后文件图标与真实状态文字同步刷新'
        }
        if ($scenario.State -eq 'empty') {
            Set-MonitorMenu $true
            Assert-Preview ((Find-Id 'MonitorStatus').Current.Name -eq '自动监控：未配置监控' -and !(Find-Id 'ToggleMonitor').Current.IsEnabled -and !(Find-Id 'ScanMonitor').Current.IsEnabled -and (Find-Id 'MonitorSettings').Current.IsEnabled) '未配置监控时禁用操作并保留设置入口'
            Set-MonitorMenu $false
            Set-CompletionMenu
            Assert-Preview ((Find-Id 'CompletionOptions').Current.IsEnabled -and (Find-Id 'CompletionReport').Current.IsEnabled) '首次使用也可设置完成后行为'
            Set-MonitorMenu $false
            [void](Open-Settings)
            Select-Section '目录管理'
            $emptyHint = Find-Id 'MonitorEmptyState'
            $addFolder = Find-Id 'AddWatchFolder'
            $folderLabel = Find-Id 'MonitorFolderLabel'
            Assert-Preview ($emptyHint -and !$emptyHint.Current.IsOffscreen -and $addFolder.Current.IsEnabled) '首次使用显示未添加状态并保留添加入口'
            Assert-Preview ([Math]::Abs($emptyHint.Current.BoundingRectangle.Right - $addFolder.Current.BoundingRectangle.Left + 8) -le 1 -and [Math]::Abs(($emptyHint.Current.BoundingRectangle.Top + $emptyHint.Current.BoundingRectangle.Bottom - $folderLabel.Current.BoundingRectangle.Top - $folderLabel.Current.BoundingRectangle.Bottom)/2) -le 1) '目录空态与标题同行，状态和添加按钮间距为8，不另占提示行'
            Save-Preview 'first-use-monitor'
            Close-Settings
        }
        if ($scenario.State -eq 'interrupted') {
            # 异常反馈只占底部一行，列表仍可滚动访问全部任务。
            foreach ($taskName in @('NAS_002.tgz','NAS_004.tar.gz')) {
                $interruptedTask = Find-Task $taskName
                $interruptedTask.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
                Start-Sleep -Milliseconds 200
                Assert-TaskIcon $interruptedTask '已中断'
                Assert-IconButton (Find-TaskPart $interruptedTask 'TaskAction') "重试 $taskName"
            }
            $retry = Find-TaskPart (Find-Task 'NAS_004.tar.gz') 'TaskAction'
            Verify-Tooltip $retry '重试' 'icon-retry-tooltip'
            $retry.SetFocus()
            Send-PreviewKey 0x20
            Assert-Preview ((Find-TaskPart (Find-Task 'NAS_004.tar.gz') 'TaskStatus').Current.Name -eq '等待分析') '重试图标支持空格操作并刷新任务状态'
            Set-MonitorMenu $true
            Assert-Preview (!(Find-Id 'ToggleMonitor').Current.IsEnabled -and [bool](Find-Id 'RecoverService')) '服务中断时禁用监控操作并显示单行恢复入口'
            Set-MonitorMenu $false
            Assert-Preview (!(Find-Name '分析服务已停止，恢复后可重试。')) '中断任务不重复占行显示全局服务错误'
            $feedback = Find-Id 'PreviewFeedback'
            $recover = Find-Id 'RecoverService'
            Assert-Preview ([Math]::Abs(($feedback.Current.BoundingRectangle.Top+$feedback.Current.BoundingRectangle.Bottom-$recover.Current.BoundingRectangle.Top-$recover.Current.BoundingRectangle.Bottom)/2) -le 1 -and $recover.Current.BoundingRectangle.Height -eq 32 -and !(Find-Id 'DismissFeedback')) '服务异常文字与恢复按钮同行居中，提示不可关闭'
            Invoke-Element (Find-Id 'RecoverService')
            Assert-Preview ((Find-Id 'MonitorStatus').Current.Name -eq '自动监控：监控中 · 2 个文件夹' -and [bool](Find-Name '已中断')) '恢复服务后保留监控启用设置和中断任务'
        }
    }
    foreach ($theme in @('light','dark')) {
        Start-Preview "--preview-theme $theme --preview-state archive"
        # 先将待验收的归档操作滚入视口，空间不足时仍核对完整的原生按钮尺寸。
        $archiveTail = Find-Task 'diag_EC661JJ36230BF38_2609141322.tgz'
        $archiveTail.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
        Start-Sleep -Milliseconds 150
        $copying = Find-TaskPart (Find-Task 'NAS_004.tar.gz') 'ArchiveTask'
        $archived = Find-TaskPart (Find-Task 'NAS_001.tgz') 'ArchiveTask'
        $other = Find-TaskPart $archiveTail 'ArchiveTask'
        foreach ($button in @($copying,$archived,$other)) { Assert-IconButton $button $button.Current.Name }
        Assert-Preview (!$copying.Current.IsEnabled -and !$archived.Current.IsEnabled -and !$other.Current.IsEnabled) "$theme 归档复制、完成及全局忙碌均禁用按钮"
        $ring = Find-RawPart $copying 'ArchiveProgress'
        Assert-Preview ($ring -and !$ring.Current.IsOffscreen -and $ring.Current.BoundingRectangle.Width -eq 16 -and $ring.Current.BoundingRectangle.Height -eq 16) "$theme 仅复制任务显示 16 像素进度环"
        Assert-Preview ($archived.Current.Name.StartsWith('已归档') -and $other.Current.Name.StartsWith('归档…')) "$theme 完成与待归档的操作名称正确"
        $otherRing = Find-RawPart $other 'ArchiveProgress'
        Assert-Preview (!$otherRing -or $otherRing.Current.IsOffscreen) "$theme 全局忙碌不会给其他任务显示进度环"
        Assert-Preview ($archived.Current.HelpText.Contains('归档位置：') -and $other.Current.HelpText.Contains('其他原包正在归档')) "$theme 归档图标保留目标位置和禁用原因"
        Save-Preview "archive-icons-$theme"
        Verify-Tooltip $archived $archived.Current.HelpText "icon-archived-$theme-tooltip"
        Verify-Tooltip $copying $copying.Current.HelpText "icon-copying-$theme-tooltip"
    }
    Start-Preview '--preview-theme dark --preview-state error'
    Assert-TaskIcon (Find-Task 'NAS_003.tgz') '分析失败'
    Assert-TaskIcon (Find-Task 'NAS_002.tgz') '正在解压'
    Save-Preview 'main-dark'
    Verify-FailureTooltip '日志包不完整或已损坏，请重新下载。' 'failure-tooltip-dark'
    Toggle-Element (Find-Id 'SelectionMode')
    Save-Preview 'tasks-selected-dark'
    Toggle-Element (Find-Id 'SelectionMode')
    Set-LogExpanded $true
    Save-Preview 'main-log-dark'
    Start-Preview '--preview-theme light --preview-width 600 --preview-height 500'
    $analyze = Find-Id 'AnalyzeArchives'
    $settings = Find-Id 'OpenSettings'
    $monitor = Find-Id 'MonitorStatus'
    $selectMode = Find-Id 'SelectionMode'
    Assert-Preview (!$analyze.Current.IsOffscreen -and !$settings.Current.IsOffscreen -and !$monitor.Current.IsOffscreen -and !$selectMode.Current.IsOffscreen -and $monitor.Current.BoundingRectangle.Right -lt $analyze.Current.BoundingRectangle.Left -and $analyze.Current.BoundingRectangle.Right -le $selectMode.Current.BoundingRectangle.Left) '窄窗口标题栏设置及单行工具栏完整显示'
    Assert-Preview ([Math]::Abs($settings.Current.BoundingRectangle.Right - (Find-Id 'Minimize').Current.BoundingRectangle.Left) -le 1) '窄窗口设置仍紧邻最小化'
    $failed = Find-Task 'NAS_003.tgz'
    $delete = Find-Name '删除 NAS_003.tgz'
    $state = Find-TaskPart $failed 'TaskStatus'
    $time = Find-TaskPart $failed 'TaskTime'
    Assert-Preview (!$delete.Current.IsOffscreen -and !$state.Current.IsOffscreen -and !$time.Current.IsOffscreen -and $delete.Current.BoundingRectangle.Right -le $failed.Current.BoundingRectangle.Right -and $time.Current.BoundingRectangle.Right -lt $delete.Current.BoundingRectangle.Left) '窄窗口状态、时间和删除按钮完整显示且不重叠'
    Save-Preview 'main-small'
    Toggle-Element (Find-Id 'SelectionMode')
    $cleanup = Find-Id 'CleanupSelection'
    $toolbar = Find-Id 'RunLogPanel'
    Assert-Preview (!$cleanup.Current.IsOffscreen -and $cleanup.Current.BoundingRectangle.Right -le $toolbar.Current.BoundingRectangle.Right) '窄窗口批量操作完整显示在工具栏内'
    Save-Preview 'selection-small'
    Toggle-Element (Find-Id 'SelectionMode')
    Set-LogExpanded $true
    Save-Preview 'main-log-small'
    Start-Preview '--preview-theme light --preview-width 600 --preview-height 360'
    $long = Find-Task 'diag_EC661JJ36230BF38_2609141322.tgz'
    $scroll = (Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    Assert-Preview ($scroll.Current.VerticallyScrollable -or (!$long.Current.IsOffscreen -and $long.Current.BoundingRectangle.Bottom -le (Find-Id 'TaskList').Current.BoundingRectangle.Bottom)) '较低窗口空间不足时使用原生滚动，能容纳时完整显示任务'
    $long.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
    Start-Sleep -Milliseconds 200
    $nameCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::AutomationIdProperty),'TaskName'
    $name = $long.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$nameCondition)
    $status = $long.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$statusCondition)
    Assert-Preview (!$status.Current.IsOffscreen -and $status.Current.Name -eq '未命中规则' -and $status.Current.BoundingRectangle.Top -ge $name.Current.BoundingRectangle.Bottom -and [Math]::Abs($status.Current.BoundingRectangle.Left - $name.Current.BoundingRectangle.Left) -le 1 -and $status.Current.BoundingRectangle.Right -lt (Find-TaskPart $long 'ArchiveTask').Current.BoundingRectangle.Left) '长名称与未命中规则分行，状态与操作仍完整可见'
    Assert-Preview ([Math]::Abs($status.Current.BoundingRectangle.Width - $longStatusWidth) -le 1) '窄窗口的状态文字保持完整宽度，避免控件边界被裁剪后误判通过'
    $offset = $long.Current.BoundingRectangle.Top - (Find-Id 'TaskList').Current.BoundingRectangle.Top
    $long.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Toggle-Element (Find-Id 'SelectionMode')
    Assert-Preview ([Math]::Abs($long.Current.BoundingRectangle.Top - (Find-Id 'TaskList').Current.BoundingRectangle.Top - $offset) -le 1) '进入多选保留列表滚动位置'
    Toggle-Element (Find-Id 'SelectionMode')
    $selected = (Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
    Assert-Preview ($selected.Count -eq 1 -and $selected[0].Current.Name -eq $long.Current.Name -and [Math]::Abs($long.Current.BoundingRectangle.Top - (Find-Id 'TaskList').Current.BoundingRectangle.Top - $offset) -le 1) '退出多选保留选择及滚动位置'
    Save-Preview 'long-name-small'
    Start-Preview '--preview-theme light --preview-state long-error --preview-width 600'
    $fullError = '日志包不完整或已损坏，读取归档末尾时失败。请重新下载日志包，并等待文件下载或复制完成后再分析；如果仍然失败，请重新导出日志包。'
    Verify-FailureTooltip $fullError 'failure-tooltip-small' $true
    foreach ($scenario in @(
        @{State='empty-error'; Text='未获取到失败原因'},
        @{State='historical-error'; Text='上次失败，未保存原因'}
    )) {
        Start-Preview "--preview-theme light --preview-state $($scenario.State)"
        Verify-FailureTooltip $scenario.Text "failure-tooltip-$($scenario.State)"
    }
    }
    Verify-TaskNames
    if (!$NamesOnly) {
    Start-Preview '--preview-theme light --preview-state shortcut-error'
    $handle = Find-Window '设置'
    Switch-Root $handle
    Start-Sleep -Milliseconds 700
    Save-Preview 'shortcut-conflict'
    Assert-Preview ([bool](Find-Name 'Ctrl + Alt + F9 已被占用，请换一个组合。')) '快捷键冲突就地提示'
    Assert-Preview ([bool](Find-Name '当前组合：Ctrl + Alt + O')) '冲突不替换原可用组合'
    }
    }
    [ordered]@{
        status='passed'; namesOnly=[bool]$NamesOnly; settingsChoicesOnly=[bool]$SettingsChoicesOnly; nameEvidence=$script:NameEvidence.ToArray()
        time=(Get-Date).ToString('o'); os=[Environment]::OSVersion.Version.ToString()
        dpi=$script:PreviewDpi
        checks=$script:Checks.ToArray(); screenshots=$script:Screenshots.ToArray()
        limits=@('本脚本使用示例数据，不执行真实分析、文件删除或安装；安装后核心另行验证', '本脚本验证 100% DPI；其它缩放见 verify_winui_display.ps1，Windows 10 和跨屏仍需实测')
    } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $OutputDirectory $resultName) -Encoding UTF8
    Write-Output "预览验收通过：$($script:Checks.Count) 项；真实截图：$($script:Screenshots.Count) 张。"
} catch {
    $failure = $_
    Write-Output $failure.ScriptStackTrace
    try { Save-Preview 'validation-failure' } catch { Write-Output '无法截取失败时的界面' }
    # 失败也覆盖本次记录，避免后续查看者误读上一轮成功的 JSON。
    [ordered]@{
        status='failed'; namesOnly=[bool]$NamesOnly; settingsChoicesOnly=[bool]$SettingsChoicesOnly; nameEvidence=$script:NameEvidence.ToArray()
        time=(Get-Date).ToString('o'); error=$failure.Exception.Message
        checks=$script:Checks.ToArray(); screenshots=$script:Screenshots.ToArray()
    } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $OutputDirectory $resultName) -Encoding UTF8
    throw $failure
} finally { Stop-Preview }
