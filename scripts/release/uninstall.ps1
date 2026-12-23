param(
    # Explicit automation keeps data. Interactive removal still requires a separate yes answer.
    [switch]$KeepUserData
)
. "$PSScriptRoot\release-common.ps1"
$directory = Get-FullPath $PSScriptRoot
$state = Read-InstallState $directory
if (-not $state.isolated) { Assert-OrdinaryUser }
$parent = if ($state.isolated) { $state.profileRoot } else { Join-Path $env:LOCALAPPDATA 'Programs' }
$directory = Assert-ChildPath $directory $parent
Assert-PlainTree $directory
if ($state.isolated) {
    $env:APPDATA = $state.roaming
    $env:LOCALAPPDATA = $state.local
}

# Asked before anything changes: closing the window here leaves Glaze as it is.
$data = Join-Path $env:APPDATA 'glaze'
$deleteData = $false
if (-not $KeepUserData -and (Test-Path -LiteralPath $data)) {
    try {
        $deleteData = (Read-Host "Delete your Glaze settings, themes and plugin data at $data ? [y/N]") -cin 'y', 'yes'
    } catch [System.InvalidOperationException] {
        Write-Host "Non-interactive session: keeping user data at $data."
    }
}

function Uninstall-Glaze {
    if (-not $state.isolated) {
        $other = @(Get-Process -Name 'glaze-*' -ErrorAction SilentlyContinue | Where-Object {
            -not $_.Path -or -not $_.Path.StartsWith($directory + '\', [StringComparison]::OrdinalIgnoreCase)
        })
        if ($other.Count) { throw 'Another Glaze installation is running. Quit it before uninstalling this copy.' }
        # Restore first. Do not unregister, kill or delete anything if recovery fails.
        Invoke-GlazeRestore $directory
        Invoke-GlazeCommand (Join-Path $directory 'glaze-core.exe') @('--autostart','off') | Out-Host
    }
    Stop-InstallProcesses $directory
    if (-not $state.isolated) {
        $clock = Join-Path $directory 'glaze-clock.exe'
        $schedule = New-Object -ComObject Schedule.Service
        $schedule.Connect()
        $folder = $null
        try { $folder = $schedule.GetFolder('\Glaze\Clock') }
        catch { if (($_.Exception.GetBaseException()).HResult -notin -2147024894, -2147024893) { throw } }
        if ($folder) {
            $owner = [Security.Principal.WindowsIdentity]::GetCurrent().Name.Replace('\', '-') + '-'
            foreach ($task in @($folder.GetTasks(1))) {
                $actions = $task.Definition.Actions
                if ($task.Name.StartsWith($owner, [StringComparison]::OrdinalIgnoreCase) -and
                    $actions.Count -eq 1 -and $actions.Item(1).Path -eq $clock) {
                    $folder.DeleteTask($task.Name, 0)
                }
            }
        }
        # Otherwise coding agents would keep a server that is gone, and PATH a folder.
        try { Invoke-GlazeCommand (Join-Path $directory 'glaze-ctl.exe') @('disconnect','everything') | Out-Host }
        catch { Write-Warning "Could not disconnect every agent from Glaze. $($_.Exception.Message)" }
        $installed = @(Get-AppxPackage -Name 'glaze.Desktop')
        if ($installed.Count) {
            [Windows.Management.Deployment.PackageManager, Windows.Management.Deployment, ContentType = WindowsRuntime] | Out-Null
            $manager = New-Object Windows.Management.Deployment.PackageManager
            foreach ($item in $installed) {
                $package = $manager.FindPackageForUser('', $item.PackageFullName)
                if ($package -and $package.EffectiveExternalLocation -and $package.EffectiveExternalLocation.Path -and
                    (Get-FullPath $package.EffectiveExternalLocation.Path) -eq $directory) {
                    & "$directory\identity\unregister.ps1" -AppDirectory $directory -WindowsRestored
                    break
                }
            }
        }
        try { Sync-GlazeAppShortcuts $directory ([Environment]::GetFolderPath('Programs')) -Remove }
        catch { Write-Warning "Could not remove all Start Menu shortcuts. $($_.Exception.Message)" }
        if ($state.shortcut -and (Test-Path -LiteralPath $state.shortcut)) {
            $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($state.shortcut)
            if ($shortcut.TargetPath -and (Get-FullPath $shortcut.TargetPath) -eq (Join-Path $directory 'glaze-studio.exe')) {
                Remove-Item -LiteralPath $state.shortcut -Force
            }
        }
        if ($state.certificateImported -and $state.certificate) {
            # Remove only the exact leaf this install added, after its package is gone.
            if (-not @(Get-AppxPackage -Name 'glaze.Desktop').Count) {
                Remove-Item -LiteralPath "Cert:\CurrentUser\TrustedPeople\$($state.certificate)" -Force -ErrorAction SilentlyContinue
            }
        }
    }
    if ($deleteData) {
        $data = Assert-ChildPath $data $env:APPDATA
        Assert-PlainTree $data
        Remove-DirectoryWithRetry $data
    }
    if (-not $state.isolated) {
        $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Glaze'
        $entry = Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue
        if ($entry -and ($entry.PSObject.Properties.Name -contains 'InstallLocation') -and
            $entry.InstallLocation -and (Get-FullPath $entry.InstallLocation) -eq $directory) {
            Remove-Item -LiteralPath $key -Recurse -Force
        }
        # Every switch took its own values back; the keys that held them go once they are empty.
        foreach ($key in 'HKCU:\Software\Glaze\Apps', 'HKCU:\Software\Glaze') {
            $item = Get-Item -LiteralPath $key -ErrorAction SilentlyContinue
            if ($item -and -not $item.SubKeyCount -and -not $item.ValueCount) { Remove-Item -LiteralPath $key }
        }
    }
    # Keep local journals/caches too: a failed or interrupted restore must remain recoverable.
    $temp = [IO.Path]::GetTempPath()
    $prefix = $directory + '\'
    $osDir = Get-FullPath ([IO.Directory]::GetCurrentDirectory())
    if ($osDir -ieq $directory -or $osDir.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
        [IO.Directory]::SetCurrentDirectory($temp)
    }
    if ($PWD.Provider.Name -eq 'FileSystem') {
        $psDir = Get-FullPath $PWD.ProviderPath
        if ($psDir -ieq $directory -or $psDir.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
            Set-Location -LiteralPath $temp
        }
    }
    Remove-DirectoryWithRetry $directory
    Write-Host 'Glaze uninstalled. User data was kept unless you explicitly chose to delete it.'
}

if ($state.isolated) {
    Uninstall-Glaze
} else {
    Invoke-WithDesktopLock { Uninstall-Glaze }
}
