; Nu Presence Windows Installer (Inno Setup 6)
; Build local (with your existing config.json):
;   ISCC.exe /DWITH_CONFIG=1 installer\NuPresence.iss
; Build public (clean template without personal config.json):
;   ISCC.exe installer\NuPresence.iss

#define MyAppName "Nu Presence"
#define MyAppVersion "1.0.0"
#define MyAppPublisher "Nu"
#define MyAppExeName "discord-presence.exe"
#define MyAppId "{{9F4B8D2C-6A31-4E5B-9C7A-2D8F1E4B7A90}"

[Setup]
AppId={#MyAppId}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\dist
OutputBaseFilename=NuPresence-Setup
SetupIconFile=..\assets\nu_presence.ico
UninstallDisplayIcon={app}\nu_presence.ico
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked
Name: "autostart"; Description: "Start Nu Presence automatically when Windows starts"; GroupDescription: "Startup:"

[Files]
Source: "..\discord-presence.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\nu_presence.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\config.example.json"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\browser-ext\*"; DestDir: "{app}\browser-ext"; Flags: ignoreversion recursesubdirs createallsubdirs
#ifdef WITH_CONFIG
Source: "..\config.json"; DestDir: "{app}"; Flags: onlyifdoesntexist uninsneveruninstall
#endif

[Icons]
; Start Menu: launches the desktop UI window (and keeps daemon running via tray if started)
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Parameters: "--ui"; IconFilename: "{app}\nu_presence.ico"
Name: "{autoprograms}\{#MyAppName} (Background)"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\nu_presence.ico"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Parameters: "--ui"; IconFilename: "{app}\nu_presence.ico"; Tasks: desktopicon
; Startup entry: starts the background tray daemon cleanly at login
Name: "{userstartup}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; IconFilename: "{app}\nu_presence.ico"; Tasks: autostart

[Run]
Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent; Description: "Start {#MyAppName} in the background"
Filename: "{app}\{#MyAppExeName}"; Parameters: "--ui"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent unchecked; Description: "Open {#MyAppName} settings window"

[Code]
procedure KillRunningApp();
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM {#MyAppExeName} /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  KillRunningApp();
  // Remove legacy Startup shortcut if present so it doesn't start two copies
  DeleteFile(ExpandConstant('{userstartup}\DiscordPresenceRS.lnk'));
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    KillRunningApp();
    DeleteFile(ExpandConstant('{userstartup}\{#MyAppName}.lnk'));
  end;
end;
