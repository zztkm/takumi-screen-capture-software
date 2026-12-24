#ifndef AppVersion
  #error Run scripts/build-installer.ps1 to build TSCS and supply AppVersion.
#endif

#define AppName "TSCS"
#define AppExe "..\target\installer-build\x86_64-pc-windows-msvc\release\tscs.exe"
; Same mutex as src/main.rs. Keep the legacy name for already-running builds.
#define AppProcessMutex "Local\CaptureStudio.App.v1"

[Setup]
; Keep this AppId stable for in-place upgrades and WinGet recognition.
AppId={{59D11EBD-191A-46E4-9922-C10EBDDC0040}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=zztkm
DefaultDirName={localappdata}\Programs\TSCS
PrivilegesRequired=lowest
MinVersion=10.0
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern
DisableProgramGroupPage=yes
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\tscs.exe
SetupIconFile=..\assets\capture-studio.ico
VersionInfoVersion={#GetVersionNumbersString(SourcePath + AppExe)}
VersionInfoTextVersion={#AppVersion}
VersionInfoProductName={#AppName}
VersionInfoProductTextVersion={#AppVersion}
VersionInfoDescription=TSCS Setup
OutputDir=..\target\installer
OutputBaseFilename=TSCS-Setup-x64

AppMutex={#AppProcessMutex}
CloseApplications=no
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"

[CustomMessages]
en.ExitTSCS=TSCS is running. Save any unsaved capture and choose Exit in the TSCS notification area menu, then try again.
ja.ExitTSCS=TSCS が起動中です。未保存の画像を保存し、通知領域の TSCS アイコンのメニューから「終了」を選んでから、やり直してください。

[Files]
Source: "{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\tscs.exe"

Name: "{userappdata}\Microsoft\Windows\SendTo\TSCS - Copy image"; Filename: "{app}\tscs.exe"; Parameters: "--copy-image"

[Code]
// AppMutex handles interactive sessions. Check silent sessions explicitly, including
// Uninstall's generated QuietUninstallString, which only passes /SILENT.
function InitializeSetup(): Boolean;
begin
  Result := not (WizardSilent and CheckForMutexes('{#AppProcessMutex}'));
  if not Result then
    Log(CustomMessage('ExitTSCS'));
end;

function InitializeUninstall(): Boolean;
begin
  Result := not (UninstallSilent and CheckForMutexes('{#AppProcessMutex}'));
  if not Result then
    Log(CustomMessage('ExitTSCS'));
end;

// Recheck in case TSCS was launched after the setup wizard opened.
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if CheckForMutexes('{#AppProcessMutex}') then
    Result := CustomMessage('ExitTSCS');
end;
