# Finite destructive-path/integrity checks against a disposable extracted release.
param(
    [Parameter(Mandatory)][string]$Archive,
    [Parameter(Mandatory)][string]$TestRoot
)
. "$PSScriptRoot\release-common.ps1"
Assert-OrdinaryUser
$TestRoot = Get-FullPath $TestRoot
if (Test-Path -LiteralPath $TestRoot) { throw 'Choose a new test directory.' }
New-Item -ItemType Directory -Path $TestRoot | Out-Null
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::ExtractToDirectory((Resolve-Path -LiteralPath $Archive).Path, $TestRoot)
$source = Join-Path $TestRoot $GlazeArchiveName
$profile = Join-Path $TestRoot 'profile'
$install = Join-Path $profile 'Local\Programs\Glaze'
function Must-Refuse([scriptblock]$Action, [string]$Name, [string]$Because = '*') {
    $refused = $false
    try { & $Action } catch {
        if ($_.Exception.Message -notlike $Because) { throw "$Name was refused for another reason: $($_.Exception.Message)" }
        $refused = $true; Write-Host "PASS $Name : $($_.Exception.Message)"
    }
    if (-not $refused) { throw "Failed to refuse $Name" }
}
foreach ($appName in $GlazeApps + $GlazeFormerApps.Replace('.exe', '')) {
    Must-Refuse { Assert-GlazeSessionsClosed @([pscustomobject]@{ProcessName=$appName}) } "open app $appName"
}
Assert-GlazeSessionsClosed @([pscustomobject]@{ProcessName='glaze-core'}, [pscustomobject]@{ProcessName='glaze-shell'})
Must-Refuse { & "$source\install.ps1" -Isolated -ProfileRoot $profile -InstallDirectory $profile } 'profile-root installation'
$realLocal = $env:LOCALAPPDATA
try {
    $env:LOCALAPPDATA = Join-Path $TestRoot 'lock'
    $lock = Join-Path $env:LOCALAPPDATA 'Temp\glaze-tools\desktop.lock'
    New-Item -ItemType Directory -Path $lock | Out-Null
    Must-Refuse { Invoke-WithDesktopLock { } 0 } 'a lock another tool just took'
    # This process, but started at another time: the one that held the lock is gone.
    [IO.File]::WriteAllLines("$lock\holder", [string[]]@($PID, 1))
    $ran = Invoke-WithDesktopLock { Must-Refuse { Invoke-WithDesktopLock { } 0 } 'a lock in use'; 'ran' } 0
    if ($ran -ne 'ran' -or (Test-Path -LiteralPath $lock)) { throw 'An abandoned lock must be taken over and given back.' }
    Write-Host 'PASS an abandoned lock is taken over'
} finally { $env:LOCALAPPDATA = $realLocal }
$file = Join-Path $source 'payload\docs\release-test.md'
$original = [IO.File]::ReadAllBytes($file)
try {
    [IO.File]::AppendAllText($file, 'damaged')
    Must-Refuse { & "$source\install.ps1" -Isolated -ProfileRoot $profile -InstallDirectory $install } 'damaged payload'
    if (Test-Path -LiteralPath $install) { throw 'Damaged payload created an install.' }
} finally { [IO.File]::WriteAllBytes($file, $original) }
$data = Join-Path $profile 'Roaming\glaze'
$fresh = Join-Path $TestRoot 'first-user'
& "$source\install.ps1" -Isolated -ProfileRoot $fresh -InstallDirectory "$fresh\Local\Programs\Glaze"
if ((Get-Content -Raw -LiteralPath "$fresh\Roaming\glaze\config.json" | ConvertFrom-Json).wallpaper_enabled -ne $false) {
    throw 'A fresh installation must keep the existing desktop wallpaper.'
}
Write-Host 'PASS fresh install keeps the current wallpaper'
New-Item -ItemType Directory -Path $data -Force | Out-Null
$config = Join-Path $data 'config.json'
$badConfig = [Text.Encoding]::UTF8.GetBytes('{ malformed user config')
[IO.File]::WriteAllBytes($config, $badConfig)
& "$source\install.ps1" -Isolated -ProfileRoot $profile -InstallDirectory $install
foreach ($name in $GlazeApps.ForEach({ "$_.exe" }) + 'glaze_apps.dll','glaze-ctl.exe','glaze-assistant.exe') {
    if ((Get-FileHash -LiteralPath "$install\$name").Hash -ne (Get-FileHash -LiteralPath "$source\payload\$name").Hash) {
        throw "Missing or changed companion in installed files ($name)"
    }
}
$testMenu = Join-Path $TestRoot 'test-menu'
Sync-GlazeAppShortcuts $install $testMenu
$links = @(Get-ChildItem -LiteralPath "$testMenu\Glaze" -Filter '*.lnk')
$ws = New-Object -ComObject WScript.Shell
$targets = @($links | ForEach-Object { $ws.CreateShortcut($_.FullName).TargetPath } | Sort-Object -Unique)
# Studio's own shortcut is made at installation, not here.
if ($targets.Count -ne $GlazeApps.Count - 1) { throw "Every app must have a shortcut of its own." }
# Two shortcuts of earlier versions: Performance goes, and Settings no longer opens Studio.
foreach ($former in @('Performance','performance',''), @('Settings','studio','--settings')) {
    $legacy = $ws.CreateShortcut("$testMenu\Glaze\Glaze $($former[0]).lnk")
    $legacy.TargetPath = "$install\glaze-$($former[1]).exe"
    $legacy.Arguments = $former[2]
    $legacy.Description = "Glaze $($former[0])"
    $legacy.Save()
}
Sync-GlazeAppShortcuts $install $testMenu
if (Test-Path -LiteralPath "$testMenu\Glaze\Glaze Performance.lnk") { throw 'Upgrade left the old Performance shortcut.' }
$settings = $ws.CreateShortcut("$testMenu\Glaze\Glaze Settings.lnk")
if ($settings.TargetPath -ne "$install\glaze-settings.exe" -or $settings.Arguments) { throw 'The Settings shortcut does not open Settings.' }
Sync-GlazeAppShortcuts $install $testMenu -Remove
if (Test-Path -LiteralPath "$testMenu\Glaze") { throw 'Shortcut cleanup failed.' }
if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($config)) -ne [Convert]::ToBase64String($badConfig)) {
    throw 'Installer overwrote malformed user data.'
}
Write-Host 'PASS malformed configuration kept byte for byte'
# A wallpaper whose movie was fetched after the installation, and a download that never ended.
. "$PSScriptRoot\wallpaper-files.ps1"
$fetched = 'themes\milky-way\loop.mp4'
if ((Test-Path -LiteralPath "$install\$fetched") -or -not (Get-WallpaperFiles $install).ContainsKey($fetched)) {
    throw 'Setup must list the big wallpaper files and leave them out.'
}
Copy-Item -LiteralPath "$PSScriptRoot\..\..\$fetched" -Destination "$install\$fetched"
New-Item -ItemType Directory -Path "$install\themes\.getting\milky-way-1" | Out-Null
Set-Content -LiteralPath "$install\themes\.getting\milky-way-1\0" -Value 'half a movie'
Set-Content -LiteralPath "$install\local-test.txt" -Value 'local file'
& "$source\install.ps1" -Isolated -ProfileRoot $profile -InstallDirectory $install
if ((Get-Content -LiteralPath "$install\local-test.txt") -ne 'local file' -or
    [Convert]::ToBase64String([IO.File]::ReadAllBytes($config)) -ne [Convert]::ToBase64String($badConfig)) {
    throw 'In-place repair did not preserve data.'
}
if ((Get-FileHash -LiteralPath "$install\$fetched").Hash -ne (Get-WallpaperFiles $install)[$fetched] -or
    (Test-Path -LiteralPath "$install\themes\.getting")) {
    throw 'An update must keep the wallpapers that were fetched, and no half ones.'
}
Write-Host 'PASS update kept a fetched wallpaper'
$installedDoc = Join-Path $install 'docs\release-test.md'
$docOriginal = [IO.File]::ReadAllBytes($installedDoc)
$docModified = [Text.Encoding]::UTF8.GetBytes("user edited release doc`n")
try {
    [IO.File]::WriteAllBytes($installedDoc, $docModified)
    Must-Refuse { & "$source\install.ps1" -Isolated -ProfileRoot $profile -InstallDirectory $install } 'locally modified tracked file'
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($installedDoc)) -ne [Convert]::ToBase64String($docModified) -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($config)) -ne [Convert]::ToBase64String($badConfig)) {
        throw 'Refused upgrade did not preserve locally modified content.'
    }
} finally { [IO.File]::WriteAllBytes($installedDoc, $docOriginal) }
$upgradeLock = [IO.File]::OpenRead($installedDoc)
try {
    Must-Refuse { & "$source\install.ps1" -Isolated -ProfileRoot $profile -InstallDirectory $install } 'locked file during in-place upgrade'
    if ((Get-Content -LiteralPath "$install\local-test.txt") -ne 'local file' -or
        -not (Test-Path -LiteralPath "$install\glaze-core.exe" -PathType Leaf) -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($config)) -ne [Convert]::ToBase64String($badConfig)) {
        throw 'Failed in-place upgrade did not preserve the existing installation.'
    }
    if (@(Get-ChildItem -LiteralPath (Split-Path $install -Parent) -Filter '.glaze-update-*' -Force).Count) {
        throw 'Failed in-place upgrade left a temporary staging folder behind.'
    }
} finally { $upgradeLock.Dispose() }
$record = Read-InstallState $install
$record.version = '99.0.0'
$record | ConvertTo-Json | Set-Content -LiteralPath "$install\glaze-install.json" -Encoding UTF8
Must-Refuse { & "$source\install.ps1" -Isolated -ProfileRoot $profile -InstallDirectory $install } 'downgrade'
$record.version = $GlazeVersion
$record | ConvertTo-Json | Set-Content -LiteralPath "$install\glaze-install.json" -Encoding UTF8
Write-Host 'PASS in-place repair preserved settings and local files'
# Exercise the same partial update as live.ps1, entirely inside this fixture.
. "$PSScriptRoot\local-update.ps1"
$build = Join-Path $TestRoot 'build'
New-Item -ItemType Directory -Path $build | Out-Null
foreach ($file in 'glaze-shell.exe','glaze_apps.dll','weather.exe') { Set-Content -LiteralPath "$build\$file" -Value "updated $file" }
$work = Join-Path $TestRoot 'swap'
$payload = New-GlazeUpdate -Directory $install -From $build -Only @('glaze-shell','weather') -Work $work
$shellHash = (Get-FileHash -LiteralPath "$install\glaze-shell.exe").Hash
$locked = [IO.File]::OpenRead("$install\plugins\weather\weather.exe")
try {
    Must-Refuse { Install-GlazeUpdate $install $payload $work } 'locked plugin during update'
    if ((Get-FileHash -LiteralPath "$install\glaze-shell.exe").Hash -ne $shellHash) { throw 'Failed update changed the shell.' }
} finally { $locked.Dispose() }
Install-GlazeUpdate $install $payload $work
$updated = Get-Content -LiteralPath "$install\release-files.json" -Raw | ConvertFrom-Json
foreach ($file in 'glaze-shell.exe','glaze_apps.dll','plugins\weather\weather.exe') {
    $expected = (Get-FileHash -LiteralPath (Join-Path $build (Split-Path $file -Leaf))).Hash
    if ((Get-FileHash -LiteralPath "$install\$file").Hash -ne $expected -or
        ($updated.files | Where-Object path -eq $file).sha256 -ne $expected) { throw "Update missed $file" }
}
Write-Host 'PASS partial update and rollback preserved the installation'
# Exercise the real recovery gate with a controlled command that exits 1. Hide the real
# process inventory only in this test scope (the desktop lock still asks for this process by id);
# the fixture never invokes real recovery/registry work.
$core = Join-Path $install 'glaze-core.exe'
$savedCore = Join-Path $install 'glaze-core.original.exe'
Move-Item -LiteralPath $core -Destination $savedCore
Add-Type -TypeDefinition 'public static class GlazeRestoreRefusal { public static int Main(string[] args) { return 1; } }' `
    -OutputAssembly $core -OutputType ConsoleApplication
$statePath = Join-Path $install 'glaze-install.json'
$stateBytes = [IO.File]::ReadAllBytes($statePath)
$state = Get-Content -LiteralPath $statePath -Raw | ConvertFrom-Json
$state.isolated = $false
$state | ConvertTo-Json | Set-Content -LiteralPath $statePath -Encoding UTF8
function Get-Process { param($Name, $Id, $ErrorAction) if ($Id) { Microsoft.PowerShell.Management\Get-Process -Id $Id } }
try {
    Must-Refuse { & "$install\uninstall.ps1" -KeepUserData } 'failed restore command' '*--restore failed (1)*'
    if (-not (Test-Path -LiteralPath $config) -or -not (Test-Path -LiteralPath $core)) { throw 'Restore failure deleted files.' }
    Write-Host 'PASS restore exit 1 kept installation and user data'
} finally {
    Remove-Item Function:Get-Process
    [IO.File]::WriteAllBytes($statePath, $stateBytes)
    Remove-Item -LiteralPath $core -Force
    Move-Item -LiteralPath $savedCore -Destination $core
}
# The sign-in without Explorer runs from beside the settings: part of this installation, not another copy.
function Get-Process { param($Name, $ErrorAction) @(
    [pscustomobject]@{ Path = "$install\glaze-core.exe" }
    [pscustomobject]@{ Path = "$env:LOCALAPPDATA\glaze\logon\glaze-logon.exe" }
    [pscustomobject]@{ Path = "$profile\elsewhere\glaze-core.exe" }
) }
try { $others = @(Get-OtherGlaze $install) } finally { Remove-Item Function:Get-Process }
if ($others.Count -ne 1 -or $others[0].Path -notlike '*\elsewhere\*') { throw "Took these for another copy: $($others.Path -join ', ')" }
Write-Host 'PASS the sign-in without Explorer is no other copy of Glaze'
function Read-Host { param($Prompt) ''; }
# Legacy helpers are named weather/rss, so shutdown must use executable location, not a
# glaze-* name filter. This helper has no children and does nothing except wait.
$helperExe = Join-Path $install 'fixture-helper.exe'
Add-Type -TypeDefinition 'public static class GlazeLegacyStopFixture { public static void Main() { System.Threading.Thread.Sleep(60000); } }' `
    -OutputAssembly $helperExe -OutputType ConsoleApplication
