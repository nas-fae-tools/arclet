param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/reanalysis",
    [switch]$TaskMenuOnly
)

# 真实 WinUI、真实核心与隔离日志包；不写正式配置，不打开报告、不调整系统显示设置。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
if ($boundary -lt 0) { throw '未找到界面验证工具的函数区' }
. ([scriptblock]::Create($helpers.Substring(0,$boundary))) $Executable $Output
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('ugreen-installer-' + [guid]::NewGuid().ToString('N'))
$data = Join-Path $testRoot 'data'
$launchArgs = "--data-dir `"$data`""
if ($TaskMenuOnly) { $launchArgs += " --installer-test-root `"$testRoot`"" }
[void][IO.Directory]::CreateDirectory($data)
$encoding = New-Object Text.UTF8Encoding $false
$config = @{watch_dirs=@();monitor_enabled=$false;recent_count=20;open_mode='none';close_to_tray=$false;autostart=$false;hotkey_enabled=$false;clean_enabled=$false;update_check=$false;floating_ball_enabled=$false}
[IO.File]::WriteAllText((Join-Path $data 'config.json'),($config | ConvertTo-Json),$encoding)
$records = @{}
$sources = @()
$outputs = @()
for ($i=0; $i -lt 10; $i++) {
    $folder = Join-Path $testRoot ('folder-' + $i)
    $name = if ($i -in @(4,5)) { 'diag_same' } else { 'diag_other_' + $i }
    $result = Join-Path $folder $name
    [void][IO.Directory]::CreateDirectory((Join-Path $result 'report'))
    $capture = $result
    if ($i -eq 9) {
        $capture = Join-Path $result 'inner-capture'
        [void][IO.Directory]::CreateDirectory($capture)
    }
    [IO.File]::WriteAllText((Join-Path $capture 'syslog'),'ordinary diagnostic log',$encoding)
    [IO.File]::WriteAllText((Join-Path $result 'report/report.html'),'<html>previous report</html>',$encoding)
    $source = $result + '.tgz'
    $sources += $source
    $outputs += $result
    $records[$source.ToLowerInvariant()] = @{size=32;status='ok';time=1700000000+$i;extracted_at=1700000000+$i;output_dir=$result}
    if ($TaskMenuOnly) {
        $record = $records[$source.ToLowerInvariant()]
        if ($i -eq 8) { $record.status = 'incomplete' }
        if ($i -eq 7) { $record.status = 'running' }
        if ($i -eq 6) { $record.client = @{kind='extract';platform='Windows'} }
    }
}
[IO.File]::WriteAllText((Join-Path $data 'processed.json'),($records | ConvertTo-Json -Depth 5),$encoding)
if ($TaskMenuOnly) {
    $mobileResult = Join-Path $testRoot 'iOS-decoded'
    [void][IO.Directory]::CreateDirectory($mobileResult)
    $mobileSource = Join-Path $testRoot 'iOS.zip'
    [IO.File]::WriteAllText($mobileSource,'isolated fixture',$encoding)
    $cloudRows = @(
        @{Id='ios';Serial='TEST';LocalPath=$mobileSource;DecodedDirectory=$mobileResult;Directory=$testRoot;Stage=5;Status='已解密';Log=@{Id='ios';Sn='TEST';FilePath='iOS.zip';LogType='client';ClientType='ios';FileType='IOS_CLIENT_LOG'}},
        @{Id='retry';Serial='TEST';LocalPath='';Directory=$testRoot;Stage=6;Status='下载失败';Log=@{Id='retry';Sn='TEST';FilePath='retry.zip';LogType='client';ClientType='ios';FileType='IOS_CLIENT_LOG'}}
    )
    foreach ($entry in $cloudRows) { $entry.DownloadedAt = [DateTimeOffset]::UtcNow.ToString('o') }
    [IO.File]::WriteAllText((Join-Path $data 'proadmin-downloads.json'),(ConvertTo-Json -InputObject $cloudRows -Depth 4),$encoding)
}
# 多个文件让真实解压阶段可被 UIA 采样；等待状态由源包独占锁确定，不注入伪造事件。
$fixture = @'
import io, tarfile, sys
with tarfile.open(sys.argv[1], 'w:gz') as archive:
    content = b'ordinary diagnostic log\n'
    for i in range(4000):
        entry = tarfile.TarInfo('logs/%04d.log' % i); entry.size = len(content)
        archive.addfile(entry, io.BytesIO(content))
