param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/scan-selection",
    [switch]$Before
)

# 使用真实 WinUI、核心及 1,000 个 TEMP 日志包验收按需扫描。
# Before 只记录修改前的自动入队与窗口响应；所有配置、输出和 Explorer 窗口均属于测试目录。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
if ($boundary -lt 0) { throw '未找到界面验证工具的函数区' }
. ([scriptblock]::Create($helpers.Substring(0,$boundary))) $Executable $Output
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ScanWindowNative {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    private static extern IntPtr SendMessageTimeout(IntPtr window, uint message, UIntPtr wParam,
        IntPtr lParam, uint flags, uint timeout, out UIntPtr result);
    public static bool Responds(IntPtr window) {
        UIntPtr result;
        return SendMessageTimeout(window, 0, UIntPtr.Zero, IntPtr.Zero, 3, 1000, out result) != IntPtr.Zero;
    }
}
'@
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('ugreen-scan-' + [guid]::NewGuid().ToString('N'))
$data = Join-Path $testRoot 'data'
$watch = Join-Path $testRoot '监控 日志包'
[void][IO.Directory]::CreateDirectory($data)
[void][IO.Directory]::CreateDirectory($watch)
$configPath = Join-Path $data 'config.json'
$encoding = New-Object Text.UTF8Encoding $false
$config = @{watch_dirs=@($watch);monitor_enabled=$false;open_mode='none';close_to_tray=$false;autostart=$false;hotkey_enabled=$false;clean_enabled=$false;update_check=$false;floating_ball_enabled=$false}
[IO.File]::WriteAllText($configPath,($config | ConvertTo-Json),$encoding)
$fixture = @'
import io, tarfile, pathlib, os, sys
root = pathlib.Path(sys.argv[1])
buffer = io.BytesIO()
with tarfile.open(fileobj=buffer, mode='w:gz') as archive:
    data = b'2026-10-11 ordinary diagnostic log\n'
    entry = tarfile.TarInfo('var/log/messages'); entry.size = len(data)
    archive.addfile(entry, io.BytesIO(data))
for i in range(1000):
    path = root / ('diag_scan_%04d.tgz' % i)
    path.write_bytes(buffer.getvalue())
    os.utime(path, (1791648000 + i, 1791648000 + i))
'@
& "$PSScriptRoot/../envs/python/python.exe" -c $fixture $watch
if ($LASTEXITCODE -ne 0) { throw '生成隔离日志包失败' }

function Wait-Scan([scriptblock]$Condition, [string]$Message) {
    $deadline = (Get-Date).AddSeconds(40)
    do {
        if (& $Condition) { Assert-Preview $true $Message; return }
        Start-Sleep -Milliseconds 100
    } while ((Get-Date) -lt $deadline)
    throw "超时：$Message"
}
function Measure-ScanResponse {
    $durations = @(); $timeouts = 0
    for ($i=0; $i -lt 30; $i++) {
        $timer = [Diagnostics.Stopwatch]::StartNew()
        if (![ScanWindowNative]::Responds($script:MainHandle)) { $timeouts++ }
        $durations += $timer.Elapsed.TotalMilliseconds
        Start-Sleep -Milliseconds 50
    }
    return @{probes=30;timeouts=$timeouts;max_ms=($durations | Measure-Object -Maximum).Maximum;mean_ms=($durations | Measure-Object -Average).Average}
}
function Select-ScanRows([int]$Count) {
    $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::ListItem)
    $rows = (Find-Id 'ScanCandidateList').FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition)
    if ($rows.Count -lt $Count) { throw '没有找到足够的候选行' }
    for ($i=0; $i -lt $Count; $i++) {
        $rows[$i].GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).AddToSelection()
    }
    Wait-Scan { (Find-Name "分析所选（$Count）").Current.IsEnabled } "可以只选择 $Count 个包"
}
function Scan-ExplorerWindows {
    return @($explorer.Windows() | Where-Object {
        try { $_.Document.Folder.Self.Path.StartsWith($testRoot+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase) } catch { $false }
    })
}

