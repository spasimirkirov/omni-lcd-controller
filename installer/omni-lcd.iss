; Installer for Omni LCD. Built by scripts/package.sh, which passes AppVersion
; (for example 0.1.0-alpha.1) and Source (the folder with the files).

#define NumericVersion Pos("-", AppVersion) > 0 ? Copy(AppVersion, 1, Pos("-", AppVersion) - 1) : AppVersion

[Setup]
AppId={{B7C1E3A2-52D4-4E0B-9A6F-3C8D17F0A5E4}
AppName=Omni LCD Controller
AppVersion={#AppVersion}
AppPublisher=Omni LCD Controller contributors
VersionInfoVersion={#NumericVersion}
; For the current user only, so no administrator rights are needed.
PrivilegesRequired=lowest
DefaultDirName={autopf}\Omni LCD Controller
DisableProgramGroupPage=yes
DisableDirPage=auto
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\dist
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\omni-lcd.exe
UninstallDisplayName=Omni LCD Controller
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
; The code below asks about a running Omni LCD and closes it.
CloseApplications=no
; The registry decides whether the box is ticked, see CurPageChanged.
UsePreviousTasks=no

[Tasks]
Name: "autostart"; Description: "Start Omni LCD with &Windows (stays next to the clock)"; Flags: unchecked
Name: "desktopicon"; Description: "Create a &desktop shortcut"; Flags: unchecked

[Files]
Source: "{#Source}\*"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Omni LCD Controller"; Filename: "{app}\omni-lcd.exe"
Name: "{autodesktop}\Omni LCD Controller"; Filename: "{app}\omni-lcd.exe"; Tasks: desktopicon

[Registry]
; The same entry as "Launch with Windows" in the settings of Omni LCD.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Omni LCD Controller"; ValueData: """{app}\omni-lcd.exe"" --background"; Tasks: autostart
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Omni LCD Controller"; Flags: deletevalue; Tasks: not autostart

[Run]
Filename: "{app}\omni-lcd.exe"; Description: "Start Omni LCD"; Flags: nowait postinstall skipifsilent

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  SYNCHRONIZE = $00100000;
  { Up to 0.1.0-alpha.4 the program was called TTPal and had its own entry. }
  OldUninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{6D0C1F0E-6B0B-4C39-9C0B-6E0D5B0F7A41}_is1';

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
    'Omni LCD needs the Microsoft Edge WebView2 Runtime for its window, and this computer does not have it.' + #13#10#13#10 +
    'You can get it from Microsoft: https://developer.microsoft.com/microsoft-edge/webview2' + #13#10#13#10 +
    'Do you want to continue anyway?', mbConfirmation, MB_YESNO, IDYES) = IDYES);
end;

{ Omni LCD keeps this event open while it runs. }
function HasEvent(Name: String): Boolean;
var
  Event: THandle;
begin
  Event := OpenEvent(SYNCHRONIZE, False, Name);
  Result := Event <> 0;
  if Result then
    CloseHandle(Event);
end;

function IsRunning: Boolean;
begin
  Result := HasEvent('Local\OmniLCD.Open') or HasEvent('Local\TTPal.Open');
end;

{ Asks a running Omni LCD to exit. Versions that do not know the request, or do
  not react in time, are ended by Windows. }
function CloseRunning(Program_: String): Boolean;
var
  Code, I: Integer;
begin
  if not Exec(Program_, '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM omni-lcd.exe /IM ttpal.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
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
  Result := SuppressibleMsgBox('Omni LCD is running.' + #13#10#13#10 +
    'Do you want to close it and continue with the installation?',
    mbConfirmation, MB_YESNO, IDYES) = IDYES;
  if Result then begin
    ExtractTemporaryFile('omni-lcd.exe');
    Result := CloseRunning(ExpandConstant('{tmp}\omni-lcd.exe'));
    if not Result then
      SuppressibleMsgBox('Omni LCD could not be closed. Exit it from its icon next to the clock and try again.',
        mbError, MB_OK, IDOK);
  end;
end;

procedure CurPageChanged(PageID: Integer);
begin
  { An update keeps the current choice, also when it was made in Omni LCD. }
  if (PageID = wpSelectTasks) and not TasksPrepared then begin
    TasksPrepared := True;
    if RegValueExists(HKCU, RunKey, 'Omni LCD Controller') or RegValueExists(HKCU, RunKey, 'TTPal') then
      WizardSelectTasks('autostart');
    if FileExists(ExpandConstant('{autodesktop}\TTPal.lnk')) then
      WizardSelectTasks('desktopicon');
  end;
end;

{ Removes TTPal. Its settings and media stay; the new program takes them over at
  its first start. }
procedure CurStepChanged(Step: TSetupStep);
var
  Program_: String;
  Code: Integer;
begin
  if (Step = ssInstall) and RegQueryStringValue(HKCU, OldUninstallKey, 'UninstallString', Program_) then
    if not Exec(RemoveQuotes(Program_), '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
      Log('TTPal could not be removed.');
end;

{ After an update from inside the program, also when the installation failed. }
procedure DeinitializeSetup;
var
  Program_: String;
  Code: Integer;
begin
  if (ExpandConstant('{param:RELAUNCH|0}') <> '1') or IsRunning then
    exit;
  Program_ := ExpandConstant('{autopf}\Omni LCD Controller\omni-lcd.exe');
  try
    Program_ := ExpandConstant('{app}\omni-lcd.exe');
  except
    { Ended before the folder was known. }
  end;
  Exec(Program_, '', '', SW_SHOWNORMAL, ewNoWait, Code);
end;

function InitializeUninstall: Boolean;
begin
  Result := True;
  if not IsRunning then
    exit;
  Result := SuppressibleMsgBox('Omni LCD is running.' + #13#10#13#10 +
    'Do you want to close it and continue?', mbConfirmation, MB_YESNO, IDYES) = IDYES;
  if Result then
    Result := CloseRunning(ExpandConstant('{app}\omni-lcd.exe'));
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Data: String;
begin
  if Step <> usPostUninstall then
    exit;
  RegDeleteValue(HKCU, RunKey, 'Omni LCD Controller');
  Data := ExpandConstant('{localappdata}\Omni LCD Controller');
  if DirExists(Data) and (SuppressibleMsgBox(
    'Do you also want to delete your Omni LCD settings and media library?' + #13#10#13#10 + Data,
    mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES) then
    DelTree(Data, True, True, True);
end;