$helper = Start-Process -FilePath $helperExe -PassThru -WindowStyle Hidden
$null = $helper.Handle
try { & "$install\uninstall.ps1" }
finally { if (-not $helper.HasExited) { $helper.Kill(); $helper.WaitForExit() } }
if ($helper.ExitCode -eq 0) { throw 'Expected the sleeping legacy helper to be stopped.' }
Write-Host 'PASS helper without glaze name stopped by install path'
if ((Test-Path -LiteralPath $install) -or -not (Test-Path -LiteralPath $config)) { throw 'Default uninstall did not preserve settings.' }
Write-Host 'PASS empty deletion answer retained user data'
function Read-Host { param($Prompt) 'y'; }
$cache = Join-Path $profile 'Local\glaze'
foreach ($journal in $true, $false) {
    & "$source\install.ps1" -Isolated -ProfileRoot $profile -InstallDirectory $install
    foreach ($folder in $data, "$cache\index") { [void][IO.Directory]::CreateDirectory($folder) }
    'names' | Set-Content -LiteralPath "$cache\index\names.bin"
    if ($journal) { '{}' | Set-Content -LiteralPath "$cache\undo-system.json" }
    & "$install\uninstall.ps1"
    if ((Test-Path -LiteralPath $install) -or (Test-Path -LiteralPath $data)) { throw 'Confirmed uninstall did not remove only the intended data.' }
    if ((Test-Path -LiteralPath "$cache\index\names.bin") -ne $journal) { throw "Confirmed uninstall and local data, with a journal: $journal" }
    if ($journal) { Remove-Item -LiteralPath "$cache\undo-system.json" }
}
if (-not (Test-Path -LiteralPath $source)) { throw 'Uninstall touched the extracted source.' }
Write-Host 'PASS explicit deletion removed only Glaze data, and no caches beside a recovery journal'
Write-Host 'PASS installer safety checks'
