; Inno Setup 6 script for the PC Remote server.
; Build with: ISCC.exe rust\installer\pc-remote.iss   (after cargo build --release in rust\)

#define AppName "PC Remote"
#define AppExe "pc-remote-server.exe"
#define ServerPort "47800"

; Default to the normal release output. A staged build can override this with
; ISCC /DServerExeDir=..\path\to\release without editing the script.
#ifndef ServerExeDir
#define ServerExeDir "..\target\release"
#endif

; The exe is built before ISCC runs; its version is the single source of truth.
; AddBackslash() keeps the path correct whether ISCC resolves SourcePath with a
; trailing separator or not, and the explicit checks fail with a useful message
; instead of producing an installer named pc-remote--setup.exe.
#define AppExePath AddBackslash(AddBackslash(SourcePath) + ServerExeDir) + AppExe
#if !FileExists(AppExePath)
#error pc-remote-server.exe not found - run cargo build --release first
#endif
#define AppVersion GetVersionNumbersString(AppExePath)
#if Len(AppVersion) == 0
#error pc-remote-server.exe has no version resource
#endif

[Setup]
AppId={{7B0F1C1E-5C0A-4D4B-9E55-2B4F0C7A6D31}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=PC Remote
; Installing under Program Files and adding a firewall rule both need elevation.
PrivilegesRequired=admin
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
OutputDir=output
OutputBaseFilename=pc-remote-{#AppVersion}-setup
Compression=lzma2
SolidCompression=yes
ArchitecturesInstallIn64BitMode=x64compatible
ArchitecturesAllowed=x64compatible
WizardStyle=modern

[Tasks]
Name: "desktopicon"; Description: "Создать значок на рабочем столе"; GroupDescription: "Дополнительно:"
Name: "firewall"; Description: "Разрешить подключения к PC Remote в локальной сети (порт {#ServerPort})"; GroupDescription: "Сеть:"; Flags: checkedonce

[Files]
Source: "{#ServerExeDir}\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\docs\protocol.md"; DestDir: "{app}\docs"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{group}\Папка данных"; Filename: "%APPDATA%\pc-remote"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
; Registers the per-user autostart entry and exits.
Filename: "{app}\{#AppExe}"; Parameters: "--install-autostart"; Flags: runhidden
Filename: "{app}\{#AppExe}"; Description: "Запустить сервер"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Removes the Run key entry before the files disappear.
Filename: "{app}\{#AppExe}"; Parameters: "--remove-autostart"; Flags: runhidden; RunOnceId: "RemoveAutostart"

[UninstallDelete]
; Devices, certificates and logs stay in %APPDATA%\pc-remote by design.
Type: filesandordirs; Name: "{app}\docs"

[Code]
const
  FirewallRuleName = 'PC-Remote-TCP-{#ServerPort}';
  FirewallPort = '{#ServerPort}';

function RunNetsh(const Params: String; var ResultCode: Integer): Boolean;
begin
  ResultCode := -1;
  Result := Exec(
    ExpandConstant('{sys}\netsh.exe'),
    Params,
    '',
    SW_HIDE,
    ewWaitUntilTerminated,
    ResultCode
  );
end;

procedure AddFirewallRule;
var
  ResultCode: Integer;
  Params: String;
begin
  if not WizardIsTaskSelected('firewall') then
    Exit;
  // netsh requires a unique rule name, so replace an older rule instead of
  // failing an upgrade with "the object already exists". A missing old rule is
  // expected on a first install and its nonzero exit code is ignored.
  RunNetsh('advfirewall firewall delete rule name=' + FirewallRuleName, ResultCode);
  Params := 'advfirewall firewall add rule name=' + FirewallRuleName +
    ' dir=in action=allow protocol=TCP localport=' + FirewallPort +
    ' profile=private,domain remoteip=localsubnet';
  if (not RunNetsh(Params, ResultCode)) or (ResultCode <> 0) then
    MsgBox(
      'Не удалось добавить правило Windows Firewall для TCP ' + FirewallPort +
      '. Разрешите входящие подключения вручную в брандмауэре.',
      mbError,
      MB_OK
    );
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    AddFirewallRule;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  ResultCode: Integer;
begin
  if CurUninstallStep = usUninstall then
    RunNetsh('advfirewall firewall delete rule name=' + FirewallRuleName, ResultCode);
end;
