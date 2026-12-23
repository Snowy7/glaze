# Isolated fixture for unelevated journal catch-up. Never touches the production config or
# cache; refuses to run while a production helper owns the shared pipe name.
# Run unelevated (e.g. `runas /trustlevel:0x20000`) to prove no admin right is needed.
param(
  [string]$Exe = 'C:\glaze-targets\index-usn\target\release\glaze-index.exe',
  [string]$Out = (Join-Path $PSScriptRoot '../evidence/journal-fixture.json'),
  # Also keep one run alive across two journal ticks (~21 min) to prove cursor advance.
  [switch]$Advance
)
$ErrorActionPreference = 'Stop'
$base = [IO.Path]::GetFullPath('C:\glaze-targets\index-usn\journal-fixture-' + [Guid]::NewGuid().ToString('N'))
$root = Join-Path $base 'root'
$cache = Join-Path $base 'cache'
$appData = Join-Path $base 'appdata'
$fixture = $null
Add-Type @'
using System; using System.IO; using System.IO.Pipes; using System.Text;
public static class JournalFixturePipe {
  public static string Request(string json) {
    using (var pipe = new NamedPipeClientStream(".", "glaze-index", PipeDirection.InOut)) {
      pipe.Connect(100); pipe.ReadMode = PipeTransmissionMode.Message;
      byte[] input = Encoding.UTF8.GetBytes(json); pipe.Write(input,0,input.Length);
      using (var output = new MemoryStream()) {
        byte[] buffer = new byte[65536];
        do { int count = pipe.Read(buffer,0,buffer.Length); output.Write(buffer,0,count); } while (!pipe.IsMessageComplete);
        return Encoding.UTF8.GetString(output.ToArray());
      }
    }
  }
}
'@
function Request($Value) { [JournalFixturePipe]::Request(($Value | ConvertTo-Json -Compress)) | ConvertFrom-Json }
function Search([string]$Name) { Request @{method='search';query=$Name;limit=50} }
function Log { if (Test-Path (Join-Path $cache 'service.log')) { @(Get-Content (Join-Path $cache 'service.log')) } else { @() } }
function Freshness { Get-Content (Join-Path $cache 'freshness.json') -Raw | ConvertFrom-Json }
function Cursor { $v = (Freshness).volumes.PSObject.Properties | Select-Object -First 1; $v.Value.journal }
function Wait-Until([scriptblock]$Test, [string]$Message, [int]$Seconds = 45) {
  $until = [DateTime]::UtcNow.AddSeconds($Seconds)
  do {
    try { if (& $Test) { return } } catch { }
    if ($script:fixture -and $script:fixture.HasExited) { throw "Fixture exited: $(Get-Content (Join-Path $base 'stderr.log') -Raw)" }
    Start-Sleep -Milliseconds 25
  } while ([DateTime]::UtcNow -lt $until)
  $stderr = if (Test-Path (Join-Path $base 'stderr.log')) { Get-Content (Join-Path $base 'stderr.log') -Raw } else { '' }
  $saved = if (Test-Path (Join-Path $cache 'freshness.json')) { Get-Content (Join-Path $cache 'freshness.json') -Raw } else { 'no freshness' }
  throw "$Message`nlog:`n$((Log) -join "`n")`nstderr:`n$stderr`nfreshness:`n$saved"
}
function Start-Fixture([int]$After, [int]$Delay) {
  $config = @{index=@{include=@(($root.Replace('\','/')+'/**'));startup_rescan_after=$After;startup_rescan_delay=$Delay}}
  [IO.File]::WriteAllText((Join-Path $appData 'glaze/config.json'), ($config | ConvertTo-Json -Depth 6))
  $savedAppData = $env:APPDATA
  try {
    $env:APPDATA = $appData
    $script:fixture = Start-Process -FilePath $Exe -ArgumentList @('--root',('"'+$root+'"'),('"'+$cache+'"')) -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $base 'stderr.log')
    $null = $script:fixture.Handle
  } finally { $env:APPDATA = $savedAppData }
  Wait-Until { (Request @{method='status'}).entries -ge 0 } 'Fixture pipe did not become ready'
}
function Stop-Fixture {
  if ($script:fixture -and -not $script:fixture.HasExited) { Stop-Process -Id $script:fixture.Id; $script:fixture.WaitForExit() }
  $script:fixture = $null
}
# The comma keeps a one-hit result an array; PowerShell 5.1 would unroll it to one object.
function Hits([string]$Name) { ,@((Search $Name).hits | Where-Object { $_.name -eq $Name }) }
try {
  if (Get-Process glaze-index -ErrorAction SilentlyContinue) { throw 'A glaze-index process already owns the pipe; not touching it' }
  $elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
  foreach ($dir in 'top/deep','top/a/moving','top/b','top/wide') { $null = [IO.Directory]::CreateDirectory((Join-Path $root $dir)) }
  $null = [IO.Directory]::CreateDirectory($cache)
  $null = [IO.Directory]::CreateDirectory((Join-Path $appData 'glaze'))
  [IO.File]::WriteAllText((Join-Path $root 'top/deep/seed.txt'),'old')
  [IO.File]::WriteAllText((Join-Path $root 'top/deep/delete-offline.txt'),'gone')
  [IO.File]::WriteAllText((Join-Path $root 'top/a/moving/moved-marker.txt'),'m')
  # A wide folder: only the children that differ may be touched.
  for ($i = 0; $i -lt 4200; $i++) { [IO.File]::WriteAllText((Join-Path $root "top/wide/w$i.dat"),'w') }

  # 1. First run: no cursor yet, so the ordinary full catch-up runs and saves one.
  Start-Fixture 21600 1
  Wait-Until { (Test-Path (Join-Path $cache 'freshness.json')) -and (Cursor) -and (Hits 'seed.txt').Count -eq 1 } 'Initial scan did not save a journal cursor'
  $firstCursor = Cursor
  Stop-Fixture

  # 2. Offline drift, with the top directory's timestamp restored so markers cannot help.
  $topTime = [IO.Directory]::GetLastWriteTimeUtc((Join-Path $root 'top'))
  [IO.File]::WriteAllText((Join-Path $root 'top/deep/created-offline.txt'),'offline')
  [IO.File]::WriteAllText((Join-Path $root 'top/deep/seed.txt'),'resized-while-stopped')
  [IO.File]::Delete((Join-Path $root 'top/deep/delete-offline.txt'))
  [IO.File]::WriteAllText((Join-Path $root 'top/wide/new-in-wide.txt'),'wide')
  [IO.File]::Delete((Join-Path $root 'top/wide/w7.dat'))
  [IO.Directory]::Move((Join-Path $root 'top/a/moving'), (Join-Path $root 'top/b/moving'))
  $null = [IO.Directory]::CreateDirectory((Join-Path $root 'top/new-dir/nested'))
  [IO.File]::WriteAllText((Join-Path $root 'top/new-dir/nested/inside-new.txt'),'n')
  [IO.Directory]::SetLastWriteTimeUtc((Join-Path $root 'top'),$topTime)

  # 3. Restart as a *recent* volume with a long delay: the old policy would do nothing for
  #    hours. Journal replay must converge immediately and without a full scan.
  $scansBefore = @(Log | Where-Object { $_ -match ' scan ' }).Count
  $start = [Diagnostics.Stopwatch]::StartNew()
  Start-Fixture 21600 120
  $readyMs = $start.Elapsed.TotalMilliseconds
  Wait-Until { (Hits 'created-offline.txt').Count -eq 1 -and (Hits 'inside-new.txt').Count -eq 1 -and (Hits 'new-in-wide.txt').Count -eq 1 -and -not (Request @{method='status'}).scanning } 'Journal catch-up did not converge'
  $convergedMs = $start.Elapsed.TotalMilliseconds
  if ((Hits 'delete-offline.txt').Count -ne 0) { throw 'Offline deletion remained indexed' }
  if ((Hits 'w7.dat').Count -ne 0) { throw 'Deletion in the wide directory remained indexed' }
  if ((Hits 'w8.dat').Count -ne 1) { throw 'Wide directory lost an unchanged child' }
  $resized = (Hits 'seed.txt')[0].size
  if ($resized -ne 21) { throw "Offline resize incorrect: $resized" }
  $moved = @(Hits 'moved-marker.txt')
  if ($moved.Count -ne 1 -or $moved[0].path -notmatch '\\top\\b\\moving\\') { throw "Moved directory not current: $($moved.path)" }
  $log = Log
  if (-not ($log | Where-Object { $_ -match 'startup catch-up: 1 journal, 0 stale, 0 recent' })) { throw 'Startup did not choose the journal' }
  $replayLine = $log | Where-Object { $_ -match 'journal replay queued' } | Select-Object -Last 1
  if (-not $replayLine) { throw 'No journal replay logged' }
  if (@($log | Where-Object { $_ -match ' scan ' }).Count -ne $scansBefore) { throw 'Journal catch-up ran a full scan' }
  $secondCursor = Cursor
  if ($secondCursor.next -le $firstCursor.next) { throw 'Cursor did not advance after replay' }
  Stop-Fixture

  # 3b. More changed directories than one replay accepts: the journal still covers the
  #     cursor, so this fails only at catch-up time and must wait for the delayed full scan.
  for ($i = 0; $i -lt 8300; $i++) {
    $null = [IO.Directory]::CreateDirectory((Join-Path $root "top/burst/d$i"))
    [IO.File]::WriteAllText((Join-Path $root "top/burst/d$i/f.txt"),'b')
  }
  [IO.File]::WriteAllText((Join-Path $root 'top/burst/d8299/burst-last.txt'),'b')
  $scansBefore = @(Log | Where-Object { $_ -match ' scan ' }).Count
  $burstStart = [Diagnostics.Stopwatch]::StartNew()
  Start-Fixture 21600 3
  Wait-Until { (Hits 'burst-last.txt').Count -eq 1 -and -not (Request @{method='status'}).scanning } 'Burst fallback did not converge' 90
  $burstMs = $burstStart.Elapsed.TotalMilliseconds
  $log = Log
  if (-not ($log | Where-Object { $_ -match 'journal unusable .*exceed.*delayed full fallback' })) { throw 'Oversized replay did not take the delayed fallback' }
  if (@($log | Where-Object { $_ -match ' scan ' }).Count -le $scansBefore) { throw 'Burst fallback did not run a full scan' }
  if ($burstMs -lt 3000) { throw "Burst fallback skipped the startup delay ($burstMs ms)" }
  Stop-Fixture

  # 4. An unusable cursor (different journal ID) is unverified drift: even a recent volume
  #    must fall back to the full catch-up.
  $fresh = Freshness
  ($fresh.volumes.PSObject.Properties | Select-Object -First 1).Value.journal.journal = 1
  [IO.File]::WriteAllText((Join-Path $cache 'freshness.json'), ($fresh | ConvertTo-Json -Depth 8 -Compress))
  [IO.File]::WriteAllText((Join-Path $root 'top/deep/after-reset.txt'),'r')
  $scansBefore = @(Log | Where-Object { $_ -match ' scan ' }).Count
  $unusableBefore = @(Log | Where-Object { $_ -match 'journal unusable' }).Count
  Start-Fixture 21600 1
  Wait-Until { (Hits 'after-reset.txt').Count -eq 1 -and -not (Request @{method='status'}).scanning } 'Fallback after journal mismatch did not converge'
  $log = Log
  if (-not ($log | Where-Object { $_ -match 'startup catch-up: 0 journal, 1 stale' })) { throw 'Mismatched journal was not treated as stale' }
  if (@($log | Where-Object { $_ -match ' scan ' }).Count -le $scansBefore) { throw 'Fallback did not run a full scan' }
  if (-not (Cursor) -or (Cursor).journal -eq 1) { throw 'Full scan did not save a fresh cursor' }
  if (@(Log | Where-Object { $_ -match 'journal unusable' }).Count -ne $unusableBefore) { throw 'A known-lost cursor was still replayed' }

  # 5. A manual rescan bypasses the journal.
  $scansBefore = @(Log | Where-Object { $_ -match ' scan ' }).Count
  $replaysBefore = @(Log | Where-Object { $_ -match 'journal replay queued' }).Count
  $null = Request @{method='rescan'}
  Wait-Until { @(Log | Where-Object { $_ -match ' scan ' }).Count -gt $scansBefore -and -not (Request @{method='status'}).scanning } 'Manual rescan did not run a full scan'
  if (@(Log | Where-Object { $_ -match 'journal replay queued' }).Count -ne $replaysBefore) { throw 'Manual rescan used the journal' }
  Stop-Fixture

  $advanced = $null
  if ($Advance) {
    # 6. While running, the saved cursor moves forward (one tick marks, the next commits),
    #    so a later restart replays minutes of journal instead of the whole session.
    Start-Fixture 21600 120
    Wait-Until { -not (Request @{method='status'}).scanning } 'Advance run did not settle'
    $before = Cursor
    [IO.File]::WriteAllText((Join-Path $root 'top/deep/live-before-tick.txt'),'l')
    Wait-Until { (Hits 'live-before-tick.txt').Count -eq 1 } 'Live change missing'
    Wait-Until { (Cursor).next -gt $before.next } 'Cursor did not advance within two ticks' 1320
    $after = Cursor
    Stop-Fixture
    [IO.File]::WriteAllText((Join-Path $root 'top/deep/after-advance.txt'),'a')
    $replays = @(Log | Where-Object { $_ -match 'journal replay queued' }).Count
    Start-Fixture 21600 120
    Wait-Until { (Hits 'after-advance.txt').Count -eq 1 -and -not (Request @{method='status'}).scanning } 'Replay after advance did not converge'
    if (@(Log | Where-Object { $_ -match 'journal replay queued' }).Count -le $replays) { throw 'Restart after advance did not replay' }
    Stop-Fixture
    $advanced = [ordered]@{ before = $before.next; after = $after.next; journal_bytes_skipped = $after.next - $before.next }
  }

  [ordered]@{
    elevated = $elevated
    cursor_advance = $advanced
    cached_ready_ms = [Math]::Round($readyMs, 2)
    journal_catchup_converged_ms = [Math]::Round($convergedMs, 2)
    replay = [string]$replayLine
    offline_create_delete_resize_move_newdir = $true
    wide_directory_children = 4200
    oversized_replay_delayed_full_ms = [Math]::Round($burstMs, 2)
    journal_mismatch_full_fallback = $true
    manual_rescan_full = $true
    log = @(Get-Content (Join-Path $cache 'service.log') | ForEach-Object { [string]$_ })
    exe_sha256 = (Get-FileHash $Exe).Hash
  } | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 $Out
  'PASS'
} finally {
  Stop-Fixture
  if (-not $base.StartsWith('C:\glaze-targets\index-usn\journal-fixture-', [StringComparison]::OrdinalIgnoreCase)) { throw 'Invalid fixture cleanup path' }
  if (Test-Path -LiteralPath $base) { Remove-Item -LiteralPath $base -Recurse -Force }
}
