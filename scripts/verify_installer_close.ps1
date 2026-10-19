param(
    [Parameter(Mandatory = $true)][string]$Installer,
    [Parameter(Mandatory = $true)][string]$Executable,
    [Parameter(Mandatory = $true)][string]$TestRoot,
    [string]$Output = "$PSScriptRoot/../dev-data/winui/installation/native-close"
)

# 使用真实 WinUI、核心和原生安装向导；所有进程、数据、互斥量和安装登记均来自隔离安装。
$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
$boundary = $helpers.IndexOf("`ntry {")
. ([scriptblock]::Create($helpers.Substring(0,$boundary))) $Executable $Output
$TestRoot = [IO.Path]::GetFullPath($TestRoot)
if ([IO.Path]::GetDirectoryName($TestRoot) -ne [IO.Path]::GetTempPath().TrimEnd('\') -or
    [IO.Path]::GetFileName($TestRoot) -notmatch '^ugreen-installer-[0-9a-f]{32}$' -or
    !(Test-Path -LiteralPath $TestRoot -PathType Container) -or
    !$PreviewExe.StartsWith($TestRoot + '\', [StringComparison]::OrdinalIgnoreCase)) {
    throw '自动关闭验收仅允许隔离安装目录。'
}
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class InstallerCloseNative {
    public sealed class Control { public IntPtr Handle; public string Text; public string Class; public int Id; }
    private delegate bool EnumProc(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc callback, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumChildWindows(IntPtr window, EnumProc callback, IntPtr data);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowTextW(IntPtr window, StringBuilder text, int capacity);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetClassNameW(IntPtr window, StringBuilder text, int capacity);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out int process);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] private static extern bool IsWindowEnabled(IntPtr window);
    [DllImport("user32.dll")] private static extern int GetDlgCtrlID(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr window, uint message, UIntPtr command, IntPtr data);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr window, uint message, UIntPtr command, IntPtr data);
    public static IntPtr FindSetup() {
        IntPtr result = IntPtr.Zero;
        EnumWindows((window, data) => {
            var text = new StringBuilder(512); GetWindowTextW(window, text, text.Capacity);
            if (IsWindowVisible(window) && text.ToString().Contains("NAS诊断助手（安装验证）")) { result=window; return false; }
            return true;
        }, IntPtr.Zero);
        return result;
    }
    public static IntPtr FindApplication(int process) {
        IntPtr result = IntPtr.Zero;
        EnumWindows((window, data) => {
            int owner; GetWindowThreadProcessId(window, out owner);
            if (owner != process) return true;
            var text = new StringBuilder(512); GetWindowTextW(window, text, text.Capacity);
            if (text.ToString().StartsWith("NAS诊断助手 v", StringComparison.Ordinal)) { result=window; return false; }
            return true;
        }, IntPtr.Zero);
        return result;
    }
    public static Control[] Controls(int process) {
        var result = new List<Control>();
        EnumWindows((window, data) => {
            int owner; GetWindowThreadProcessId(window, out owner);
            if (owner != process) return true;
            EnumChildWindows(window, (child, unused) => {
                if (!IsWindowVisible(child) || !IsWindowEnabled(child)) return true;
                var text = new StringBuilder(1024); GetWindowTextW(child, text, text.Capacity);
                var name = new StringBuilder(128); GetClassNameW(child, name, name.Capacity);
                result.Add(new Control { Handle=child, Text=text.ToString(), Class=name.ToString(), Id=GetDlgCtrlID(child) });
                return true;
            }, IntPtr.Zero);
            return true;
        }, IntPtr.Zero);
        return result.ToArray();
    }
}
'@
$data = Join-Path $TestRoot 'data'
$configPath = Join-Path $data 'config.json'
$script:SetupProcess = $null
$script:SetupOwner = 0
$script:CoreProcess = $null
$script:CloseCases = New-Object 'System.Collections.Generic.List[object]'
$completed = $false

