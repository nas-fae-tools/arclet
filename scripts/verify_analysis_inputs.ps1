param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/analysis-inputs"
)

# 真实系统选择窗口验收；分析、配置及报告全部限制在本次创建的 TEMP 目录。
# 复用现有 UIA、键盘与窗口截图工具，测试结束只退出本脚本启动的程序。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
. ([scriptblock]::Create($helpers.Substring(0,$boundary))) $Executable $Output
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('ugreen-inputs-' + [guid]::NewGuid().ToString('N'))
$data = Join-Path $testRoot 'data'
$packages = Join-Path $testRoot '日志 包'
[void][IO.Directory]::CreateDirectory($data)
[IO.File]::WriteAllText((Join-Path $data 'config.json'),'{"watch_dirs":[],"open_mode":"none","close_to_tray":false,"autostart":false,"hotkey_enabled":false,"clean_enabled":false}',(New-Object Text.UTF8Encoding $false))
$fixture = @'
import io, os, sys, tarfile
root=sys.argv[1]
for name in ['single.tgz','another.tgz','日志目录/diag_a.tgz','日志目录/子目录/zymmdiag_b.tar.gz','第二个目录/DIAG_c.tgz.1.temp','日志目录/Temp/diag_excluded.tgz','日志目录/ugos-heif-fix.tar.gz','日志目录/heif_modern_x86_64.tar.gz','日志目录/diag_下载/ordinary.tgz']:
    path=os.path.join(root,name); os.makedirs(os.path.dirname(path),exist_ok=True)
    with tarfile.open(path,'w:gz') as archive:
        for member,content in [('log/syslog','2026-10-02T18:25:13.446701+08:00 DH4300PLUS-6839 kernel: [    5.664723] mcu_dhx300plus 4-0015: mcu_ver:13\n'),('appLog/discovery_serv.log','{"type":"DH4300 Plus"}\n')]:
            content=content.encode('utf-8'); entry=tarfile.TarInfo(member); entry.size=len(content)
            archive.addfile(entry,io.BytesIO(content))
os.makedirs(os.path.join(root,'空目录'),exist_ok=True)
os.makedirs(os.path.join(root,'无读取权限'),exist_ok=True)
'@
$fixturePath = Join-Path $testRoot 'fixture.py'
[IO.File]::WriteAllText($fixturePath, $fixture, (New-Object Text.UTF8Encoding $false))
python -X utf8 $fixturePath $packages
if ($LASTEXITCODE -ne 0) { throw '创建日志包测试数据失败' }

