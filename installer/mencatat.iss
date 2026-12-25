; Per-user Windows installer for Mencatat (no admin privileges required).
; Built in CI via Inno Setup 6 (`ISCC.exe`):
;   ISCC /DMyAppVersion=0.1.0 /DMyExePath=target\release\mencatat.exe /DMyOutputDir=dist /DMyOutputBaseFilename=mencatat-windows-x64-setup installer\mencatat.iss

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif
#ifndef MyExePath
  #define MyExePath "..\target\release\mencatat.exe"
#endif
#ifndef MyOutputDir
  #define MyOutputDir "..\dist"
#endif
#ifndef MyOutputBaseFilename
  #define MyOutputBaseFilename "mencatat-windows-x64-setup"
#endif

[Setup]
AppId={{4C2B7E91-7D3A-49E1-8F52-1A6D8C3E9B02}
AppName=Mencatat
AppVersion={#MyAppVersion}
AppVerName=Mencatat {#MyAppVersion}
AppPublisher=jateez
AppPublisherURL=https://github.com/jateez/mencatat
AppSupportURL=https://github.com/jateez/mencatat/issues
DefaultDirName={localappdata}\Programs\mencatat
DefaultGroupName=Mencatat
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#MyOutputDir}
OutputBaseFilename={#MyOutputBaseFilename}
SetupIconFile=..\assets\mencatat.ico
UninstallDisplayIcon={app}\mencatat.exe
UninstallDisplayName=Mencatat
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=force
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#MyExePath}"; DestDir: "{app}"; DestName: "mencatat.exe"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Mencatat"; Filename: "{app}\mencatat.exe"; WorkingDir: "{app}"; Comment: "Minimalist Vim-inspired text editor"
Name: "{autodesktop}\Mencatat"; Filename: "{app}\mencatat.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\mencatat.exe"; ValueType: string; ValueName: ""; ValueData: "{app}\mencatat.exe"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\mencatat.exe"; ValueType: string; ValueName: "Path"; ValueData: "{app}"; Flags: uninsdeletekey

[Run]
Filename: "{app}\mencatat.exe"; Description: "{cm:LaunchProgram,Mencatat}"; Flags: nowait postinstall skipifsilent
