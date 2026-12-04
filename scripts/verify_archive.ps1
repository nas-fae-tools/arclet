param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/archive"
)

# 真实 WinUI、核心与单实例转交。所有源包、记录和目录由本脚本新建，正式菜单及用户数据不变。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
. ([scriptblock]::Create($helpers.Substring(0, $boundary))) $Executable $Output
if (Get-NetTCPConnection -LocalPort 53217 -State Listen -ErrorAction SilentlyContinue) { throw '请等已有实例退出后运行隔离归档验收，不关闭用户实例。' }
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('ugreen-archive-' + [guid]::NewGuid().ToString('N'))
$data = Join-Path $testRoot 'data'
$archive = Join-Path $testRoot '归档'
# 源包位于工作区，归档位于 TEMP；不同卷时同时覆盖真实跨卷复制。
$packages = Join-Path ([IO.Path]::GetFullPath("$PSScriptRoot/../dev-data")) ('archive-sources-' + [guid]::NewGuid().ToString('N'))
foreach ($dir in @($data, $archive, $packages)) { [void][IO.Directory]::CreateDirectory($dir) }
$config = @{watch_dirs=@();archive_dir=$archive;open_mode='none';close_to_tray=$false;autostart=$false;
    hotkey_enabled=$false;clean_enabled=$false;update_check=$false;monitor_enabled=$false;floating_ball_enabled=$false}
[IO.File]::WriteAllText((Join-Path $data 'config.json'), ($config | ConvertTo-Json), (New-Object System.Text.UTF8Encoding))
$fixture = @'
import io,json,tarfile,sys,pathlib
root=pathlib.Path(sys.argv[1])
for name,sn in [('diag_DEVICE123_1700000000.tgz','DEVICE123'),('改名 原包.tar.gz','RAW123'),('diag_BATCH_1700000001.tgz','BATCH'),('diag_BATCH_1700000002.tgz','BATCH'),('diag_RETRY_1700000000.tgz','RETRY'),('diag_SETUP_1700000000.tgz','SETUP')]:
    with tarfile.open(root/name,'w:gz') as package:
        for p,b in [('logs/sysinfo.json',json.dumps({'sn':sn}).encode()),('var/log/messages',b'2026-10-11 15:00:00 ordinary diagnostic log\n')]:
            info=tarfile.TarInfo(p);info.size=len(b);package.addfile(info,io.BytesIO(b))
(root/'diag_RETRY_1700000000').write_text('block output directory')
(root/'diag_BROKEN_1700000000.tgz').write_bytes(b'broken')
'@
$OutputEncoding = New-Object System.Text.UTF8Encoding
$fixture | python -X utf8 - $packages
if ($LASTEXITCODE -ne 0) { throw '创建归档验收样本失败' }

