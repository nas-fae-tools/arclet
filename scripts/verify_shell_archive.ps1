param(
    [string]$Executable = "$PSScriptRoot/../dev-data/winui/app/UGREEN-NasDiag.exe",
    [string]$Output = "$PSScriptRoot/../dev-data/winui/shell-archive"
)

# 使用已有真实 Explorer 操作与随机注册表动词；产品菜单、用户包及已有窗口不变。
$source = [IO.File]::ReadAllText("$PSScriptRoot/verify_shell_analysis.ps1").Replace("`r`n","`n")
$boundary = $source.IndexOf('try {' + "`n" + '    $foreground =')
if ($boundary -lt 0) { throw '找不到资源管理器验收辅助函数边界' }
$prefix = $source.Substring(0,$boundary).Replace('$PSScriptRoot',$PSScriptRoot).
    Replace('--shell-analyze','--shell-archive').Replace('用 NAS诊断助手分析（隔离验收）','归档原包（隔离验收）')
. ([scriptblock]::Create($prefix)) $Executable $Output
$archiveRoot = Join-Path $testRoot '归档'
[void][IO.Directory]::CreateDirectory($archiveRoot)
$config = [IO.File]::ReadAllText($configPath) | ConvertFrom-Json
$config | Add-Member archive_dir $archiveRoot
[IO.File]::WriteAllText($configPath, ($config | ConvertTo-Json), (New-Object System.Text.UTF8Encoding))
$fixture = @'
import io,json,tarfile,sys,pathlib
for name in ['资源管理器 中文.tgz','后台实例 归档.tgz']:
    p=pathlib.Path(sys.argv[1])/name
    with tarfile.open(p,'w:gz') as package:
        b=json.dumps({'sn':'EXPLORER123'}).encode()
        h=tarfile.TarInfo('logs/sysinfo.json');h.size=len(b);package.addfile(h,io.BytesIO(b))
'@
python -X utf8 -c $fixture $packages
if ($LASTEXITCODE -ne 0) { throw '创建资源管理器归档样本失败' }

try {
    $menuRegistered = $true
    Set-TestShellMenu 'register'
    $shell.Open($packages)
    Wait-Shell {
        foreach ($candidate in $shell.Windows()) {
            try { if ($candidate.Document.Folder.Self.Path -eq $packages) { $script:explorer=$candidate; return $true } } catch { }
        }; return $false
    } '打开隔离资源管理器窗口'
    Open-ShellMenu @('资源管理器 中文.tgz')
    Wait-Shell { Find-ShellMenu } '真实 Explorer 显示单选归档菜单'
    $menu = Find-ShellMenu
    [void][PreviewWindowNative]::MovePointer([int](($menu[0]+$menu[2])/2),[int](($menu[1]+$menu[3])/2))
    [ShellTestNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
    [ShellTestNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
    Wait-Shell {
        $processes = @(Get-CimInstance Win32_Process -Filter "Name='UGREEN-NasDiag.exe'" | Where-Object { $_.ExecutablePath -eq $PreviewExe -and $_.CommandLine.Contains($data) })
        if ($processes.Count -ne 1) { return $false }
        $script:PreviewProcess = Get-Process -Id $processes[0].ProcessId
        $script:MainHandle = [ShellTestNative]::Find($script:PreviewProcess.Id)
        return $script:MainHandle -ne [IntPtr]::Zero
    } '真实菜单冷启动单个归档主实例'
    $script:PreviewHandle = $script:MainHandle
    Switch-Root $script:MainHandle
    Wait-Shell { $button=Find-Name '归档'; $button -and $button.Current.IsEnabled } '点击 Explorer 菜单进入归档确认'
    Assert-Preview (Test-Path -LiteralPath (Join-Path $packages '资源管理器 中文.tgz')) '真实菜单确认前保留原包'
    Save-Preview 'explorer-archive-confirm'
    Invoke-Element (Find-Name '归档')
    Wait-Shell { !(Test-Path -LiteralPath (Join-Path $packages '资源管理器 中文.tgz')) } '真实 Explorer 确认后移动原包'
    Assert-Preview ([bool](Find-Name '选择或拖入日志包') -and !(Find-Id 'SelectionMode').Current.IsEnabled) '真实 Explorer 未分析归档不创建分析任务'
    Assert-Preview ((Get-ChildItem -LiteralPath $archiveRoot -Recurse -File).Count -eq 1) '真实 Explorer 归档只生成原包副本'
    Stop-Preview
    # 原分析入口冷启动保持隐藏；转交归档须主动加载窗口树，不能丢失确认请求。
    $analysisPath = Join-Path $packages '冷启动 中文.tgz'
    $script:PreviewProcess = Start-Process -FilePath $PreviewExe -ArgumentList "--data-dir `"$data`" --shell-analyze `"$analysisPath`"" -WindowStyle Hidden -PassThru
    Wait-Shell { $script:MainHandle=[ShellTestNative]::Find($script:PreviewProcess.Id); $script:MainHandle -ne [IntPtr]::Zero -and (Test-Path -LiteralPath (Join-Path $packages '冷启动 中文/report/report.html')) } '分析入口建立隐藏主实例'
    Assert-Preview (![ShellTestNative]::IsWindowVisible($script:MainHandle)) '分析入口保留后台运行'
    Submit-ShellInput (Join-Path $packages '后台实例 归档.tgz')
    Switch-Root $script:MainHandle
    Wait-Shell { $button=Find-Name '归档'; $button -and $button.Current.IsEnabled } '隐藏实例接收归档后加载窗口并显示确认'
    Assert-Preview ([ShellTestNative]::IsWindowVisible($script:MainHandle) -and (Test-Path -LiteralPath (Join-Path $packages '后台实例 归档.tgz'))) '隐藏实例转交仍等待用户确认'
    Invoke-Element (Find-Name '取消')
    $completed = $true
} catch {
    try { Switch-Root $script:MainHandle; Write-Output (Find-Id 'PreviewFeedback').Current.Name; Save-Preview 'shell-archive-failure' } catch { }
    throw
} finally {
    if ($menuRegistered) { Set-TestShellMenu 'remove' }
    if ($explorer) { $explorer.Quit() }
    Stop-Preview
    @{completed=$completed;checks=$script:Checks.ToArray();test_directory=$testRoot;screenshots=$script:Screenshots.ToArray()} |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $OutputDirectory 'shell-archive-results.json') -Encoding UTF8
    Write-Output "资源管理器归档实测 $($script:Checks.Count) 项；完成：$completed。"
}
