param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/verification"
)

# 复用第一阶段 UIA 与截图工具，但只加载函数区，不运行示例验收。
# 所有真实分析、删除与配置修改均限制在本脚本新建的临时目录；不修改用户自启入口。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
if ($boundary -lt 0) { throw '未找到界面验证工具的函数区' }
. ([scriptblock]::Create($helpers.Substring(0,$boundary))) $Executable $Output
Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class CoreTestNative {
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool RegisterHotKey(IntPtr window, int id, uint modifiers, uint key);
    [DllImport("user32.dll")] public static extern bool UnregisterHotKey(IntPtr window, int id);
    private delegate bool EnumProc(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc callback, IntPtr data);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowText(IntPtr window, StringBuilder text, int length);
    public static IntPtr FindMain(uint process) {
        IntPtr result = IntPtr.Zero;
        EnumWindows((window, data) => {
            uint id; GetWindowThreadProcessId(window, out id);
            var title = new StringBuilder(256); GetWindowText(window,title,256);
            if (id == process && title.ToString().StartsWith("NAS诊断助手 v", StringComparison.Ordinal)) { result = window; return false; }
            return true;
        },IntPtr.Zero);
        return result;
    }
}
'@
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('ugreen-winui-' + [guid]::NewGuid().ToString('N'))
$data = Join-Path $testRoot 'data'
$watch = Join-Path $testRoot '监控 目录\较长的诊断日志包文件夹名称用于验证路径省略及行内操作的布局和可访问性'
[void][IO.Directory]::CreateDirectory($data)
[void][IO.Directory]::CreateDirectory($watch)
$configPath = Join-Path $data 'config.json'
$initialConfig = @{watch_dirs=@($watch);open_mode='none';close_to_tray=$false;autostart=$false;hotkey_enabled=$false;clean_enabled=$false;clean_sources=$false;update_check=$false} | ConvertTo-Json
[IO.File]::WriteAllText($configPath,$initialConfig,(New-Object Text.UTF8Encoding $false))
$fixture = @'
import io, tarfile, os, sys
root = sys.argv[1]
with tarfile.open(os.path.join(root,'fixture.tgz'),'w:gz') as archive:
    data = b'2026-10-06 ordinary log\n' + os.urandom(8192).hex().encode()
    entry = tarfile.TarInfo('var/log/messages'); entry.size = len(data)
    archive.addfile(entry, io.BytesIO(data))
'@
python -c $fixture $testRoot
if ($LASTEXITCODE -ne 0) { throw '创建测试日志包失败' }
$existing = Join-Path $watch 'diag_EC661JJ36230BF38_2609141322.tgz'
Copy-Item -LiteralPath (Join-Path $testRoot 'fixture.tgz') -Destination $existing

function Wait-Core([scriptblock]$Condition, [string]$Message) {
    $deadline = (Get-Date).AddSeconds(20)
    do { if (& $Condition) { Assert-Preview $true $Message; return }; Start-Sleep -Milliseconds 200 } while ((Get-Date) -lt $deadline)
    throw "超时：$Message"
}
function Core-Process {
    Get-CimInstance Win32_Process -Filter "Name='ugreen-diag-core.exe'" | Where-Object { $_.ParentProcessId -eq $script:PreviewProcess.Id }
}
function Read-Config { Get-Content -LiteralPath $configPath -Raw -Encoding UTF8 | ConvertFrom-Json }
function Read-Processed([string]$Source) {
    $records = Get-Content -LiteralPath (Join-Path $data 'processed.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    return ($records.PSObject.Properties | Where-Object { $_.Name -ieq $Source } | Select-Object -First 1).Value
}
function Find-Combo([string]$Name) {
    $nameCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty),$Name
    $typeCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::ComboBox)
    $condition = New-Object System.Windows.Automation.AndCondition $nameCondition,$typeCondition
    return $script:Root.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
}
function Task-Count {
    $list = Find-Id 'TaskList'
    if (!$list) { return 0 }
    $condition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::ListItem)
    return $list.FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition).Count
}
function Set-ShortcutKey([string]$Name) {
    $combo = Find-Combo '按键'
    $combo.SetFocus()
    $pattern = $combo.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
    $pattern.Expand()
    # 原生下拉列表虚拟化，仅显示当前范围；键盘 End 定位末尾，不查找未生成的容器。
    Send-PreviewKey 0x23
    if ($Name -eq 'F23') { Send-PreviewKey 0x26 }
    Send-PreviewKey 0x0D
}

