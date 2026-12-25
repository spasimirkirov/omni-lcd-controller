; Installer for TTPal. Built by scripts/package.sh, which passes AppVersion
; (for example 0.1.0-alpha.1) and Source (the folder with the files).

#define NumericVersion Pos("-", AppVersion) > 0 ? Copy(AppVersion, 1, Pos("-", AppVersion) - 1) : AppVersion

[Setup]
AppId={{6D0C1F0E-6B0B-4C39-9C0B-6E0D5B0F7A41}
AppName=TTPal
AppVersion={#AppVersion}
AppPublisher=TTPal contributors
VersionInfoVersion={#NumericVersion}
; For the current user only, so no administrator rights are needed.
PrivilegesRequired=lowest
DefaultDirName={autopf}\TTPal
DisableProgramGroupPage=yes
DisableDirPage=auto
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\dist
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\ttpal.exe
UninstallDisplayName=TTPal
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
; The code below asks about a running TTPal and closes it.
CloseApplications=no
; The registry decides whether the box is ticked, see CurPageChanged.
UsePreviousTasks=no

[Tasks]
Name: "autostart"; Description: "Start TTPal with &Windows (stays next to the clock)"; Flags: unchecked
Name: "desktopicon"; Description: "Create a &desktop shortcut"; Flags: unchecked

[Files]
Source: "{#Source}\*"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
; Left over from 0.1.0-alpha.1, which used a page in the browser.
Type: files; Name: "{localappdata}\TTPal\panel-token"

[Icons]
Name: "{autoprograms}\TTPal"; Filename: "{app}\ttpal.exe"
Name: "{autodesktop}\TTPal"; Filename: "{app}\ttpal.exe"; Tasks: desktopicon

[Registry]
; The same entry as "Launch with Windows" in the settings of TTPal.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "TTPal"; ValueData: """{app}\ttpal.exe"" --background"; Tasks: autostart
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "TTPal"; Flags: deletevalue; Tasks: not autostart

[Run]
Filename: "{app}\ttpal.exe"; Description: "Start TTPal"; Flags: nowait postinstall skipifsilent

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  SYNCHRONIZE = $00100000;

var
  TasksPrepared: Boolean;

function OpenEvent(Access: DWORD; Inherit: BOOL; Name: String): THandle;
  external 'OpenEventW@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';

{ The window needs WebView2. Windows 11 contains it, Windows 10 usually does. }
function HasWebView2: Boolean;
var
  Version: String;
  Key: String;
begin
  Key := 'Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';
  Result := (RegQueryStringValue(HKLM32, 'SOFTWARE\' + Key, 'pv', Version) or
    RegQueryStringValue(HKCU, 'Software\' + Key, 'pv', Version)) and
    (Version <> '') and (Version <> '0.0.0.0');
end;

function InitializeSetup: Boolean;
begin
  Result := HasWebView2 or (SuppressibleMsgBox(
    'TTPal needs the Microsoft Edge WebView2 Runtime for its window, and this computer does not have it.' + #13#10#13#10 +
    'You can get it from Microsoft: https://developer.microsoft.com/microsoft-edge/webview2' + #13#10#13#10 +
    'Do you want to continue anyway?', mbConfirmation, MB_YESNO, IDYES) = IDYES);
end;

{ TTPal keeps this event open while it runs. }
function IsRunning: Boolean;
var
  Event: THandle;
begin
  Event := OpenEvent(SYNCHRONIZE, False, 'Local\TTPal.Open');
  Result := Event <> 0;
  if Result then
    CloseHandle(Event);
end;

{ Asks a running TTPal to exit. Versions that do not know the request, or do
  not react in time, are ended by Windows. }
function CloseRunning(Program_: String): Boolean;
var
  Code, I: Integer;
begin
  if not Exec(Program_, '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM ttpal.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
  for I := 1 to 30 do begin
    if not IsRunning then
      break;
    Sleep(100);
  end;
  Result := not IsRunning;
end;

function NextButtonClick(PageID: Integer): Boolean;
begin
  Result := True;
  if (PageID <> wpReady) or not IsRunning then
    exit;
  Result := SuppressibleMsgBox('TTPal is running.' + #13#10#13#10 +
    'Do you want to close it and continue with the installation?',
    mbConfirmation, MB_YESNO, IDYES) = IDYES;
  if Result then begin
    ExtractTemporaryFile('ttpal.exe');
    Result := CloseRunning(ExpandConstant('{tmp}\ttpal.exe'));
    if not Result then
      SuppressibleMsgBox('TTPal could not be closed. Exit it from its icon next to the clock and try again.',
        mbError, MB_OK, IDOK);
  end;
end;

procedure CurPageChanged(PageID: Integer);
begin
  { An update keeps the current choice, also when it was made in TTPal. }
  if (PageID = wpSelectTasks) and not TasksPrepared then begin
    TasksPrepared := True;
    if RegValueExists(HKCU, RunKey, 'TTPal') then
      WizardSelectTasks('autostart');
  end;
end;

function InitializeUninstall: Boolean;
begin
  Result := True;
  if not IsRunning then
    exit;
  Result := SuppressibleMsgBox('TTPal is running.' + #13#10#13#10 +
    'Do you want to close it and continue?', mbConfirmation, MB_YESNO, IDYES) = IDYES;
  if Result then
    Result := CloseRunning(ExpandConstant('{app}\ttpal.exe'));
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Data: String;
begin
  if Step <> usPostUninstall then
    exit;
  RegDeleteValue(HKCU, RunKey, 'TTPal');
  Data := ExpandConstant('{localappdata}\TTPal');
  if DirExists(Data) and (SuppressibleMsgBox(
    'Do you also want to delete your TTPal settings and media library?' + #13#10#13#10 + Data,
    mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES) then
    DelTree(Data, True, True, True);
end;