function Wait-Inputs([scriptblock]$Condition, [string]$Message) {
    $deadline = (Get-Date).AddSeconds(25)
    do {
        if (& $Condition) { Assert-Preview $true $Message; return }
        Start-Sleep -Milliseconds 150
    } while ((Get-Date) -lt $deadline)
    $dialog = Find-Window '选择日志包或存放日志包的文件夹'
    if ($dialog -ne [IntPtr]::Zero) { Switch-Root $dialog }
    Save-Preview 'failure'
    throw "超时：$Message"
}
function Input-TaskCount {
    $list = Find-Id 'TaskList'
    if (!$list) { return 0 }
    $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::ListItem)
    return $list.FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition).Count
}
function Open-InputPicker([switch]$Empty) {
    Switch-Root $script:MainHandle
    [void][PreviewWindowNative]::SetForegroundWindow($script:MainHandle)
    if ($Empty) { $button = Find-Id 'EmptyAnalyze' } else { $button = Find-Id 'AnalyzeArchives' }
    $button.SetFocus(); Send-PreviewKey 0x20
    Wait-Inputs { (Find-Window '选择日志包或存放日志包的文件夹') -ne [IntPtr]::Zero } '分析入口打开原生系统混选窗口'
    Switch-Root (Find-Window '选择日志包或存放日志包的文件夹')
    Assert-Preview ([bool](Input-OpenButton) -and !(Find-Name '分析所选项')) '系统窗口只使用原生打开按钮，不额外添加按钮'
}
function Input-OpenButton {
    $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::AutomationIdProperty),'1'
    foreach ($item in $script:Root.FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition)) {
        if ($item.Current.Name.StartsWith('打开')) { return $item }
    }
    return $null
}
function Set-InputNames([string[]]$Paths) {
    $edit = Find-Id '1148'
    if (!$edit) { throw '没有找到系统窗口的文件名输入框' }
    # GetSelectedItems 读取浏览列表的选择，文件名输入框中的文字不代表已经选中。
    # 先用键盘进入共同父目录，再通过系统列表的标准选择模式混选文件与文件夹。
    $parents = @($Paths | ForEach-Object { [IO.Path]::GetDirectoryName($_) } | Select-Object -Unique)
    if ($parents.Count -ne 1) { throw '本验收的混选项应位于同一浏览目录' }
    $edit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($parents[0])
    $edit.SetFocus(); Send-PreviewKey 0x0D
    Wait-Inputs { [bool](Find-Name ([IO.Path]::GetFileName($Paths[0]))) } '键盘进入中文空格路径并显示日志包与目录'
    $first = $true
    foreach ($path in $Paths) {
        $item = Find-Name ([IO.Path]::GetFileName($path))
        if (!$item) { throw "没有找到系统列表中的输入项：$path" }
        $selection = $item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)
        if ($first) { $selection.Select(); $first = $false } else { $selection.AddToSelection() }
    }
}
function Confirm-Inputs([switch]$Mouse) {
    # Alt+O 使用原生打开按钮的键盘访问键；混选后系统可能把它呈现为菜单按钮。
    [void][PreviewWindowNative]::SetForegroundWindow($script:PreviewHandle)
    if ($Mouse) {
        $rect = (Input-OpenButton).Current.BoundingRectangle
        [void][PreviewWindowNative]::MovePointer([int]($rect.Left+24),[int]($rect.Top+$rect.Height/2))
        [PreviewWindowNative]::mouse_event(0x02,0,0,0,[UIntPtr]::Zero)
        [PreviewWindowNative]::mouse_event(0x04,0,0,0,[UIntPtr]::Zero)
    } else {
        [PreviewWindowNative]::keybd_event(0x12,0,0,[UIntPtr]::Zero)
        Send-PreviewKey 0x4F
        [PreviewWindowNative]::keybd_event(0x12,0,2,[UIntPtr]::Zero)
    }
    Switch-Root $script:MainHandle
    Wait-Inputs { (Find-Id 'AnalyzeArchives').Current.IsEnabled } '目录展开结束后分析按钮恢复可用'
}