try {
    Start-Preview "--data-dir `"$data`""
    [void](Open-Settings)
    Select-Section '目录管理'
    Wait-Scan { (Find-Id 'ScanWatchFolder').Current.IsEnabled } '真实核心就绪，暂停监控仍可扫描'
    $timer = [Diagnostics.Stopwatch]::StartNew()
    Invoke-Element (Find-Id 'ScanWatchFolder')
    if ($Before) {
        Wait-Scan { (Find-Id 'SettingsFeedback').Current.Name.Contains('加入 1000 个任务') } '修改前点击扫描自动加入 1,000 个任务'
        $scanMilliseconds = $timer.Elapsed.TotalMilliseconds
        $response = Measure-ScanResponse
        Close-Settings
        $count = Task-Count
        Save-Preview 'before-1000-tasks'
        @{phase='before';scan_ms=$scanMilliseconds;response=$response;visible_tasks=$count;test_directory=$testRoot;checks=$script:Checks.ToArray()} |
            ConvertTo-Json -Depth 6 | Set-Content (Join-Path $OutputDirectory 'scan-before.json') -Encoding UTF8
        Write-Output "修改前：扫描 $([math]::Round($scanMilliseconds)) ms，自动入队 1,000；窗口响应超时 $($response.timeouts)/30。"
        return
    }
    Wait-Scan { Find-Id 'ScanCandidateList' } '扫描只展示候选清单'
    $scanMilliseconds = $timer.Elapsed.TotalMilliseconds
    Assert-Preview ((Find-Id 'ScanSummary').Current.Name.Contains('待分析 1000')) '清单覆盖 1,000 个日志包'
    Assert-Preview (!(Find-Name '分析所选（0）').Current.IsEnabled) '默认不勾选，分析按钮禁用'
    Save-Preview '01-candidates'
    Invoke-Element (Find-Name '取消')
    Close-Settings
    Assert-Preview ([bool](Find-Id 'EmptyAnalyze')) '取消扫描没有产生任务'
    $response = Measure-ScanResponse
    Assert-Preview ($response.timeouts -eq 0) '扫描与取消后窗口正常响应'
    # 后续选择、批量打开和说明浮层验收在同一真实核心中进行。
    [void](Open-Settings)
    Select-Section '目录管理'
    Invoke-Element (Find-Id 'ScanWatchFolder')
    Wait-Scan { Find-Id 'ScanCandidateList' } '重新扫描可正常展示清单'
    $list = Find-Id 'ScanCandidateList'
    $selection = $list.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern)
    Assert-Preview ($selection.Current.GetSelection().Count -eq 0) '重新扫描不保留旧选择'
    $scroll = $list.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    Assert-Preview $scroll.Current.VerticallyScrollable '候选清单使用原生滚动'
    $scroll.SetScrollPercent(-1,100)
    Start-Sleep -Milliseconds 150
    Assert-Preview ($scroll.Current.VerticalScrollPercent -gt 99) '1,000 项候选列表能滚动到末尾'
    $scroll.SetScrollPercent(-1,0)
    Invoke-Element (Find-Id 'SelectAllScanCandidates')
    Assert-Preview ([bool](Find-Name '分析所选（1000）')) '全选显示准确数量'
    Invoke-Element (Find-Id 'ClearScanCandidates')
    Assert-Preview (!(Find-Name '分析所选（0）').Current.IsEnabled) '取消全选恢复禁用状态'
    Invoke-Element (Find-Id 'SelectAllScanCandidates')
    $timer.Restart()
    Invoke-Element (Find-Name '分析所选（1000）')
    Wait-Scan { (Find-Id 'SettingsFeedback').Current.Name.Contains('加入 1000 个任务') } '明确确认后才加入 1,000 个所选任务'
    $enqueueMilliseconds = $timer.Elapsed.TotalMilliseconds
    $queueResponse = Measure-ScanResponse
    Assert-Preview ($queueResponse.timeouts -eq 0) '千包提交后窗口正常响应'
    Close-Settings
    $taskScroll = (Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    Assert-Preview $taskScroll.Current.VerticallyScrollable '千包任务列表保留原生滚动'
    $taskScroll.SetScrollPercent(-1,100)
    Start-Sleep -Milliseconds 150
    Assert-Preview ($taskScroll.Current.VerticalScrollPercent -gt 99) '千包任务列表能滚动到末尾'
    Assert-Preview ([ScanWindowNative]::Responds($script:MainHandle)) '千包任务滚动后窗口正常响应'
    $taskScroll.SetScrollPercent(-1,0)
    Save-Preview '02-selected-tasks'
    [void](Open-Settings)
    Invoke-Element (Find-Id 'OpenHelp')
    Wait-Scan { Find-Id 'CloseUsageHelp' } '使用说明以轻量浮层打开'
    Save-Preview '03-usage-help'
    Invoke-Element (Find-Id 'CloseUsageHelp')
    Wait-Scan { !(Find-Id 'CloseUsageHelp') } '右上角关闭说明'
    Assert-Preview ((Find-Id 'OpenHelp').Current.HasKeyboardFocus) '关闭说明后焦点返回入口'
    Invoke-Element (Find-Id 'OpenHelp')
    Send-PreviewKey 0x1B
    Wait-Scan { !(Find-Id 'CloseUsageHelp') } 'Esc 关闭说明'
    Invoke-Element (Find-Id 'OpenHelp')
    $rect = (Find-Id 'SettingsSections').Current.BoundingRectangle
    [void][PreviewWindowNative]::MovePointer([int]($rect.Left+5),[int]($rect.Top+5))
    [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
    [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
    Wait-Scan { !(Find-Id 'CloseUsageHelp') } '点击外部关闭说明'
    Close-Settings

    # 用新的独立数据目录开启“完成后打开目录”，验证抑制策略没有偷偷改永久设置。
    Stop-Preview
    $policyData = Join-Path $testRoot 'policy-data'
    $policyWatch = Join-Path $testRoot '打开策略 日志包'
    [void][IO.Directory]::CreateDirectory($policyData)
    [void][IO.Directory]::CreateDirectory($policyWatch)
    foreach ($i in 0..2) {
        [IO.File]::Copy((Join-Path $watch ('diag_scan_{0:0000}.tgz' -f $i)),(Join-Path $policyWatch ('diag_policy_{0}.tgz' -f $i)))
    }
    $config.watch_dirs = @($policyWatch); $config.open_mode = 'folder'
    $policyConfig = Join-Path $policyData 'config.json'
    [IO.File]::WriteAllText($policyConfig,($config | ConvertTo-Json),$encoding)
    $explorer = New-Object -ComObject Shell.Application
    Start-Preview "--data-dir `"$policyData`""
    [void](Open-Settings)
    Select-Section '目录管理'
    Wait-Scan { (Find-Id 'ScanWatchFolder').Current.IsEnabled } '打开策略验收核心就绪'
    Invoke-Element (Find-Id 'ScanWatchFolder')
    Wait-Scan { Find-Id 'ScanCandidateList' } '关闭设置前仍只有候选清单'
    Select-ScanRows 2
    Close-Settings
    Wait-Scan { Find-Id 'EmptyAnalyze' } '勾选后关闭设置也不产生任务'
    [void](Open-Settings)
    Select-Section '目录管理'
    Invoke-Element (Find-Id 'ScanWatchFolder')
    Wait-Scan { Find-Id 'ScanCandidateList' } '关闭设置后可重新扫描'
    Select-ScanRows 2
    Invoke-Element (Find-Name '分析所选（2）')
    Wait-Scan { (Find-Id 'SettingsFeedback').Current.Name.Contains('加入 2 个任务') } '只提交两个所选包'
    Close-Settings
    Wait-Scan { [IO.File]::Exists((Join-Path $policyWatch 'diag_policy_2/report/report.html')) -and [IO.File]::Exists((Join-Path $policyWatch 'diag_policy_1/report/report.html')) } '多包完成真实分析'
    Start-Sleep -Milliseconds 800
    Assert-Preview (@(Scan-ExplorerWindows).Count -eq 0) '配置为打开目录时，多包完成仍不弹出 Explorer'
    Assert-Preview (![IO.Directory]::Exists((Join-Path $policyWatch 'diag_policy_0'))) '未选择的包不被分析'
    Assert-Preview ((Get-Content -LiteralPath $policyConfig -Raw -Encoding UTF8 | ConvertFrom-Json).open_mode -eq 'folder') '批量策略不修改永久完成后设置'
    [void](Open-Settings)
    Select-Section '目录管理'
    Invoke-Element (Find-Id 'ScanWatchFolder')
    Wait-Scan { (Find-Id 'ScanSummary').Current.Name.Contains('待分析 1') } '重复扫描跳过两个已完成包'
    Select-ScanRows 1
    Invoke-Element (Find-Name '分析所选（1）')
    Close-Settings
    Wait-Scan { @(Scan-ExplorerWindows).Count -eq 1 } '单包完成沿用打开目录设置'
    Assert-Preview (@(Scan-ExplorerWindows)[0].Document.Folder.Self.Path -ieq (Join-Path $policyWatch 'diag_policy_0')) '单包只打开对应的解压目录'
    foreach ($window in (Scan-ExplorerWindows)) { $window.Quit() }

    # 只缩小隔离应用的窗口，不改变系统缩放或高对比度设置。
    Stop-Preview
    Start-Preview '--preview-state=success --preview-theme=dark'
    $settingsHandle = Open-Settings
    $dpiScale = [PreviewWindowNative]::GetDpiForWindow($settingsHandle)/96.0
    [void][PreviewWindowNative]::SetWindowPos($settingsHandle,[IntPtr]::Zero,0,0,[int](400*$dpiScale),[int](360*$dpiScale),0x16)
    Invoke-Element (Find-Id 'OpenHelp')
    Wait-Scan { Find-Id 'CloseUsageHelp' } '窄窗口深色说明可以打开'
    Save-Preview '04-narrow-dark-help'
    $closeRect = (Find-Id 'CloseUsageHelp').Current.BoundingRectangle
    Assert-Preview (!$closeRect.IsEmpty -and !(Find-Id 'CloseUsageHelp').Current.IsOffscreen) '窄窗口说明关闭按钮可见'
    $helpScroll = (Find-Id 'UsageScroll').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    Assert-Preview $helpScroll.Current.VerticallyScrollable '窄窗口说明使用原生纵向滚动'
    $helpScroll.SetScrollPercent(-1,100)
    Start-Sleep -Milliseconds 200
    Assert-Preview ($helpScroll.Current.VerticalScrollPercent -gt 99) '窄窗口可滚动查看完全退出说明'
    Save-Preview '05-narrow-dark-help-bottom'
    Send-PreviewKey 0x1B
    Wait-Scan { !(Find-Id 'CloseUsageHelp') } '窄窗口说明可用 Esc 关闭'
    Close-Settings
    @{phase='after';scan_ms=$scanMilliseconds;enqueue_ms=$enqueueMilliseconds;response=$response;queue_response=$queueResponse;test_directory=$testRoot;checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray()} |
        ConvertTo-Json -Depth 6 | Set-Content (Join-Path $OutputDirectory 'scan-selection-results.json') -Encoding UTF8
    Write-Output "按需扫描验收通过：$($script:Checks.Count) 项；扫描 $([math]::Round($scanMilliseconds)) ms，确认入队 $([math]::Round($enqueueMilliseconds)) ms。"
} catch {
    $scanFailure = $_
    try { Save-Preview 'failure' } catch {}
    throw $scanFailure
} finally {
    if ($explorer) { foreach ($window in (Scan-ExplorerWindows)) { try { $window.Quit() } catch {} } }
    Stop-Preview
}
