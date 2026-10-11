param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/orphan-outputs"
)

# 在新建 TEMP 目录验证真实核心任务的确认、取消和删除；不触碰正式配置、日志或自启。
# 复用现有 UIA 工具；隔离管道转发器只发送一次 enqueue，后续协议由真实核心处理。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
if ($boundary -lt 0) { throw '未找到界面验证工具的函数区' }
. ([scriptblock]::Create($helpers.Substring(0,$boundary))) $Executable $Output
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('ugreen-orphans-' + [guid]::NewGuid().ToString('N'))
$data = Join-Path $testRoot 'data'
$watch = Join-Path $testRoot 'watch'
$single = Join-Path $watch 'diag_directory-task'
$batch = Join-Path $watch 'DIAG_batch-directory'
$ordinary = Join-Path $watch 'ordinary'
foreach ($path in @($data,$watch,$single,$batch,$ordinary)) { [void][IO.Directory]::CreateDirectory($path) }
foreach ($path in @($single,$batch,$ordinary)) { [IO.File]::WriteAllText((Join-Path $path 'syslog'),'2026-10-08 ordinary diagnostic log') }
$config = @{watch_dirs=@($watch);monitor_enabled=$false;open_mode='none';close_to_tray=$false;autostart=$false;hotkey_enabled=$false;clean_enabled=$false;update_check=$false} | ConvertTo-Json
[IO.File]::WriteAllText((Join-Path $data 'config.json'),$config,(New-Object Text.UTF8Encoding $false))
$archive = Join-Path $testRoot 'diag_archive.tgz'
$fixture = @'
import io, tarfile, sys
with tarfile.open(sys.argv[1], 'w:gz') as archive:
    data = b'2026-10-08 ordinary diagnostic log\n'
    item = tarfile.TarInfo('log/syslog'); item.size = len(data)
    archive.addfile(item, io.BytesIO(data))
'@
python -c $fixture $archive
if ($LASTEXITCODE -ne 0) { throw '创建隔离日志包失败' }
$missingArchive = Join-Path $testRoot 'diag_missing-source.tgz'
$missingOutput = Join-Path $testRoot 'diag_missing-source'
Copy-Item -LiteralPath $archive -Destination $missingArchive

# 复制当前构建到隔离目录，转发器不伪造任务/报告/删除结果，也不修改交付目录。
$app = Join-Path $testRoot 'app'
[void][IO.Directory]::CreateDirectory($app)
Get-ChildItem -LiteralPath ([IO.Path]::GetDirectoryName($PreviewExe)) | ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination $app -Recurse }
$realCore = Join-Path $app 'actual-diag-core.exe'
Copy-Item -LiteralPath (Join-Path $app 'ugreen-diag-core.exe') -Destination $realCore
@{core=$realCore;paths=@($single,$batch,$archive,$missingArchive)} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $app 'seed.json') -Encoding UTF8
$forwarder = @'
package main
import ("bufio"; "encoding/json"; "fmt"; "os"; "os/exec"; "path/filepath"; "bytes")
func main() {
    executable, _ := os.Executable()
    content, err := os.ReadFile(filepath.Join(filepath.Dir(executable), "seed.json")); if err != nil { panic(err) }
    var seed struct { Core string; Paths []string }
    if err = json.Unmarshal(bytes.TrimPrefix(content, []byte{239,187,191}), &seed); err != nil { panic(err) }
    core := exec.Command(seed.Core, os.Args[1:]...); core.Stdout = os.Stdout; core.Stderr = os.Stderr
    input, err := core.StdinPipe(); if err != nil { panic(err) }
    if err = core.Start(); err != nil { panic(err) }
    scanner := bufio.NewScanner(os.Stdin); scanner.Buffer(make([]byte, 4096), 2*1024*1024)
    seeded := false
    for scanner.Scan() {
        line := scanner.Text(); if _, err = fmt.Fprintln(input, line); err != nil { break }
        var request struct { Method string }; json.Unmarshal([]byte(line), &request)
        if !seeded && request.Method == "initialize" {
            seeded = true
            if err = json.NewEncoder(input).Encode(map[string]any{"id":"orphan-test-seed", "method":"enqueue", "paths":seed.Paths}); err != nil { break }
        }
    }
    input.Close(); if err = core.Wait(); err != nil { os.Exit(1) }
}
'@
$forwarderPath = Join-Path $testRoot 'forwarder.go'
[IO.File]::WriteAllText($forwarderPath,$forwarder,(New-Object Text.UTF8Encoding $false))
go build -o (Join-Path $app 'ugreen-diag-core.exe') $forwarderPath
if ($LASTEXITCODE -ne 0) { throw '构建隔离管道转发器失败' }
$PreviewExe = Join-Path $app 'UGREEN-NasDiag.exe'

