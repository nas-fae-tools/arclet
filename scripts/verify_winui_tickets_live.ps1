param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/ticket-verification/live",
    [switch]$TaskTransitions,
    [switch]$SettingsOnly
)

# 真实登录验收仅使用环境变量，凭据不进入参数、文件或输出；仅读取远端统计和排班。
if (!$env:UGREEN_TICKET_USERNAME -or !$env:UGREEN_TICKET_PASSWORD) {throw '请通过当前进程环境变量提供工单账号和密码。'}
$ErrorActionPreference='Stop'
$accountSettingsOnly=$SettingsOnly
$helpers=[IO.File]::ReadAllText("$PSScriptRoot/verify_winui_tickets.ps1")
$helpers=$helpers.Replace('$PSScriptRoot/verify_floating_ball.ps1',"$PSScriptRoot/verify_floating_ball.ps1")
$helpers=$helpers.Replace('$PSScriptRoot/verify_ui_preview.ps1',"$PSScriptRoot/verify_ui_preview.ps1")
$boundary=$helpers.IndexOf("`ntry {")
. ([scriptblock]::Create($helpers.Substring(0,$boundary))) $Executable $Output
$testRoot=Join-Path ([IO.Path]::GetTempPath()) ('ugreen-installer-'+[guid]::NewGuid().ToString('N'))
$data=Join-Path $testRoot 'data'
[void][IO.Directory]::CreateDirectory($data)
$config=@{watch_dirs=@();open_mode='none';close_to_tray=$false;autostart=$false;hotkey_enabled=$false;clean_enabled=$false;update_check=$false;tool_store_url=''}
[IO.File]::WriteAllText((Join-Path $data 'config.json'),($config|ConvertTo-Json),(New-Object Text.UTF8Encoding $false))
$sessionFile=Join-Path $data 'ticket-session.dat'
function Open-TicketPage {
    Switch-Root $script:MainHandle
    Invoke-Element (Find-Id 'OpenSettings')
    Wait-Ticket {$script:TicketSettings=Find-Window '设置';$script:TicketSettings-ne [IntPtr]::Zero} '实际运行使用独立设置窗口'
    $script:PreviewHandle=$script:TicketSettings;Switch-Root $script:TicketSettings
    Wait-Ticket {$null-ne (Find-Id 'TicketSection')} '提供独立工单分类'
    (Find-Id 'TicketSection').GetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Start-Sleep -Milliseconds 400
}
function Wait-Live([scriptblock]$Condition,[string]$Message) {
    $deadline=(Get-Date).AddSeconds(35)
    do {if (& $Condition) {Assert-Preview $true $Message;return};Start-Sleep -Milliseconds 150} while((Get-Date)-lt $deadline)
    throw "等待失败：$Message"
}
function Verify-LiveTaskTransitions {
    # 真实核心处理本次生成的日志；共享锁只阻塞这些测试输入，不注入事件或修改远端接待状态。
    $inputs=Join-Path $OutputDirectory 'task-inputs'
    [void][IO.Directory]::CreateDirectory($inputs)
    $fixture=@'
import io,os,sys,tarfile
payload=b'2026-11-30T12:00:00+08:00 nas kernel: ordinary diagnostic fixture\n'*1000000
for name in ['diag_task_away.tgz','diag_task_hover.tgz']:
    with tarfile.open(os.path.join(sys.argv[1],name),'w:gz',compresslevel=1) as archive:
        entry=tarfile.TarInfo('var/log/syslog.log');entry.size=len(payload)
        archive.addfile(entry,io.BytesIO(payload))
'@
    python -X utf8 -c $fixture $inputs
    if($LASTEXITCODE-ne 0){throw '创建任务切换验收输入失败'}
    foreach($mode in @('away','hover')) {
        $taskInput=Join-Path $inputs "diag_task_$mode.tgz"
        $report=Join-Path $inputs "diag_task_$mode/report/report.html"
        $rect=New-Object PreviewWindowNative+Rect
        [void][PreviewWindowNative]::GetWindowRect($script:LiveBall,[ref]$rect)
        [void][PreviewWindowNative]::MovePointer($rect.Right+60,$rect.Bottom+60)
        $lock=[IO.File]::Open($taskInput,[IO.FileMode]::Open,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
        try {
            $request=Start-Process -FilePath $PreviewExe -ArgumentList "--data-dir `"$data`" --shell-analyze `"$taskInput`"" -PassThru -WindowStyle Hidden
            if(!$request.WaitForExit(15000)){throw '隔离任务入队请求未退出'}
            Wait-Live {[TicketWindowNative]::Title($script:LiveBall).Contains('等待分析')} "$mode：真实任务进入等待队列"
            $script:LiveBubble=[TicketWindowNative]::Find($script:PreviewProcess.Id,'NasDiagStatusBubble_')
            Start-Sleep -Milliseconds 450
            Assert-Preview (![TicketWindowNative]::IsWindowVisible($script:LiveBubble)) "$mode：鼠标远离时排队气泡保持隐藏"
            Assert-Preview ([TicketWindowNative]::IsWindowVisible($badge)) "$mode：真实排队期间统计标记保留"
            if($mode-eq 'hover'){
                [void][PreviewWindowNative]::MovePointer([int](($rect.Left+$rect.Right)/2),[int](($rect.Top+$rect.Bottom)/2))
                Wait-Live {[TicketWindowNative]::IsWindowVisible($script:LiveBubble) -and [TicketWindowNative]::Title($script:LiveBubble).Contains('等待分析 · 1 个任务')} '悬停球体显示真实排队状态'
                Assert-Preview ([TicketWindowNative]::Title($script:LiveBubble) -notmatch '距下班|在线|接待|辛苦') '真实排队气泡只显示任务'
            }
        }finally{$lock.Dispose()}
        if($mode-eq 'hover'){
            Wait-Live {[TicketWindowNative]::IsWindowVisible($script:LiveBubble) -and [TicketWindowNative]::Title($script:LiveBubble).Contains("分析：diag_task_$mode.tgz")} '悬停期间从排队直接更新为真实运行任务'
            Assert-Preview ([TicketWindowNative]::Title($script:LiveBubble) -notmatch '距下班|在线|接待|辛苦') '真实分析气泡只显示任务'
            Capture-Ticket "live-task-$mode" @($script:LiveBall,$badge,$script:LiveBubble)
        }
        Assert-Preview ([TicketWindowNative]::IsWindowVisible($badge)) "$mode：真实分析期间统计标记保留"
        $deadline=(Get-Date).AddSeconds(180)
        $hidden=$false
        do {
            if($mode-eq 'hover' -and ![TicketWindowNative]::IsWindowVisible($script:LiveBubble)){$hidden=$true}
            if($mode-eq 'away' -and [TicketWindowNative]::IsWindowVisible($script:LiveBubble)){throw '鼠标远离时出现了状态气泡'}
            $finished=(Test-Path -LiteralPath $report) -and [TicketWindowNative]::Title($script:LiveBall) -match '就绪|工单账号离线'
            if(!$finished){Start-Sleep -Milliseconds 25}
        }while(!$finished -and (Get-Date)-lt $deadline)
        Assert-Preview $finished "$mode：真实任务生成报告且队列为空"
        if($mode-eq 'away') {
            Wait-Ticket {![TicketWindowNative]::IsWindowVisible($script:LiveBubble)} '全部完成且鼠标远离时自动收起气泡'
            Start-Sleep -Milliseconds 450
            Assert-Preview (![TicketWindowNative]::IsWindowVisible($script:LiveBubble)) '完成后不补弹工单或全部完成气泡'
        }else {
            Assert-Preview (!$hidden) '全部完成且仍悬停时气泡持续可见，无隐藏重开'
            Wait-Ticket {[TicketWindowNative]::IsWindowVisible($script:LiveBubble) -and [TicketWindowNative]::Title($script:LiveBubble).Contains('距下班')} '全部完成且仍悬停时直接切回值班详情'
            Capture-Ticket 'live-task-complete-hover' @($script:LiveBall,$badge,$script:LiveBubble)
            [void][PreviewWindowNative]::MovePointer($rect.Right+60,$rect.Bottom+60)
            Wait-Ticket {![TicketWindowNative]::IsWindowVisible($script:LiveBubble)} '完成后移开鼠标收起空闲详情'
            [void][PreviewWindowNative]::MovePointer([int](($rect.Left+$rect.Right)/2),[int](($rect.Top+$rect.Bottom)/2))
            Wait-Ticket {[TicketWindowNative]::IsWindowVisible($script:LiveBubble) -and [TicketWindowNative]::Title($script:LiveBubble).Contains('距下班')} '完成后再次悬停恢复值班详情'
        }
        Assert-Preview ([TicketWindowNative]::IsWindowVisible($badge)) "$mode：任务完成后统计标记继续常驻"
    }
}
try {
    Start-Preview "--data-dir `"$data`" --installer-test-root `"$testRoot`""
    Open-TicketPage
    Wait-Live {(Find-Id 'TicketGap').Current.IsEnabled} '未登录时分析核心正常启动'
    Assert-Preview ($null -eq (Find-Id 'TicketStatus') -and $null -ne (Find-Id 'TicketUsername')) '工单未登录直接展示表单，不占状态行'
    (Find-Id 'TicketUsername').GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue($env:UGREEN_TICKET_USERNAME)
    (Find-Id 'TicketPassword').GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue($env:UGREEN_TICKET_PASSWORD)
    (Find-Id 'TicketRemember').GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern).Toggle()
    Invoke-Element (Find-Id 'TicketLogin')
    Wait-Live {$statusElement=Find-Id 'TicketStatus';$null -ne $statusElement -and $statusElement.Current.Name.Contains('已登录')} '真实账号登录并读取统计'
    # 会话建立早于首次统计/排班返回；等待登录请求收尾，不能提前向禁用的控件发送焦点。
    Wait-Live {(Find-Id 'TicketComparisonMode').Current.IsEnabled} '登录读取结束，设置操作恢复可用'
    Assert-Preview (Test-Path -LiteralPath $sessionFile) '记住登录生成加密会话'
    Add-Type -AssemblyName System.Security
    $bytes=[IO.File]::ReadAllBytes($sessionFile)
    $plain=[Security.Cryptography.ProtectedData]::Unprotect($bytes,$null,[Security.Cryptography.DataProtectionScope]::CurrentUser)
    try {$session=[Text.Encoding]::UTF8.GetString($plain)|ConvertFrom-Json} finally {[Array]::Clear($plain,0,$plain.Length)}
    Assert-Preview (![Text.Encoding]::UTF8.GetString($bytes).Contains($session.Token)) '落盘会话不含明文令牌'
    $headers=@{Authorization='Bearer '+$session.Token}
    $realtime=Invoke-RestMethod -Uri 'https://go.axname.top:3001/api/statistics/engineer-realtime' -Headers $headers -TimeoutSec 15
    $online=@($realtime.engineers.rows|Where-Object {$_.online-eq $true}).Count
    $self=$realtime.engineers.rows|Where-Object {$_.name-eq $session.User.Username}
    $status=(Find-Id 'TicketStatus').Current.Name
    Assert-Preview ($status.Contains($session.User.Username) -and $status -notmatch '在线|接待|距下班') '已登录账号区不重复展示实时统计'
    Assert-Preview ($null -eq (Find-Id 'TicketUsername') -and $null -ne (Find-Id 'TicketLogout')) '登录后仅保留账号与退出入口'
    (Find-Id 'TicketComparisonMode').SetFocus()
    Verify-TicketActionEdges '已登录默认窗口'
    Save-Preview 'signed-in'
    [void][PreviewWindowNative]::SetWindowPos($script:PreviewHandle,[IntPtr]::Zero,0,0,420,350,0x0006)
    Start-Sleep -Milliseconds 300
    Verify-TicketActionEdges '已登录窄窗口'
    Save-Preview 'signed-in-narrow'
    # 测试实例完全退出再启动，验证服务恢复；不会操作真实用户配置或其他进程。
    Stop-Preview
    Start-Preview "--data-dir `"$data`" --installer-test-root `"$testRoot`""
    Open-TicketPage
    Wait-Live {$statusElement=Find-Id 'TicketStatus';$null -ne $statusElement -and $statusElement.Current.Name.Contains('已登录')} '重启实际应用从加密会话恢复登录和统计'
    if (!$accountSettingsOnly) {
        $script:Root.GetCurrentPattern([Windows.Automation.WindowPattern]::Pattern).Close()
        [void][TicketWindowNative]::ShowWindow($script:MainHandle,0)
        Wait-Ticket {$script:LiveBall=[TicketWindowNative]::Find($script:PreviewProcess.Id,'NasDiagFloatingBall_');[TicketWindowNative]::IsWindowVisible($script:LiveBall)} '实际运行隐藏工作台后显示悬浮球'
        $badge=[TicketWindowNative]::Find($script:PreviewProcess.Id,'NasDiagTicketBadge_')
        Assert-Preview ([TicketWindowNative]::IsWindowVisible($badge) -and [TicketWindowNative]::Title($badge).Contains("在线 $online · 接待 $($self.recep)")) '实际值班在线人数常显'
        $rect=New-Object PreviewWindowNative+Rect
        [void][PreviewWindowNative]::GetWindowRect($script:LiveBall,[ref]$rect)
        [void][PreviewWindowNative]::MovePointer([int](($rect.Left+$rect.Right)/2),[int](($rect.Top+$rect.Bottom)/2))
        Start-Sleep -Milliseconds 900
        $bubble=[TicketWindowNative]::Find($script:PreviewProcess.Id,'NasDiagStatusBubble_')
        $text=[TicketWindowNative]::Title($bubble)
        Assert-Preview ($text.Contains('距下班') -and $text.Contains('24:00')) '实际 B 班展示至24:00的下班倒计时'
        Capture-Ticket 'live-ball' @($script:LiveBall,$badge,$bubble)
        if($TaskTransitions){Verify-LiveTaskTransitions}
        [void][TicketWindowNative]::ShowWindow($script:MainHandle,5)
        Open-TicketPage
    }
    (Find-Id 'TicketComparisonMode').SetFocus()
    if ($null -ne (Find-Id 'TicketComparisonWarning')) {
        $label=(Find-Id 'TicketComparisonLabel').Current.BoundingRectangle
        $warning=(Find-Id 'TicketComparisonWarning').Current.BoundingRectangle
        $scale=[PreviewWindowNative]::GetDpiForWindow($script:PreviewHandle)/96
        Assert-Preview ([Math]::Abs($warning.Left-$label.Right-4*$scale)-lt 2 -and [Math]::Abs(($warning.Top+$warning.Height/2)-($label.Top+$label.Height/2))-lt 2) '比较提示图标紧邻标签并垂直居中'
        (Find-Id 'TicketComparisonWarning').SetFocus()
        [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
        Wait-Live { $null -ne (Find-Id 'TicketComparisonError') } '比较提示支持键盘展开完整原因'
        Assert-Preview ((Find-Id 'TicketComparisonError').Current.Name.Length -gt 0) '比较提示正文完整可读'
        [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
        (Find-Id 'TicketComparisonMode').SetFocus()
    } else {
        Assert-Preview ((Find-Id 'TicketComparisonMode').Current.Name -match ' · [0-9]+ 人') '有效比较人数合并到范围按钮'
    }
    Save-Preview 'signed-in-restored'
    Invoke-Element (Find-Id 'TicketLogout')
    Wait-Live {!(Test-Path -LiteralPath $sessionFile) -and $null -eq (Find-Id 'TicketStatus') -and $null -ne (Find-Id 'TicketUsername')} '退出登录清除实际加密会话并折叠状态行'
    [pscustomobject]@{kind='live read-only API and isolated desktop';at=(Get-Date).ToString('o');online=$online;receptions=$self.recep;checks=$script:Checks;screenshots=$script:Screenshots;dataDirectory=$data}|ConvertTo-Json -Depth 4|Set-Content (Join-Path $OutputDirectory 'results.json') -Encoding UTF8
    Write-Output ("真实工单验收通过：{0} 项；在线 {1} 人，今日接待 {2} 个" -f $script:Checks.Count,$online,$self.recep)
} finally {
    $headers=$null;$session=$null;$env:UGREEN_TICKET_PASSWORD=$null;$env:UGREEN_TICKET_USERNAME=$null
    Stop-Preview
    # 异常中止也清除本次隔离目录中的记住登录，不把可恢复会话留在验收材料里。
    if(Test-Path -LiteralPath $sessionFile){Remove-Item -LiteralPath $sessionFile}
}
