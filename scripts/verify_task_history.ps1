param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/history"
)

# 只在新建的 TEMP 目录写配置和处理记录；使用真实 WinUI 与 Go 核心核验历史展示。
# 不伪造任务事件，不打开报告；Explorer 仅打开本脚本的隔离目录。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
if ($boundary -lt 0) { throw '未找到界面验证工具的函数区' }
. ([scriptblock]::Create($helpers.Substring(0,$boundary))) $Executable $Output
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('ugreen-history-' + [guid]::NewGuid().ToString('N'))
$data = Join-Path $testRoot 'data'
[void][IO.Directory]::CreateDirectory($data)
$configPath = Join-Path $data 'config.json'
$processedPath = Join-Path $data 'processed.json'
$encoding = New-Object Text.UTF8Encoding $false
$config = @{watch_dirs=@();monitor_enabled=$false;recent_count=3;open_mode='both';close_to_tray=$false;autostart=$false;hotkey_enabled=$false;clean_enabled=$false;update_check=$false;floating_ball_enabled=$false}
[IO.File]::WriteAllText($configPath,($config | ConvertTo-Json),$encoding)
$records = @{}
$outputs = @{}
$extractionBase = [datetimeoffset]::Parse('2026-10-01T08:00:00+08:00').ToUnixTimeSeconds()
$processedBase = [datetimeoffset]::Parse('2026-10-09T08:00:00+08:00').ToUnixTimeSeconds()
for ($i=1; $i -le 8; $i++) {
    $outputPath = Join-Path $testRoot ('diag_history_{0:d2}' -f $i)
    $outputs[$i] = $outputPath
    [void][IO.Directory]::CreateDirectory((Join-Path $outputPath 'report'))
    [IO.File]::WriteAllText((Join-Path $outputPath 'syslog'),'ordinary diagnostic log',$encoding)
    if ($i -ne 7) { [IO.File]::WriteAllText((Join-Path $outputPath 'report/report.html'),'<html>historical report</html>',$encoding) }
    # 处理完成顺序与真实解压顺序相反，不能按 time 误选最近结果。
    $record = @{size=42;time=$processedBase-$i*60;status='ok';output_dir=$outputPath;extracted_at=$extractionBase+$i*60}
    if ($i -eq 1) { $record.Remove('extracted_at'); $record.time=$extractionBase+60 }
    if ($i -eq 2) { $record.Remove('output_dir') }
    $records[($outputPath + '.tgz').ToLowerInvariant()] = $record
}
# 同目录的直接分析记录覆盖来源，但继承档案记录的真实解压时间。
$records[$outputs[4].ToLowerInvariant()] = @{size=0;time=$processedBase+100;status='ok';output_dir=$outputs[4]}
foreach ($case in @('hidden','missing','file','protected')) {
    $path = Join-Path $testRoot ('diag_' + $case)
    if ($case -in @('hidden','protected')) { [void][IO.Directory]::CreateDirectory($path) }
    if ($case -eq 'file') { [IO.File]::WriteAllText($path,'ordinary file',$encoding) }
    $record = @{size=42;time=$processedBase+200;status='ok';output_dir=$path;extracted_at=$processedBase+200}
    if ($case -eq 'hidden') { $record.hidden=$true }
    if ($case -eq 'protected') { $record.time=0; $record.Remove('status') }
    $records[($path + '.tgz').ToLowerInvariant()] = $record
}
# 使用未挂载盘符验证“暂不可访问”，不修改磁盘或映射网络盘。
$usedDrives = [IO.DriveInfo]::GetDrives().Name
$offlineDrive = @('Z','Y','X','W','V','U') | Where-Object { ($_ + ':\') -notin $usedDrives } | Select-Object -First 1
if (!$offlineDrive) { throw '未找到隔离断盘测试可用的未挂载盘符' }
$offlineOutput = $offlineDrive + ':\diag_history_offline'
$records[($offlineOutput + '.tgz').ToLowerInvariant()] = @{size=42;time=$extractionBase-60;status='ok';output_dir=$offlineOutput;extracted_at=$extractionBase-60}
[IO.File]::WriteAllText($processedPath,($records | ConvertTo-Json -Depth 5),$encoding)
$originalProcessed = [IO.File]::ReadAllText($processedPath)
$explorer = New-Object -ComObject Shell.Application

function Wait-History([scriptblock]$Condition, [string]$Message) {
    $deadline = (Get-Date).AddSeconds(25)
    do { if (& $Condition) { Assert-Preview $true $Message; return }; Start-Sleep -Milliseconds 150 } while ((Get-Date) -lt $deadline)
    throw "超时：$Message"
}
function History-Items {
    $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::ListItem)
    return (Find-Id 'TaskList').FindAll([System.Windows.Automation.TreeScope]::Children,$condition)
}
function History-Names {
    return @(History-Items | ForEach-Object { (Find-TaskPart $_ 'TaskName').Current.Name })
}
function Assert-HistoryOrder([string[]]$Names, [string]$Message) {
    Assert-Preview (((History-Names) -join '|') -eq ($Names -join '|')) $Message
}
function Read-HistoryConfig { Get-Content -LiteralPath $configPath -Raw -Encoding UTF8 | ConvertFrom-Json }
function Read-HistoryRecord([string]$Source) {
    $stored = Get-Content -LiteralPath $processedPath -Raw -Encoding UTF8 | ConvertFrom-Json
    return ($stored.PSObject.Properties | Where-Object { $_.Name -ieq $Source } | Select-Object -First 1).Value
}
function Set-HistorySort([string]$Value) {
    Set-SettingsChoice 'SortOrder' $Value
}
function Refresh-HistoryWindow {
    [void](Open-Settings)
    Close-Settings
}

try {
    Start-Preview "--data-dir `"$data`""
    Wait-History { (Task-Count) -eq 9 } '启动默认展示全部有效结果，旧recent_count不截断列表'
    Assert-Preview (!(Find-Id 'HistoryToggle')) '移除查看全部及收起入口'
    $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($PreviewExe).ProductVersion -replace '\+.*$',''
    $expectedTitle = 'NAS诊断助手 v' + $version
    Assert-Preview ($script:Root.Current.Name -eq $expectedTitle -and (Find-Id 'MainTitleBar').Current.Name -eq $expectedTitle) '原生窗口标题与可见标题显示实际程序版本'
    Assert-HistoryOrder @('diag_history_08.tgz','diag_history_07.tgz','diag_history_06.tgz','diag_history_05.tgz','diag_history_04','diag_history_03.tgz','diag_history_02.tgz','diag_history_01.tgz','diag_history_offline.tgz') '先核验去重，再按解压时间排序全部有效结果'
    (Find-Task 'diag_history_08.tgz').SetFocus()
    Assert-Preview ((Find-TaskPart (Find-Task 'diag_history_08.tgz') 'TaskAction').Current.Name -eq '打开报告 diag_history_08.tgz') '旧记录的最新成功报告按现有归属规则恢复可用'
    Assert-Preview ((Find-TaskPart (Find-Task 'diag_history_07.tgz') 'TaskStatus').Current.Name -eq '报告不存在') '报告缺失仍保留存在的解压目录'
    Save-Preview '01-first-batch'
    Assert-Preview ([IO.File]::ReadAllText($processedPath) -eq $originalProcessed) '恢复历史只读取记录，不自动分析或改写处理状态'
    Assert-Preview (@($explorer.Windows() | Where-Object { try { $_.Document.Folder.Self.Path.StartsWith($testRoot+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase) } catch { $false } }).Count -eq 0) '恢复历史即使配置为完成后打开，也不自动打开历史目录'
    Set-LogExpanded $true
    $log = (Find-Id 'RunLog').GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
    Assert-Preview (!$log.Contains('开始分析') -and !$log.Contains('解压失败')) '历史恢复不重新分析或重放失败告警'
    Set-LogExpanded $false

    Wait-History { (Task-Count) -eq 9 } '默认包含八个目录与暂不可访问记录，排除隐藏、缺失、文件和保护占位记录'
    $offline = Find-Task 'diag_history_offline.tgz'
    $offline.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
    Assert-Preview ((Find-TaskPart $offline 'TaskStatus').Current.Name -eq '暂不可访问') '未挂载磁盘保留历史并准确提示暂不可访问'
    $legacy = Find-Task 'diag_history_01.tgz'
    $legacyDetail = (Find-TaskPart $legacy 'TaskTime').Current.HelpText
    Assert-Preview ($legacyDetail.Contains('处理时间：') -and !$legacyDetail.Contains('解压时间：')) '旧记录明确标注处理时间回退'
    $latest = Find-Task 'diag_history_08.tgz'
    $latestDetail = (Find-TaskPart $latest 'TaskInputIcon').Current.HelpText
    Assert-Preview ($latestDetail.Contains($outputs[8]) -and $latestDetail.Contains('解压时间：2026-10-01 08:08:00')) '历史完整路径与真实解压时间可通过悬停和可访问说明读取'
    Assert-Preview (@(History-Names | Where-Object { $_ -like 'diag_history_04*' }).Count -eq 1) '压缩包与目录分析记录按输出目录合并'
    Save-Preview '02-all-history'

    [void](Open-Settings)
    Set-CompletionSetting '不自动打开'
    Wait-History { (Read-HistoryConfig).open_mode -eq 'none' } '后续手动分析使用不自动打开设置'
    Assert-Preview (!(Find-Id 'RecentCount')) '常规设置移除最近记录数量'
    Assert-Preview ((Read-HistoryConfig).recent_count -eq 3) '保存其它设置保留旧recent_count值'
    Set-HistorySort '最新在后'
    Wait-History { (Read-HistoryConfig).recent_sort -eq 'old' } '沿用正反排序设置'
    Save-Preview '03-history-settings'
    Close-Settings
    Wait-History { (Task-Count) -eq 9 } '排序后首批覆盖全部九条有效记录'
    Assert-HistoryOrder @('diag_history_offline.tgz','diag_history_01.tgz','diag_history_02.tgz','diag_history_03.tgz','diag_history_04','diag_history_05.tgz','diag_history_06.tgz','diag_history_07.tgz','diag_history_08.tgz') '最新在后按完整有效记录正序浏览'
    Stop-Preview
    Start-Preview "--data-dir `"$data`""
    Wait-History { (Task-Count) -eq 9 } '重启从首批开始，旧数量不参与WinUI展示'
    Assert-Preview ((Read-HistoryConfig).recent_count -eq 3) '重启保留旧配置值'

    # 核验刷新不重建容器、不清除选择，并保留现有列表滚动位置。
    Wait-History { (Task-Count) -eq 9 } '默认列表支持真实滚动'
    Toggle-Element (Find-Id 'SelectionMode')
    $selected = Find-Task 'diag_history_04'
    $selected.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $selectedId = $selected.GetRuntimeId() -join ','
    $scroll = (Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    Assert-Preview ($scroll.Current.VerticallyScrollable) '全部历史超过视口，使用实际纵向滚动核验'
    $scroll.SetScrollPercent(-1,40)
    Start-Sleep -Milliseconds 200
    $offset = $scroll.Current.VerticalScrollPercent
    Refresh-HistoryWindow
    $selection = (Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
    Assert-Preview ($selection.Count -eq 1 -and ($selection[0].GetRuntimeId() -join ',') -eq $selectedId -and [Math]::Abs($scroll.Current.VerticalScrollPercent-$offset) -le 1) '窗口后台刷新保留任务对象、选择和滚动位置'
    Toggle-Element (Find-Id 'SelectionMode')
    Show-TaskMenu (Find-Task 'diag_history_08.tgz')
    Invoke-Element (Find-Name '从列表移除')
    Wait-History { (Read-HistoryRecord ($outputs[8]+'.tgz')).hidden -eq $true } '移除任务持久保存输出目录隐藏标记'
    Wait-History { (Task-Count) -eq 8 -and (History-Names) -notcontains 'diag_history_08.tgz' } '移除后的列表不恢复旧行'
    Stop-Preview
    Start-Preview "--data-dir `"$data`""
    Wait-History { (Task-Count) -eq 8 } '隐藏后重启保留其余全部记录'
    Assert-Preview ((History-Names) -notcontains 'diag_history_08.tgz') '手动隐藏跨重启保留'
    Wait-History { (Task-Count) -eq 8 } '默认浏览全部同样遵守隐藏标记'
    Assert-Preview ((History-Names) -notcontains 'diag_history_08.tgz') '刷新不恢复被隐藏结果'

    # 从真实右键分析入口重新分析隐藏目录的日志包，核验取消隐藏和真实时间更新。
    $reanalyzedSource = $outputs[8] + '.tgz'
    $archiveFixture = @'
import io, tarfile, sys
with tarfile.open(sys.argv[1], 'w:gz') as archive:
    content = b'ordinary diagnostic log\n'
    entry = tarfile.TarInfo('syslog'); entry.size = len(content)
    archive.addfile(entry, io.BytesIO(content))
'@
    python -c $archiveFixture $reanalyzedSource
    if ($LASTEXITCODE -ne 0) { throw '创建隐藏结果重新分析的隔离包失败' }
    $second = Start-Process -FilePath $PreviewExe -ArgumentList "--data-dir `"$data`" --shell-analyze `"$reanalyzedSource`"" -PassThru -WindowStyle Hidden
    Assert-Preview ($second.WaitForExit(10000)) '重新分析入口转交现有实例'
    Wait-History { $rec = Read-HistoryRecord $reanalyzedSource; $rec.status -eq 'ok' -and !$rec.hidden -and $rec.extracted_at -gt $processedBase -and (History-Names) -contains 'diag_history_08.tgz' } '再次成功分析解除隐藏并保存新的真实解压时间'
    Assert-Preview ((Task-Count) -eq 9 -and @(History-Names | Where-Object { $_ -eq 'diag_history_08.tgz' }).Count -eq 1) '隐藏目录重新分析后只显示最新一个结果'

    # 删除有效目录后移除对应行，去重记录不删除。
    $deletePath = [IO.Path]::GetFullPath($outputs[7])
    if (!$deletePath.StartsWith([IO.Path]::GetFullPath($testRoot)+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase)) { throw '隔离删除路径越界' }
    [IO.Directory]::Delete($deletePath,$true)
    Refresh-HistoryWindow
    Wait-History { (Task-Count) -eq 8 -and (History-Names) -notcontains 'diag_history_07.tgz' } '目录删除后保留其余八条有效结果'
    Assert-Preview ([bool](Read-HistoryRecord ($outputs[7]+'.tgz'))) '缺失目录只移出列表，处理记录继续用于去重'
    Assert-HistoryOrder @('diag_history_offline.tgz','diag_history_01.tgz','diag_history_02.tgz','diag_history_03.tgz','diag_history_04','diag_history_05.tgz','diag_history_06.tgz','diag_history_08.tgz') '删除后保持其余有效记录的完整顺序'
    Wait-History { (Task-Count) -eq 8 -and (History-Names) -notcontains 'diag_history_07.tgz' } '刷新全部记录不恢复已删除目录'
    $processedAfterDelete = [IO.File]::ReadAllText($processedPath)
    Stop-Preview
    Start-Preview "--data-dir `"$data`""
    Wait-History { (Task-Count) -eq 8 -and (History-Names) -notcontains 'diag_history_07.tgz' } '删除输出后重新启动不恢复旧记录'
    Assert-Preview ((Task-Count) -eq 8) '删除输出后重启保持有效记录和顺序'
    Assert-Preview ([IO.File]::ReadAllText($processedPath) -eq $processedAfterDelete) '删除输出后的重启核验不改写原处理记录'

    Show-TaskMenu (Find-Task 'diag_history_06.tgz')
    Invoke-Element (Find-Name '打开解压目录')
    Wait-History { @($explorer.Windows() | Where-Object { try { $_.Document.Folder.Self.Path -ieq $outputs[6] } catch { $false } }).Count -gt 0 } '源包已不存在仍能打开历史解压目录'
    foreach ($window in @($explorer.Windows())) {
        try { if ($window.Document.Folder.Self.Path -ieq $outputs[6]) { $window.Quit() } } catch {}
    }
    Save-Preview '04-hidden-and-missing'

    # 内部保留历史与本次失败，界面只显示当前失败；核心恢复不重跑、不显示旧历史行。
    $failedSource = $outputs[6] + '.tgz'
    [IO.File]::WriteAllBytes($failedSource,(New-Object byte[] 32))
    Show-TaskMenu (Find-Task 'diag_history_06.tgz')
    Invoke-Element (Find-Name '重新分析')
    Wait-History { (Task-Count) -eq 8 -and (Find-Name '删除 diag_history_06.tgz') -and @(History-Names | Where-Object { $_ -eq 'diag_history_06.tgz' }).Count -eq 1 } '重新分析失败只显示本次失败，同目录不重复展示'
    $core = Get-CimInstance Win32_Process -Filter "Name='ugreen-diag-core.exe'" | Where-Object { $_.ParentProcessId -eq $script:PreviewProcess.Id }
    if (!$core) { throw '未找到本测试前端的分析核心' }
    Stop-Process -Id $core.ProcessId
    Wait-History { [bool](Find-Id 'RecoverService') } '重新分析失败后提供核心恢复入口'
    Invoke-Element (Find-Id 'RecoverService')
    Wait-History { !(Find-Id 'RecoverService') -and (Task-Count) -eq 8 } '核心恢复后仍按目录展示，不重复加载历史'
    Assert-Preview (@(History-Names | Where-Object { $_ -eq 'diag_history_06.tgz' }).Count -eq 1 -and (Read-HistoryRecord $failedSource).status -eq 'incomplete') '同目录只显示本次失败，恢复不自动重跑'
    Save-Preview '05-core-history-recovery'
    Stop-Preview

    # 真实分批专项仍使用本脚本的独立数据目录；仅在用户允许桌面验收时执行整个脚本。
    $batchRecords = @{}
    for ($i=1; $i -le 101; $i++) {
        $batchPath = Join-Path $testRoot ('diag_batch_{0:d3}' -f $i)
        [void][IO.Directory]::CreateDirectory($batchPath)
        $batchRecords[($batchPath+'.tgz').ToLowerInvariant()] = @{size=42;time=$processedBase+$i;status='ok';output_dir=$batchPath;extracted_at=$processedBase+$i}
    }
    [IO.File]::WriteAllText($processedPath,($batchRecords | ConvertTo-Json -Depth 5),$encoding)
    Start-Preview "--data-dir `"$data`""
    Wait-History { (Task-Count) -eq 50 } '101条记录启动仅加载首批50条'
    Toggle-Element (Find-Id 'SelectionMode')
    Assert-Preview ((Find-Id 'SelectAllTasks').Current.Name -eq '全选已加载记录') '全选无障碍名称明确只操作已加载记录'
    Toggle-Element (Find-Id 'SelectAllTasks')
    $selectionPattern = (Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern)
    Assert-Preview ($selectionPattern.Current.GetSelection().Count -eq 50) '全选只选择首批50条'
    $scroll = (Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $scroll.SetScrollPercent(-1,100)
    Wait-History { (Task-Count) -eq 100 } '滚到底部自动追加50条'
    Assert-Preview ($selectionPattern.Current.GetSelection().Count -eq 50) '追加记录不会自动加入原全选'
    $scroll.SetScrollPercent(-1,100)
    Wait-History { (Task-Count) -eq 101 } '最后一批仅追加剩余一条'
    $scroll.SetScrollPercent(-1,100)
    Refresh-HistoryWindow
    Wait-History { (Task-Count) -eq 101 } '普通刷新和末尾滚动不重置范围或重复追加'
    Save-Preview '06-scroll-batches'
    Stop-Preview
    Start-Preview "--data-dir `"$data`""
    Wait-History { (Task-Count) -eq 50 } '重启不恢复会话批次，从首批重新展示'
    Stop-Preview

    # 同SN同类型折叠仍使用上述隔离输出；本段只核验界面，不打开报告或执行删除。
    foreach ($record in $batchRecords.Values) { $record.device_serial = 'FOLD-TEST' }
    $foldConfig = Read-HistoryConfig
    $foldConfig.recent_sort = 'new'
    [IO.File]::WriteAllText($configPath,($foldConfig | ConvertTo-Json -Depth 6),$encoding)
    [IO.File]::WriteAllText($processedPath,($batchRecords | ConvertTo-Json -Depth 5),$encoding)
    Start-Preview "--data-dir `"$data`""
    Wait-History { (Task-Count) -eq 1 } '同SN同类型101份日志默认只显示最新普通行'
    $anchor = Find-Task 'diag_batch_101.tgz'
    $anchorId = $anchor.GetRuntimeId() -join ','
    $bounds = $script:Root.Current.BoundingRectangle
    $fold = Find-TaskPart $anchor 'TaskRelatedHistory'
    Assert-Preview ($fold.Current.Name.Contains('共 101 份') -and $fold.Current.Name.Contains('展开历史日志')) '代表行份数包括尚未加载历史，入口具有明确读屏说明'
    Assert-Preview (!$fold.Current.IsOffscreen -and $fold.Current.BoundingRectangle.Width -gt 0 -and $fold.Current.BoundingRectangle.Right -le $anchor.Current.BoundingRectangle.Right) '份数入口完整显示在普通日志行内'
    Invoke-Element $fold
    Wait-History { (Task-Count) -eq 51 } '点击份数首次只展开50份旧日志'
    Assert-Preview (($script:Root.Current.BoundingRectangle.Width -eq $bounds.Width) -and ($script:Root.Current.BoundingRectangle.Height -eq $bounds.Height)) '展开历史不放大主窗口'
    Assert-Preview (((Find-Task 'diag_batch_101.tgz').GetRuntimeId() -join ',') -eq $anchorId) '展开不重建最新行容器'
    Assert-Preview ((Find-TaskPart (Find-Task 'diag_batch_100.tgz') 'TaskName').Current.BoundingRectangle.Left -eq (Find-TaskPart (Find-Task 'diag_batch_101.tgz') 'TaskName').Current.BoundingRectangle.Left) '旧日志与代表行同级平铺，名称左边缘对齐'
    Toggle-Element (Find-Id 'SelectionMode')
    $child = Find-Task 'diag_batch_100.tgz'
    $child.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $child.SetFocus()
    Invoke-Element (Find-TaskPart (Find-Task 'diag_batch_101.tgz') 'TaskRelatedHistory')
    Wait-History { (Task-Count) -eq 1 } '再次点击份数收起历史'
    $selectionPattern = (Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern)
    Assert-Preview ($selectionPattern.Current.GetSelection().Count -eq 0) '收起清除隐藏行选择，不转交给最新日志'
    Assert-Preview ([System.Windows.Automation.AutomationElement]::FocusedElement.Current.AutomationId -eq 'TaskRelatedHistory') '收起后键盘焦点回到份数按钮'
    Toggle-Element (Find-Id 'SelectionMode')
    Invoke-Element (Find-TaskPart (Find-Task 'diag_batch_101.tgz') 'TaskRelatedHistory')
    Wait-History { (Task-Count) -eq 51 } '再次展开复用已加载范围'
    $scroll = (Find-Id 'TaskList').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $scroll.SetScrollPercent(-1,100)
    Wait-History { (Task-Count) -eq 101 } '浏览展开区段末尾追加其余50份历史'
    Refresh-HistoryWindow
    Wait-History { (Task-Count) -eq 101 } '后台刷新保留展开范围，不重复追加'
    Save-Preview '07-related-latest-expanded'
    Stop-Preview
    Start-Preview "--data-dir `"$data`""
    Wait-History { (Task-Count) -eq 1 } '重启恢复最新一份，展开状态不持久化'
    Stop-Preview
    @{status='passed';checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();test_directory=$testRoot;version=$version} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'history-results.json') -Encoding UTF8
    Write-Output "历史记录验收通过：$($script:Checks.Count) 项；$($script:Screenshots.Count) 张截图。"
} catch {
    $failure = $_
    Write-Output $failure.ScriptStackTrace
    try { Write-Output ('当前可访问任务：' + ((History-Items | ForEach-Object { $_.Current.Name + ' / ' + $_.Current.BoundingRectangle.ToString() }) -join '; ')) } catch {}
    try { Save-Preview 'failed-check' } catch {}
    @{status='failed';error=$failure.Exception.Message;checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();test_directory=$testRoot} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'history-results.json') -Encoding UTF8
    throw $failure
} finally {
    if ($explorer) {
        foreach ($window in @($explorer.Windows())) { try { if ($window.Document.Folder.Self.Path -ieq $outputs[6]) { $window.Quit() } } catch {} }
    }
    if ($script:PreviewProcess -and !$script:PreviewProcess.HasExited) { $script:PreviewProcess.Kill(); [void]$script:PreviewProcess.WaitForExit(5000) }
    Write-Output "隔离验证数据：$testRoot"
}