function Wait-Orphan([scriptblock]$Condition, [string]$Message) {
    $deadline = (Get-Date).AddSeconds(25)
    do { if (& $Condition) { Assert-Preview $true $Message; return }; Start-Sleep -Milliseconds 150 } while ((Get-Date) -lt $deadline)
    throw "超时：$Message"
}
function Open-DirectoryDelete([string]$Name) {
    Show-TaskMenu (Find-Task $Name)
    (Find-Name '删除文件…').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Start-Sleep -Milliseconds 200
    Assert-Preview ((Find-Id 'DeleteOutput') -and !(Find-Id 'DeleteSource') -and !(Find-Id 'DeleteBoth')) '目录任务菜单仅提供删除解压文件夹'
    Invoke-Element (Find-Id 'DeleteOutput')
}

try {
    Start-Preview "--data-dir `"$data`""
    Wait-Orphan { (Find-Id 'MonitorStatus').Current.Name -eq '自动监控：已暂停 · 1 个文件夹' } '隔离核心已就绪且监控暂停'
    Wait-Orphan { try { (Task-Count) -eq 4 -and (Find-TaskPart (Find-Task 'diag_directory-task') 'TaskInputIcon').Current.Name -eq '未命中规则' -and (Find-TaskPart (Find-Task 'DIAG_batch-directory') 'TaskInputIcon').Current.Name -eq '未命中规则' -and (Find-TaskPart (Find-Task 'diag_archive.tgz') 'TaskInputIcon').Current.Name -eq '未命中规则' -and (Find-TaskPart (Find-Task 'diag_missing-source.tgz') 'TaskInputIcon').Current.Name -eq '未命中规则' } catch { $false } } '真实核心通过 enqueue 分析两个目录和两个日志包'
    Remove-Item -LiteralPath (Join-Path $single 'report/report.html')
    Open-DirectoryDelete 'diag_directory-task'
    Assert-Preview ((Find-Id 'DeleteScope').Current.Name -eq '删除解压文件夹及报告。') '无源包目录确认只描述目录范围'
    Assert-Preview ((Find-Id 'DeletePaths').Current.Name -eq $single) '目录路径只列一次，不伪造源包'
    Assert-Preview ([bool](Find-Name '无源包时，删除后无法恢复。')) '无源包目录显示唯一副本提示'
    Save-Preview '01-directory-delete-confirm'
    Invoke-Element (Find-Name '取消')
    Assert-Preview (Test-Path -LiteralPath $single) '取消删除保留无源包和报告的目录'
    Open-DirectoryDelete 'diag_directory-task'
    Invoke-Element (Find-Name '删除')
    Wait-Orphan { !(Test-Path -LiteralPath $single) -and (Task-Count) -eq 3 } '确认后实际删除无源包和报告的目录任务'

    Remove-Item -LiteralPath $missingArchive
    Show-TaskMenu (Find-Task 'diag_missing-source.tgz')
    (Find-Name '删除文件…').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Start-Sleep -Milliseconds 200
    Invoke-Element (Find-Id 'DeleteBoth')
    Assert-Preview ((Find-Id 'DeletePaths').Current.Name -eq ($missingArchive + "（已不存在）`n" + $missingOutput)) '日志包任务确认标明源包已不存在并列出解压目录'
    Save-Preview '02-missing-source-confirm'
    Invoke-Element (Find-Name '取消')
    Assert-Preview (Test-Path -LiteralPath $missingOutput) '取消删除保留缺失源包任务的解压目录'
    Show-TaskMenu (Find-Task 'diag_missing-source.tgz')
    (Find-Name '删除文件…').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Start-Sleep -Milliseconds 200
    Invoke-Element (Find-Id 'DeleteBoth')
    Invoke-Element (Find-Name '删除')
    Wait-Orphan { !(Test-Path -LiteralPath $missingOutput) -and (Task-Count) -eq 2 } '源包消失后任务删除仍实际删除解压目录'

    Toggle-Element (Find-Id 'SelectionMode')
    Toggle-Element (Find-Id 'SelectAllTasks')
    foreach ($range in @('DeleteOutput','DeleteBoth')) {
        (Find-Id 'CleanupSelection').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
        Start-Sleep -Milliseconds 200
        Invoke-Element (Find-Id $range)
        $expectedPaths = @($batch,(Join-Path $testRoot 'diag_archive'))
        if ($range -eq 'DeleteBoth') { $expectedPaths += $archive }
        $actualPaths = (Find-Id 'DeletePaths').Current.Name -split "`n"
        Assert-Preview ((($actualPaths | Sort-Object) -join "`n") -eq (($expectedPaths | Sort-Object) -join "`n")) "混选删除范围准确且目录不重复：$range"
        Invoke-Element (Find-Name '取消')
        Assert-Preview ((Test-Path -LiteralPath $batch) -and (Test-Path -LiteralPath $archive)) "取消混选删除保留文件：$range"
    }
    (Find-Id 'CleanupSelection').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Start-Sleep -Milliseconds 200
    Invoke-Element (Find-Id 'DeleteSource')
    Assert-Preview ((Find-Id 'DeletePaths').Current.Name -eq $archive) '混选仅源包跳过目录任务'
    Assert-Preview ([bool](Find-Name '已跳过 1 项。')) '混选仅源包显示跳过数量'
    Save-Preview '03-mixed-source-confirm'
    Invoke-Element (Find-Name '删除')
    Wait-Orphan { !(Test-Path -LiteralPath $archive) -and (Task-Count) -eq 2 } '仅源包实际删除文件并保留两个解压结果'
    Assert-Preview (Test-Path -LiteralPath $batch) '混选仅源包保留解压目录'
    Send-PreviewKey 0x1B

    $withReport = Join-Path $watch 'diag_orphan-with-report'
    $withoutReport = Join-Path $watch '备注_DIAG_orphan-no-report'
    [void][IO.Directory]::CreateDirectory((Join-Path $withReport 'report'))
    [IO.File]::WriteAllText((Join-Path $withReport 'report/report.html'),'report')
    [void][IO.Directory]::CreateDirectory($withoutReport)
    [IO.File]::WriteAllText((Join-Path $withoutReport 'syslog'),'original log')
    [void](Open-Settings)
    Select-Section '自动监控'
    Invoke-Element (Find-Id 'CleanupWatchFolder')
    Assert-Preview ([bool](Find-Name '清理 3 个文件夹？')) '无源包目录和已登记的目录输入自身都列入清理'
    Save-Preview '04-orphan-cleanup-confirm'
    Invoke-Element (Find-Name '取消')
    Assert-Preview ((Test-Path -LiteralPath $withReport) -and (Test-Path -LiteralPath $withoutReport)) '取消清理保留有报告和无报告目录'
    Invoke-Element (Find-Id 'CleanupWatchFolder')
    Invoke-Element (Find-Name '清理')
    Wait-Orphan { !(Test-Path -LiteralPath $batch) -and !(Test-Path -LiteralPath $withReport) -and !(Test-Path -LiteralPath $withoutReport) } '确认清理实际删除三种无源包目录'
    Assert-Preview (Test-Path -LiteralPath $ordinary) '普通目录继续保留'
    Close-Settings
    Wait-Orphan { (Task-Count) -eq 1 } '目录清理移除缺失结果，保留监控目录外的解压结果'
    Save-Preview '05-cleanup-result'
    Stop-Preview
    @{status='passed';input_method='real-core-enqueue';drag_drop='not verified';checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();test_directory=$testRoot} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'orphan-outputs-results.json') -Encoding UTF8
    Write-Output "无源包目录验收通过：$($script:Checks.Count) 项；$($script:Screenshots.Count) 张截图。"
} catch {
    try { Save-Preview 'failure' } catch { }
    @{status='failed';error=$_.Exception.Message;checks=$script:Checks.ToArray();test_directory=$testRoot} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'orphan-outputs-results.json') -Encoding UTF8
    throw
} finally {
    if ($script:PreviewProcess -and !$script:PreviewProcess.HasExited) { $script:PreviewProcess.Kill(); [void]$script:PreviewProcess.WaitForExit(5000) }
    Write-Output "隔离测试数据：$testRoot"
}
