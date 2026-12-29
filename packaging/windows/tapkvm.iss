; The setup program of the TapKVM client for Windows (Inno Setup 6, D219).
; Made by packaging/windows/setup.ps1 from the unpacked release zip, so it installs the
; same program that the zip has.
;
; For the current user, without administrator rights. The folder is the one of install.ps1 up
; to 1.5.1: an installation from that script is taken over. The client updates its own program
; in this folder (D198), which needs write permission and no setup program.
#ifndef AppVersion
  #error Use /DAppVersion=1.6.0
#endif
#ifndef AppArch
  #error Use /DAppArch=x64 or arm64
#endif
#ifndef SourceDir
  #error Use /DSourceDir=<the unpacked zip>
#endif

[Setup]
; The client knows this id too (crates/tapkvm-client/src/wininstall.rs). Never change it.
AppId={{6B0C2F3E-7D0B-4E57-9A43-2C1F5B8E7A60}
AppName=TapKVM client
AppVersion={#AppVersion}
AppPublisher=TapKVM
AppPublisherURL=https://github.com/jahkd/TapKVM
AppSupportURL=https://github.com/jahkd/TapKVM/issues
UninstallDisplayName=TapKVM client
UninstallDisplayIcon={app}\tapkvm.ico
DefaultDirName={localappdata}\Programs\TapKVM
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
OutputBaseFilename=tapkvm-client-{#AppVersion}-windows-{#AppArch}-setup
SetupIconFile={#SourceDir}\tapkvm.ico
LicenseFile={#SourceDir}\LICENSE.txt
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes
MinVersion=10.0
; Windows asks a client that runs to close, and then ends it.
CloseApplications=force
RestartApplications=no
#if AppArch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#elif AppArch == "x64"
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#else
  #error AppArch is x64 or arm64
#endif

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; Flags: unchecked
Name: "addtopath"; Description: "Add tapkvm-client to the &PATH of this user (for the command line)"; Flags: unchecked

[InstallDelete]
; Left over from install.ps1.
Type: files; Name: "{app}\install.ps1"
Type: files; Name: "{app}\README.txt"
Type: files; Name: "{app}\SHA256SUMS"

[Files]
Source: "{#SourceDir}\tapkvm-client.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\tapkvm.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\THIRD_PARTY_NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\sbom.cdx.json"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; The name and the place of install.ps1, so that there is one shortcut only.
Name: "{userprograms}\TapKVM"; Filename: "{app}\tapkvm-client.exe"; WorkingDir: "{app}"; IconFilename: "{app}\tapkvm.ico"
Name: "{userdesktop}\TapKVM"; Filename: "{app}\tapkvm-client.exe"; WorkingDir: "{app}"; IconFilename: "{app}\tapkvm.ico"; Tasks: desktopicon

[Registry]
; The entry of install.ps1 in Settings > Apps.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Uninstall\TapKVM"; ValueType: none; Flags: deletekey
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Tasks: addtopath; Check: NotInPath

[Run]
Filename: "{app}\tapkvm-client.exe"; Description: "Start TapKVM"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Take *Full screen at login* away, if it is on.
Filename: "{app}\tapkvm-client.exe"; Parameters: "kiosk disable"; Flags: runhidden; RunOnceId: "kiosk"

[UninstallDelete]
; What the client's own update can leave: the previous program, a download that stopped, its lock.
Type: files; Name: "{app}\tapkvm-client.exe.*"
Type: files; Name: "{app}\.tapkvm-client.exe.lock"
Type: dirifempty; Name: "{app}"

[Code]
function UserPath: string;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Result) then
    Result := '';
end;

function NotInPath: Boolean;
begin
  Result := Pos(';' + Uppercase(ExpandConstant('{app}')) + ';', ';' + Uppercase(UserPath) + ';') = 0;
end;

{ Remove only this folder. The other items of the PATH stay as they are. }
procedure RemoveFromPath;
var
  Rest, Kept, Item: string;
  At: Integer;
  Found: Boolean;
begin
  Rest := UserPath;
  Kept := '';
  Found := False;
  while Rest <> '' do
  begin
    At := Pos(';', Rest);
    if At = 0 then
      At := Length(Rest) + 1;
    Item := Copy(Rest, 1, At - 1);
    Delete(Rest, 1, At);
    if CompareText(Item, ExpandConstant('{app}')) = 0 then
      Found := True
    else
      Kept := Kept + ';' + Item;
  end;
  if Found then
    RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Copy(Kept, 2, Length(Kept)));
end;

{ A program that runs cannot be deleted. Only the one of this folder is closed. }
procedure CloseClient;
var
  Code: Integer;
  Exe: string;
begin
  Exe := ExpandConstant('{app}\tapkvm-client.exe');
  StringChangeEx(Exe, '''', '''''', True);   { in PowerShell, '' is one ' }
  Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoProfile -NonInteractive -Command "Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith(''' +
    Exe + ''') } | Stop-Process -Force"',
    '', SW_HIDE, ewWaitUntilTerminated, Code);
  Sleep(500);
end;

{ Windows has already asked the client to close. This is for one that did not. }
procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssInstall) and FileExists(ExpandConstant('{app}\tapkvm-client.exe')) then
    CloseClient;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    CloseClient;
  if CurUninstallStep = usPostUninstall then
    RemoveFromPath;
end;
