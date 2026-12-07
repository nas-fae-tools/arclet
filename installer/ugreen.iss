; 当前用户安装：完整部署自包含运行时，不删除安装目录之外的数据。
; 自启迁移由同一前端的隐藏安装入口执行，复用桌面设置的注册表/快捷方式逻辑。
#ifndef AppVersion
  #error AppVersion is required
#endif
#ifndef AppDisplayVersion
  #define AppDisplayVersion AppVersion
#endif
#ifndef AppSource
  #error AppSource is required
#endif
#ifndef OutputPath
  #define OutputPath "..\release"
#endif
#ifndef VerificationId
  #define VerificationId ""
#endif
#if VerificationId != ""
  #define RuntimeMutex "UGREEN-NAS-Diag-Tools-Test-" + VerificationId
  #define InstallerMutex "UGREEN-NAS-Diag-Tools-Setup-Test-" + VerificationId
#else
  #define RuntimeMutex "UGREEN-NAS-Diag-Tools"
  #define InstallerMutex "UGREEN-NAS-Diag-Tools-Setup"
#endif

[Setup]
#if VerificationId != ""
AppId=UGREENTest-{#VerificationId}
AppName=NAS诊断助手（安装验证）
DefaultDirName={#VerificationRoot}\安装 程序
DefaultGroupName=UGREEN NAS 验证 {#VerificationId}
OutputBaseFilename=ugreen-installer-verification
#else
AppId={{92F5D547-7D7E-40D1-A724-3FC2D11A97B0}
AppName=NAS诊断助手
DefaultDirName={localappdata}\Programs\NasDiag
DefaultGroupName=NAS诊断助手
OutputBaseFilename=UGREEN-NasDiag-{#AppDisplayVersion}-Setup
#endif
AppVersion={#AppDisplayVersion}
AppPublisher=UGREEN FAE Tools
AppComments=NAS 日志诊断；卸载保留设置、规则和诊断文件。
UninstallDisplayName=NAS诊断助手
UninstallDisplayIcon={app}\UGREEN-NasDiag.exe
VersionInfoDescription=NAS诊断助手安装包
VersionInfoVersion={#AppVersion}
VersionInfoProductTextVersion={#AppDisplayVersion}
PrivilegesRequired=lowest
; Inno 7 原生 x64 安装器与应用架构一致，并启用高熵 ASLR；沿用原 AppId 和安装模式。
SetupArchitecture=x64
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19045
; 启动时不以 AppMutex 拦截交互式安装；原生关闭完成后、写文件前重新核对同一互斥量。
SetupMutex={#InstallerMutex}
CloseApplications=yes
; 核心由前端正常退出流程管理，避免 Restart Manager 先终止核心导致设置无法保存。
CloseApplicationsFilter=UGREEN-NasDiag.exe
RestartApplications=no
WizardStyle=modern
; 保留原有安装步骤，大图只用于完成页，其余页面复用桌面品牌图标。
DisableWelcomePage=yes
WizardImageFile=assets\wizard.png
WizardSmallImageFile=..\internal\desktop\assets\normal.png
DisableProgramGroupPage=yes
SetupIconFile=..\internal\desktop\assets\normal.ico
OutputDir={#OutputPath}
Compression=lzma2/max
SolidCompression=yes
UsePreviousAppDir=yes
UsePreviousGroup=no
UsePreviousTasks=yes

[Languages]
Name: "chinesesimplified"; MessagesFile: "ChineseSimplified.isl"

[Messages]
UninstallAppRunningError=请先从托盘退出 NAS诊断助手，再继续卸载。
FinishedHeadingLabel=安装完成
FinishedLabel=NAS诊断助手已安装。设置、规则及诊断文件保持原样。
UninstalledAll=程序已卸载。设置、规则、处理记录及诊断文件已保留。

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; Flags: unchecked
Name: "contextmenu"; Description: "添加资源管理器右键分析与归档菜单"

[Files]
#ifdef TauriProduct
Source: "{#WebViewBootstrap}"; Flags: dontcopy
#endif
Source: "{#AppSource}\*"; DestDir: "{app}"; Excludes: "*.pdb,*.log,rules.json,config.json,processed.json"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
#if VerificationId != ""
Name: "{#VerificationRoot}\programs\NAS诊断助手\NAS诊断助手"; Filename: "{app}\UGREEN-NasDiag.exe"; Parameters: "--data-dir ""{#VerificationRoot}\data"" --installer-test-root ""{#VerificationRoot}"""; WorkingDir: "{app}"
Name: "{#VerificationRoot}\desktop\NAS诊断助手"; Filename: "{app}\UGREEN-NasDiag.exe"; Parameters: "--data-dir ""{#VerificationRoot}\data"" --installer-test-root ""{#VerificationRoot}"""; Tasks: desktopicon
#else
Name: "{userprograms}\{groupname}\NAS诊断助手"; Filename: "{app}\UGREEN-NasDiag.exe"; WorkingDir: "{app}"
Name: "{userdesktop}\NAS诊断助手"; Filename: "{app}\UGREEN-NasDiag.exe"; Tasks: desktopicon
#endif

[Run]
#if VerificationId != ""
; 原生完成页也限定测试数据目录，勾选启动时不会访问正式用户配置。
Filename: "{app}\UGREEN-NasDiag.exe"; Parameters: "--data-dir ""{#VerificationRoot}\data"" --installer-test-root ""{#VerificationRoot}"""; Description: "打开 NAS诊断助手"; Flags: nowait postinstall skipifsilent
#else
Filename: "{app}\UGREEN-NasDiag.exe"; Description: "打开 NAS诊断助手"; Flags: nowait postinstall skipifsilent
#endif

[Code]
#ifdef TauriProduct
const
  WebViewKey = 'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';
#endif
var
  UpdatingMutex: THandle;

function CreateUpdatingMutex(Attributes: NativeUInt; InitialOwner: Integer; Name: String): THandle;
  external 'CreateMutexW@kernel32.dll stdcall';
function CloseUpdatingMutex(Handle: THandle): Integer;
  external 'CloseHandle@kernel32.dll stdcall';
function RmStartSession(var Session: LongWord; Flags: LongWord; Key: String): LongWord;
  external 'RmStartSession@rstrtmgr.dll stdcall';
function RmRegisterResources(Session: LongWord; FileCount: LongWord; var FileNames: NativeInt;
  ApplicationCount: LongWord; Applications: NativeUInt; ServiceCount: LongWord; Services: NativeUInt): LongWord;
  external 'RmRegisterResources@rstrtmgr.dll stdcall';
function RmShutdown(Session: LongWord; Flags: LongWord; Callback: NativeUInt): LongWord;
  external 'RmShutdown@rstrtmgr.dll stdcall';
function RmEndSession(Session: LongWord): LongWord;
  external 'RmEndSession@rstrtmgr.dll stdcall';

procedure ReleaseUpdatingMutex;
begin
  if UpdatingMutex <> 0 then
  begin
    CloseUpdatingMutex(UpdatingMutex);
    UpdatingMutex := 0;
  end;
end;

function InitializeSetup(): Boolean;
begin
  Result := False;
  { 静默安装沿用运行中拒绝行为；应用内更新助手已在启动安装器前等待程序退出。 }
  if WizardSilent and CheckForMutexes('{#RuntimeMutex}') then
  begin
    Log('NAS诊断助手正在运行，静默安装已停止。请退出程序后重试，或打开交互式安装向导。');
    Exit;
  end;
  { 与更新助手共用启动保护；即使助手已持有它，本安装器仍持有自己的句柄。 }
  UpdatingMutex := CreateUpdatingMutex(0, 0, '{#RuntimeMutex}-Updating');
  if UpdatingMutex = 0 then
  begin
    SuppressibleMsgBox('无法保护安装过程，请关闭本安装向导后重试。' + #13#10 + SysErrorMessage(DLLGetLastError), mbError, MB_OK, IDOK);
    Exit;
  end;
  Result := True;
end;

procedure DeinitializeSetup;
begin
  ReleaseUpdatingMutex;
end;

function CloseRunningApplication: LongWord;
var
  Session: LongWord;
  SessionKey, FileName: String;
  FileNamePointer: NativeInt;
begin
  SessionKey := StringOfChar(#0, 33);
  Result := RmStartSession(Session, 0, SessionKey);
  if Result <> 0 then Exit;
  try
    FileName := ExpandConstant('{app}\UGREEN-NasDiag.exe');
    FileNamePointer := CastStringToInteger(FileName);
    Result := RmRegisterResources(Session, 1, FileNamePointer, 0, 0, 0, 0);
    if Result = 0 then Result := RmShutdown(Session, 0, 0);
  finally
    RmEndSession(Session);
  end;
end;

procedure CheckApplicationStopped;
var
  Error: LongWord;
begin
  if not CheckForMutexes('{#RuntimeMutex}') then Exit;
  { Inno 自己的关闭发生在 ssInstall 之后；BeforeInstall 会吞掉包括 Abort 在内的异常。
    因此在支持可靠中止的 ssInstall 中按原生单选项调用同一 Windows Restart Manager，
    关闭后再核对互斥。使用 0 标志正常关闭，核心继续由前端负责收尾。 }
  if not WizardSilent and WizardForm.PreparingYesRadio.Checked then
  begin
    Error := CloseRunningApplication;
    if Error <> 0 then Log('Windows 自动关闭返回错误：' + IntToStr(Error));
  end;
  if CheckForMutexes('{#RuntimeMutex}') then
  begin
    Log('NAS诊断助手尚未完全退出，安装已停止，程序文件未覆盖。');
    SuppressibleMsgBox('NAS诊断助手尚未完全退出，安装已停止。请重试并选择“自动关闭应用程序”；若旧版本无法自动关闭，请从托盘退出后重新安装。', mbError, MB_OK, IDOK);
    Abort;
  end;
end;

#ifdef TauriProduct
function WebViewInstalled: Boolean;
var
  Version: String;
begin
  Result := (RegQueryStringValue(HKCU, WebViewKey, 'pv', Version) and (Version <> '') and (Version <> '0.0.0.0')) or
    (RegQueryStringValue(HKLM32, WebViewKey, 'pv', Version) and (Version <> '') and (Version <> '0.0.0.0')) or
    (RegQueryStringValue(HKLM64, WebViewKey, 'pv', Version) and (Version <> '') and (Version <> '0.0.0.0'));
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ExitCode: Integer;
begin
  Result := '';
  if WebViewInstalled then Exit;
#if VerificationId != ""
  Result := '隔离验收需要系统已有 WebView2 运行时。';
#else
  { 写入应用文件前确认环境可启动。引导程序由构建入口复核微软签名。 }
  ExtractTemporaryFile('MicrosoftEdgeWebview2Setup.exe');
  if not Exec(ExpandConstant('{tmp}\MicrosoftEdgeWebview2Setup.exe'), '/silent /install', '', SW_HIDE, ewWaitUntilTerminated, ExitCode) then
    Result := '无法启动 WebView2 安装程序：' + SysErrorMessage(ExitCode)
  else if not WebViewInstalled then
    Result := 'WebView2 运行时安装失败（退出码 ' + IntToStr(ExitCode) + '）。请检查网络后重试。';
#endif
end;
#endif

procedure InitializeWizard;
begin
  { 原生标题默认比说明左移；统一所有步骤的文字基线，并沿用 DPI 缩放后的控件尺寸。 }
  WizardForm.PageNameLabel.Left := WizardForm.PageDescriptionLabel.Left;
  WizardForm.PageNameLabel.Width := WizardForm.PageDescriptionLabel.Width;
end;

function InstallerParameters(Action: String): String;
begin
  Result := Action;
#if VerificationId != ""
  Result := Result + ' --installer-test-root "{#VerificationRoot}"';
#endif
end;

var
  InstallerActionError: String;

#ifdef TauriProduct
function GetCustomSetupExitCode: Integer;
begin
  { 静默安装的步骤异常可能被 Inno 抑制。更新助手仍需要收到失败退出码。 }
  if InstallerActionError <> '' then Result := 12
  else Result := 0;
end;
#endif

function RunStartupAction(Action: String): Boolean;
var
  Code: Integer;
begin
  InstallerActionError := '';
  if not Exec(ExpandConstant('{app}\UGREEN-NasDiag.exe'),
    InstallerParameters(Action), ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, Code) then
    InstallerActionError := '无法启动安装维护程序（Windows 错误 ' + IntToStr(Code) + '）：' + SysErrorMessage(Code)
  else if Code <> 0 then
  begin
#ifdef TauriProduct
    if Code = 2 then
      InstallerActionError := '安装归属核验失败，请核对当前用户的安装登记'
    else if Code = 3 then
      InstallerActionError := '无法迁移或写入系统入口，请核对当前用户的权限和旧配置'
    else
#endif
      InstallerActionError := '安装维护程序失败';
    InstallerActionError := InstallerActionError + '（退出码 ' + IntToStr(Code) + '）';
  end;
  Result := InstallerActionError = '';
  if not Result then
    Log(Action + '：' + InstallerActionError + '。详细信息见用户数据目录中的 installer.log。');
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then CheckApplicationStopped;
  if CurStep = ssPostInstall then
  begin
    if not RunStartupAction('--installer-migrate') then
      RaiseException(InstallerActionError + '。请检查用户数据目录中的 installer.log 后重新安装。已有数据已保留。');
    if not RunStartupAction('--installer-add-report-protocol') then
      RaiseException('报告日志目录协议注册失败，请检查 installer.log 后重新安装。');
    if WizardIsTaskSelected('contextmenu') then
    begin
      if not RunStartupAction('--installer-add-context-menu') then
        RaiseException('右键菜单注册失败，请检查 installer.log 后重新安装。');
    end
    else if not RunStartupAction('--installer-remove-context-menu') then
      RaiseException('右键菜单移除失败，请检查 installer.log 后重新安装。');
    { 完成页允许启动新版本；失败或取消时由 DeinitializeSetup 释放。 }
    ReleaseUpdatingMutex;
  end;
end;

function InitializeUninstall(): Boolean;
begin
  { 先处理本安装拥有的入口。保留其它版本入口及用户数据，不执行递归目录清理。 }
  if CheckForMutexes('{#RuntimeMutex}') then
  begin
    Result := False;
    SuppressibleMsgBox('请先从托盘退出 NAS诊断助手，再继续卸载。', mbError, MB_OK, IDOK);
    Exit;
  end;
  Result := RunStartupAction('--installer-remove-report-protocol');
  if Result then Result := RunStartupAction('--installer-remove-context-menu');
  if Result then Result := RunStartupAction('--installer-remove-startup');
  if not Result then
    MsgBox('无法移除本安装的自启、右键菜单或报告协议入口。请检查路径或权限后重试。程序和用户数据已保留。', mbError, MB_OK);
end;