function Wait-Archive([scriptblock]$Check, [string]$Message) {
    $deadline = (Get-Date).AddSeconds(25)
    do { try { if (& $Check) { return } } catch { }; Start-Sleep -Milliseconds 150 } while ((Get-Date) -lt $deadline)
    throw $Message
}
function Shell-Input([string]$Option, [string]$Path) {
    $p = Start-Process -FilePath $PreviewExe -ArgumentList "--data-dir `"$data`" $Option `"$Path`"" -WindowStyle Hidden -PassThru
    if (!$p.WaitForExit(10000) -or $p.ExitCode -ne 0) { throw "右键转交失败：$Option" }
}
function Wait-ArchiveConfirm {
    Wait-Archive { $button = Find-Name '归档'; $button -and $button.Current.IsEnabled } '归档确认未出现'
}
function Wait-Archived([string]$Name) {
    Wait-Archive {
        if (Find-Id 'SelectAllTasks') {
            $stored = Get-Content -LiteralPath (Join-Path $data 'processed.json') -Raw -Encoding UTF8 | ConvertFrom-Json
            return [bool]($stored.PSObject.Properties.Value | Where-Object { $_.archive.completed -and (Split-Path $_.archive.original -Leaf) -eq $Name })
        }
        return (Find-ArchiveAction (Find-Task $Name)).Current.Name.StartsWith('已归档')
    } "任务未显示已归档：$Name"
}
$sourceLock = $null
try {
    Start-Preview "--data-dir `"$data`""
    Shell-Input '--shell-analyze' (Join-Path $packages 'diag_DEVICE123_1700000000.tgz')
    Wait-Archive { (Find-ArchiveAction (Find-Task 'diag_DEVICE123_1700000000.tgz')).Current.IsEnabled } '成功任务未启用菜单归档操作'
    $source = Join-Path $packages 'diag_DEVICE123_1700000000.tgz'
    $report = Join-Path $packages 'diag_DEVICE123_1700000000/report/report.html'
    $before = [Convert]::ToBase64String([IO.File]::ReadAllBytes($report))
    [void][PreviewWindowNative]::SetWindowPos($script:MainHandle,[IntPtr]::Zero,60,60,560,400,0x0040)
    Start-Sleep -Milliseconds 300
    $button = Find-ArchiveAction (Find-Task 'diag_DEVICE123_1700000000.tgz')
    $listRect = (Find-Id 'TaskList').Current.BoundingRectangle
    $buttonRect = $button.Current.BoundingRectangle
    Assert-Preview ($button.Current.Name -eq '归档原包…' -and $button.Current.IsEnabled) '菜单归档具有明确文案且可执行'
    Assert-Preview (!$button.Current.IsOffscreen -and $buttonRect.Width -gt 0) '最小窗口可以访问更多中的归档菜单'
    Save-Preview '01-archive-row-minimum'
    Invoke-Element $button
    Wait-ArchiveConfirm
    Assert-Preview (Test-Path -LiteralPath $source) '确认前保留原包'
    Save-Preview '02-archive-confirm'
    Invoke-Element (Find-Name '取消')
    Start-Sleep -Milliseconds 300
    Assert-Preview (Test-Path -LiteralPath $source) '取消确认不移动原包'
    # 关闭确认框后先把焦点交回任务行，再发送真实右键，避免点到尚未退场的确认层。
    [void][PreviewWindowNative]::SetForegroundWindow($script:MainHandle)
    $task = Find-Task 'diag_DEVICE123_1700000000.tgz'
    $task.SetFocus()
    Start-Sleep -Milliseconds 250
    $taskRect = $task.Current.BoundingRectangle
    [void][PreviewWindowNative]::MovePointer([int]($taskRect.Left+60),[int]($taskRect.Top+$taskRect.Height/2))
    [PreviewWindowNative]::mouse_event(8,0,0,0,[UIntPtr]::Zero)
    [PreviewWindowNative]::mouse_event(16,0,0,0,[UIntPtr]::Zero)
    Wait-Archive { Find-Name '归档原包…' } '任务右键归档菜单未出现'
    Invoke-Element (Find-Name '归档原包…')
    Wait-ArchiveConfirm
    Assert-Preview (Test-Path -LiteralPath $source) '任务右键使用同一确认并保留原包'
    Invoke-Element (Find-Name '取消')
    $button = Find-ArchiveAction (Find-Task 'diag_DEVICE123_1700000000.tgz')
    $button.SetFocus(); Send-PreviewKey 0x20
    Wait-ArchiveConfirm
    # 只锁定本脚本原包，真实触发删除失败；完整副本落盘后由同一行内入口继续清理。
    $sourceLock = New-Object IO.FileStream $source,([IO.FileMode]::Open),([IO.FileAccess]::Read),([IO.FileShare]::Read)
    Invoke-Element (Find-Name '归档')
    Wait-Archive { (Find-Id 'PreviewFeedback').Current.Name.Contains('删除原包失败') -and (Find-ArchiveAction (Find-Task 'diag_DEVICE123_1700000000.tgz')).Current.IsEnabled } '删除失败未反馈原因或未恢复继续归档按钮'
    $pending = (Get-Content -LiteralPath (Join-Path $data 'processed.json') -Raw -Encoding UTF8 | ConvertFrom-Json).PSObject.Properties.Value | Where-Object { $_.archive.original -eq $source }
    Assert-Preview (!$pending.archive.completed -and (Test-Path -LiteralPath $source) -and (Test-Path -LiteralPath $pending.archive.path)) '删除失败保留原包、完整副本和未完成记录'
    Save-Preview '03-archive-pending'
    $sourceLock.Dispose(); $sourceLock = $null
    Invoke-Element (Find-ArchiveAction (Find-Task 'diag_DEVICE123_1700000000.tgz'))
    Wait-ArchiveConfirm
    Invoke-Element (Find-Name '归档')
    Wait-Archived 'diag_DEVICE123_1700000000.tgz'
    Assert-Preview (!(Test-Path -LiteralPath $source)) '完成后移除原包'
    Assert-Preview ($before -eq [Convert]::ToBase64String([IO.File]::ReadAllBytes($report))) '归档保留报告原始内容'
    $record = (Get-Content -LiteralPath (Join-Path $data 'processed.json') -Raw -Encoding UTF8 | ConvertFrom-Json).PSObject.Properties.Value | Where-Object { $_.archive.original -eq $source }
    Assert-Preview ($record.archive.completed -and (Test-Path -LiteralPath $record.archive.path)) '完整副本与完成记录已保存'
    Assert-Preview ($record.archive.path -eq $pending.archive.path) '继续归档复用完整副本，不重复复制'
    Assert-Preview ((Split-Path (Split-Path $record.archive.path) -Leaf) -match '^DEVICE123_\d{8}_\d{6}$') '子目录采用设备序列号与归档时间'
    Assert-Preview (!(Find-ArchiveAction (Find-Task 'diag_DEVICE123_1700000000.tgz')).Current.IsEnabled) '已归档按钮禁用并显示完成状态'
    $archivedButton = Find-ArchiveAction (Find-Task 'diag_DEVICE123_1700000000.tgz')
    Assert-Preview ($archivedButton.Current.Name -eq '已归档' -and $archivedButton.Current.HelpText.Contains('归档位置')) '已归档菜单保留完成状态及实际位置'
    Verify-Tooltip $archivedButton $archivedButton.Current.HelpText 'icon-archived-tooltip'
    Save-Preview '03-archived'

    Send-PreviewKey 0x1B
    Shell-Input '--shell-archive' (Join-Path $packages '改名 原包.tar.gz')
    Wait-ArchiveConfirm
    Save-Preview '04-shell-archive'
    Invoke-Element (Find-Name '归档')
    Wait-Archive { !(Test-Path -LiteralPath (Join-Path $packages '改名 原包.tar.gz')) } '右键未分析原包归档失败'
    Start-Sleep -Milliseconds 300
    Assert-Preview ((Task-Count) -eq 1) '未分析包归档不生成分析任务'

    foreach ($name in @('diag_BATCH_1700000001.tgz','diag_BATCH_1700000002.tgz','diag_RETRY_1700000000.tgz','diag_BROKEN_1700000000.tgz')) { Shell-Input '--shell-analyze' (Join-Path $packages $name) }
    Wait-Archive { (Find-ArchiveAction (Find-Task 'diag_BATCH_1700000002.tgz')).Current.IsEnabled } '批量任务未完成'
    Wait-Archive { (Find-Task 'diag_RETRY_1700000000.tgz').Current.Name.Length -gt 0 } '失败任务未出现'
    Assert-Preview (!(Find-ArchiveAction (Find-Task 'diag_RETRY_1700000000.tgz'))) '等待重试的失败任务不显示归档'
    Wait-Archive { (Find-TaskPart (Find-Task 'diag_BROKEN_1700000000.tgz') 'TaskStatus').Current.Name -eq '分析失败' } '损坏包未显示失败状态'
    Assert-Preview (!(Find-ArchiveAction (Find-Task 'diag_BROKEN_1700000000.tgz'))) '损坏包只显示删除，不显示归档'
    Send-PreviewKey 0x1B
    Toggle-Element (Find-Id 'SelectionMode')
    (Find-Task 'diag_BROKEN_1700000000.tgz').GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Assert-Preview (!(Find-Id 'ArchiveSelection').Current.IsEnabled) '只选择失败包时批量归档禁用'
    foreach ($name in @('diag_BATCH_1700000001.tgz','diag_BATCH_1700000002.tgz')) {
        (Find-Task $name).GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).AddToSelection()
    }
    Save-Preview '05-archive-batch-toolbar'
    Invoke-Element (Find-Id 'ArchiveSelection')
    Wait-ArchiveConfirm
    Invoke-Element (Find-Name '归档')
    Wait-Archived 'diag_BATCH_1700000001.tgz'
    Wait-Archived 'diag_BATCH_1700000002.tgz'
    Assert-Preview (Test-Path -LiteralPath (Join-Path $packages 'diag_BROKEN_1700000000.tgz')) '混选归档跳过失败包并保留原文件'
    Assert-Preview ((Get-ChildItem -LiteralPath $archive -Directory | Where-Object { $_.Name -match '^BATCH_' }).Count -eq 2) '同批相同序列号生成两个独立子目录'
    Toggle-Element (Find-Id 'SelectionMode')
    Shell-Input '--shell-archive' (Join-Path $packages 'diag_DEVICE123_1700000000')
    Wait-Archive { $b = Find-Name '归档'; $b -and !$b.Current.IsEnabled } '已登记目录未定位到已归档原包'
    Invoke-Element (Find-Name '取消')
    Assert-Preview $true '结果目录入口识别原包并阻止重复归档'

    Stop-Preview
    Start-Preview "--data-dir `"$data`""
    Wait-Archived 'diag_DEVICE123_1700000000.tgz'
    Assert-Preview (Test-Path -LiteralPath $report) '重启后保留原结果与已归档状态'
    Send-PreviewKey 0x1B
    Open-Settings
    Select-Section '目录管理'
    Wait-Archive { (Find-Id 'ArchiveDirectory').Current.Name.Contains($archive) } '归档目录设置未恢复'
    $settingsScroll = (Find-Id 'SettingsScroll').GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    if ($settingsScroll.Current.VerticallyScrollable) { $settingsScroll.SetScrollPercent(-1,100); Start-Sleep -Milliseconds 200 }
    Save-Preview '06-archive-settings'
    Invoke-Element (Find-Id 'ClearArchiveDirectory')
    Wait-Archive { [string](Get-Content -LiteralPath (Join-Path $data 'config.json') -Raw -Encoding UTF8 | ConvertFrom-Json).archive_dir -eq '' } '清空归档目录未保存'
    Assert-Preview (Test-Path -LiteralPath $record.archive.path) '清空目录设置保留已有归档'
    Assert-Preview ((Find-Id 'ChooseArchiveDirectory').Current.Name -eq '添加归档文件夹' -and !(Find-Id 'OpenArchiveDirectory') -and !(Find-Id 'ClearArchiveDirectory')) '移除归档设置后恢复添加入口并收起目录行'
    Close-Settings
    Shell-Input '--shell-archive' (Join-Path $packages 'diag_SETUP_1700000000.tgz')
    $script:FolderPicker = $null
    Wait-Archive {
        $processCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ProcessIdProperty),$script:PreviewProcess.Id
        $dialogCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ClassNameProperty),'#32770'
        $windows = [System.Windows.Automation.AutomationElement]::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children,$processCondition)
        foreach ($window in $windows) {
            # FolderPicker 是设置窗口的 owned window，UIA 可把它放在主窗口子树；文件夹输入框为 1152。
            foreach ($dialog in $window.FindAll([System.Windows.Automation.TreeScope]::Subtree,$dialogCondition)) {
                $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::AutomationIdProperty),'1152'
                if ($dialog.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)) { $script:FolderPicker=$dialog; return $true }
            }
        }; return $false
    } '未配置时没有进入系统归档文件夹选择'
    $script:Root = $script:FolderPicker
    Switch-Root ([IntPtr]$script:FolderPicker.Current.NativeWindowHandle)
    (Find-Id '1152').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($archive)
    Invoke-Element (Find-Id '1')
    Switch-Root $script:MainHandle
    Wait-ArchiveConfirm
    Assert-Preview (Test-Path -LiteralPath (Join-Path $packages 'diag_SETUP_1700000000.tgz')) '选择归档目录后重新确认，未提前移动原包'
    Invoke-Element (Find-Name '取消')
    Assert-Preview ((Get-Content -LiteralPath (Join-Path $data 'config.json') -Raw -Encoding UTF8 | ConvertFrom-Json).archive_dir -eq $archive) '未配置入口完成目录设置并保存'
    $evidence = @{checks=$script:Checks;screenshots=$script:Screenshots;data=$data;sources=$packages;archive=$archive;
        cross_volume=([IO.Path]::GetPathRoot($packages) -ne [IO.Path]::GetPathRoot($archive));dpi=[PreviewWindowNative]::GetDpiForWindow($script:MainHandle)}
    $evidence | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $OutputDirectory 'archive-results.json') -Encoding UTF8
    Write-Output "归档隔离验收通过：$($script:Checks.Count) 项，$OutputDirectory"
} catch {
    try {
        Switch-Root $script:MainHandle
        Write-Output (Find-Id 'PreviewFeedback').Current.Name
        Save-Preview 'archive-failure'
    } catch { }
    throw
} finally { if ($sourceLock) { $sourceLock.Dispose() }; Stop-Preview }
