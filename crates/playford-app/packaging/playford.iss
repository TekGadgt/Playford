; The Windows installer, made by package.py with Inno Setup 6 (iscc), which
; passes Version, Arch (x64 or arm64), ArchName (x86_64 or aarch64), Source (the Playford folder the zip
; holds) and Output (where the installer goes) as /D defines.
;
; It installs for the person running it, with no administrator rights, into
; %LOCALAPPDATA%\Programs\Playford, unless they choose all users. It adds a
; Start menu entry, and opens .ptf and .musicxml files (Playford is offered for
; MusicXML and becomes the default for PTF), and it uninstalls from Settings.

#ifndef Version
  #error Pass /DVersion=...
#endif

[Setup]
; The same ID for every version, so a new one replaces the old.
AppId={{3A38C86D-16C2-401C-8172-4B131A9C5553}
AppName=Playford
AppVersion={#Version}
AppVerName=Playford {#Version}
AppPublisher=Playford
AppPublisherURL=https://playford.app/
AppSupportURL=https://github.com/TekGadgt/Playford/issues
AppUpdatesURL=https://github.com/TekGadgt/Playford/releases
DefaultDirName={autopf}\Playford
DefaultGroupName=Playford
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
ChangesAssociations=yes
CloseApplications=yes
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
SetupIconFile=..\assets\icons\windows\playford.ico
UninstallDisplayIcon={app}\Playford.exe
UninstallDisplayName=Playford
OutputDir={#Output}
OutputBaseFilename=Playford-{#Version}-windows-{#ArchName}-setup
LicenseFile={#Source}\licenses\Playford-LICENSE-MIT.txt

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Source}\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

[Icons]
Name: "{autoprograms}\Playford"; Filename: "{app}\Playford.exe"
Name: "{autodesktop}\Playford"; Filename: "{app}\Playford.exe"; Tasks: desktopicon

[Registry]
; PTF, Playford's own: Playford opens it.
Root: HKA; Subkey: "Software\Classes\.ptf"; ValueType: string; ValueName: ""; ValueData: "Playford.ptf"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.ptf"; ValueType: string; ValueName: "Content Type"; ValueData: "text/x-playford"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.ptf\OpenWithProgids"; ValueType: string; ValueName: "Playford.ptf"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Playford.ptf"; ValueType: string; ValueName: ""; ValueData: "Playford score"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Playford.ptf\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\Playford.exe,0"
Root: HKA; Subkey: "Software\Classes\Playford.ptf\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Playford.exe"" ""%1"""
; MusicXML: offered in Open With, leaving another program's default alone.
Root: HKA; Subkey: "Software\Classes\.musicxml\OpenWithProgids"; ValueType: string; ValueName: "Playford.musicxml"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Playford.musicxml"; ValueType: string; ValueName: ""; ValueData: "MusicXML score"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Playford.musicxml\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\Playford.exe,0"
Root: HKA; Subkey: "Software\Classes\Playford.musicxml\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Playford.exe"" ""%1"""
; The program itself, for Open With's list.
Root: HKA; Subkey: "Software\Classes\Applications\Playford.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Playford"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\Playford.exe\SupportedTypes"; ValueType: string; ValueName: ".ptf"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\Applications\Playford.exe\SupportedTypes"; ValueType: string; ValueName: ".musicxml"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\Applications\Playford.exe\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Playford.exe"" ""%1"""

[Run]
Filename: "{app}\Playford.exe"; Description: "{cm:LaunchProgram,Playford}"; Flags: nowait postinstall skipifsilent
