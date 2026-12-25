# Installs an old version, updates it, and removes it again. It changes the programs
# and settings of the current user, so it only runs on GitHub's computers.
param([string]$Old, [string]$New)

$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'Only for GitHub Actions.' }

$name = 'Omni LCD Controller'
$programs = "$env:LOCALAPPDATA\Programs"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$uninstall = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$oldKey = "$uninstall\{6D0C1F0E-6B0B-4C39-9C0B-6E0D5B0F7A41}_is1"

function Check([string]$what, $ok) {
    if (-not $ok) { throw "Failed: $what" }
    Write-Host "ok: $what"
}
function Wait-For([string]$what, [scriptblock]$condition) {
    for ($i = 0; $i -lt 100 -and -not (& $condition); $i++) { Start-Sleep -Milliseconds 200 }
    Check $what (& $condition)
}
function Install([string]$file, [string[]]$more) {
    $process = Start-Process $file (@('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART') + $more) -Wait -PassThru
    Check "$(Split-Path $file -Leaf) ends normally" ($process.ExitCode -eq 0)
}
function Get-Autostart { (Get-Item $run).GetValueNames() }

Install $Old '/TASKS=autostart'
$oldData = "$env:LOCALAPPDATA\TTPal"
New-Item -ItemType Directory -Force "$oldData\media" | Out-Null
Set-Content "$oldData\media\a.gif" 'test'
@{ schema_version = 1; settings = @{ default_fps = 21 }; devices = @{ 'x-1' = @{ profile = @{ media = "$oldData\media\a.gif" } } } } |
    ConvertTo-Json -Depth 9 | Set-Content "$oldData\config.json" -Encoding ascii
Start-Process "$programs\TTPal\ttpal.exe" '--background'
Wait-For 'the old program runs' { Test-Path "$oldData\logs\ttpal.log" }

Install $New
Check 'the old program was closed' (-not (Get-Process ttpal -ErrorAction Ignore))
Check 'the old program was removed' (-not (Test-Path "$programs\TTPal\ttpal.exe") -and -not (Test-Path $oldKey))
Check 'automatic start moved' ((Get-Autostart) -contains $name -and (Get-Autostart) -notcontains 'TTPal')

$program = "$programs\$name\omni-lcd.exe"
$data = "$env:LOCALAPPDATA\$name"
Start-Process $program
Wait-For 'the new program runs' { Test-Path "$data\logs\omni-lcd.log" }
Start-Sleep 2
Check 'it keeps running' (Get-Process omni-lcd -ErrorAction Ignore)
Check 'settings and media moved' (-not (Test-Path $oldData) -and (Test-Path "$data\media\a.gif"))
$config = Get-Content "$data\config.json" -Raw | ConvertFrom-Json
Check 'the settings are the same' ($config.settings.default_fps -eq 21)
Check 'the picture has its new path' ($config.devices.'x-1'.profile.media -eq "$data\media\a.gif")

Install $New
Check 'an update closes the program' (-not (Get-Process omni-lcd -ErrorAction Ignore))
Check 'an update keeps automatic start' ((Get-Autostart) -contains $name)

# `-Wait` would also wait for the program that the installer starts.
$process = Start-Process $New '/SILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/RELAUNCH=1' -PassThru
$null = $process.Handle # Keeps the exit code available.
Check 'an update from inside the program ends in time' $process.WaitForExit(60000)
Check 'it ends normally' ($process.ExitCode -eq 0)
Wait-For 'the update function starts the program again' { Get-Process omni-lcd -ErrorAction Ignore }

Install "$programs\$name\unins000.exe"
Wait-For 'the program is removed' { -not (Test-Path $program) }
Check 'automatic start is removed' ((Get-Autostart) -notcontains $name)
Check 'settings stay' (Test-Path "$data\config.json")
