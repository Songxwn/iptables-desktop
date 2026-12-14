; Inno Setup 6 script for iptables-config-tool (Windows installer).
; ISCC is invoked with /DArm64Build=1 for the ARM64 installer; the version is passed by CI.
#ifndef AppVersion
#define AppVersion "0.10.0"
#endif
#ifndef AppFileVersion
#define AppFileVersion "0.10.0.0"
#endif
#define AppName "iptables-config-tool"
#define ExeName "iptables-config-tool.exe"

[Setup]
AppId={{7A0F3F1E-6C7B-4C55-9C2E-2D6B8B4F1A90}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
VersionInfoVersion={#AppFileVersion}
VersionInfoDescription={#AppName} Setup
VersionInfoProductName={#AppName}
VersionInfoProductVersion={#AppFileVersion}
AppPublisher={#AppName}
; Default to the per-user Programs folder, which needs no administrator rights.
DefaultDirName={userpf}\{#AppName}
DefaultGroupName={#AppName}
UninstallDisplayIcon={app}\{#ExeName}
SetupIconFile=..\assets\icon.ico
WizardStyle=modern dynamic
; Always show the folder page so the install location can be chosen.
DisableDirPage=no
PrivilegesRequired=lowest
ArchitecturesInstallIn64BitMode=x64compatible or arm64
#ifdef Arm64Build
ArchitecturesAllowed=arm64
OutputBaseFilename=iptables-config-tool-windows-arm64-setup
#else
ArchitecturesAllowed=x64compatible
OutputBaseFilename=iptables-config-tool-windows-amd64-setup
#endif
Compression=lzma2
SolidCompression=yes
OutputDir=..

[Languages]
Name: en; MessagesFile: "compiler:Default.isl"
Name: zh; MessagesFile: "build\ChineseSimplified.isl"

[Tasks]
Name: desktopicon; Description: {cm:CreateDesktopIcon}; GroupDescription: {cm:AdditionalIcons}

[Files]
Source: "..\build\{#ExeName}"; DestDir: "{app}"; DestName: "{#ExeName}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: isreadme
Source: "..\FONT-LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#ExeName}"
Name: "{group}\{cm:UninstallProgram,{#AppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#ExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#ExeName}"; Description: {cm:LaunchProgram,{#AppName}}; Flags: nowait postinstall skipifsilent
