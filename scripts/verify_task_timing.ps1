param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/timing",
    [Parameter(Mandatory = $true)]
    [string]$Package
)

# 使用真实日志包的临时副本验收计时；原包只读，不触碰正式配置或自启入口。
# 复用现有 UIA 工具，只加载函数区，避免同时启动另一套窗口验收。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
if ($boundary -lt 0) { throw '未找到界面验证工具的函数区' }
. ([scriptblock]::Create($helpers.Substring(0,$boundary))) $Executable $Output
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class TimingTestNative {
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
}
'@
if (!(Test-Path -LiteralPath $Package -PathType Leaf)) { throw '请提供有效的性能验证日志包路径' }
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('ugreen-timing-' + [guid]::NewGuid().ToString('N'))
$data = Join-Path $testRoot 'data'
$watch = Join-Path $testRoot 'watch'
[void][IO.Directory]::CreateDirectory($data)
[void][IO.Directory]::CreateDirectory($watch)
$configPath = Join-Path $data 'config.json'
$config = @{watch_dirs=@($watch);monitor_enabled=$true;open_mode='none';close_to_tray=$true;autostart=$false;hotkey_enabled=$false;clean_enabled=$false} | ConvertTo-Json
[IO.File]::WriteAllText($configPath,$config,(New-Object Text.UTF8Encoding $false))
$name = [IO.Path]::GetFileName($Package)

function Wait-Timing([scriptblock]$Condition, [string]$Message) {
    $deadline = (Get-Date).AddSeconds(35)
    do { if (& $Condition) { Assert-Preview $true $Message; return }; Start-Sleep -Milliseconds 100 } while ((Get-Date) -lt $deadline)
    throw "超时：$Message"
}
function Timing-Core {
    Get-CimInstance Win32_Process -Filter "Name='ugreen-diag-core.exe'" | Where-Object { $_.ParentProcessId -eq $script:PreviewProcess.Id }
}
function Task-Count {
    $list = Find-Id 'TaskList'
    if (!$list) { return 0 }
    $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::ListItem)
    return $list.FindAll([System.Windows.Automation.TreeScope]::Children,$condition).Count
}
function Timing-State($Task) { (Find-TaskPart $Task 'TaskInputIcon').Current.Name }
function Duration-Seconds($Task) {
    $hint = (Find-TaskPart $Task 'TaskDuration').Current.Name
    if ($hint -notmatch '实际处理耗时：([\d.]+) 秒') { throw "缺少精确计时：$hint" }
    return [double]::Parse($matches[1],[Globalization.CultureInfo]::InvariantCulture)
}
function Duration-Text($Task) {
    (Find-TaskPart $Task 'TaskDuration').GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
}
function Assert-TimingFit($Task, [string]$Mode) {
    $duration = Find-TaskPart $Task 'TaskDuration'
    $time = Find-TaskPart $Task 'TaskTime'
    $action = $Task.FindFirst([System.Windows.Automation.TreeScope]::Descendants,
        (New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::Button)))
    Assert-Preview (!$duration.Current.IsOffscreen -and !$time.Current.IsOffscreen -and !$action.Current.IsOffscreen -and
        $duration.Current.BoundingRectangle.Right -lt $action.Current.BoundingRectangle.Left -and
        $duration.Current.BoundingRectangle.Left -gt $time.Current.BoundingRectangle.Right) "$Mode 耗时、时间和操作完整显示且不重叠"
}

