# Only fixed commands run here. All names, paths and other inputs arrive as data.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$request = ConvertFrom-Json $env:GLAZE_CHANGE
$item = $request.item
$action = $request.action

function Get-Jobs {
    $service = New-Object -ComObject Schedule.Service
    $service.Connect()
    $queue = [Collections.Queue]::new()
    $queue.Enqueue($service.GetFolder('\'))
    while ($queue.Count) {
        $folder = $queue.Dequeue()
        try {
            foreach ($sub in $folder.GetFolders(0)) { $queue.Enqueue($sub) }
            foreach ($task in $folder.GetTasks(1)) {
                if ($request -and $task.Path -cne $item.id) { continue }
                $runs = @($task.Definition.Actions | ForEach-Object {
                    if ($_.Type -eq 0) { "$($_.Path) $($_.Arguments)" } else { 'Windows background action' }
                }) -join ' / '
                if ($request) {
                    if ($runs -cne $item.original -or [bool]$task.Enabled -ne $item.enabled -or [int]$task.State -ne $item.kind) { throw 'This task changed. Refresh first.' }
                    switch ($action) {
                        'run' { $null = $task.Run($null) }
                        'stop' { $task.Stop(0) }
                        'disable' { $task.Enabled = $false }
                        'enable' { $task.Enabled = $true }
                        default { throw 'Choose a task action.' }
                    }
                    return
                }
                $when = @($task.Definition.Triggers | ForEach-Object {
                    switch ($_.Type) {
                        0 { 'When available' } 1 { 'At a set time' } 2 { 'Daily' } 3 { 'Weekly' }
                        4 { 'Monthly' } 5 { 'Monthly' } 6 { 'When idle' } 7 { 'When registered' }
                        8 { 'At start-up' } 9 { 'At sign-in' } 11 { 'When the session changes' }
                        default { 'After an event' }
                    }
                }) -join ', '
                if (!$when) { $when = 'On demand' }
                $state = @('Unknown','Off','Waiting','Ready','Running')[$task.State]
                $last = if ($task.LastRunTime.Year -lt 2000) { 'Has not run yet' } else {
                    $result = switch ($task.LastTaskResult) {
                        0 { 'Finished successfully' } 267009 { 'Running' } 267014 { 'Stopped' }
                        default { "Did not finish successfully (code $_)" }
                    }
                    "Last run $($task.LastRunTime.ToString('g'))  -  $result"
                }
                $next = if ($task.NextRunTime.Year -ge 2000) { "Next run $($task.NextRunTime.ToString('g'))" }
                @{id=$task.Path;name=$task.Name;summary="$state  -  $when";enabled=[bool]$task.Enabled
                  kind=[int]$task.State;original=$runs;detail="$runs`n$last`n$next`n$($task.Path)"}
            }
        } catch [System.UnauthorizedAccessException] { if ($request) { exit 5 } }
    }
    if ($request) { throw 'This task is no longer available.' }
}

function Get-Starts {
    $run = 'Software\Microsoft\Windows\CurrentVersion\Run'
    $approved = 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
    $delays = @{}
    if (!$request) {
        $log = 'Microsoft-Windows-Diagnostics-Performance/Operational'
        $events = @(Get-WinEvent -FilterHashtable @{LogName=$log;Id=100,101} -MaxEvents 100 -ErrorAction SilentlyContinue)
        $times = @()
        foreach ($event in $events) {
            $data = @{}
            foreach ($d in ([xml]$event.ToXml()).Event.EventData.Data) { $data[$d.Name] = $d.'#text' }
            if ($event.Id -eq 100 -and $data.BootTime) {
                if ($times.Count -eq 5) { break }
                $seconds = [math]::Round([double]$data.BootTime / 1000,1)
                $times += @{date=$event.TimeCreated.ToString('g');seconds=$seconds}
            } elseif ($data.Name -and !$delays.ContainsKey([string]$data.Name)) {
                $delays[[string]$data.Name] = "Added $([math]::Round([double]$data.DegradationTime / 1000,2)) seconds at start-up"
            }
        }
        $full = $times.Count -gt 0
        if (!$full) {
            # The system log has two useful milestones even without Diagnostics-Performance access.
            $starts = @(Get-WinEvent -FilterHashtable @{LogName='System';ProviderName='Microsoft-Windows-Kernel-General';Id=12} -MaxEvents 5 -ErrorAction SilentlyContinue)
            $ready = @(Get-WinEvent -FilterHashtable @{LogName='System';ProviderName='EventLog';Id=6005} -MaxEvents 16 -ErrorAction SilentlyContinue)
            $until = [datetime]::MaxValue
            foreach ($start in $starts) {
                $end = $ready | Where-Object { $_.TimeCreated -gt $start.TimeCreated -and $_.TimeCreated -lt $until } | Select-Object -Last 1
                $until = $start.TimeCreated
                if (!$end) { continue }
                $elapsed = ($end.TimeCreated - $start.TimeCreated).TotalSeconds
                if ($elapsed -gt 600) { continue }
                $times += @{date=$start.TimeCreated.ToString('g');seconds=[math]::Round($elapsed,1)}
            }
        }
        if ($times.Count) {
            $summary = "$($times[0].seconds) seconds"
            $detail = 'Windows includes background work in its start-up time.'
            if (!$full) {
                $summary += ' to event logging'
                $detail = 'Time until the Windows event log service started. Full start-up times and app delays are unavailable for this account.'
            }
            @{id='boot/recent';name='Recent starts';summary=$summary;detail=$detail;timings=$times}
        } else {
            @{id='boot/none';name='No recent timings';summary='Windows start-up log';detail='Windows has no readable start-up times for this account.'}
        }
    }
    foreach ($scope in 'You','PC') {
        $hive = if ($scope -eq 'You') { [Microsoft.Win32.Registry]::CurrentUser } else { [Microsoft.Win32.Registry]::LocalMachine }
        $key = $hive.OpenSubKey($run)
        if (!$key) { continue }
        $states = $hive.OpenSubKey($approved)
        foreach ($name in $key.GetValueNames()) {
            $id = "$scope/$name"
            $cmd = [string]$key.GetValue($name)
            $state = if ($states) { $states.GetValue($name) }
            if ($state -and $state[0] -notin 2,3,6,7) { continue }
            $on = !$state -or $state[0] -in 2,6
            if ($request) {
                if ($item.id -cne $id) { continue }
                if ($item.original -cne $cmd -or $item.enabled -ne $on -or $action -notin 'enable','disable') { throw 'Refresh before changing start-up.' }
                $bytes = [byte[]]::new(12)
                $bytes[0] = 2
                if ($action -eq 'disable') {
                    $bytes[0] = 3
                    [BitConverter]::GetBytes([DateTime]::UtcNow.ToFileTimeUtc()).CopyTo($bytes,4)
                }
                $hive.CreateSubKey($approved).SetValue($name,$bytes,[Microsoft.Win32.RegistryValueKind]::Binary)
                return
            }
            $exe = if ($cmd -match '(?i)^"?(.+?\.exe)(?:"|\s|$)') { [IO.Path]::GetFileName($Matches[1]) }
            $summary = if ($exe -and $delays.ContainsKey($exe)) { $delays[$exe] } elseif (!$full) { "$scope  -  Delay unknown" } else { "$scope  -  No delay reported" }
            if ($exe) { $delays.Remove($exe) }
            @{id=$id;name=$name;summary=$summary;original=$cmd;detail=$cmd;enabled=$on}
        }
    }
    if ($request) { throw 'This program is no longer registered.' }
    foreach ($name in $delays.Keys) { @{id="delay/$name";name=$name;summary=$delays[$name];detail='Windows did not report a matching start-up switch.'} }
}

function Get-Families {
    Add-Type -AssemblyName System.Drawing
    $folder = [IO.Path]::Combine([Environment]::GetFolderPath('LocalApplicationData'),'Microsoft\Windows\Fonts')
    $path = 'Software\Microsoft\Windows NT\CurrentVersion\Fonts'
    $hive = [Microsoft.Win32.Registry]::CurrentUser
    $key = $hive.OpenSubKey($path)
    if ($request) {
        if ($action -eq 'install') {
            $file = Get-Item -LiteralPath $item.name
            if ($file.Extension -notin '.ttf','.otf' -or $file.PSIsContainer) { throw 'Choose a TrueType or OpenType font.' }
            $fonts = [Drawing.Text.PrivateFontCollection]::new()
            $fonts.AddFontFile($file.FullName)
            $family = $fonts.Families[0].Name
            $fonts.Dispose()
            $name = "$family (TrueType)"
            if (!$family -or ($key -and $key.GetValue($name))) { throw 'This family is already installed.' }
            $null = [IO.Directory]::CreateDirectory($folder)
            $dest = [IO.Path]::Combine($folder,$file.Name)
            [IO.File]::Copy($file.FullName,$dest,$false)
            try { $hive.CreateSubKey($path).SetValue($name,$dest) } catch { [IO.File]::Delete($dest); throw }
        } elseif ($action -eq 'remove') {
            $font = $key.GetValue($item.id)
            if (!$font -or $font -cne $item.original -or [IO.Path]::GetDirectoryName($font) -ne $folder -or [IO.Path]::GetExtension($font) -notin '.otf','.ttf') { throw 'Only personal fonts can be removed.' }
            $write = $hive.OpenSubKey($path,$true)
            $write.DeleteValue($item.id)
            try { [IO.File]::Delete($font) } catch { $write.SetValue($item.id,$font); throw }
        } else { throw 'Choose a font action.' }
        return
    }
    $personal = @{}
    if ($key) {
        foreach ($name in $key.GetValueNames()) {
            $file = [string]$key.GetValue($name)
            if ([IO.Path]::GetDirectoryName($file) -eq $folder) {
                $family = $name -replace ' \((TrueType|OpenType)\)$',''
                $personal[$family] = @{id=$name;name=$family;summary='Personal font';original=$file;detail=$file}
            }
        }
    }
    foreach ($family in [Drawing.FontFamily]::Families) {
        if (!$personal.ContainsKey($family.Name)) { @{id=$family.Name;name=$family.Name;summary='Installed';detail='Managed by Windows or another app.'} }
    }
    $personal.Values
}

$rows = @(switch ($env:GLAZE_PAGE) {
    'Scheduled tasks' { Get-Jobs }
    'Start-up' { Get-Starts }
    'Fonts' { Get-Families }
})
ConvertTo-Json -InputObject $rows -Depth 4 -Compress
