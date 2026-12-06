; Inno Setup 6 script for the PC Remote server.
; Build with: ISCC.exe installer\pc-remote.iss   (after cargo build --release)

#define AppName "PC Remote"
#define AppVersion "0.1.0"
#define AppExe "pc-remote-server.exe"

[Setup]
AppId={{7B0F1C1E-5C0A-4D4B-9E55-2B4F0C7A6D31}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=PC Remote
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

[Files]
Source: "..\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\docs\protocol.md"; DestDir: "{app}\docs"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{group}\Папка данных"; Filename: "%APPDATA%\pc-remote"

[Run]
; Registers the per-user autostart entry and exits.
Filename: "{app}\{#AppExe}"; Parameters: "--install-autostart"; Flags: runhidden
Filename: "{app}\{#AppExe}"; Description: "Запустить сервер"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Removes the Run key entry before the files disappear.
Filename: "{app}\{#AppExe}"; Parameters: "--remove-autostart"; Flags: runhidden

[UninstallDelete]
; Devices, certificates and logs stay in %APPDATA%\pc-remote by design.
Type: filesandordirs; Name: "{app}\docs"