'@
python -c $fixture $sources[4]
if ($LASTEXITCODE -ne 0) { throw '创建重新分析的隔离包失败' }
[IO.File]::WriteAllBytes($sources[5],(New-Object byte[] 32))

function Wait-Reanalysis([scriptblock]$Condition, [string]$Message) {
    $deadline = (Get-Date).AddSeconds(45)
    do {
        try { if (& $Condition) { $script:Checks.Add($Message); return } } catch {}
        Start-Sleep -Milliseconds 100
    } while ((Get-Date) -lt $deadline)
    throw "超时：$Message"
}
function Result-Rows([string]$Path) {
    $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::ListItem)
    return @((Find-Id 'TaskList').FindAll([System.Windows.Automation.TreeScope]::Children,$condition) | Where-Object {
        (Find-TaskPart $_ 'TaskInputIcon').Current.HelpText.Contains($Path)
    })
}
function Submit-Reanalysis([string]$Path) {
    $second = Start-Process -FilePath $PreviewExe -ArgumentList "$launchArgs --shell-analyze `"$Path`"" -PassThru -WindowStyle Hidden
    if (!$second.WaitForExit(10000)) { throw '重新分析入口没有完成转交' }
}
function Read-ReanalysisRecord([string]$Path) {
    $stored = Get-Content -LiteralPath (Join-Path $data 'processed.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    return ($stored.PSObject.Properties | Where-Object { $_.Name -ieq $Path } | Select-Object -First 1).Value
}
function Scroll-Offset {
    $viewport = (Find-Id 'TaskList').Current.BoundingRectangle.Height
    $viewSize = $scroll.Current.VerticalViewSize
    return $scroll.Current.VerticalScrollPercent / 100 * $viewport * (100 / $viewSize - 1)
}

try {
    Start-Preview $launchArgs
    $expectedRows = if ($TaskMenuOnly) { 12 } else { 10 }
    Wait-Reanalysis { (Task-Count) -eq $expectedRows } '独立输出目录和云端记录按任务恢复'
    Show-TaskMenu (Find-Task 'diag_other_9.tgz')
    (Find-Name '复制').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Wait-Reanalysis { $item = Find-Id 'CopyLogDirectory'; $item -and $item.Current.IsEnabled -and $item.Current.HelpText -eq (Join-Path $outputs[9] 'inner-capture') } '原包缺失时复制项指向实际内层采集目录'
    Assert-Preview ([bool](Find-Name '源路径') -and !(Find-Name '文件名')) '复制菜单区分日志目录和源路径'
    Send-PreviewKey 0x1B
    Send-PreviewKey 0x1B
    if ($TaskMenuOnly) {
        Show-TaskMenu (Find-Task 'diag_other_8.tgz')
        Assert-Preview ([bool](Find-Name '复制失败原因') -and !(Find-Name '从列表移除') -and !(Find-Name '归档原包…')) '历史失败任务提供原因，隐藏归档和移除'
        Send-PreviewKey 0x1B
        Show-TaskMenu (Find-Task 'diag_other_7.tgz')
        Assert-Preview ([bool](Find-Name '重试分析') -and !(Find-Name '打开报告')) '中断记录显示重试分析'
        Send-PreviewKey 0x1B
        Show-TaskMenu (Find-Task 'diag_other_6.tgz')
        Assert-Preview ([bool](Find-Name '打开日志目录') -and !(Find-Name '打开报告')) '客户端已解压记录提供结果目录'
        (Find-Name '复制').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
        Wait-Reanalysis { $item = Find-Id 'CopyLogDirectory'; $item -and $item.Current.IsEnabled -and $item.Current.HelpText -eq $outputs[6] } '客户端复制项使用本次解压结果'
        Send-PreviewKey 0x1B
        Send-PreviewKey 0x1B
        Show-TaskMenu (Find-Task 'iOS.zip')
        Assert-Preview ([bool](Find-Name '打开日志目录') -and !(Find-Name '打开报告')) '已解密任务提供日志目录'
        (Find-Name '复制').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
        Wait-Reanalysis { $item = Find-Id 'CopyLogDirectory'; $item -and $item.Current.IsEnabled -and $item.Current.HelpText -eq $mobileResult } '移动端复制实际解密结果目录'
        Send-PreviewKey 0x1B
        Send-PreviewKey 0x1B
        Show-TaskMenu (Find-Task 'retry.zip')
        Assert-Preview ([bool](Find-Name '重试下载') -and !(Find-Name '打开日志目录')) '云端缺少本地文件时提供重试下载'
        Send-PreviewKey 0x1B
        Stop-Preview
        Write-Output ($script:Checks -join [Environment]::NewLine)
        return
    }
    Assert-Preview ((Result-Rows $outputs[4]).Count -eq 1 -and (Result-Rows $outputs[5]).Count -eq 1) '不同目录同名包分别展示完整路径'
    Toggle-Element (Find-Id 'SelectionMode')
    $row = (Result-Rows $outputs[4])[0]
    $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $row.SetFocus()
    $scroll = (Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $scroll.SetScrollPercent(-1,40)
    Start-Sleep -Milliseconds 200
    # 底部反馈会改变视口高度；验证实际偏移，不把百分比随高度变化误判为滚动跳动。
    $offset = Scroll-Offset
    $locked = [IO.File]::Open($sources[4],[IO.FileMode]::Open,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
    try {
        Submit-Reanalysis $sources[4]
        Wait-Reanalysis { (Task-Count) -eq 10 -and (Result-Rows $outputs[4]).Count -eq 1 -and (Find-TaskPart (Result-Rows $outputs[4])[0] 'TaskStatus').Current.Name -eq '等待文件写入' } '重新分析等待阶段始终只显示一行'
        $selection = (Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
        Assert-Preview ($selection.Count -eq 1 -and (Find-TaskPart $selection[0] 'TaskInputIcon').Current.HelpText.Contains($outputs[4])) '选择迁移到同目录的新任务'
        $focused = [System.Windows.Automation.AutomationElement]::FocusedElement
        Assert-Preview ($focused -and (Find-TaskPart $focused 'TaskInputIcon').Current.HelpText.Contains($outputs[4])) '键盘焦点保留在替换后的结果行'
        $currentOffset = Scroll-Offset
        Assert-Preview ([Math]::Abs($currentOffset-$offset) -le 2) "替换与活动任务排序保留列表滚动位置：$offset → $currentOffset 像素"
        Submit-Reanalysis $sources[4]
        Assert-Preview ((Task-Count) -eq 10 -and (Result-Rows $outputs[4]).Count -eq 1) '连续请求活动日志包不新增展示记录'
        Save-Preview '01-waiting-single-row'
    } finally { $locked.Dispose() }
    Wait-Reanalysis { (Read-ReanalysisRecord $sources[4]).status -eq 'running' } '真实重新分析进入运行阶段'
    Assert-Preview ((Result-Rows $outputs[4]).Count -eq 1 -and (Task-Count) -eq 10) '运行阶段仍仅显示一行'
    Wait-Reanalysis { (Read-ReanalysisRecord $sources[4]).status -eq 'ok' -and (Find-TaskPart (Result-Rows $outputs[4])[0] 'TaskStatus').Current.Name -eq '未命中规则' } '成功结果覆盖当前行'
    Toggle-Element (Find-Id 'SelectionMode')
    Submit-Reanalysis $sources[5]
    Wait-Reanalysis { (Read-ReanalysisRecord $sources[5]).status -eq 'incomplete' -and (Find-TaskPart (Result-Rows $outputs[5])[0] 'TaskStatus').Current.Name -eq '分析失败' } '重新分析失败只展示本次失败'
    Assert-Preview ((Result-Rows $outputs[4]).Count -eq 1 -and (Result-Rows $outputs[5]).Count -eq 1 -and (Task-Count) -eq 10) '同名包状态独立，成功与失败均不产生第二行'
    Assert-Preview (!(Find-TaskPart (Result-Rows $outputs[5])[0] 'TaskAction')) '失败行不能打开旧成功报告'
    Save-Preview '02-failed-single-row'

    $before = (Read-ReanalysisRecord $sources[5]).time
    $core = Get-CimInstance Win32_Process -Filter "Name='ugreen-diag-core.exe'" | Where-Object { $_.ParentProcessId -eq $script:PreviewProcess.Id }
    if (!$core) { throw '未找到隔离测试实例的核心' }
    Stop-Process -Id $core.ProcessId
    Wait-Reanalysis { [bool](Find-Id 'RecoverService') } '核心中断提供恢复入口'
    Invoke-Element (Find-Id 'RecoverService')
    Wait-Reanalysis { !(Find-Id 'RecoverService') -and (Task-Count) -eq 10 } '核心恢复后仍按十个目录展示'
    Assert-Preview ((Result-Rows $outputs[5]).Count -eq 1 -and (Read-ReanalysisRecord $sources[5]).time -eq $before) '核心恢复不重复失败记录、不自动重跑'

    [IO.File]::Delete($sources[4])
    Show-TaskMenu (Result-Rows $outputs[4])[0]
    Invoke-Element (Find-Name '重新分析')
    Wait-Reanalysis { (Read-ReanalysisRecord $outputs[4]).status -eq 'ok' -and (Find-TaskPart (Result-Rows $outputs[4])[0] 'TaskName').Current.Name -eq 'diag_same' } '源包缺失后改为分析目录仍延续同一行'
    Assert-Preview ((Result-Rows $outputs[4]).Count -eq 1 -and (Task-Count) -eq 10) '压缩包与目录输入按结果路径合并'
    Show-TaskMenu (Result-Rows $outputs[4])[0]
    Invoke-Element (Find-Name '从列表移除')
    Wait-Reanalysis { (Result-Rows $outputs[4]).Count -eq 0 -and (Task-Count) -eq 9 } '移除当前结果后旧任务不重新出现'
    Assert-Preview ((Test-Path $outputs[4]) -and (Test-Path $sources[5])) '移除记录保留结果文件和另一个同名包'
    Invoke-Element (Find-Name '删除 diag_same.tgz')
    Invoke-Element (Find-Name '删除')
    Wait-Reanalysis { !(Test-Path $sources[5]) -and !(Test-Path $outputs[5]) -and (Task-Count) -eq 8 } '删除失败结果时同步移除折叠历史'
    [void](Open-Settings); Close-Settings
    Assert-Preview ((Result-Rows $outputs[4]).Count -eq 0 -and (Result-Rows $outputs[5]).Count -eq 0) '核验快照不会重新显示已移除或已删除结果'
    Stop-Preview
    Start-Preview $launchArgs
    Wait-Reanalysis { (Task-Count) -eq 8 } '重启继续遵守隐藏记录和已删除目录'
    Save-Preview '03-removed-and-deleted'
    Stop-Preview
    @{status='passed';checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();test_directory=$testRoot} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'reanalysis-results.json') -Encoding UTF8
    Write-Output "重新分析验收通过：$($script:Checks.Count) 项。"
} catch {
    $failure = $_
    try { if ($script:PreviewProcess -and !$script:PreviewProcess.HasExited) { Save-Preview 'failure' } } catch {}
    try { Stop-Preview } catch {}
    @{status='failed';error=$failure.Exception.Message;checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();test_directory=$testRoot} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'reanalysis-results.json') -Encoding UTF8
    throw $failure
}
