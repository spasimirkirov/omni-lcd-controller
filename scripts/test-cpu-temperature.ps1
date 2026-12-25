# Installs the CPU temperature service, updates it, and removes it again. It installs a
# driver, so it only runs on GitHub's computers. Those are virtual machines, which have no
# temperature sensor; the value itself needs a test on real hardware.
param([string]$Setup)

$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'Only for GitHub Actions.' }

$service = 'OmniLcdSensor'
$folder = "$env:ProgramFiles\Omni LCD CPU temperature"
$silent = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'

function Check([string]$what, $ok) {
    if (-not $ok) { throw "Failed: $what" }
    Write-Host "ok: $what"
}

foreach ($round in 'installation', 'update') {
    $log = "$env:RUNNER_TEMP\$round.log"
    $process = Start-Process $Setup ($silent + "/LOG=$log") -Wait -PassThru
    Select-String 'sc.exe|net.exe|PawnIO_setup' $log | ForEach-Object Line
    Check "$round ends normally" ($process.ExitCode -eq 0)
    Check 'the driver is installed' (Test-Path "$env:ProgramFiles\PawnIO\PawnIOLib.dll")
    Check 'the service runs' ((Get-Service $service).Status -eq 'Running')
    $info = Get-CimInstance Win32_Service -Filter "Name='$service'"
    Check 'its path is quoted' ($info.PathName -eq "`"$folder\omni-lcd-sensor.exe`"")
    Check 'it starts with Windows' ($info.StartMode -eq 'Auto')
}
& "$folder\omni-lcd-sensor.exe" --once
Write-Host "direct reading ended with $LASTEXITCODE"
Start-Sleep 3
Check 'the service keeps running' ((Get-Service $service).Status -eq 'Running')

$process = Start-Process "$folder\unins000.exe" $silent -Wait -PassThru
Check 'the removal ends normally' ($process.ExitCode -eq 0)
for ($i = 0; $i -lt 50 -and (Test-Path "$folder\omni-lcd-sensor.exe"); $i++) { Start-Sleep -Milliseconds 200 }
Check 'the service is removed' (-not (Get-Service $service -ErrorAction Ignore))
Check 'its files are removed' (-not (Test-Path "$folder\omni-lcd-sensor.exe"))
exit 0
