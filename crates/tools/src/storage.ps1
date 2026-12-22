# Fixed command text. All request data, including volume names, comes through JSON.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$req = ConvertFrom-Json $env:GLAZE_DISK_REQUEST
$homeVolume = Get-Volume -FilePath $env:GLAZE_TOOLS_EXE -ErrorAction SilentlyContinue
function Protected($disk, $part, $volume) {
    $basic = ($disk.PartitionStyle -eq 'GPT' -and $part.GptType -eq '{ebd0a0a2-b9e5-4433-87c0-68b6b72699c7}') -or
        ($disk.PartitionStyle -eq 'MBR' -and $part.MbrType -in @(6,7,11,12,14))
    return (!$basic -or !$homeVolume.UniqueId -or !$volume.UniqueId -or $volume.UniqueId -eq $homeVolume.UniqueId -or
        $part.IsBoot -ne $false -or $part.IsSystem -ne $false -or $part.IsHidden -ne $false -or
        $part.IsActive -or $part.IsReadOnly -or $disk.IsReadOnly -or $disk.IsOffline -or
        $part.DriveLetter -eq $env:SystemDrive[0] -or $part.DriveLetter -eq $env:GLAZE_TOOLS_EXE[0])
}
if (!$req) {
    $all = @(foreach ($d in Get-Disk | Sort-Object Number) {
        $volumes = @(if (!$d.IsOffline -and $d.PartitionStyle -ne 'RAW') {
            foreach ($p in Get-Partition -DiskNumber $d.Number | Sort-Object Offset) {
                $v = Get-Volume -Partition $p -ErrorAction SilentlyContinue
                $letter = if ([int]$p.DriveLetter) { [string]$p.DriveLetter } else { '' }
                @{
                    part=[uint32]$p.PartitionNumber; id=[string]$v.UniqueId; name=[string]$v.FileSystemLabel
                    letter=$letter; fs=[string]$v.FileSystem; health=[string]$v.HealthStatus; kind=[string]$p.Type
                    size=$p.Size; capacity=[uint64]$v.Size; free=[uint64]$v.SizeRemaining; offset=$p.Offset
                    protected=(Protected $d $p $v)
                }
            }
        })
        @{
            number=$d.Number; id=[string]$d.UniqueId; name=[string]$d.FriendlyName; style=[string]$d.PartitionStyle
            bus=[string]$d.BusType; size=$d.Size; health=[string]$d.HealthStatus; offline=$d.IsOffline
            readonly=$d.IsReadOnly; system=($d.IsBoot -or $d.IsSystem); volumes=$volumes
        }
    })
    ConvertTo-Json -InputObject $all -Depth 5 -Compress
    exit
}

$d = Get-Disk -Number $req.number
if (!$req.disk -or $d.UniqueId -cne $req.disk -or $d.Size -ne $req.disk_size) { throw 'Disk changed' }
if ($req.action -eq 'Online') {
    if (!$d.IsOffline -or $d.IsSystem -or $d.IsBoot) { throw 'Disk unavailable' }
    Set-Disk -InputObject $d -IsOffline $false
    exit
}
if ($d.IsOffline -or $d.IsReadOnly) { throw 'Disk unavailable' }
if ($req.action -eq 'Create') {
    if ($d.PartitionStyle -notin 'GPT','MBR' -or $req.amount -lt 1MB) { throw 'Invalid partition' }
    New-Partition -InputObject $d -Offset $req.offset -Size $req.amount -AssignDriveLetter | Out-Null
    exit
}
$p = Get-Partition -DiskNumber $d.Number -PartitionNumber $req.part
$v = Get-Volume -Partition $p
if ((Protected $d $p $v) -or $p.Offset -ne $req.offset -or $p.Size -ne $req.size -or
    !$req.volume -or $v.UniqueId -cne $req.volume -or [string]$v.FileSystemLabel -cne $req.name -or
    ([int]$p.DriveLetter -and [string]$p.DriveLetter -cne $req.letter)) { throw 'Volume changed' }
switch ($req.action) {
    'Letter' { Set-Partition -InputObject $p -NewDriveLetter $req.input }
    'Rename' { Set-Volume -InputObject $v -NewFileSystemLabel $req.input }
    'Resize' { Resize-Partition -InputObject $p -Size $req.amount -Confirm:$false }
    'Format' {
        if (!$req.name -or $req.input -cne $req.name) { throw 'Name changed' }
        Format-Volume -InputObject $v -FileSystem NTFS -NewFileSystemLabel $req.name -Confirm:$false | Out-Null
    }
    'Delete' {
        if (!$req.name -or $req.input -cne $req.name) { throw 'Name changed' }
        Remove-Partition -InputObject $p -Confirm:$false
    }
    'Eject' {
        if ($d.BusType -notin 'USB','SD','MMC' -or $d.IsBoot -or $d.IsSystem -or !$req.letter) { throw 'Not removable' }
        foreach ($other in Get-Partition -DiskNumber $d.Number) {
            if (Protected $d $other (Get-Volume -Partition $other)) { throw 'Protected disk' }
        }
        $item = (New-Object -ComObject Shell.Application).Namespace(17).ParseName($req.letter + ':')
        if ((Get-Volume -DriveLetter $req.letter).UniqueId -cne $req.volume) { throw 'Volume changed' }
        $item.InvokeVerb('Eject')
    }
    default { throw 'Unknown action' }
}