; 当前用户安装：完整部署自包含运行时，不删除安装目录之外的数据。
; 自启迁移由同一前端的隐藏安装入口执行，复用桌面设置的注册表/快捷方式逻辑。
#ifndef AppVersion
  #error AppVersion is required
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
OutputBaseFilename=UGREEN-NasDiag-{#AppVersion}-Setup
#endif
AppVersion={#AppVersion}
AppPublisher=UGREEN FAE Tools
AppComments=NAS 日志诊断；卸载保留设置、规则和诊断文件。
UninstallDisplayName=NAS诊断助手
UninstallDisplayIcon={app}\UGREEN-NasDiag.exe
VersionInfoDescription=NAS诊断助手安装包
VersionInfoVersion={#AppVersion}
PrivilegesRequired=lowest
; Inno 7 原生 x64 安装器与应用架构一致，并启用高熵 ASLR；沿用原 AppId 和安装模式。
SetupArchitecture=x64
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19045
AppMutex=UGREEN-NAS-Diag-Tools
SetupMutex=UGREEN-NAS-Diag-Tools-Setup
CloseApplications=no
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
SetupAppRunningError=请先从托盘退出 NAS诊断助手，再继续安装。当前任务不会被强制中断。
UninstallAppRunningError=请先从托盘退出 NAS诊断助手，再继续卸载。
FinishedHeadingLabel=安装完成
FinishedLabel=NAS诊断助手已安装。设置、规则及诊断文件保持原样。
UninstalledAll=程序已卸载。设置、规则、处理记录及诊断文件已保留。

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; Flags: unchecked
Name: "contextmenu"; Description: "添加资源管理器右键分析与归档菜单"

[Files]
Source: "{#AppSource}\*"; DestDir: "{app}"; Excludes: "*.pdb,*.log,rules.json,config.json,processed.json"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
#if VerificationId != ""
Name: "{#VerificationRoot}\programs\NAS诊断助手\NAS诊断助手"; Filename: "{app}\UGREEN-NasDiag.exe"; WorkingDir: "{app}"
Name: "{#VerificationRoot}\desktop\NAS诊断助手"; Filename: "{app}\UGREEN-NasDiag.exe"; Tasks: desktopicon
#else
Name: "{userprograms}\{groupname}\NAS诊断助手"; Filename: "{app}\UGREEN-NasDiag.exe"; WorkingDir: "{app}"
Name: "{userdesktop}\NAS诊断助手"; Filename: "{app}\UGREEN-NasDiag.exe"; Tasks: desktopicon
#endif

[Run]
#if VerificationId != ""
; 原生完成页也限定测试数据目录，勾选启动时不会访问正式用户配置。
Filename: "{app}\UGREEN-NasDiag.exe"; Parameters: "--data-dir ""{#VerificationRoot}\data"""; Description: "打开 NAS诊断助手"; Flags: nowait postinstall skipifsilent
#else
Filename: "{app}\UGREEN-NasDiag.exe"; Description: "打开 NAS诊断助手"; Flags: nowait postinstall skipifsilent
#endif

[Code]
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

function RunStartupAction(Action: String): Boolean;
var
  Code: Integer;
begin
  Result := Exec(ExpandConstant('{app}\UGREEN-NasDiag.exe'),
    InstallerParameters(Action), ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
  if not Result then
    Log('安装入口处理失败，请检查用户数据目录中的 installer.log。');
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    if not RunStartupAction('--installer-migrate') then
      RaiseException('自启迁移失败。请检查用户数据目录中的 installer.log，修复路径或权限后重新安装。已有数据已保留。');
    if WizardIsTaskSelected('contextmenu') then
    begin
      if not RunStartupAction('--installer-add-context-menu') then
        RaiseException('右键菜单注册失败，请检查 installer.log 后重新安装。');
    end
    else if not RunStartupAction('--installer-remove-context-menu') then
      RaiseException('右键菜单移除失败，请检查 installer.log 后重新安装。');
  end;
end;

function InitializeUninstall(): Boolean;
begin
  { 先处理本安装拥有的入口。保留其它版本入口及用户数据，不执行递归目录清理。 }
  if CheckForMutexes('UGREEN-NAS-Diag-Tools') then
  begin
    Result := False;
    SuppressibleMsgBox('请先从托盘退出 NAS诊断助手，再继续卸载。', mbError, MB_OK, IDOK);
    Exit;
  end;
  Result := RunStartupAction('--installer-remove-context-menu');
  if Result then Result := RunStartupAction('--installer-remove-startup');
  if not Result then
    MsgBox('无法移除本安装的自启或右键菜单入口。请检查路径或权限后重试；程序和用户数据已保留。', mbError, MB_OK);
end;
