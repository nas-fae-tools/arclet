param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/ticket-verification/ui",
    [switch]$Accessibility,
    [switch]$RuntimeSettings,
    [switch]$SettingsOnly
)

# 默认明确预览；RuntimeSettings 仅在独立数据目录验证核心设置保存，不登录或联网。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
. ([scriptblock]::Create($helpers.Substring(0, $boundary))) $Executable $Output
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class TicketWindowNative {
    private delegate bool EnumProc(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc callback,IntPtr data);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window,out uint process);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] private static extern int GetClassNameW(IntPtr window,StringBuilder text,int size);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] private static extern int GetWindowTextW(IntPtr window,StringBuilder text,int size);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window,int command);
    [DllImport("user32.dll")] public static extern IntPtr GetWindowLongPtrW(IntPtr window,int index);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] private static extern bool SystemParametersInfoW(uint action,uint parameter,out int value,uint flags);
    public static bool AnimationsEnabled(){int value;return SystemParametersInfoW(0x1042,0,out value,0)&&value!=0;}
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll")] private static extern bool GetCursorPos(out Point point);
    public static bool PointerHits(IntPtr window) {Point point;return GetCursorPos(out point)&&WindowFromPoint(point)==window;}
    [StructLayout(LayoutKind.Sequential)] public struct Point {public int X,Y;public Point(int x,int y){X=x;Y=y;}}
    public static IntPtr Find(uint process,string prefix) {
        IntPtr result=IntPtr.Zero;
        EnumWindows((window,data)=>{uint id;GetWindowThreadProcessId(window,out id);if(id!=process)return true;var text=new StringBuilder(256);GetClassNameW(window,text,256);if(text.ToString().StartsWith(prefix)){result=window;return false;}return true;},IntPtr.Zero);
        return result;
    }
    public static string Title(IntPtr window){var text=new StringBuilder(1024);GetWindowTextW(window,text,1024);return text.ToString();}
}
'@
if ($Accessibility) {
    # 复用已有无障碍验收的原生切换实现，且始终在 finally 恢复原系统设置。
    $nativeSource=[IO.File]::ReadAllText("$PSScriptRoot/verify_floating_ball.ps1")
    $nativeStart=$nativeSource.IndexOf('public static class BallAccessibilityNative')
    $nativeEnd=$nativeSource.IndexOf("`n'@",$nativeStart)
    Add-Type -TypeDefinition ("using System;using System.Runtime.InteropServices;"+$nativeSource.Substring($nativeStart,$nativeEnd-$nativeStart))
}
function Ticket-BallSnapshot {
    $r=New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($script:TicketBall,[ref]$r)
    $image=New-Object Drawing.Bitmap ($r.Right-$r.Left),($r.Bottom-$r.Top)
    $graphics=[Drawing.Graphics]::FromImage($image)
    try {$graphics.CopyFromScreen($r.Left,$r.Top,0,0,$image.Size)}finally{$graphics.Dispose()}
    return $image
}
function Ticket-Pixels($Image) {
    $stream=New-Object IO.MemoryStream
    try {$Image.Save($stream,[Drawing.Imaging.ImageFormat]::Png);return [Convert]::ToBase64String($stream.ToArray())}finally{$stream.Dispose()}
}
function Verify-TicketAccessibility([string]$Name,[IntPtr]$Badge) {
    if (!$Accessibility) {return}
    $saved=[BallAccessibilityNative]::ReadContrast()
    $animations=[TicketWindowNative]::AnimationsEnabled()
    $reduced=$null;$high=$null;$after=$null
    try {
        [BallAccessibilityNative]::SetAnimations($false)
        Start-Sleep -Milliseconds 900
        $reduced=Ticket-BallSnapshot
        Start-Sleep -Milliseconds 500
        $after=Ticket-BallSnapshot
        Assert-Preview ((Ticket-Pixels $reduced)-eq (Ticket-Pixels $after)) "$Name：关闭系统动画后真实窗口保持静态"
        $after.Dispose();$after=$null
        [BallAccessibilityNative]::SetContrast($saved,$true)
        Start-Sleep -Seconds 2
        $r=New-Object PreviewWindowNative+Rect
        [void][PreviewWindowNative]::GetWindowRect($script:TicketBall,[ref]$r)
        $center=New-Object TicketWindowNative+Point ([int](($r.Left+$r.Right)/2)),([int](($r.Top+$r.Bottom)/2))
        Wait-Ticket {[TicketWindowNative]::WindowFromPoint($center)-eq $script:TicketBall} "$Name：高对比度切换后球体仍可命中"
        $high=Ticket-BallSnapshot
        if (($saved.Flags-band 1)-eq 0){Assert-Preview ((Ticket-Pixels $high)-ne (Ticket-Pixels $reduced)) "$Name：系统高对比度切换为独立轮廓"}
        $rgb=[BallAccessibilityNative]::GetSysColor(8)
        $foreground=[Drawing.Color]::FromArgb(255,($rgb-band 255),(($rgb-shr 8)-band 255),(($rgb-shr 16)-band 255)).ToArgb()
        $matches=0
        for($y=0;$y-lt $high.Height;$y++){for($x=0;$x-lt $high.Width;$x++){if($high.GetPixel($x,$y).ToArgb()-eq $foreground){$matches++}}}
        Assert-Preview ($matches-ge 20) "$Name：实际轮廓使用 Windows 系统文字色"
        Capture-Ticket "$Name-accessibility" @($script:TicketBall,$Badge)
    }finally{
        try{[BallAccessibilityNative]::SetContrast($saved,($saved.Flags-band 1)-ne 0)}finally{[BallAccessibilityNative]::SetAnimations($animations)}
        foreach($image in @($reduced,$high,$after)){if($image){$image.Dispose()}}
    }
    Wait-Ticket {([BallAccessibilityNative]::ReadContrast().Flags-band 1)-eq ($saved.Flags-band 1) -and [TicketWindowNative]::AnimationsEnabled()-eq $animations} "$Name：原系统高对比度和动画设置已恢复"
}
function Verify-TicketSettingsAlignment([string]$Layout) {
    # 比较真实控件坐标，避免额外内边距在默认窗口和窄窗口中再次造成错位。
    $textType=New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::Text)
    $labels=@('接待差值提醒阈值','接待持平时提醒上线') | ForEach-Object {
        $name=New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty),$_
        $condition=New-Object System.Windows.Automation.AndCondition $textType,$name
        $element=$script:Root.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
        if (!$element) {throw "未找到设置标签：$_"}
        $element.Current.BoundingRectangle
    }
    Assert-Preview ([Math]::Abs($labels[0].Left-$labels[1].Left)-le 1) "$Layout：工单设置标签左侧对齐"
    $toggle=(Find-Id 'TicketResumeReminder').Current.BoundingRectangle
    $save=(Find-Id 'TicketSave').Current.BoundingRectangle
    $login=(Find-Id 'TicketLogin').Current.BoundingRectangle
    Assert-Preview ([Math]::Abs($toggle.Right-$save.Right)-le 1 -and [Math]::Abs($toggle.Right-$login.Right)-le 1) "$Layout：开关与登录、保存按钮右侧对齐"
}
function Wait-Ticket([scriptblock]$Condition,[string]$Message) {
    $deadline=(Get-Date).AddSeconds(12)
    do {if (& $Condition) {Assert-Preview $true $Message; return};Start-Sleep -Milliseconds 120} while((Get-Date)-lt $deadline)
    throw "等待失败：$Message"
}
function Capture-Ticket([string]$Name,[IntPtr[]]$Windows) {
    $rects=@($Windows | Where-Object {$_ -ne [IntPtr]::Zero -and [TicketWindowNative]::IsWindowVisible($_)} | ForEach-Object {
        $r=New-Object PreviewWindowNative+Rect
        [void][PreviewWindowNative]::GetWindowRect($_,[ref]$r)
        $r
    })
    $left=($rects.Left|Measure-Object -Minimum).Minimum-8; $top=($rects.Top|Measure-Object -Minimum).Minimum-8
    $right=($rects.Right|Measure-Object -Maximum).Maximum+8; $bottom=($rects.Bottom|Measure-Object -Maximum).Maximum+8
    $bitmap=New-Object System.Drawing.Bitmap ([int]($right-$left)),([int]($bottom-$top))
    $graphics=[Drawing.Graphics]::FromImage($bitmap)
    try {$graphics.CopyFromScreen([int]$left,[int]$top,0,0,$bitmap.Size);$path=Join-Path $OutputDirectory "$Name.png";$bitmap.Save($path,[Drawing.Imaging.ImageFormat]::Png);$script:Screenshots.Add($path)}
    finally {$graphics.Dispose();$bitmap.Dispose()}
}
try {
    Start-Preview '--preview-state=empty --preview-page=general --preview-theme=light'
    Start-Sleep -Milliseconds 400
    $settings=Find-Window '设置'
    Assert-Preview ($settings -ne [IntPtr]::Zero) '常规设置可打开'
    $script:PreviewHandle=$settings; Switch-Root $settings
    Assert-Preview ($null-eq (Find-Id 'TicketUsername')) '常规页不混入工单登录表单'
    $section=Find-Id 'TicketSection'
    $section.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Wait-Ticket {$null-ne (Find-Id 'TicketUsername')} '独立工单设置页提供账号输入'
    Assert-Preview ($null-ne (Find-Id 'TicketPassword')) '使用原生密码输入'
    Assert-Preview ((Find-Id 'TicketRemember').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off) '记住登录默认关闭'
    Assert-Preview ((Find-Id 'TicketGap').GetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern).Current.Value -eq 2) '接待阈值默认 2'
    Assert-Preview ((Find-Id 'TicketResumeReminder').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off) '接待持平上线提醒默认关闭'
    (Find-Id 'TicketResumeReminder').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    Assert-Preview ((Find-Id 'TicketResumeReminder').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) '上线提醒开关独立于阈值保存按钮'
    Assert-Preview ((Find-Id 'TicketStatus').Current.Name.Contains('预览')) '预览明确说明不联网'
    Assert-Preview ($null-ne (Find-Id 'TicketLogin') -and $null-ne (Find-Id 'TicketSave')) '登录和阈值保存可独立操作'
    Verify-TicketSettingsAlignment '默认窗口'
    Save-Preview 'ticket-settings'
    [void][PreviewWindowNative]::SetWindowPos($settings,[IntPtr]::Zero,0,0,420,420,0x0006)
    Start-Sleep -Milliseconds 400
    Verify-TicketSettingsAlignment '420px 窄窗口'
    Save-Preview 'ticket-settings-narrow'
    Stop-Preview

    Start-Preview '--preview-state=empty --preview-page=tickets --preview-theme=dark'
    $script:PreviewHandle=Find-Window '设置';Switch-Root $script:PreviewHandle
    Assert-Preview ($null-ne (Find-Id 'TicketUsername')) '深色主题可直接打开独立工单页'
    Verify-TicketSettingsAlignment '深色窗口'
    Save-Preview 'ticket-settings-dark'
    Stop-Preview

    if ($SettingsOnly) {
        [pscustomobject]@{kind='isolated WinUI ticket settings';checks=$script:Checks;screenshots=$script:Screenshots} | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $OutputDirectory 'results.json') -Encoding UTF8
        return
    }

    foreach ($case in @('information','reception','queued-warning','offline')) {
        $queued=$case-eq 'queued-warning'
        $state=if($queued){'interrupted'}else{'tasks'}
        $ticket=if($queued){'reception'}else{$case}
        Start-Preview "--preview-state=$state --preview-ticket=$ticket --preview-theme=light"
        if($queued){Invoke-Element (Find-Name '重试 NAS_002.tgz')}
        [void][TicketWindowNative]::ShowWindow($script:MainHandle,0)
        Wait-Ticket {$script:BusyBall=[TicketWindowNative]::Find($script:PreviewProcess.Id,'NasDiagFloatingBall_');[TicketWindowNative]::IsWindowVisible($script:BusyBall)} "$case：有任务时工作球体显示"
        $rect=New-Object PreviewWindowNative+Rect
        [void][PreviewWindowNative]::GetWindowRect($script:BusyBall,[ref]$rect)
        [void][PreviewWindowNative]::MovePointer($rect.Right+60,$rect.Bottom+60)
        $expected=if($queued){'等待分析 · 1 个任务'}else{'分析：NAS_002.tgz'}
        Wait-Ticket {$script:BusyBubble=[TicketWindowNative]::Find($script:PreviewProcess.Id,'NasDiagStatusBubble_');[TicketWindowNative]::IsWindowVisible($script:BusyBubble) -and [TicketWindowNative]::Title($script:BusyBubble).Contains($expected)} "$case：鼠标远离仍自动汇报当前任务"
        $text=[TicketWindowNative]::Title($script:BusyBubble)
        Assert-Preview ($text -notmatch '示例班|距下班|在线|接待|辛苦|其他在线最低') "$case：工作气泡不附加工单或鼓励文字"
        if($queued){Assert-Preview ($text.Contains('分析服务已停止')) '异常形态仍按任务资格独占气泡'}
        else{Assert-Preview ($text.Contains('正在解压') -and $text.Contains('排队 1')) "$case：保留任务阶段和队列数"}
        Wait-Ticket {$script:BusyBadge=[TicketWindowNative]::Find($script:PreviewProcess.Id,'NasDiagTicketBadge_');[TicketWindowNative]::IsWindowVisible($script:BusyBadge)} "$case：任务期间在线及接待标记保持常驻"
        $expectedBadge=if($case-eq 'information'){'在线 6 · 接待 8'}elseif($case-eq 'offline'){'在线 1 · 接待 8'}else{'在线 6 · 接待 2'}
        Assert-Preview ([TicketWindowNative]::Title($script:BusyBadge).Contains($expectedBadge)) "$case：任务期间统计标记内容准确"
        $style=[TicketWindowNative]::GetWindowLongPtrW($script:BusyBadge,-20).ToInt64()
        Assert-Preview (($style-band 0x080800A8)-eq 0x080800A8) "$case：任务期间标记仍不激活并鼠标穿透"
        [void][PreviewWindowNative]::MovePointer([int](($rect.Left+$rect.Right)/2),[int](($rect.Top+$rect.Bottom)/2))
        Start-Sleep -Milliseconds 500
        Assert-Preview ([TicketWindowNative]::Title($script:BusyBubble).Contains($expected) -and [TicketWindowNative]::Title($script:BusyBubble) -notmatch '距下班|在线|接待|辛苦') "$case：悬停继续显示任务"
        Capture-Ticket "ticket-business-$case" @($script:BusyBall,$script:BusyBubble,$script:BusyBadge)
        Stop-Preview
    }

    foreach ($case in @('reception','information','unavailable','off-duty','offline','resume','resume-lower')) {
        Start-Preview "--preview-state=empty --preview-ticket=$case --preview-theme=light"
        if($case-in @('resume','resume-lower')) {
            [void](Open-Settings)
            (Find-Id 'TicketSection').GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
            Wait-Ticket {$null-ne (Find-Id 'TicketResumeReminder')} "$case：工单页可设置上线提醒"
            (Find-Id 'TicketResumeReminder').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
            Close-Settings
        }
        [void][TicketWindowNative]::ShowWindow($script:MainHandle,0)
        Wait-Ticket {$script:TicketBall=[TicketWindowNative]::Find($script:PreviewProcess.Id,'NasDiagFloatingBall_');$script:TicketBall-ne [IntPtr]::Zero -and [TicketWindowNative]::IsWindowVisible($script:TicketBall)} "$case：隐藏工作台后显示球体"
        Assert-Preview ((Find-Window 'NAS诊断助手')-eq $script:MainHandle) "$case：同名球体和统计标记不影响主窗口定位"
        $badge=[TicketWindowNative]::Find($script:PreviewProcess.Id,'NasDiagTicketBadge_')
        if ($case-eq 'off-duty') {
            Assert-Preview ($badge-eq [IntPtr]::Zero -or ![TicketWindowNative]::IsWindowVisible($badge)) '非值班不展示工单附加信息'
        } else {
            Wait-Ticket {$script:TicketBadge=[TicketWindowNative]::Find($script:PreviewProcess.Id,'NasDiagTicketBadge_');$script:TicketBadge-ne [IntPtr]::Zero -and [TicketWindowNative]::IsWindowVisible($script:TicketBadge)} "$case：在线人数标记常显"
            $badge=$script:TicketBadge
            $expected=switch($case){'unavailable'{'在线 — · 接待 —'} 'information'{'在线 6 · 接待 8'} 'offline'{'在线 1 · 接待 8'} 'resume'{'在线 1 · 接待 5'} 'resume-lower'{'在线 1 · 接待 4'} default{'在线 6 · 接待 2'}}
            Assert-Preview ([TicketWindowNative]::Title($badge).Contains($expected)) "$case：人数与不可用状态准确"
            $style=[TicketWindowNative]::GetWindowLongPtrW($badge,-20).ToInt64()
            Assert-Preview (($style-band 0x080800A8)-eq 0x080800A8) "$case：标记不激活并鼠标穿透"
        }
        # 提醒会短暂显示六秒，等待结束后再验证真实悬停气泡。
        if ($case-eq 'information') {Start-Sleep -Seconds 7}
        $rect=New-Object PreviewWindowNative+Rect
        [void][PreviewWindowNative]::GetWindowRect($script:TicketBall,[ref]$rect)
        [void][PreviewWindowNative]::MovePointer([int](($rect.Left+$rect.Right)/2),[int](($rect.Top+$rect.Bottom)/2))
        Start-Sleep -Milliseconds 900
        $bubble=[TicketWindowNative]::Find($script:PreviewProcess.Id,'NasDiagStatusBubble_')
        if($case-ne 'off-duty') {
            Wait-Ticket {
                # 外部鼠标输入会打断悬停；先恢复真实命中，再判断气泡，不能把移开后的正常收起视为产品失败。
                if (![TicketWindowNative]::PointerHits($script:TicketBall)) {
                    if (![PreviewWindowNative]::MovePointer([int](($rect.Left+$rect.Right)/2),[int](($rect.Top+$rect.Bottom)/2))) {throw '无法移动鼠标，悬停验收未执行。'}
                    return $false
                }
                [TicketWindowNative]::IsWindowVisible($bubble) -and [TicketWindowNative]::Title($bubble).Contains('距下班')
            } "$case：悬停显示值班倒计时"
            if($case-eq 'information') {Assert-Preview ([TicketWindowNative]::Title($bubble).Contains('多 3 个')) '事实提醒不输出挂起建议'}
            if($case-eq 'reception') {Assert-Preview ([TicketWindowNative]::Title($bubble).Contains('辛苦了')) '当班鼓励正常显示'}
            if($case-in @('offline','resume','resume-lower')) {
                $fact=switch($case){'offline'{'当前离线，暂停接待'} 'resume'{'接待已持平，可上线'} default{'接待低于在线最低，可上线'}}
                Assert-Preview ([TicketWindowNative]::Title($bubble).Contains($fact)) "$case：离线或上线事实替换鼓励"
                Assert-Preview ([TicketWindowNative]::Title($script:TicketBall).Contains('工单账号离线')) "$case：持平后仍保持实际离线形态"
                Assert-Preview (([TicketWindowNative]::Title($bubble).Split("`n")).Count-eq 4) "$case：离线详情保持四行"
            }
        }
        Capture-Ticket $case @($script:TicketBall,$badge,$bubble)
        if($case-in @('reception','information','offline')){Verify-TicketAccessibility $case $badge}
        if ($case-eq 'reception') {
            $work=[Windows.Forms.Screen]::FromHandle($script:TicketBall).WorkingArea
            $width=$rect.Right-$rect.Left;$height=$rect.Bottom-$rect.Top
            $sx=[int](($rect.Left+$rect.Right)/2);$sy=[int](($rect.Top+$rect.Bottom)/2)
            [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
            for($step=1;$step-le 12;$step++) {
                [void][PreviewWindowNative]::MovePointer([int]($sx+($work.Right-$width/2-$sx)*$step/12),[int]($sy+($work.Bottom-$height/2-$sy)*$step/12))
                Start-Sleep -Milliseconds 30
            }
            [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
            Start-Sleep -Milliseconds 500
            $badgeRect=New-Object PreviewWindowNative+Rect
            [void][PreviewWindowNative]::GetWindowRect($badge,[ref]$badgeRect)
            Assert-Preview ($badgeRect.Right-le $work.Right -and $badgeRect.Left-ge $work.Left -and $badgeRect.Bottom-le $work.Bottom -and $badgeRect.Top-ge $work.Top) '常驻人数及接待量跟随球体并避让屏幕边缘'
            $hit=[TicketWindowNative]::WindowFromPoint((New-Object TicketWindowNative+Point ([int](($badgeRect.Left+$badgeRect.Right)/2)),([int](($badgeRect.Top+$badgeRect.Bottom)/2))))
            Assert-Preview ($hit-ne $badge) '常驻统计文字区域鼠标实际穿透'
            Capture-Ticket 'ticket-edge' @($script:TicketBall,$badge)
        }
        [void][TicketWindowNative]::ShowWindow($script:MainHandle,5)
        Wait-Ticket {![TicketWindowNative]::IsWindowVisible($script:TicketBall)} "$case：恢复工作台后隐藏球体"
        if($badge-ne [IntPtr]::Zero){Assert-Preview (![TicketWindowNative]::IsWindowVisible($badge)) "$case：人数标记随球体隐藏"}
        Stop-Preview
    }
    if($RuntimeSettings) {
        $data=Join-Path $OutputDirectory ('settings-data-'+[guid]::NewGuid().ToString('N'))
        [void][IO.Directory]::CreateDirectory($data)
        $configPath=Join-Path $data 'config.json'
        $config=@{watch_dirs=@();open_mode='none';close_to_tray=$false;autostart=$false;hotkey_enabled=$false;clean_enabled=$false;update_check=$false;tool_store_url=''}
        [IO.File]::WriteAllText($configPath,($config|ConvertTo-Json),(New-Object Text.UTF8Encoding $false))
        Start-Preview "--data-dir `"$data`""
        [void](Open-Settings)
        (Find-Id 'TicketSection').GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
        Wait-Ticket {(Find-Id 'TicketResumeReminder').Current.IsEnabled} '未登录时核心仍可保存上线提醒设置'
        Assert-Preview ((Find-Id 'TicketResumeReminder').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState-eq [System.Windows.Automation.ToggleState]::Off) '真实核心旧配置兼容，上线提醒默认关闭'
        (Find-Id 'TicketResumeReminder').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
        Wait-Ticket {(Get-Content -LiteralPath $configPath -Raw|ConvertFrom-Json).ticket_resume_reminder_enabled-eq $true -and (Find-Id 'TicketResumeReminder').Current.IsEnabled} '开关即时保存到真实核心配置'
        $saved=[IO.File]::ReadAllText($configPath)
        # 本次独立配置改为空目录制造落盘失败，finally 恢复原文件；不改正式配置或权限。
        [IO.File]::Delete($configPath);[void][IO.Directory]::CreateDirectory($configPath)
        try {
            (Find-Id 'TicketResumeReminder').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
            Wait-Ticket {(Find-Id 'TicketResumeReminder').Current.IsEnabled -and (Find-Id 'TicketResumeReminder').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState-eq [System.Windows.Automation.ToggleState]::On} '关闭开关保存失败后恢复原开启状态'
            Assert-Preview ((Find-Id 'TicketFeedback').Current.Name.Length-gt 0) '开关保存失败显示可见错误'
            Save-Preview 'ticket-switch-rollback'
        }finally{
            [IO.Directory]::Delete($configPath)
            [IO.File]::WriteAllText($configPath,$saved,(New-Object Text.UTF8Encoding $false))
        }
        Stop-Preview
        Start-Preview "--data-dir `"$data`""
        [void](Open-Settings)
        (Find-Id 'TicketSection').GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
        Wait-Ticket {(Find-Id 'TicketResumeReminder').Current.IsEnabled -and (Find-Id 'TicketResumeReminder').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState-eq [System.Windows.Automation.ToggleState]::On} '重启实际应用恢复已保存上线提醒开关'
        (Find-Id 'TicketResumeReminder').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
        Wait-Ticket {(Get-Content -LiteralPath $configPath -Raw|ConvertFrom-Json).ticket_resume_reminder_enabled-eq $false} '开关可立即关闭并保存'
        Stop-Preview
    }
    [pscustomobject]@{kind='isolated WinUI preview and optional runtime settings';checks=$script:Checks;screenshots=$script:Screenshots} | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $OutputDirectory 'results.json') -Encoding UTF8
    Write-Output ("工单界面验收通过：{0} 项" -f $script:Checks.Count)
} finally {Stop-Preview}