try {
    Start-Preview "--data-dir `"$data`""
    $testedDpi = [PreviewWindowNative]::GetDpiForWindow($script:MainHandle)
    Wait-Timing { Timing-Core } '启动当前构建的分析核心'
    Start-Sleep -Seconds 2
    Assert-Preview ((Task-Count) -eq 0) '本次任务初始为空'
    Copy-Item -LiteralPath $Package -Destination (Join-Path $watch $name)
    Wait-Timing { try { (Timing-State (Find-Task $name)) -like '正在*' } catch { $false } } '新增包稳定后开始真实分析'
    $task = Find-Task $name
    $task.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Start-Sleep -Milliseconds 150
    $selectedId = $task.GetRuntimeId() -join ','
    $offset = $task.Current.BoundingRectangle.Top - (Find-Id 'TaskList').Current.BoundingRectangle.Top
    $initial = Duration-Seconds $task
    Assert-Preview ((Duration-Text $task).StartsWith('已用 ')) '处理中显示已用时间'
    Save-Preview '01-processing'
    Start-Sleep -Milliseconds 1100
    Assert-Preview ((Duration-Seconds $task) -gt $initial) '处理计时每秒增长'
    $selection = (Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
    $selectionIds = @($selection | ForEach-Object { $_.GetRuntimeId() -join ',' }) -join ';'
    $currentOffset = $task.Current.BoundingRectangle.Top - (Find-Id 'TaskList').Current.BoundingRectangle.Top
    Assert-Preview ($selection.Count -eq 1 -and ($selection[0].GetRuntimeId() -join ',') -eq $selectedId -and
        [Math]::Abs($currentOffset - $offset) -le 1) "计时刷新保留选择和滚动位置：ID $selectedId/$selectionIds，偏移 $offset/$currentOffset"
    $beforeHidden = Duration-Seconds $task
    $script:Root.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    Wait-Timing { ![TimingTestNative]::IsWindowVisible($script:MainHandle) } '隐藏到托盘仍保留进程'
    Start-Sleep -Milliseconds 1100
    $second = Start-Process -FilePath $PreviewExe -ArgumentList "--data-dir `"$data`"" -PassThru -WindowStyle Hidden
    Assert-Preview ($second.WaitForExit(10000)) '第二次启动恢复原窗口'
    Wait-Timing { [TimingTestNative]::IsWindowVisible($script:MainHandle) } '从托盘恢复工作台'
    Wait-Timing { (Duration-Seconds (Find-Task $name)) -gt $beforeHidden } '托盘隐藏期间实际处理耗时继续累计'
    Wait-Timing { (Timing-State (Find-Task $name)) -eq '已完成' } '真实分析成功完成'
    $task = Find-Task $name
    $completed = (Find-TaskPart $task 'TaskDuration').Current.Name
    Assert-Preview ((Duration-Text $task).StartsWith('耗时 ') -and $completed.Contains('处理次数：1')) '成功显示最终耗时和实际处理次数'
    Start-Sleep -Milliseconds 1200
    Assert-Preview ((Find-TaskPart $task 'TaskDuration').Current.Name -eq $completed) '成功后计时停止增长'
    Assert-TimingFit $task '默认窗口'
    Save-Preview '02-completed'
    Toggle-Element (Find-Id 'SelectionMode')
    (Find-Task $name).GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Assert-Preview ((Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection().Count -eq 1) '多选模式保留选中任务'
    Assert-TimingFit (Find-Task $name) '多选模式'
    Save-Preview '03-selection'
    $scale = $testedDpi / 96.0
    [void][PreviewWindowNative]::SetWindowPos($script:MainHandle,[IntPtr]::Zero,0,0,[int](560*$scale),[int](400*$scale),0x16)
    Start-Sleep -Milliseconds 350
    Assert-TimingFit (Find-Task $name) '560 窄窗口多选模式'
    Save-Preview '04-narrow'
    Toggle-Element (Find-Id 'SelectionMode')
    [void][PreviewWindowNative]::SetWindowPos($script:MainHandle,[IntPtr]::Zero,0,0,[int](600*$scale),[int](400*$scale),0x16)

    $bad = Join-Path $watch 'diag_broken.tgz'
    [IO.File]::WriteAllBytes($bad,(New-Object byte[] 2048))
    Wait-Timing { try { (Timing-State (Find-Task 'diag_broken.tgz')) -eq '分析失败' } catch { $false } } '损坏包真实失败并返回耗时'
    $failed = Find-Task 'diag_broken.tgz'
    $failureDuration = (Find-TaskPart $failed 'TaskDuration').Current.Name
    Assert-Preview ((Duration-Text $failed).StartsWith('耗时 ') -and $failureDuration.Contains('处理次数：1') -and
        (Find-Name '删除 diag_broken.tgz') -and !(Find-Name '重试 diag_broken.tgz')) '失败计时完整且仍只提供删除'
    Start-Sleep -Milliseconds 1200
    Assert-Preview ((Find-TaskPart $failed 'TaskDuration').Current.Name -eq $failureDuration) '失败后计时停止增长'
    Save-Preview '05-failed'

    # 重新分析必须创建新任务；直接终止本测试前端的核心，核对已知时间冻结与恢复。
    $task = Find-Task $name
    $oldSeconds = Duration-Seconds $task
    Show-TaskMenu $task
    Invoke-Element (Find-Name '重新分析')
    Wait-Timing { (Task-Count) -eq 3 -and (Timing-State (Find-Task $name)) -like '正在*' } '手动重新分析创建新任务'
    $retry = Find-Task $name
    Assert-Preview (($retry.GetRuntimeId() -join ',') -ne $selectedId -and (Duration-Seconds $retry) -lt $oldSeconds -and
        (Find-TaskPart $retry 'TaskDuration').Current.Name.Contains('处理次数：1')) '新任务重新计时，不继承旧任务耗时'
    Start-Sleep -Milliseconds 1100
    $core = Timing-Core
    Stop-Process -Id $core.ProcessId
    Wait-Timing { (Find-Id 'RecoverService') -and (Timing-State (Find-Task $name)) -eq '已中断' } '核心中断保留当前处理耗时'
    $retry = Find-Task $name
    $interrupted = (Find-TaskPart $retry 'TaskDuration').Current.Name
    Start-Sleep -Milliseconds 1200
    Assert-Preview ((Find-TaskPart $retry 'TaskDuration').Current.Name -eq $interrupted -and (Duration-Seconds $retry) -gt 0) '中断后已知计时冻结'
    Save-Preview '06-interrupted'
    Invoke-Element (Find-Id 'RecoverService')
    Wait-Timing { !(Find-Id 'RecoverService') } '恢复核心成功'
    Assert-Preview ((Find-TaskPart (Find-Task $name) 'TaskDuration').Current.Name -eq $interrupted -and (Task-Count) -eq 3) '恢复登记保留计时，不自动续跑'

    [void](Open-Settings)
    $comboCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::ComboBox)
    $close = $script:Root.FindAll([System.Windows.Automation.TreeScope]::Descendants,$comboCondition) | Where-Object { $_.Current.Name -eq '关闭窗口时' } | Select-Object -First 1
    $close.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Select-Section '退出软件'
    Close-Settings
    Wait-Timing { !(Get-Content -LiteralPath $configPath -Raw -Encoding UTF8 | ConvertFrom-Json).close_to_tray } '测试窗口设为完全退出'
    $core = Timing-Core
    Stop-Preview
    Wait-Timing { !(Get-Process -Id $core.ProcessId -ErrorAction SilentlyContinue) } '正常退出无遗留核心进程'
    $record = @{status='passed';checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();test_directory=$testRoot;package=$Package;dpi=$testedDpi;high_contrast='not tested';completed_hint=$completed;interrupted_hint=$interrupted}
    $record | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'timing-results.json') -Encoding UTF8
    Write-Output "计时验收通过：$($script:Checks.Count) 项；$($script:Screenshots.Count) 张真实截图。"
} catch {
    $failure = $_
    try { Save-Preview 'failed-check' } catch { Write-Output '窗口尚未显示，无法截取失败画面' }
    @{status='failed';error=$failure.Exception.Message;checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray()} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'timing-results.json') -Encoding UTF8
    throw $failure
} finally {
    if ($script:PreviewProcess -and !$script:PreviewProcess.HasExited) { $script:PreviewProcess.Kill(); [void]$script:PreviewProcess.WaitForExit(5000) }
    Write-Output "隔离验证数据：$testRoot"
}