function Wait-Close([scriptblock]$Condition, [string]$Message, [int]$Seconds = 30) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    do {
        if (& $Condition) { Assert-Preview $true $Message; return }
        Start-Sleep -Milliseconds 100
    } while ((Get-Date) -lt $deadline)
    throw "超时：$Message"
}
function Start-CloseApp([string]$InputPath = '') {
    $config = @{autostart=$false;hotkey_enabled=$false;clean_enabled=$false;update_check=$false;
        floating_ball_enabled=$false;close_to_tray=$true;open_mode='none';recent_count=9;watch_dirs=@()}
    [IO.File]::WriteAllText($configPath,($config | ConvertTo-Json),(New-Object Text.UTF8Encoding $false))
    $arguments = "--data-dir `"$data`" --installer-test-root `"$TestRoot`""
    if ($InputPath) { $arguments = "--shell-analyze `"$InputPath`" " + $arguments }
    if ($InputPath) {
        # 右键分析按产品约定后台启动；用本进程 HWND 找到隐藏窗口，不要求 UIA 可见。
        $script:PreviewProcess = Start-Process -FilePath $PreviewExe -ArgumentList $arguments -PassThru
        Wait-Close {
            $script:MainHandle = [InstallerCloseNative]::FindApplication($script:PreviewProcess.Id)
            return $script:MainHandle -ne [IntPtr]::Zero
        } '后台分析已创建隔离主窗口'
    } else { Start-Preview $arguments }
    $script:TestedDpi = [PreviewWindowNative]::GetDpiForWindow($script:MainHandle)
    Wait-Close {
        $child = Get-CimInstance Win32_Process -Filter "Name='ugreen-diag-core.exe'" |
            Where-Object { $_.ParentProcessId -eq $script:PreviewProcess.Id }
        if ($child) { $script:CoreProcess = Get-Process -Id $child.ProcessId; return $true }
        return $false
    } '隔离前端启动自己的分析核心'
}
function Assert-AppExited {
    Wait-Close { $script:PreviewProcess.HasExited } '前端通过正常退出完全结束'
    Wait-Close { $script:CoreProcess.HasExited } '前端退出前已结束自己的核心'
    $config = Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json
    Assert-Preview ($config.recent_count -eq 9 -and !$config.autostart) '退出后保留用户设置'
}
function Close-TestApp {
    if ($script:PreviewProcess -and !$script:PreviewProcess.HasExited) {
        $script:MainHandle = [InstallerCloseNative]::FindApplication($script:PreviewProcess.Id)
        [void][InstallerCloseNative]::SendMessageW($script:MainHandle,0x11,[UIntPtr]::Zero,[IntPtr]::new(1))
        [void][InstallerCloseNative]::PostMessageW($script:MainHandle,0x16,[UIntPtr]::new(1),[IntPtr]::new(1))
        Assert-AppExited
    }
}
function Find-SetupControl([string]$Pattern) {
    @([InstallerCloseNative]::Controls($script:SetupOwner) |
        Where-Object { $_.Class -match 'Button$|CheckBox$' -and $_.Text -match $Pattern } | Select-Object -First 1)
}
function Click-Setup([string]$Pattern) {
    $control = Find-SetupControl $Pattern
    if ($control.Count -eq 0) { return $false }
    [void][InstallerCloseNative]::PostMessageW($control[0].Handle,0xF5,[UIntPtr]::Zero,[IntPtr]::Zero)
    return $true
}
function Open-ClosePrompt([string]$Label) {
    $arguments = "/SP- /NORESTART /LOG=`"$(Join-Path $TestRoot ($Label + '.log'))`""
    $script:SetupProcess = Start-Process -FilePath $Installer -ArgumentList $arguments -PassThru
    $script:SetupOwner = 0
    Wait-Close {
        if ($script:SetupProcess.HasExited) { throw '安装器在显示原生关闭提示前退出。' }
        $window = [InstallerCloseNative]::FindSetup()
        if ($window -eq [IntPtr]::Zero) { return $false }
        $owner = 0
        [void][InstallerCloseNative]::GetWindowThreadProcessId($window,[ref]$owner)
        $info = Get-CimInstance Win32_Process -Filter "ProcessId=$owner"
        if ($owner -ne $script:SetupProcess.Id -and $info.ParentProcessId -ne $script:SetupProcess.Id) {
            throw '安装窗口不属于本次测试启动的安装进程。'
        }
        $script:SetupOwner = $owner
        if ((Find-SetupControl '^自动关闭应用程序').Count -gt 0) {
            Switch-Root $window
            Save-Preview $Label
            Switch-Root $script:MainHandle
            return $true
        }
        [void](Click-Setup '^(下一步|安装)')
        return $false
    } '原生安装向导显示自动关闭应用程序选项' 45
}
function Finish-Setup([bool]$Launch = $false) {
    $finishState = @{configured=$false}
    Wait-Close {
        if ($script:SetupProcess.HasExited) { return $true }
        if (!$finishState.configured -and (Find-SetupControl '^完成').Count -gt 0) {
            # Inno 的启动选项是自绘列表项，不能用普通 CheckBox 消息读写。
            # 唯一启动项默认勾选；需要不启动时用列表的原生空格键切换一次。
            $runList = [InstallerCloseNative]::Controls($script:SetupOwner) |
                Where-Object { $_.Class -eq 'TNewCheckListBox' } | Select-Object -First 1
            if (!$runList) { throw '完成页缺少启动选项列表。' }
            if (!$Launch) {
                [void][InstallerCloseNative]::SendMessageW($runList.Handle,0x186,[UIntPtr]::Zero,[IntPtr]::Zero)
                [void][InstallerCloseNative]::SendMessageW($runList.Handle,0x100,[UIntPtr]::new(0x20),[IntPtr]::Zero)
                [void][InstallerCloseNative]::SendMessageW($runList.Handle,0x101,[UIntPtr]::new(0x20),[IntPtr]::Zero)
            }
            $finishState.configured = $true
        }
        [void](Click-Setup '^(确定|完成|是|中止)')
        # Windows 消息框按钮使用系统语言；按标准 ID 识别，避免英文 CI 上漏点 Yes/OK。
        # 仅匹配本次安装进程的原生 Button，不命中向导自身的 TNewButton。
        $buttons = @([InstallerCloseNative]::Controls($script:SetupOwner) | Where-Object { $_.Class -eq 'Button' })
        # 单个 OK 消息框的实际控件可能使用 IDCANCEL(2)，以支持 Esc；仅单按钮时接受它。
        $confirmation = $buttons | Where-Object { $_.Id -in @(1,3,6) -or ($_.Id -eq 2 -and $buttons.Count -eq 1) } | Select-Object -First 1
        if ($confirmation) { [void][InstallerCloseNative]::PostMessageW($confirmation.Handle,0xF5,[UIntPtr]::Zero,[IntPtr]::Zero) }
        return $false
    } '本次安装向导已结束' 90
    $script:SetupProcess.Refresh()
    $script:CloseCases.Add(@{exit=$script:SetupProcess.ExitCode;launch=$Launch})
}

try {
    Start-CloseApp
    [void][InstallerCloseNative]::SendMessageW($script:MainHandle,0x11,[UIntPtr]::Zero,[IntPtr]::new(1))
    [void][InstallerCloseNative]::SendMessageW($script:MainHandle,0x16,[UIntPtr]::Zero,[IntPtr]::new(1))
    Assert-Preview (!$script:PreviewProcess.HasExited -and !$script:CoreProcess.HasExited) '取消系统关闭通知后前端与核心继续运行'
    Open-ClosePrompt 'cancel-install'
    $probe = Start-Process -FilePath $PreviewExe -ArgumentList "--data-dir `"$data`" --installer-test-root `"$TestRoot`"" -PassThru -WindowStyle Hidden
    Wait-Close {
        $controls = [InstallerCloseNative]::Controls($probe.Id)
        return @($controls | Where-Object { $_.Text -like '*正在安装更新*' }).Count -gt 0 -and
            @($controls | Where-Object { $_.Class -eq 'Button' }).Count -eq 1
    } '安装期间阻止再次启动隔离程序'
    $button = [InstallerCloseNative]::Controls($probe.Id) | Where-Object { $_.Class -eq 'Button' } | Select-Object -First 1
    [void][InstallerCloseNative]::PostMessageW($button.Handle,0xF5,[UIntPtr]::Zero,[IntPtr]::Zero)
    Wait-Close { $probe.HasExited } '被阻止的启动正常结束'
    Assert-Preview ($probe.ExitCode -eq 1) '安装启动保护返回失败状态'
    [void](Click-Setup '^取消')
    Finish-Setup
    Assert-Preview (!$script:PreviewProcess.HasExited -and !$script:CoreProcess.HasExited) '取消安装不关闭程序或核心'
    Close-TestApp

    Start-CloseApp
    Open-ClosePrompt 'refuse-close'
    [void](Click-Setup '^不要关闭应用程序')
    Start-Sleep -Milliseconds 100
    [void](Click-Setup '^(下一步|安装)')
    Finish-Setup
    $refusal = [IO.File]::ReadAllText((Join-Path $TestRoot 'refuse-close.log'))
    Assert-Preview ($script:SetupProcess.ExitCode -ne 0 -and $refusal.Contains('尚未完全退出') -and
        !$refusal.Contains('Dest filename:')) '选择不关闭时在写入程序文件前停止安装'
    Assert-Preview (!$script:PreviewProcess.HasExited -and !$script:CoreProcess.HasExited) '拒绝关闭后程序与核心继续运行'
    Close-TestApp

    Start-CloseApp
    # 额外持有同一运行互斥，模拟关闭后仍有运行实例未释放资源。
    $remainingRuntime = New-Object Threading.Mutex $false,('UGREEN-NAS-Diag-Tools-Test-' + [IO.Path]::GetFileName($TestRoot).Substring(17))
    try {
        Open-ClosePrompt 'close-failure'
        [void](Click-Setup '^自动关闭应用程序')
        [void](Click-Setup '^(下一步|安装)')
        Assert-AppExited
        Finish-Setup
        $failure = [IO.File]::ReadAllText((Join-Path $TestRoot 'close-failure.log'))
        Assert-Preview ($script:SetupProcess.ExitCode -ne 0 -and $failure.Contains('尚未完全退出') -and
            !$failure.Contains('Dest filename:')) '关闭后运行互斥仍未释放时停止安装且不写入程序文件'
    } finally { $remainingRuntime.Dispose() }

    foreach ($mode in @('main','tray','settings','task')) {
        $inputPath = ''
        if ($mode -eq 'task') {
            $fixtureDirectory = Join-Path $TestRoot 'fixture'
            [void][IO.Directory]::CreateDirectory($fixtureDirectory)
            $sourceLog = Join-Path $fixtureDirectory 'messages.log'
            $chunk = [Text.Encoding]::UTF8.GetBytes(("Oct 18 12:00:00 nas kernel: installer shutdown verification`n" * 16384))
            $stream = [IO.File]::Create($sourceLog)
            try { for ($i=0; $i -lt 256; $i++) { $stream.Write($chunk,0,$chunk.Length) } } finally { $stream.Dispose() }
            $inputPath = Join-Path $TestRoot 'diag_installer_running.tgz'
            python -c 'import sys, tarfile; archive = tarfile.open(sys.argv[1], ''w:gz'', compresslevel=1); archive.add(sys.argv[2], arcname=''var/log/messages''); archive.close()' $inputPath $sourceLog
            if ($LASTEXITCODE -ne 0) { throw '创建真实分析测试包失败。' }
        }
        Start-CloseApp $inputPath
        if ($mode -eq 'task') {
            Wait-Close {
                if (!(Test-Path -LiteralPath (Join-Path $data 'processed.json'))) { return $false }
                $records = Get-Content -LiteralPath (Join-Path $data 'processed.json') -Raw | ConvertFrom-Json
                return @($records.PSObject.Properties.Value | Where-Object { $_.status -eq 'running' }).Count -gt 0
            } '真实日志包已进入分析阶段'
        }
        if ($mode -eq 'tray') {
            [void][InstallerCloseNative]::PostMessageW($script:MainHandle,0x10,[UIntPtr]::Zero,[IntPtr]::Zero)
            Wait-Close { ![InstallerCloseNative]::IsWindowVisible($script:MainHandle) -and !$script:PreviewProcess.HasExited } '关闭主窗口后真实驻留托盘'
        }
        if ($mode -eq 'settings') { [void](Open-Settings); Switch-Root $script:MainHandle }
        Open-ClosePrompt ('close-' + $mode)
        if ($mode -eq 'task') {
            $records = Get-Content -LiteralPath (Join-Path $data 'processed.json') -Raw | ConvertFrom-Json
            Assert-Preview (@($records.PSObject.Properties.Value | Where-Object { $_.status -eq 'running' }).Count -gt 0) '确认关闭前仍有真实分析任务正在执行'
        }
        [void](Click-Setup '^自动关闭应用程序')
        Start-Sleep -Milliseconds 100
        [void](Click-Setup '^(下一步|安装)')
        Assert-AppExited
        Finish-Setup ($mode -eq 'main')
        Assert-Preview ($script:SetupProcess.ExitCode -eq 0) "$mode 场景通过原生关闭后成功安装"
        if ($mode -eq 'main') {
            Wait-Close {
                $child = Get-CimInstance Win32_Process -Filter "Name='UGREEN-NasDiag.exe'" |
                    Where-Object { $_.ExecutablePath -eq $PreviewExe }
                if ($child) { $script:PreviewProcess = Get-Process -Id $child.ProcessId; return $true }
                return $false
            } '完成页成功启动隔离的新版本'
            Wait-Close { $script:MainHandle = Find-Window 'NAS诊断助手'; $script:MainHandle -ne [IntPtr]::Zero } '新版窗口正常显示'
            Wait-Close {
                $child = Get-CimInstance Win32_Process -Filter "Name='ugreen-diag-core.exe'" |
                    Where-Object { $_.ParentProcessId -eq $script:PreviewProcess.Id }
                if ($child) { $script:CoreProcess = Get-Process -Id $child.ProcessId; return $true }
                return $false
            } '新版重新启动自己的分析核心'
            Close-TestApp
        }
        if ($mode -eq 'task') { Assert-Preview ((Test-Path -LiteralPath $inputPath) -and (Test-Path -LiteralPath $sourceLog)) '结束分析后源日志包和文件保留' }
    }
    $completed = $true
} catch {
    $script:CloseError = $_.ToString()
    Write-Output "已完成的原生检查：$($script:Checks -join '；')"
    [InstallerCloseNative]::Controls($script:SetupOwner) | Select-Object Class,Id,Text | Format-Table -AutoSize | Out-String | Write-Output
    throw
} finally {
    try {
        Close-TestApp
        if ($script:SetupProcess -and !$script:SetupProcess.HasExited) { [void](Click-Setup '^取消'); Finish-Setup }
    } finally {
        @{status=$(if ($completed) {'passed'} else {'incomplete'});error=$script:CloseError;
            time=(Get-Date).ToString('o');os=[Environment]::OSVersion.Version.ToString();dpi=$script:TestedDpi;checks=$script:Checks.ToArray();
            screenshots=$script:Screenshots.ToArray();cases=$script:CloseCases.ToArray();test_directory=$TestRoot} |
            ConvertTo-Json -Depth 6 | Set-Content (Join-Path $OutputDirectory 'native-close-results.json') -Encoding UTF8
    }
}
Write-Output "原生安装关闭验收通过：$($script:Checks.Count) 项。"
