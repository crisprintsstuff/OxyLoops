#ifndef AppVersion
  #define AppVersion "0.0.1"
#endif
#ifndef NumericVersion
  #define NumericVersion "0.0.1.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\target\x86_64-pc-windows-msvc\dist"
#endif
#define RepoRoot "..\.."
#define Repository "https://github.com/crisprintsstuff/OxyLoops"

[Setup]
AppId={{8C4E2B61-9A3F-4D7E-B1C5-3F7A6E9D2048}
AppName=OxyLoops
AppVersion={#AppVersion}
AppPublisher=The OxyLoops Contributors
AppPublisherURL={#Repository}
AppSupportURL={#Repository}/issues
AppUpdatesURL={#Repository}/releases
VersionInfoVersion={#NumericVersion}
VersionInfoProductName=OxyLoops
DefaultDirName={autopf}\OxyLoops
DisableDirPage=no
DefaultGroupName=OxyLoops
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
SetupIconFile={#RepoRoot}\packaging\icons\oxyloops.ico
UninstallDisplayIcon={app}\oxyloops.ico
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir={#RepoRoot}\dist
OutputBaseFilename=OxyLoops-{#AppVersion}-windows-x86_64-setup

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\oxyloops.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\oxyloops-plugin-worker.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RepoRoot}\packaging\icons\oxyloops.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RepoRoot}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RepoRoot}\LICENSE-MIT"; DestDir: "{app}"; DestName: "LICENSE-MIT.txt"; Flags: ignoreversion
Source: "{#RepoRoot}\LICENSE-APACHE"; DestDir: "{app}"; DestName: "LICENSE-APACHE.txt"; Flags: ignoreversion
Source: "{#RepoRoot}\LICENSE-FONTS"; DestDir: "{app}"; DestName: "LICENSE-FONTS.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\OxyLoops"; Filename: "{app}\oxyloops.exe"; IconFilename: "{app}\oxyloops.ico"; WorkingDir: "{app}"
Name: "{autodesktop}\OxyLoops"; Filename: "{app}\oxyloops.exe"; IconFilename: "{app}\oxyloops.ico"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\oxyloops.exe"; Description: "{cm:LaunchProgram,OxyLoops}"; Flags: nowait postinstall skipifsilent
