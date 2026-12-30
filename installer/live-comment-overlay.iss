#ifndef AppVersion
  #define AppVersion "1.3.3"
#endif

[Setup]
AppId={{8E7F4B7C-3C1D-4F5A-9B2E-5B1C7D3A9F10}
AppName=Live Comment Overlay
AppVersion={#AppVersion}
AppVerName=Live Comment Overlay {#AppVersion}
AppPublisher=zallekun
AppPublisherURL=https://github.com/zallekun/live-comment-overlay
AppSupportURL=https://github.com/zallekun/live-comment-overlay/issues
AppUpdatesURL=https://github.com/zallekun/live-comment-overlay/releases/latest
DefaultDirName={localappdata}\Programs\Live Comment Overlay
DefaultGroupName=Live Comment Overlay
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=live-comment-overlay-windows-x86_64-setup
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\live-comment-overlay.exe
UninstallDisplayName=Live Comment Overlay
LicenseFile=..\LICENSE
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Buat shortcut di Desktop"; GroupDescription: "Shortcut:"

[Files]
Source: "..\target\release\live-comment-overlay.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Live Comment Overlay"; Filename: "{app}\live-comment-overlay.exe"
Name: "{group}\Uninstall Live Comment Overlay"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Live Comment Overlay"; Filename: "{app}\live-comment-overlay.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\live-comment-overlay.exe"; Description: "Jalankan Live Comment Overlay"; Flags: nowait postinstall skipifsilent

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  // Tutup instance yang sedang jalan supaya file bisa diganti saat upgrade.
  Exec('taskkill.exe', '/IM live-comment-overlay.exe /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Result := '';
end;
