param([string]$Executable = "$PSScriptRoot/../dev-data/winui-preview/app/UGREEN-NasDiag.exe", [string]$Output = "$PSScriptRoot/../dev-data/window-ranges", [string]$RuntimeExecutable)

$helpers = [IO.File]::ReadAllText("$PSScriptRoot/verify_ui_preview.ps1")
. ([scriptblock]::Create($helpers.Substring(0,$helpers.IndexOf("`ntry {")))) $Executable $Output
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class RangeNative {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern int GetWindowLongW(IntPtr window, int index);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string className, IntPtr title);
}
'@
function Read-Size([IntPtr]$Handle, [switch]$Client) {
    $rect = New-Object PreviewWindowNative+Rect
    if ($Client) { $rect = New-Object RangeNative+Rect; [void][RangeNative]::GetClientRect($Handle,[ref]$rect) } else { [void][PreviewWindowNative]::GetWindowRect($Handle,[ref]$rect) }
    return @(($rect.Right-$rect.Left),($rect.Bottom-$rect.Top))
}
function Test-ContentZoom([IntPtr]$Handle, [string]$Id, [int[]]$Default, [int[]]$Large, [switch]$Client) {
    $previous = $script:PreviewHandle
    Switch-Root $Handle
    $dpi = [PreviewWindowNative]::GetDpiForWindow($Handle)/96.0
    $outer = Read-Size $Handle
    $inner = Read-Size $Handle -Client:$Client
    try {
        $heights = foreach ($size in @($Default,$Large,$Default)) {
            [void][PreviewWindowNative]::SetWindowPos($Handle,[IntPtr]::Zero,0,0,([int]($size[0]*$dpi)+$outer[0]-$inner[0]),([int]($size[1]*$dpi)+$outer[1]-$inner[1]),0x16)
            Start-Sleep -Milliseconds 320
            $control = Find-Id $Id
            if (!$control) { throw "未找到缩放验收控件 $Id" }
            if ($size[0] -eq $Large[0] -and $Id -in @('TaskName','AutostartSwitch')) {
                Save-Preview ("zoom-"+$Id)
                if ($Id -eq 'AutostartSwitch') {
                    $pattern = $control.GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern)
                    $original = $pattern.Current.ToggleState
                    $bounds = $control.Current.BoundingRectangle
                    foreach ($click in @(1,2)) {
                        [void][PreviewWindowNative]::MovePointer([int]($bounds.Left+$bounds.Width/2),[int]($bounds.Top+$bounds.Height/2))
                        [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
                        [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
                        Start-Sleep -Milliseconds ([Windows.Forms.SystemInformation]::DoubleClickTime + 100)
                        Assert-Preview (($pattern.Current.ToggleState -eq $original) -eq ($click -eq 2)) "放大后实际点击设置开关，第 $click 次切换生效"
                    }
                }
            }
            $control.Current.BoundingRectangle.Height
        }
        $ratio = [Math]::Min($Large[0]/$Default[0],$Large[1]/$Default[1])
        Assert-Preview ($heights[0] -gt 0 -and [Math]::Abs($heights[1]-$heights[0]*$ratio) -le 2 -and [Math]::Abs($heights[2]-$heights[0]) -le 1) "$Id 实际控件高度 $($heights -join ' → ')，放大约 $([Math]::Round($ratio,2)) 倍后还原"
    } finally { Switch-Root $previous }
}
function Test-Range([IntPtr]$Handle, $Bounds, [switch]$Client) {
    $scale = [PreviewWindowNative]::GetDpiForWindow($Handle)/96.0
    $work = [Windows.Forms.Screen]::FromHandle($Handle).WorkingArea
    foreach ($index in @(0,2)) {
        $requested = if ($index -eq 0) { 50 } else { 4000 }
        [void][PreviewWindowNative]::SetWindowPos($Handle,[IntPtr]::Zero,0,0,$requested,$requested,0x16)
        Start-Sleep -Milliseconds 200
        $size = Read-Size $Handle -Client:$Client
        $outer = Read-Size $Handle
        $wantW = [Math]::Min($Bounds[$index]*$scale,$work.Width-$outer[0]+$size[0]); $wantH = [Math]::Min($Bounds[$index+1]*$scale,$work.Height-$outer[1]+$size[1])
        Assert-Preview ([Math]::Abs($size[0]-$wantW) -le 1 -and [Math]::Abs($size[1]-$wantH) -le 1) "原生尺寸 $size 符合 $wantW × $wantH"
    }
}
$dataDir = Join-Path $OutputDirectory ([guid]::NewGuid().ToString('N'))
$originalPointer = [Windows.Forms.Cursor]::Position
function Test-CornerDrag([IntPtr]$Handle, [switch]$Client, [int]$Direction=1) {
    $rect = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::SetForegroundWindow($Handle)
    [void][PreviewWindowNative]::GetWindowRect($Handle,[ref]$rect)
    $before = Read-Size $Handle -Client:$Client
    $cornerX = $rect.Right-3; $cornerY = $rect.Bottom-3
    [void][PreviewWindowNative]::MovePointer($cornerX,$cornerY)
    Start-Sleep -Milliseconds 100
    [PreviewWindowNative]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
    try {
        foreach ($delta in @(8,24,40,54)) { [void][PreviewWindowNative]::MovePointer(($cornerX+$Direction*$delta),($cornerY+$Direction*5)); Start-Sleep -Milliseconds 60 }
    } finally { [PreviewWindowNative]::mouse_event(4,0,0,0,[UIntPtr]::Zero) }
    Start-Sleep -Milliseconds 250
    $after = Read-Size $Handle -Client:$Client
    Assert-Preview (($after[0]-$before[0])*$Direction -gt 4 -and [Math]::Abs($after[1]-$after[0]*$before[1]/$before[0]) -le 2) "实际拖动右下角 $before → $after 保持比例"
}
try {
    Start-Preview "--preview-state client-delete --data-dir `"$dataDir`""
    Test-ContentZoom $script:MainHandle 'CloudLogs' @(600,360) @(825,573)
    Test-ContentZoom $script:MainHandle 'TaskName' @(600,360) @(825,573)
    $dpi = [PreviewWindowNative]::GetDpiForWindow($script:MainHandle)/96.0
    [void][PreviewWindowNative]::SetWindowPos($script:MainHandle,[IntPtr]::Zero,0,0,([int](825*$dpi)),([int](573*$dpi)),0x16)
    Start-Sleep -Milliseconds 300
    foreach ($name in @('Windows.zip','iOS.zip')) {
        Show-TaskMenu (Find-Task $name)
        (Find-Name '删除文件…').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
        Start-Sleep -Milliseconds 200
        Invoke-Element (Find-Id 'DeleteClientBoth')
        $paths = (Find-Id 'DeletePaths').Current.Name
        Assert-Preview ($paths.Contains($name) -and $paths.Contains('处理结果目录') -and ($paths.Contains('解密 ZIP') -eq ($name -eq 'iOS.zip'))) "$name 确认框列出本条原包及实际结果类型"
        Assert-Preview ((Find-Name '取消').Current.BoundingRectangle.Height -gt 0 -and !(Find-Name '删除').Current.IsOffscreen) "$name 放大窗口内的确认和取消按钮可见"
        Invoke-Element (Find-Name '取消')
        Assert-Preview ([bool](Find-Task $name)) "$name 取消后任务保留"
    }
    [void][PreviewWindowNative]::SetWindowPos($script:MainHandle,[IntPtr]::Zero,0,0,([int](600*$dpi)),([int](360*$dpi)),0x16)
    Start-Sleep -Milliseconds 300
    Test-CornerDrag $script:MainHandle
    Test-CornerDrag $script:MainHandle -Direction -1
    $beforeMax = Read-Size $script:MainHandle
    [void][PreviewWindowNative]::PostMessageW($script:MainHandle,0x112,[UIntPtr]::new(0xF030),[IntPtr]::Zero)
    Start-Sleep -Milliseconds 350
    $max = Read-Size $script:MainHandle
    $scale = [PreviewWindowNative]::GetDpiForWindow($script:MainHandle)/96.0
    $work = [Windows.Forms.Screen]::FromHandle($script:MainHandle).WorkingArea
    Assert-Preview ([math]::Abs($max[0]-[math]::Min(1040*$scale,$work.Width)) -le 1 -and [math]::Abs($max[1]-[math]::Min(800*$scale,$work.Height)) -le 1) "主窗口实际最大化 $max"
    [void][PreviewWindowNative]::PostMessageW($script:MainHandle,0x112,[UIntPtr]::new(0xF120),[IntPtr]::Zero)
    Start-Sleep -Milliseconds 350
    Assert-Preview ((Read-Size $script:MainHandle) -join ',' -eq ($beforeMax -join ',')) '还原至拖动后的尺寸'
    [void][PreviewWindowNative]::SetForegroundWindow($script:MainHandle)
    if ([RangeNative]::GetForegroundWindow() -ne $script:MainHandle) { throw '贴靠验收需要隔离窗口获得焦点' }
    [PreviewWindowNative]::keybd_event(0x5b,0,0,[UIntPtr]::Zero)
    try { [PreviewWindowNative]::keybd_event(0x25,0,0,[UIntPtr]::Zero); [PreviewWindowNative]::keybd_event(0x25,0,2,[UIntPtr]::Zero) }
    finally { [PreviewWindowNative]::keybd_event(0x5b,0,2,[UIntPtr]::Zero) }
    Start-Sleep -Milliseconds 600
    $snap = New-Object PreviewWindowNative+Rect
    [void][PreviewWindowNative]::GetWindowRect($script:MainHandle,[ref]$snap)
    Assert-Preview ([math]::Abs($snap.Left-$work.Left) -lt 16*$scale -and $snap.Right-$snap.Left -le 1040*$scale+1 -and $snap.Bottom-$snap.Top -le 800*$scale+1) 'Win+左贴靠后仍在设计上限内'
    Test-Range $script:MainHandle @(520,360,1040,800)
    Set-LogExpanded $true
    Assert-Preview ((Read-Size $script:MainHandle)[1] -le $max[1] -and (Find-Task 'Windows.zip').Current.BoundingRectangle.Height -gt 0) '上限高度展开运行日志时仍显示任务'
    Set-LogExpanded $false
    $originalScreen = [Windows.Forms.Screen]::FromHandle($script:MainHandle)
    foreach ($screen in [Windows.Forms.Screen]::AllScreens) {
        if ($screen.DeviceName -eq $originalScreen.DeviceName) { continue }
        $area = $screen.WorkingArea
        [void][PreviewWindowNative]::SetWindowPos($script:MainHandle,[IntPtr]::Zero,$area.Left,$area.Top,0,0,0x15)
        Start-Sleep -Milliseconds 400
        Test-Range $script:MainHandle @(520,360,1040,800)
        Assert-Preview ([Windows.Forms.Screen]::FromHandle($script:MainHandle).DeviceName -eq $screen.DeviceName) "跨屏实测 DPI $([PreviewWindowNative]::GetDpiForWindow($script:MainHandle))"
    }
    [void][PreviewWindowNative]::SetWindowPos($script:MainHandle,[IntPtr]::Zero,($work.Left+40),($work.Top+40),0,0,0x15)
    Start-Sleep -Milliseconds 400
    $settings = Open-Settings
    Test-ContentZoom $settings 'AutostartSwitch' @(580,350) @(780,570)
    Test-Range $settings @(480,350,840,720)
    Assert-Preview (!(Find-Id 'OpenHelp')) '设置导航已释放帮助图标位置'
    Select-Section '关于与更新'
    Invoke-Element (Find-Id 'CheckUpdate')
    $update = Find-Window '软件更新'
    Assert-Preview ($update -ne [IntPtr]::Zero) '已打开更新窗口'
    Test-ContentZoom $update 'UpdateLater' @(480,420) @(600,525)
    Test-Range $update @(400,300,720,640)
    [void][PreviewWindowNative]::PostMessageW($update,0x10,[UIntPtr]::Zero,[IntPtr]::Zero)
    Close-Settings
    Invoke-Element (Find-Id 'CloudLogs')
    $cloud = Find-Window '云端日志'
    Assert-Preview ($cloud -ne [IntPtr]::Zero) '已打开云端选择窗'
    Assert-Preview (([RangeNative]::GetWindowLongW($cloud,-16) -band 0x30000) -eq 0) '云端标题栏仅保留关闭按钮'
    Test-CornerDrag $cloud -Client
    Test-CornerDrag $cloud -Client -Direction -1
    Test-ContentZoom $cloud 'CloudSerial' @(480,80) @(552,92) -Client
    Test-Range $cloud @(480,80,560,600) -Client
    [void][PreviewWindowNative]::PostMessageW($cloud,0x10,[UIntPtr]::Zero,[IntPtr]::Zero)
    Start-Sleep -Milliseconds 400
    Assert-Preview ((Find-Window '云端日志') -eq [IntPtr]::Zero) '关闭后云端选择窗已退出'
    Invoke-Element (Find-Id 'CloudLogs')
    Assert-Preview ((Find-Window '云端日志') -ne [IntPtr]::Zero) '主窗口可重新打开云端选择窗'
    if ($RuntimeExecutable) {
        Stop-Preview
        $PreviewExe = (Resolve-Path -LiteralPath $RuntimeExecutable).Path
        $testRoot = Join-Path ([IO.Path]::GetTempPath()) ('ugreen-installer-'+[guid]::NewGuid().ToString('N'))
        $data = Join-Path $testRoot 'data'
        [void][IO.Directory]::CreateDirectory($data)
        $samples = Join-Path $testRoot 'samples'
        $decoded = Join-Path $samples 'iOS-decoded'
        [void][IO.Directory]::CreateDirectory($decoded)
        $source = Join-Path $samples 'iOS.zip'
        $archive = Join-Path $samples 'iOS-decoded.zip'
        [IO.File]::WriteAllText((Join-Path $decoded 'example.log'),'isolated fixture')
        Compress-Archive -LiteralPath (Join-Path $decoded 'example.log') -DestinationPath $source
        Copy-Item -LiteralPath $source -Destination $archive
        $entry = @{Id='test-ios';Serial='EXAMPLE';LocalPath=$source;DownloadedAt=[DateTimeOffset]::UtcNow.ToString('o');DecodedArchive=$archive;DecodedDirectory=$decoded;Stage=5;Status='已解密';Directory=$samples;Log=@{Id='test-ios';Sn='EXAMPLE';FilePath='iOS.zip';LogType='client';ClientType='ios';FileType='IOS_CLIENT_LOG';CreatedAt=''}}
        [IO.File]::WriteAllText((Join-Path $data 'proadmin-downloads.json'),(ConvertTo-Json -InputObject @($entry) -Depth 4))
        $initial = @{watch_dirs=@($samples);close_to_tray=$false;monitor_enabled=$false;autostart=$false;hotkey_enabled=$false;update_check=$false;tool_store_url='';open_mode='none'} | ConvertTo-Json
        [IO.File]::WriteAllText((Join-Path $data 'config.json'),$initial)
        Start-Preview "--data-dir `"$data`" --installer-test-root `"$testRoot`""
        $settings = Open-Settings
        Select-Section '日志平台'
        Invoke-Element (Find-Id 'CloudLogin')
        $login = Find-Window '登录管理平台'
        Assert-Preview ($login -ne [IntPtr]::Zero) '隔离正式客户端已打开平台登录窗口'
        Test-ContentZoom $login 'LoginStatus' @(900,680) @(1080,816)
        Test-Range $login @(720,520,1280,900)
        [void][PreviewWindowNative]::PostMessageW($login,0x10,[UIntPtr]::Zero,[IntPtr]::Zero)
        Close-Settings
        foreach ($scope in @('DeleteClientSource','DeleteClientOutput')) {
            Show-TaskMenu (Find-Task 'iOS.zip')
            (Find-Name '删除文件…').GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
            Start-Sleep -Milliseconds 200
            Invoke-Element (Find-Id $scope)
            $paths = (Find-Id 'DeletePaths').Current.Name
            $expected = if ($scope -eq 'DeleteClientSource') { @($source) } else { @($archive,$decoded) }
            $actual = @($paths -split '\r?\n' | Where-Object { [IO.Path]::IsPathFullyQualified($_) })
            Assert-Preview (($actual -join '|') -eq ($expected -join '|')) "正式客户端 $scope 确认路径与隔离样本一致"
            Invoke-Element (Find-Name '删除')
            foreach ($path in $expected) { Assert-Preview (!(Test-Path -LiteralPath $path)) "正式客户端 $scope 已从磁盘删除 $([IO.Path]::GetFileName($path))" }
            if ($scope -eq 'DeleteClientSource') {
                Assert-Preview ((Test-Path -LiteralPath $archive) -and (Test-Path -LiteralPath $decoded)) '仅删原包保留解密 ZIP 和目录'
            }
            Start-Preview "--data-dir `"$data`" --installer-test-root `"$testRoot`""
        }
        $deadline = (Get-Date).AddSeconds(5)
        while (!(Find-Id 'EmptyAnalyze') -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 100 }
        Assert-Preview ([bool](Find-Id 'EmptyAnalyze') -and !(Find-Id 'TaskList')) '删除结果后重启正式客户端，列表显示空状态'
        [void](Open-Settings)
        Set-SettingsChoice 'CloseMode' '隐藏到托盘'
        Close-Settings
        [void][PreviewWindowNative]::PostMessageW($script:MainHandle,0x10,[UIntPtr]::Zero,[IntPtr]::Zero)
        $deadline = (Get-Date).AddSeconds(4)
        do {
            Start-Sleep -Milliseconds 100
            $ball = [RangeNative]::FindWindowW(('NasDiagFloatingBall_'+$script:PreviewProcess.Id),[IntPtr]::Zero)
        } while ($ball -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline)
        Assert-Preview ($ball -ne [IntPtr]::Zero) '隔离客户端隐藏后显示悬浮球'
        $ballSize = Read-Size $ball
        $pixels = [Math]::Round(64*[PreviewWindowNative]::GetDpiForWindow($ball)/96.0)
        Assert-Preview ($ballSize[0] -eq $pixels -and $ballSize[1] -eq $pixels) "悬浮球实测 $ballSize，符合固定 64×64 DIP"
        [void][PreviewWindowNative]::PostMessageW($script:MainHandle,0x8001,[UIntPtr]::Zero,[IntPtr]0x202)
        Start-Sleep -Milliseconds 250
        [void](Open-Settings)
        Set-SettingsChoice 'CloseMode' '退出软件'
        Close-Settings
    }
} finally { Stop-Preview; [Windows.Forms.Cursor]::Position = $originalPointer; $script:Checks | ConvertTo-Json | Set-Content (Join-Path $OutputDirectory 'checks.json') -Encoding utf8 }