try {
    Start-Preview "--data-dir `"$data`""
    $testedDpi = [PreviewWindowNative]::GetDpiForWindow($script:MainHandle)
    Wait-Core { Core-Process } '前端启动隐藏 Go 核心'
    Wait-Core { (Find-Id 'MonitorStatus').Current.Name -eq '自动监控：监控中 · 1 个文件夹' } '前端按核心就绪状态显示监控'
    Assert-Preview (!(Find-Name '本次任务') -and !(Find-Name '分析服务已就绪')) '主窗口移除常驻底栏提示'
    Assert-Preview ((Task-Count) -eq 0) '没有历史结果时列表为空，已有日志包未自动分析'
    Save-Preview '01-empty'
    $settingsHandle = Open-Settings
    Select-Section '目录管理'
    Assert-Preview (!(Find-Name '设置 · 界面预览') -and (!(Find-Id 'SettingsFeedback') -or (Find-Id 'SettingsFeedback').Current.IsOffscreen)) '正式设置不显示预览标记或常驻保存说明'
    Save-Preview '02-settings-monitor'
    $settingsRect = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($settingsHandle,[ref]$settingsRect)
    [void][PreviewWindowNative]::SetWindowPos($settingsHandle,[IntPtr]::Zero,0,0,[int](420*$testedDpi/96),[int](350*$testedDpi/96),0x16)
    Start-Sleep -Milliseconds 300
    Assert-SettingsFit '目录管理'
    $nameCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::NameProperty),$watch
    $textCondition = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::Text)
    $folderPath = (Find-Id 'WatchFolderList').FindFirst([System.Windows.Automation.TreeScope]::Descendants,(New-Object System.Windows.Automation.AndCondition $nameCondition,$textCondition))
    $scanBounds = (Find-Id 'ScanWatchFolder').Current.BoundingRectangle
    Assert-Preview ($folderPath -and $scanBounds.Left -ge $folderPath.Current.BoundingRectangle.Right -and $scanBounds.Top -lt $folderPath.Current.BoundingRectangle.Bottom -and $scanBounds.Width -eq 32*$testedDpi/96 -and $scanBounds.Height -eq 32*$testedDpi/96) '窄窗口长路径与操作同排，按钮保持原生尺寸且完整路径可通过可访问名称读取'
    Save-Preview '02-settings-folder-narrow'
    [void][PreviewWindowNative]::SetWindowPos($settingsHandle,[IntPtr]::Zero,0,0,$settingsRect.Right-$settingsRect.Left,$settingsRect.Bottom-$settingsRect.Top,0x16)
    Start-Sleep -Milliseconds 200
    Invoke-Element (Find-Id 'ScanWatchFolder')
    Wait-Core { Find-Id 'ScanCandidateList' } '目录扫描只列出启动前已有日志包'
    Assert-Preview (!(Find-Name '分析所选（0）').Current.IsEnabled) '候选默认不选，不能直接入队'
    Invoke-Element (Find-Id 'SelectAllScanCandidates')
    Invoke-Element (Find-Name '分析所选（1）')
    Wait-Core { (Find-Name '扫描完成：发现 1 个包，加入 1 个任务，跳过 0 个包') } '明确选择后补分析并反馈入队数量'
    Invoke-Element (Find-Id 'ScanWatchFolder')
    Wait-Core { (Find-Name '发现 1 个包 · 待分析 0 · 跳过 1') } '重复扫描跳过已排队任务'
    Close-Settings
    Wait-Core { Test-Path (Join-Path $watch 'diag_EC661JJ36230BF38_2609141322/report/report.html') } '真实分析沿用同名解压文件夹和报告路径'
    Wait-Core { try { $task = Find-Task 'diag_EC661JJ36230BF38_2609141322.tgz'; (Find-TaskPart $task 'TaskStatus').Current.Name -eq '未命中规则' } catch { $false } } '零命中任务成功并显示未命中规则'
    Save-Preview '03-main-real-result'
    Set-LogExpanded $true
    Assert-Preview ((Find-Name '统一运行日志').GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains('开始分析')) '统一日志显示真实分析过程'
    Save-Preview '04-running-log'
    Set-LogExpanded $false

    # 自动监控真实发现、损坏包的唯一操作及确认取消/删除。
    $bad = Join-Path $watch 'diag_broken.tgz'
    [IO.File]::WriteAllBytes($bad,(New-Object byte[] 2048))
    [IO.File]::SetLastWriteTimeUtc($bad,[datetime]'2000-01-01')
    Wait-Core { try { $failed = Find-Task 'diag_broken.tgz'; (Find-TaskPart $failed 'TaskStatus').Current.Name -eq '分析失败' } catch { $false } } '自动监控发现新增损坏日志包并展示失败'
    $failed = Find-Task 'diag_broken.tgz'
    $failedStatus = Find-TaskPart $failed 'TaskStatus'
    $failedReason = $failedStatus.Current.HelpText
    Assert-Preview (!(Find-TaskPart $failed 'ArchiveTask')) '真实失败任务隐藏归档按钮'
    Assert-Preview (![string]::IsNullOrWhiteSpace($failedReason)) '真实失败任务提供核心原因的无障碍说明'
    Verify-Tooltip $failedStatus $failedReason '05-failure-tooltip'
    Verify-Tooltip (Find-TaskPart $failed 'TaskStateIndicator') $failedReason '05-failure-icon-tooltip'
    Assert-Preview ((Find-Name '删除 diag_broken.tgz') -and !(Find-Name '重试 diag_broken.tgz')) '失败任务保留普通删除且不提供分析重试'
    $failed.SetFocus(); Save-Preview '05-failure'
    Invoke-Element (Find-Name '删除 diag_broken.tgz')
    Assert-Preview ((Find-Id 'DeleteScope').Current.Name -eq '删除源日志包、解压文件夹及报告。') '默认删除源日志包及解压文件夹'
    Assert-Preview ((Find-Id 'DeleteFileList') -and !(Find-Name '仅演示，不删除文件。')) '真实删除确认直接展示路径'
    Save-Preview '06-delete-confirm'
    Invoke-Element (Find-Name '取消')
    Assert-Preview (Test-Path $bad) '取消确认保留真实源文件'
    Invoke-Element (Find-Name '删除 diag_broken.tgz')
    Invoke-Element (Find-Name '删除')
    Wait-Core { !(Test-Path $bad) -and (Task-Count) -eq 1 } '确认后真实删除坏包并移除任务'

    Toggle-Monitor
    Wait-Core { !(Read-Config).monitor_enabled } '暂停监控真实保存'
    $pausedInput = Join-Path $watch 'diag_paused.tgz'
    [IO.File]::WriteAllBytes($pausedInput,(New-Object byte[] 2048))
    Start-Sleep -Seconds 3
    Assert-Preview ((Task-Count) -eq 1) '暂停时不发现新任务'
    Toggle-Monitor
    Wait-Core { try { Find-Name '删除 diag_paused.tgz' } catch { $false } } '恢复监控发现暂停期间新包'
    Invoke-Element (Find-Name '删除 diag_paused.tgz')
    Invoke-Element (Find-Name '删除')
    Wait-Core { !(Test-Path $pausedInput) -and (Task-Count) -eq 1 } '恢复发现的失败包可受保护删除'

    # 日志只展示摘要和警告。关闭自动滚动后仍接收新日志，折叠不会丢失阅读位置。
    Set-LogExpanded $true
    $auto = (Find-Id 'LogAutoScroll').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
    Assert-Preview ($auto.Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) '自动滚动每次启动默认开启'
    $log = (Find-Name '统一运行日志').GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
    Assert-Preview ($log.Contains('耗时') -and $log.Contains('未命中规则') -and !$log.Contains('文件遍历完成') -and !$log.Contains('阶段耗时') -and !$log.Contains('扫描阶段完成')) '界面保留完成摘要且不打印逐文件和性能细节'
    $detail = Get-Content -LiteralPath (Join-Path $data 'monitor.log') -Raw -Encoding UTF8
    Assert-Preview ($detail.Contains('文件遍历完成') -and $detail.Contains('阶段耗时') -and $detail.Contains('cmd/dmidecode.log')) '文件日志保留细节及内存信息缺失提示'
    Toggle-Element (Find-Id 'LogAutoScroll')
    $logScroll = Get-LogScroll
    Assert-Preview ($logScroll.Current.VerticallyScrollable) '运行日志使用原生滚动区域'
    $logScroll.SetScrollPercent(-1,0)
    Toggle-Monitor
    Wait-Core { !(Read-Config).monitor_enabled } '日志阅读期间继续接收监控暂停事件'
    Assert-Preview ($logScroll.Current.VerticalScrollPercent -lt 1) '关闭自动滚动后新增日志不改变阅读位置'
    Set-LogExpanded $false
    Toggle-Monitor
    Wait-Core { (Read-Config).monitor_enabled } '收起日志仍接收监控恢复事件'
    Set-LogExpanded $true
    Assert-Preview ((Find-Id 'LogAutoScroll').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off -and $logScroll.Current.VerticalScrollPercent -lt 1) '折叠再展开保留自动滚动选择及位置'
    Toggle-Element (Find-Id 'LogAutoScroll')
    Wait-Core { $logScroll.Current.VerticalScrollPercent -gt 99 } '开启自动滚动立即定位末尾'
    Save-Preview '04-log-auto-scroll'
    Toggle-Element (Find-Id 'LogAutoScroll')
    Set-LogExpanded $false

    # 隔离目录移动后主动核对，验证真实不可用/恢复状态；不伪造绿色就绪状态。
    $offline = $watch + '-offline'
    Move-Item -LiteralPath $watch -Destination $offline
    Set-MonitorMenu $true
    Invoke-Element (Find-Id 'ScanMonitor')
    Wait-Core { (Find-Id 'MonitorStatus').Current.Name -eq '自动监控：监控不可用 · 1 个文件夹' } '监控根不可读时显示真实异常状态'
    Save-Preview '05-monitor-unavailable'
    Move-Item -LiteralPath $offline -Destination $watch
    Set-MonitorMenu $true
    Invoke-Element (Find-Id 'ScanMonitor')
    Wait-Core { (Find-Id 'MonitorStatus').Current.Name -eq '自动监控：监控中 · 1 个文件夹' } '目录恢复后核对并恢复真实就绪状态'

    # 双向保存及写入失败恢复，不触碰正常用户配置。
    [void](Open-Settings)
    Set-CompletionSetting '打开文件夹'
    Wait-Core { (Read-Config).open_mode -eq 'folder' } '完成后选项真实保存'
    Set-CompletionSetting '不自动打开'
    Wait-Core { (Read-Config).open_mode -eq 'none' } '不自动打开选项保留'
    Set-SettingsChoice 'SortOrder' '最新在后'
    Wait-Core { (Read-Config).recent_sort -eq 'old' } '列表顺序保留原编号映射并真实保存'
    Set-SettingsChoice 'SortOrder' '最新在前'
    Wait-Core { (Read-Config).recent_sort -eq 'new' } '恢复列表顺序'
    Move-Item -LiteralPath $configPath -Destination ($configPath + '.saved')
    [void][IO.Directory]::CreateDirectory($configPath)
    Set-CompletionSetting '打开报告'
    Wait-Core { (Find-Id 'CompletionMode').Current.Name -eq '完成后：不自动打开' } '保存失败恢复原设置'
    Assert-SettingsChoice 'CompletionMode' '完成后' '不自动打开'
    Save-Preview '07-settings-save-failure'
    Close-Settings
    Start-Sleep -Seconds 9
    Assert-Preview ((Find-Id 'PreviewFeedback').Current.Name -like '保存设置失败：*' -and (Find-Id 'DismissFeedback').Current.IsEnabled) '保存错误持续显示完整原因且支持关闭'
    Invoke-Element (Find-Id 'DismissFeedback')
    Assert-Preview (!(Find-Id 'PreviewFeedback') -or (Find-Id 'PreviewFeedback').Current.IsOffscreen) '关闭错误后底栏完全收起'
    [void](Open-Settings)

    [IO.Directory]::Delete($configPath)
    Move-Item -LiteralPath ($configPath + '.saved') -Destination $configPath
    Select-Section '关于与更新'
    Assert-Preview (!(Find-Id 'UpdateSource') -or (Find-Id 'UpdateSource').Current.IsOffscreen) '更新地址输入框默认收起，不占用设置页空间'
    Invoke-Element (Find-Id 'EditUpdateSource')
    $sourceBox = (Find-Id 'UpdateSource').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    Assert-Preview ($sourceBox.Current.Value -eq 'http://192.168.101.104:9863') '缺少字段的旧配置回显默认工具商店'
    Save-Preview '07-update-source-editor'
    $sourceBox.SetValue('ftp://127.0.0.1:1/nasdiag')
    Invoke-Element (Find-Id 'SaveUpdateSource')
    Wait-Core { (Find-Id 'UpdateSourceError').Current.Name -like '*http/https*' } '地址格式错误显示原因且保留草稿'
    Assert-Preview ($sourceBox.Current.Value -eq 'ftp://127.0.0.1:1/nasdiag' -and (Read-Config).tool_store_url -eq 'http://192.168.101.104:9863') '非法草稿不污染已保存地址'
    # 暂缓本地响应，直接观察真实请求期间的禁用状态；不访问正式更新源或下载安装包。
    $updateListener = New-Object System.Net.Sockets.TcpListener ([Net.IPAddress]::Loopback),0
    $updateListener.Start()
    $testSource = "http://127.0.0.1:$($updateListener.LocalEndpoint.Port)/nasdiag/"
    $sourceBox.SetValue('  ' + $testSource + '  ')
    Move-Item -LiteralPath $configPath -Destination ($configPath + '.saved')
    [void][IO.Directory]::CreateDirectory($configPath)
    Invoke-Element (Find-Id 'SaveUpdateSource')
    Wait-Core { (Find-Id 'UpdateSourceError').Current.Name -like '*保存设置失败*' } '地址保存失败显示错误'
    Assert-Preview ((Find-Id 'UpdateStatus').Current.Name -ne '尚未配置工具商店' -and $sourceBox.Current.Value -eq ('  ' + $testSource + '  ')) '保存失败保留原来源及输入草稿'
    [IO.Directory]::Delete($configPath)
    Move-Item -LiteralPath ($configPath + '.saved') -Destination $configPath
    foreach ($action in @('SaveUpdateSource','CheckUpdate')) {
        Invoke-Element (Find-Id $action)
        Wait-Core { $updateListener.Pending() } '已保存地址实际收到更新检查请求'
        Assert-Preview (!(Find-Id 'EditUpdateSource').Current.IsEnabled -and !(Find-Id 'CheckUpdate').Current.IsEnabled -and (!(Find-Id 'UpdateSource') -or (Find-Id 'UpdateSource').Current.IsOffscreen)) '请求期间禁用地址编辑与重复检查，输入框已收起'
        $peer = $updateListener.AcceptTcpClient()
        try {
            $reader = [IO.StreamReader]::new($peer.GetStream(), [Text.Encoding]::ASCII, $false, 1024, $true)
            Assert-Preview ($reader.ReadLine() -eq 'GET /nasdiag/api/updates/v1/nasdiag/latest?platform=windows&arch=x64 HTTP/1.1') '实际客户端仅访问商店统一接口，保留反代子路径'
            $reader.Dispose()
            $response = [Text.Encoding]::ASCII.GetBytes("HTTP/1.1 503 Service Unavailable`r`nContent-Length: 0`r`nConnection: close`r`n`r`n")
            $peer.GetStream().Write($response,0,$response.Length)
        } finally { $peer.Dispose() }
        Wait-Core { (Read-Config).tool_store_url -eq $testSource -and (Find-Id 'UpdateStatus').Current.Name -like '*检查更新失败*' -and (Find-Id 'CheckUpdate').Current.IsEnabled } '连接失败保留新地址，允许使用已保存地址重试'
    }
    $updateListener.Stop()
    Wait-Core { (Find-Id 'EditUpdateSource').Current.IsEnabled } '检查结束恢复地址编辑入口'
    Assert-Preview (!(Find-Id 'UpdateSource') -or (Find-Id 'UpdateSource').Current.IsOffscreen) '保存成功后输入框收起，连接失败不重新展开'
    Save-Preview '07-update-source-collapsed'
    Invoke-Element (Find-Id 'EditUpdateSource')
    $sourceBox = (Find-Id 'UpdateSource').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    Assert-Preview ($sourceBox.Current.Value -eq $testSource) '再次编辑回显去空白后的已保存地址'
    $sourceBox.SetValue('')
    Invoke-Element (Find-Id 'SaveUpdateSource')
    Wait-Core { (Find-Id 'UpdateStatus').Current.Name -eq '尚未配置工具商店' } '清空地址立即停用并清除旧来源的失败结果'
    Select-Section '常规'
    Set-CompletionSetting '打开文件夹'
    Wait-Core { (Read-Config).open_mode -eq 'folder' -and (Read-Config).tool_store_url -eq '' } '其他设置保存不覆盖已清空的地址'
    Set-CompletionSetting '不自动打开'
    Wait-Core { (Read-Config).open_mode -eq 'none' } '恢复本次验收的完成后选项'
    Select-Section '快捷键'
    Toggle-Element (Find-Name '启用快捷键')
    Set-SettingsChoice 'ShortcutAction' '显示任务列表'
    Wait-Core { (Read-Config).hotkey_action -eq 'list' } '快捷键触发动作保留原编号映射并真实保存'
    Set-SettingsChoice 'ShortcutAction' '打开最新文件夹'
    Wait-Core { (Read-Config).hotkey_action -eq 'open' } '恢复快捷键触发动作'
    Set-ShortcutKey 'F24'
    Invoke-Element (Find-Name '应用')
    Wait-Core { (Read-Config).hotkey_key -eq 'F24' } '快捷键应用后真实保存'
    Assert-Preview (![CoreTestNative]::RegisterHotKey([IntPtr]::Zero,991,3,0x87)) '当前快捷键已注册到系统'
    Assert-Preview ([CoreTestNative]::RegisterHotKey([IntPtr]::Zero,992,3,0x86)) '测试占用候选快捷键'
    Set-ShortcutKey 'F23'
    Invoke-Element (Find-Name '应用')
    Assert-Preview ((Read-Config).hotkey_key -eq 'F24') '冲突保留原可用组合与配置'
    Save-Preview '08-shortcut-conflict'
    [void][CoreTestNative]::UnregisterHotKey([IntPtr]::Zero,992)
    Toggle-Element (Find-Name '启用快捷键')
    Close-Settings

    # 核心中断和恢复；已有任务与处理记录合并展示，不重复恢复或自动入队。
    $core = Core-Process
    Stop-Process -Id $core.ProcessId
    Wait-Core { Find-Id 'RecoverService' } '核心中断显示原窗口内恢复入口'
    Assert-Preview ((Task-Count) -eq 1) '核心中断保留当前窗口任务'
    Save-Preview '09-core-interrupted'
    Invoke-Element (Find-Id 'RecoverService')
    Wait-Core { $p = Core-Process; $p -and $p.ProcessId -ne $core.ProcessId } '恢复启动新核心'
    Wait-Core { !(Find-Id 'RecoverService') } '恢复成功移除异常提示'
    [void](Open-Settings)
    Select-Section '关于与更新'
    Invoke-Element (Find-Id 'EditUpdateSource')
    Assert-Preview ((Find-Id 'UpdateSource').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -eq '' -and (Find-Id 'UpdateStatus').Current.Name -eq '尚未配置工具商店') '核心重启后显式空地址保持停用'
    Close-Settings

    # 关闭到托盘、单实例恢复和 Job Object 清理。
    [void](Open-Settings)
    Set-SettingsChoice 'CloseMode' '隐藏到托盘'
    Wait-Core { (Read-Config).close_to_tray } '关闭行为真实保存'
    Close-Settings
    $script:Root.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    Wait-Core { ![CoreTestNative]::IsWindowVisible($script:MainHandle) -and !$script:PreviewProcess.HasExited } '关闭主窗口隐藏到托盘且进程继续'
    $second = Start-Process -FilePath $PreviewExe -ArgumentList "--data-dir `"$data`"" -PassThru -WindowStyle Hidden
    Assert-Preview ($second.WaitForExit(10000)) '第二次启动退出并复用原进程'
    Wait-Core { [CoreTestNative]::IsWindowVisible($script:MainHandle) } '单实例 SHOW 恢复窗口'
    Assert-Preview ((Task-Count) -eq 1) '隐藏和显示保持本次任务'
    Set-LogExpanded $true
    Assert-Preview ((Find-Id 'LogAutoScroll').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off) '托盘恢复保留自动滚动选择'
    Set-LogExpanded $false
    $report = Join-Path $watch 'diag_EC661JJ36230BF38_2609141322/report/report.html'
    Move-Item -LiteralPath $report -Destination ($report + '.saved')
    $task = Find-Task 'diag_EC661JJ36230BF38_2609141322.tgz'
    Invoke-Element (Find-TaskPart $task 'TaskAction')
    Wait-Core { (Find-TaskPart $task 'TaskStatus').Current.Name -eq '报告不存在' } '打开前检查缺失报告并提供重新分析'
    Move-Item -LiteralPath ($report + '.saved') -Destination $report
    $core = Core-Process
    $script:PreviewProcess.Kill(); [void]$script:PreviewProcess.WaitForExit(5000)
    Wait-Core { !(Get-Process -Id $core.ProcessId -ErrorAction SilentlyContinue) } '前端异常退出由 Job Object 清理核心'
    Copy-Item -LiteralPath (Join-Path $testRoot 'fixture.tgz') -Destination (Join-Path $watch 'diag_downtime.tgz')
    # UIA 根节点不枚举未显示窗口；静默场景用 HWND 枚举验证，不强行 Activate。
    $script:PreviewProcess = Start-Process -FilePath $PreviewExe -ArgumentList "--silent --data-dir `"$data`"" -PassThru -WindowStyle Hidden
    Wait-Core { Core-Process } '静默启动仍启动分析核心'
    Wait-Core { $script:MainHandle = [CoreTestNative]::FindMain($script:PreviewProcess.Id); $script:MainHandle -ne [IntPtr]::Zero } '静默启动创建隐藏主窗口'
    Assert-Preview (![CoreTestNative]::IsWindowVisible($script:MainHandle)) '静默启动不展示主窗口'
    $second = Start-Process -FilePath $PreviewExe -ArgumentList "--data-dir `"$data`"" -PassThru -WindowStyle Hidden
    [void]$second.WaitForExit(10000)
    Wait-Core { [CoreTestNative]::IsWindowVisible($script:MainHandle) } '静默启动可被第二次启动显示'
    Switch-Root $script:MainHandle
    Start-Sleep -Seconds 9
    Assert-Preview ((Task-Count) -eq 1) '完全退出后恢复仍存在的解压目录，停机新增包不补扫'
    [void](Open-Settings)
    Set-SettingsChoice 'CloseMode' '退出软件'
    Wait-Core { !(Read-Config).close_to_tray } '切换为退出程序'

    Close-Settings

    # 第三阶段：连续写入、变化包、同输出报告、等待时中断和恢复。只使用隔离源文件。
    $writing = Join-Path $watch 'diag_session.tar.gz'
    # 下载器可允许共享读取；整个写入阶段保持句柄，覆盖元数据暂时不变但仍占用的情况。
    $writer = [IO.File]::Open($writing,[IO.FileMode]::Create,[IO.FileAccess]::Write,[IO.FileShare]::ReadWrite)
    try {
        for ($i=0; $i -lt 4; $i++) {
            $chunk = New-Object byte[] (32 + $i)
            $writer.Write($chunk,0,$chunk.Length)
            $writer.Flush($true)
            Start-Sleep -Seconds 3
            Assert-Preview ((Task-Count) -eq 1) ('写入占用不提前分析：第 ' + ($i+1) + ' 次')
        }
        $complete = [IO.File]::ReadAllBytes((Join-Path $testRoot 'fixture.tgz'))
        $writer.Position = 0
        $writer.SetLength($complete.Length)
        $writer.Write($complete,0,$complete.Length)
        $writer.Flush($true)
    } finally { $writer.Dispose() }
    Start-Sleep -Milliseconds 800
    Assert-Preview ((Task-Count) -eq 1) '最后写入后不足2秒不入队'
    Wait-Core { try { (Find-TaskPart (Find-Task 'diag_session.tar.gz') 'TaskStatus').Current.Name -eq '未命中规则' } catch { $false } } '稳定后自动处理 TAR.GZ 日志包'
    $sessionReport = Join-Path $watch 'diag_session/report/report.html'
    Assert-Preview (Test-Path $sessionReport) 'TAR.GZ 保留旁边同名解压和报告路径'
    Assert-Preview ((Task-Count) -eq 2) '同一签名只自动入队一次，历史结果继续保留'
    $previousProcessedTime = (Read-Processed $writing).time
    [IO.File]::SetLastWriteTimeUtc($writing,[IO.File]::GetLastWriteTimeUtc($writing).AddSeconds(10))
    Start-Sleep -Milliseconds 800
    Assert-Preview ((Task-Count) -eq 2) '同大小修改时间变化也重新稳定等待'
    Wait-Core { $rec = Read-Processed $writing; $rec.time -gt $previousProcessedTime -and $rec.status -eq 'ok' -and (Task-Count) -eq 2 -and (Find-TaskPart (Find-Task 'diag_session.tar.gz') 'TaskStatus').Current.Name -eq '未命中规则' } '变化包成功后同目录仅保留最新结果'
    Save-Preview '10-session-report-updated'
    $latest = Find-Task 'diag_session.tar.gz'
    $previousProcessedTime = (Read-Processed $writing).time
    Show-TaskMenu $latest
    Invoke-Element (Find-Name '重新分析')
    Wait-Core { $rec = Read-Processed $writing; $rec.time -gt $previousProcessedTime -and $rec.status -eq 'ok' -and (Task-Count) -eq 2 -and (Find-TaskPart (Find-Task 'diag_session.tar.gz') 'TaskStatus').Current.Name -eq '未命中规则' } '同签名允许手动重新分析，最新结果替换旧记录'

    $retainedBroken = Join-Path $watch 'diag_retained-broken.tgz'
    [IO.File]::WriteAllBytes($retainedBroken,(New-Object byte[] 32))
    Wait-Core { Find-Name '删除 diag_retained-broken.tgz' } '损坏包形成失败任务供核心恢复后保留'

    # 共享锁让手动任务转为等待；中断应保留该任务而非默默丢失。
    $locked = [IO.File]::Open($writing,[IO.FileMode]::Open,[IO.FileAccess]::ReadWrite,[IO.FileShare]::None)
    try {
        $latest = Find-Task 'diag_session.tar.gz'
        Show-TaskMenu $latest
        Invoke-Element (Find-Name '重新分析')
        Wait-Core { Find-Name '等待文件写入' } '暂不可读的手动任务保留为等待文件写入'
        Save-Preview '11-session-waiting'
        $core = Core-Process
        Stop-Process -Id $core.ProcessId
        Wait-Core { (Find-Id 'RecoverService') -and (Find-Name '已中断') } '核心中断将等待任务标记已中断'
        Assert-Preview ((Task-Count) -eq 3) '核心中断保留三个不同目录，同目录只展示中断任务'
        Assert-Preview ((Find-Name '重试 diag_session.tar.gz') -and !(Find-Name '打开报告 diag_session.tar.gz')) '中断时仅提供当前任务重试，不显示旧成功报告入口'
        Save-Preview '12-session-interrupted'
    } finally { $locked.Dispose() }
    Invoke-Element (Find-Id 'RecoverService')
    Wait-Core { !(Find-Id 'RecoverService') } '恢复核心重新初始化监控'
    Start-Sleep -Seconds 9
    Assert-Preview ((Task-Count) -eq 3 -and (Find-Name '已中断')) '恢复不补扫、不自动恢复未完成任务'
    $previousProcessedTime = (Read-Processed $writing).time
    Assert-IconButton (Find-Name '重试 diag_session.tar.gz') '重试 diag_session.tar.gz'
    Invoke-Element (Find-Name '重试 diag_session.tar.gz')
    Wait-Core { $rec = Read-Processed $writing; $rec.time -gt $previousProcessedTime -and $rec.status -eq 'ok' -and (Task-Count) -eq 3 -and (Find-TaskPart (Find-Task 'diag_session.tar.gz') 'TaskStatus').Current.Name -eq '未命中规则' } '中断任务由用户重试并成功，替换同目录旧结果'

    Assert-Preview ((Task-Count) -eq 3) '新核心成功覆盖报告后，旧成功与中断记录不再重复展示'

    # 原子替换即使保持时间及大小，前端在核心中断核对时仍需阻止旧任务打开。
    $replacement = $sessionReport + '.replacement'
    $bytes = [IO.File]::ReadAllBytes($sessionReport)
    $bytes[0] = $bytes[0] -bxor 1
    [IO.File]::WriteAllBytes($replacement,$bytes)
    [IO.File]::SetLastWriteTimeUtc($replacement,[IO.File]::GetLastWriteTimeUtc($sessionReport))
    [IO.File]::Delete($sessionReport)
    [IO.File]::Move($replacement,$sessionReport)
    $core = Core-Process
    Stop-Process -Id $core.ProcessId
    Wait-Core { (Find-Id 'RecoverService') -and (Find-Name '报告需确认') } '相同时间和大小的报告替换无法归属旧任务'
    Invoke-Element (Find-Id 'RecoverService')
    Wait-Core { !(Find-Id 'RecoverService') } '报告归属异常保留至用户重新分析'
    $uncertain = Find-Task 'diag_session.tar.gz'
    $uncertain.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
    Save-Preview '13-session-report-uncertain'
    $retainedFailed = Find-Task 'diag_retained-broken.tgz'
    $retainedFailed.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView()
    Invoke-Element (Find-Name '删除 diag_retained-broken.tgz')
    Invoke-Element (Find-Name '删除')
    Wait-Core { !(Test-Path $retainedBroken) -and (Task-Count) -eq 2 } '恢复后失败任务仍可按原任务编号受保护删除'
    Assert-Preview ((Test-Path $writing) -and (Test-Path $sessionReport)) '恢复任务的删除不影响其它任务源文件和报告'
    Toggle-Monitor
    Wait-Core { !(Read-Config).monitor_enabled } '手动目录管理前暂停监控'
    Assert-Preview (!(Read-Config).clean_sources) 'WinUI 保存其它设置保留旧 clean_sources=false'
    $unprocessed = Join-Path $watch 'diag_unprocessed.tgz'
    Copy-Item -LiteralPath (Join-Path $testRoot 'fixture.tgz') -Destination $unprocessed
    [void](Open-Settings)
    Select-Section '目录管理'
    Assert-Preview ((Find-Id 'ScanWatchFolder').Current.IsEnabled -and (Find-Id 'CleanupWatchFolder').Current.IsEnabled -and (Find-Id 'RemoveWatchFolder').Current.IsEnabled) '暂停后目录扫描、清理和移除仍可使用'
    Invoke-Element (Find-Id 'CleanupWatchFolder')
    Assert-Preview ([System.Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq '取消') '真实目录清理默认取消'
    Verify-CleanupLayout '真实核心隔离清理确认'
    Save-Preview '14-folder-cleanup-confirm'
    Invoke-Element (Find-Name '取消')
    Assert-Preview ((Test-Path $existing) -and (Test-Path $sessionReport)) '取消目录清理保留源包和报告'
    Invoke-Element (Find-Id 'CleanupWatchFolder')
    $packageCount = [int]([regex]::Match((Find-Id 'CleanupPackages').Current.Name,'\d+').Value)
    $resultCount = [int]([regex]::Match((Find-Id 'CleanupResults').Current.Name,'\d+').Value)
    Invoke-Element (Find-Name "清理 $($packageCount+$resultCount) 项")
    Wait-Core { !(Test-Path $existing) -and !(Test-Path $writing) -and !(Test-Path $sessionReport) } '手动清理忽略保留天数，删除解压结果、报告及对应源包'
    Assert-Preview (!(Test-Path $unprocessed) -and !(Test-Path (Join-Path $watch 'diag_downtime.tgz'))) '手动按类别确认包含从未分析过的日志包'
    Assert-Preview (!(Read-Config).clean_sources) '新手动清理不覆盖旧配置开关'
    Copy-Item -LiteralPath (Join-Path $testRoot 'fixture.tgz') -Destination $unprocessed
    Close-Settings
    Wait-Core { (Task-Count) -eq 0 } '目录清理后移除所有相关终态，旧中断记录不重新出现'
    [void](Open-Settings)
    Select-Section '目录管理'
    Invoke-Element (Find-Id 'RemoveWatchFolder')
    Wait-Core { (Read-Config).watch_dirs.Count -eq 0 } '行内移除真实保存监控目录配置'
    Assert-Preview ((Test-Path $watch) -and (Test-Path $unprocessed)) '移除目录保留现有源文件'
    Close-Settings
    $core = Core-Process
    Stop-Preview
    Wait-Core { !(Get-Process -Id $core.ProcessId -ErrorAction SilentlyContinue) } '正常退出等待核心停止且没有孤儿进程'
    $record = @{status='passed';checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();test_directory=$testRoot;dpi=$testedDpi;startup='not modified'}
    $record | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'core-results.json') -Encoding UTF8
    Write-Output "真实核心验收完成：$($script:Checks.Count) 项；$($script:Screenshots.Count) 张截图。"
} catch {
    $failure = $_
    Write-Output $failure.ScriptStackTrace
    try { Save-Preview 'verification-failure' } catch { Write-Output '无法截取核心验收失败的界面' }
    @{status='failed';error=$failure.Exception.Message;checks=$script:Checks.ToArray();screenshots=$script:Screenshots.ToArray();test_directory=$testRoot} |
        ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutputDirectory 'core-results.json') -Encoding UTF8
    throw $failure
} finally {
    if ($updateListener) { $updateListener.Stop() }
    [void][CoreTestNative]::UnregisterHotKey([IntPtr]::Zero,991)
    [void][CoreTestNative]::UnregisterHotKey([IntPtr]::Zero,992)
    if ($script:PreviewProcess -and !$script:PreviewProcess.HasExited) { $script:PreviewProcess.Kill(); [void]$script:PreviewProcess.WaitForExit(5000) }
    # 保留隔离测试目录，方便排查和复核，不自动递归删除。
    Write-Output "测试数据：$testRoot"
}
