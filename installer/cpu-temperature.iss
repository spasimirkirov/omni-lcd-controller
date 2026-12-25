; Optional installer for the CPU temperature: the PawnIO driver and a service that
; publishes the value. Built by scripts/package.sh, which passes AppVersion, Source (the
; folder with omni-lcd-sensor.exe) and Driver (the folder with PawnIO_setup.exe).

#define NumericVersion Pos("-", AppVersion) > 0 ? Copy(AppVersion, 1, Pos("-", AppVersion) - 1) : AppVersion
#define DriverVersion "2.2.0"

[Setup]
AppId={{3E9A5D1C-7F46-4B0D-8C25-91D0B7E4A2F3}
AppName=Omni LCD CPU temperature
AppVersion={#AppVersion}
AppPublisher=Omni LCD Controller contributors
VersionInfoVersion={#NumericVersion}
; The service runs with high rights, so only administrators may change its files.
PrivilegesRequired=admin
DefaultDirName={commonpf}\Omni LCD CPU temperature
DisableDirPage=yes
UsePreviousAppDir=no
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0
OutputDir=..\dist
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\omni-lcd-sensor.exe
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
CloseApplications=no
InfoBeforeFile=cpu-temperature.txt

[Files]
Source: "{#Source}\omni-lcd-sensor.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\third_party\pawnio\*"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Source}\THIRD_PARTY_LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Driver}\PawnIO_setup.exe"; Flags: dontcopy

[Code]
const
  Service = 'OmniLcdSensor';

function Run(File, Parameters: String): Integer;
begin
  if not Exec(File, Parameters, '', SW_HIDE, ewWaitUntilTerminated, Result) then
    Result := -1;
  Log(File + ' ' + Parameters + ': ' + IntToStr(Result));
end;

function Sc(Parameters: String): Integer;
begin
  Result := Run(ExpandConstant('{sys}\sc.exe'), Parameters);
end;

{ Waits until the service has ended, so that its file can be replaced. }
procedure StopService;
begin
  Run(ExpandConstant('{sys}\net.exe'), 'stop ' + Service);
end;

function HasDriver: Boolean;
var
  Version: String;
  Have, Need: Int64;
begin
  Result := RegQueryStringValue(HKLM64, 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO', 'DisplayVersion', Version) and
    StrToVersion(Version, Have) and StrToVersion('{#DriverVersion}', Need) and (ComparePackedVersion(Have, Need) >= 0);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Result := '';
  StopService;
  if HasDriver then
    exit;
  ExtractTemporaryFile('PawnIO_setup.exe');
  Code := Run(ExpandConstant('{tmp}\PawnIO_setup.exe'), '-install -silent');
  { 3010: installed, needs a restart. }
  if Code = 3010 then
    NeedsRestart := False
  else if (Code <> 0) and not HasDriver then
    Result := 'The PawnIO driver could not be installed (code ' + IntToStr(Code) + ').';
end;

procedure CurStepChanged(Step: TSetupStep);
var
  Program_: String;
begin
  if Step <> ssPostInstall then
    exit;
  Program_ := '"\"' + ExpandConstant('{app}\omni-lcd-sensor.exe') + '\""';
  if Sc('create ' + Service + ' start= auto obj= LocalSystem binPath= ' + Program_ + ' DisplayName= "Omni LCD CPU temperature"') <> 0 then
    Sc('config ' + Service + ' start= auto obj= LocalSystem binPath= ' + Program_);
  Sc('description ' + Service + ' "Reads the processor temperature and shows it to Omni LCD. Accepts no commands."');
  { Only what it needs of the rights of the system: shared memory for all sessions. }
  Sc('privs ' + Service + ' SeChangeNotifyPrivilege/SeCreateGlobalPrivilege');
  Sc('failure ' + Service + ' reset= 86400 actions= restart/5000/restart/60000//');
  if Sc('start ' + Service) <> 0 then
    SuppressibleMsgBox('The service could not be started. Restart the computer and try again.', mbError, MB_OK, IDOK);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if Step = usUninstall then begin
    StopService;
    Sc('delete ' + Service);
  end;
  if Step = usPostUninstall then
    SuppressibleMsgBox('The PawnIO driver is still installed, because other programs may use it. ' +
      'If you do not need it, remove "PawnIO" in the Windows settings under Installed apps.', mbInformation, MB_OK, IDOK);
end;
