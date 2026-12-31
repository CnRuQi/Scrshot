#ifndef MyAppVersion
  #define MyAppVersion "2.1.10"
#endif

#ifndef SourceDir
  #define SourceDir "..\dist\scrshot"
#endif

#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

#ifndef OutputBaseFilename
  #define OutputBaseFilename "Scrshot-Setup-v" + MyAppVersion + "-windows-x64"
#endif

[Setup]
AppId={{BF4FCFC3-AE7A-42D3-973E-8AC32EFB567B}}
AppName=Scrshot
AppVersion={#MyAppVersion}
AppVerName=Scrshot {#MyAppVersion}
AppPublisher=Scrshot
DefaultDirName={autopf}\Scrshot
DefaultGroupName=Scrshot
DisableProgramGroupPage=yes
AllowNoIcons=yes
LicenseFile=..\LICENSE
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}
SetupIconFile=..\resources\app.ico
UninstallDisplayIcon={app}\scrshot.exe
UninstallDisplayName=Scrshot 截贴图工具
VersionInfoVersion={#MyAppVersion}.0
VersionInfoProductName=Scrshot
VersionInfoDescription=Scrshot 截贴图工具安装程序
VersionInfoCompany=Scrshot
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ShowLanguageDialog=no
AppMutex=Scrshot_SingleInstance_Mutex_Unique
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "chinesesimplified"; MessagesFile: "ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Dirs]
Name: "{app}\plugins"; Permissions: users-modify

[Files]
Source: "{#SourceDir}\scrshot.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\*"; DestDir: "{app}"; Excludes: "scrshot.exe,config\*,logs\*"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist

[Icons]
Name: "{autoprograms}\Scrshot"; Filename: "{app}\scrshot.exe"
Name: "{autodesktop}\Scrshot"; Filename: "{app}\scrshot.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\scrshot.exe"; Description: "{cm:LaunchProgram,Scrshot}"; Flags: nowait postinstall skipifsilent

[Code]
function InitializeSetup(): Boolean;
var
  ResultCode: Integer;
begin
  // 安装前自动关闭正在运行的 Scrshot（托盘常驻），
  // 避免只有 AppMutex 提示、点多次确定也无法继续的问题。
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM scrshot.exe /T', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(300);
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  ConfigDir: string;
  LogsDir: string;
  PluginsDir: string;
  AppDataDir: string;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Scrshot');

    if not UninstallSilent then
    begin
      ConfigDir := ExpandConstant('{app}\config');
      LogsDir := ExpandConstant('{app}\logs');
      PluginsDir := ExpandConstant('{app}\plugins');
      AppDataDir := ExpandConstant('{userappdata}\Scrshot');

      if DirExists(ConfigDir) or DirExists(LogsDir) or DirExists(PluginsDir) or DirExists(AppDataDir) then
      begin
        if MsgBox('是否同时清理 Scrshot 的配置文件、运行日志以及已下载的离线插件？' + #13#10 +
                  '（选择“否”将保留这些数据，便于日后重新安装时继续使用。）',
                  mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
        begin
          if DirExists(ConfigDir) then
            DelTree(ConfigDir, True, True, True);
          if DirExists(LogsDir) then
            DelTree(LogsDir, True, True, True);
          if DirExists(PluginsDir) then
            DelTree(PluginsDir, True, True, True);
          if DirExists(AppDataDir) then
            DelTree(AppDataDir, True, True, True);
          RemoveDir(ExpandConstant('{app}'));
        end;
      end;
    end;
  end;
end;