try {
    $denied = Join-Path $packages '无读取权限'
    $restoreAcl = Get-Acl -LiteralPath $denied
    $blockedAcl = Get-Acl -LiteralPath $denied
    $deny = New-Object System.Security.AccessControl.FileSystemAccessRule ([System.Security.Principal.WindowsIdentity]::GetCurrent().User),([System.Security.AccessControl.FileSystemRights]::Read),([System.Security.AccessControl.AccessControlType]::Deny)
    $blockedAcl.AddAccessRule($deny)
    Set-Acl -LiteralPath $denied -AclObject $blockedAcl
    Start-Preview "--data-dir `"$data`""
    Wait-Inputs { (Find-Id 'MonitorStatus').Current.Name -like '*未配置监控*' } '手动扫描不依赖监控清单'
    Assert-Preview ((Find-Id 'AnalyzeArchives').Current.ControlType -eq [System.Windows.Automation.ControlType]::Button -and !(Find-Id 'AnalyzeDirectory')) '主界面只有一个普通分析按钮'
    Save-Preview '01-main'
    Open-InputPicker -Empty
    Save-Preview '02-native-picker'
    Set-InputNames @((Join-Path $packages '日志目录'))
    $directoryItem = Find-Name '日志目录'
    $rect = $directoryItem.Current.BoundingRectangle
    [void][PreviewWindowNative]::MovePointer([int]($rect.Left+60),[int]($rect.Top+$rect.Height/2))
    for ($click=0; $click -lt 2; $click++) {
        [PreviewWindowNative]::mouse_event(0x02,0,0,0,[UIntPtr]::Zero)
        [PreviewWindowNative]::mouse_event(0x04,0,0,0,[UIntPtr]::Zero)
        Start-Sleep -Milliseconds 80
    }
    Wait-Inputs { [bool](Find-Name 'diag_a.tgz') } '双击目录保留系统浏览行为'
    Set-InputNames @((Join-Path $packages 'single.tgz'),(Join-Path $packages '日志目录'))
    Send-PreviewKey 0x1B
    Switch-Root $script:MainHandle
    Assert-Preview ((Input-TaskCount) -eq 0) '取消选择不创建任务'

    Open-InputPicker
    Set-InputNames @((Join-Path $packages 'single.tgz'),(Join-Path $packages '日志目录'))
    Save-Preview '03-mixed-selection'
    Confirm-Inputs -Mouse
    Wait-Inputs { (Input-TaskCount) -eq 3 } '日志包和目录混选展开为三个独立任务'
    foreach ($relative in @('single/report/report.html','日志目录/diag_a/report/report.html','日志目录/子目录/zymmdiag_b/report/report.html')) {
        $report = Join-Path $packages $relative
        Wait-Inputs { Test-Path -LiteralPath $report } '每个日志包分别生成报告'
        Assert-Preview ([IO.File]::ReadAllText($report).Contains('MCU版本：13；当前最新版本：15。需要升级至15。')) '真实 DH4300 Plus 报告提示升级到15'
    }
    Assert-Preview (!(Test-Path -LiteralPath (Join-Path $packages '日志目录/Temp/diag_excluded/report/report.html'))) '目录扫描排除根目录 Temp'
    foreach ($relative in @('日志目录/ugos-heif-fix','日志目录/heif_modern_x86_64','日志目录/diag_下载/ordinary')) {
        Assert-Preview (!(Test-Path -LiteralPath (Join-Path $packages $relative))) '普通压缩包及父目录含 diag_ 的普通包不产生解压结果或报告'
    }
    Save-Preview '04-mixed-results'

    Open-InputPicker
    Set-InputNames @((Join-Path $packages 'single.tgz'),(Join-Path $packages 'another.tgz'))
    Confirm-Inputs
    Wait-Inputs { (Input-TaskCount) -eq 5 } '一次选择多个日志包且允许手动重新分析'

    Open-InputPicker
    Set-InputNames @((Join-Path $packages '日志目录'),(Join-Path $packages '第二个目录'))
    Confirm-Inputs
    Wait-Inputs { (Input-TaskCount) -eq 8 } '一次选择多个目录并递归处理子目录和 TGZ.TEMP'
    Save-Preview '05-multiple-directories'

    Open-InputPicker
    Set-InputNames @((Join-Path $packages '第二个目录'))
    Confirm-Inputs
    Wait-Inputs { (Input-TaskCount) -eq 9 } '单选一个目录通过原生打开按钮提交'

    Open-InputPicker
    Set-InputNames @((Join-Path $packages '空目录'))
    Confirm-Inputs
    Assert-Preview ((Input-TaskCount) -eq 9 -and [bool](Find-Name '所选目录中未找到文件名包含 diag_ 的日志包。')) '空目录明确提示名称规则且不创建任务'
    Save-Preview '06-empty-directory'
    Open-InputPicker
    Set-InputNames @((Join-Path $packages 'single.tgz'),$denied)
    Confirm-Inputs
    $feedback = Find-Id 'PreviewFeedback'
    Assert-Preview ((Input-TaskCount) -eq 9 -and $feedback.Current.Name.Contains($denied) -and $feedback.Current.Name.Contains('没有读取权限')) '权限失败显示路径和中文原因，整批不入队'
    Save-Preview '07-permission-error'
    Verify-Tooltip $feedback $feedback.Current.Name '08-permission-error-detail'
    Open-InputPicker
    $edit = Find-Id '1148'
    $edit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue((Join-Path $packages 'another.tgz'))
    $edit.SetFocus(); Send-PreviewKey 0x0D
    Switch-Root $script:MainHandle
    Wait-Inputs { (Input-TaskCount) -eq 10 } '原生文件名输入框支持键盘提交单个日志包'
    Open-InputPicker
    $edit = Find-Id '1148'
    $edit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue((Join-Path $packages '日志目录/diag_a.tgz'))
    $edit.SetFocus()
    Confirm-Inputs -Mouse
    Wait-Inputs { (Input-TaskCount) -eq 11 } '输入完整文件路径后，原生打开按钮支持鼠标确认'
    $config = [IO.File]::ReadAllText((Join-Path $data 'config.json')) | ConvertFrom-Json
    Assert-Preview ($config.watch_dirs.Count -eq 0 -and !$config.autostart) '手动选择不改监控目录或自启'
    $completed = $true
} finally {
    if ($restoreAcl) { Set-Acl -LiteralPath $denied -AclObject $restoreAcl }
    $record = @{status=$(if ($completed) {'passed'} else {'incomplete'});checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();test_directory=$testRoot}
    $record | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'analysis-inputs-results.json') -Encoding UTF8
    if ($script:PreviewProcess -and !$script:PreviewProcess.HasExited) { $script:PreviewProcess.Kill(); [void]$script:PreviewProcess.WaitForExit(5000) }
    Write-Output "混选验收 $($script:Checks.Count) 项；测试数据：$testRoot"
}
