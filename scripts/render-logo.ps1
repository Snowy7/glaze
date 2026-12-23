# Renders assets/logo/*.svg to PNGs and multi-size .ico files, with headless Edge.
# Each mark has a large source and a hand-tuned small one used at <= 32 px:
#   Glaze (app)  mark.svg  + mark-small.svg  -> png/mark-<px>.png  + glaze.ico
#   Files        files.svg + files-small.svg -> png/files-<px>.png + glaze-files.ico
# The other apps are named and rendered like Files.
#   powershell -NoProfile -File scripts/render-logo.ps1 [-Only mark|files|photos|...]
param([ValidateSet("mark", "files", "photos", "capture", "media", "tasks", "desktop", "settings", "notes", "calculator", "clock", "tools")][string[]]$Only)
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$logo = Join-Path $root "assets\logo"
$out = Join-Path $logo "png"
New-Item -ItemType Directory -Force $out | Out-Null

$marks = @("mark", "files", "photos", "capture", "media", "tasks", "desktop", "settings", "notes", "calculator", "clock", "tools") | ForEach-Object {
  @{ Name = $_; Large = "$_.svg"; Small = "$_-small.svg"; Ico = if ($_ -eq "mark") { "glaze.ico" } else { "glaze-$_.ico" } }
} | Where-Object { -not $Only -or $Only -contains $_.Name }

$edge = @(
  "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe",
  "$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $edge) { throw "Microsoft Edge not found" }
# A profile of our own, so concurrent runs (or a user's Edge) never share one.
$profile = Join-Path $env:TEMP "glaze-logo-edge-$PID"
Add-Type -AssemblyName System.Drawing

function StopEdge {
  # Headless Edge can leave helper processes behind; end the ones on our profile.
  Get-CimInstance Win32_Process -Filter "Name = 'msedge.exe'" |
    Where-Object { $_.CommandLine -like "*$profile*" } |
    ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
}

# Draws every mark at every size on one page: one start of Edge, which now and then never
# answers, instead of one for each picture.
function RenderSheet([object[]]$marks, [int[]]$sizes, [string]$png) {
  $rows = foreach ($mark in $marks) {
    $x = 0
    foreach ($s in $sizes) {
      $svg = if ($s -le 32) { $mark.Small } else { $mark.Large }
      $uri = ([Uri](Join-Path $logo $svg)).AbsoluteUri
      "<img src=""$uri"" style=""left:${x}px;top:$([array]::IndexOf($marks, $mark) * 512)px;width:${s}px;height:${s}px"">"
      $x += $s
    }
  }
  $html = Join-Path $env:TEMP "glaze-logo-$PID.html"
  Set-Content -Path $html -Encoding UTF8 -Value @"
<!doctype html><html><head><style>html,body{margin:0;background:transparent;overflow:hidden}
img{position:absolute;display:block}</style></head><body>$($rows -join "`n")</body></html>
"@
  $width = ($sizes | Measure-Object -Sum).Sum
  $args = @("--headless=new", "--disable-gpu", "--hide-scrollbars", "--user-data-dir=`"$profile`"",
    "--default-background-color=00000000", "--force-device-scale-factor=1",
    "--window-size=$width,$($marks.Count * 512)", "--screenshot=`"$png`"", ([Uri]$html).AbsoluteUri)
  try {
    foreach ($try in 1..3) {
      # Edge reports progress on stderr, which Windows PowerShell would turn into errors.
      $run = Start-Process -FilePath $edge -ArgumentList $args -PassThru -WindowStyle Hidden `
        -RedirectStandardError (Join-Path $env:TEMP "glaze-logo-edge-$PID.log")
      [void]$run.WaitForExit(20000)
      StopEdge
      if (Test-Path $png) { return }
    }
    throw "render failed: Edge made no picture in three tries"
  } finally { Remove-Item $html -ErrorAction SilentlyContinue }
}

# .ico with PNG-compressed entries (supported since Vista).
function WriteIco([string]$name, [int[]]$sizes, [string]$ico) {
  # The leading comma keeps each byte[] whole; without it PowerShell unrolls
  # every array into one flat list of bytes (and every entry looks 1 byte long).
  $blobs = @($sizes | ForEach-Object { , [IO.File]::ReadAllBytes((Join-Path $out "$name-$_.png")) })
  $stream = New-Object IO.MemoryStream
  $w = New-Object IO.BinaryWriter $stream
  $w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)
  $offset = 6 + 16 * $sizes.Count
  for ($i = 0; $i -lt $sizes.Count; $i++) {
    $s = $sizes[$i]; $dim = if ($s -ge 256) { 0 } else { $s }
    $w.Write([byte]$dim); $w.Write([byte]$dim); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$blobs[$i].Length); $w.Write([uint32]$offset)
    $offset += $blobs[$i].Length
  }
  foreach ($b in $blobs) { $w.Write([byte[]]$b) }
  $w.Flush()
  [IO.File]::WriteAllBytes((Join-Path $logo $ico), $stream.ToArray())
}

$sizes = 16, 20, 24, 32, 48, 64, 128, 256, 512
$marks = @($marks)
$sheetPath = Join-Path $env:TEMP "glaze-logo-$PID.png"
try {
  RenderSheet $marks $sizes $sheetPath
  $sheet = New-Object Drawing.Bitmap $sheetPath
  try {
    for ($row = 0; $row -lt $marks.Count; $row++) {
      $x = 0
      foreach ($s in $sizes) {
        $cut = $sheet.Clone((New-Object Drawing.Rectangle $x, ($row * 512), $s, $s), [Drawing.Imaging.PixelFormat]::Format32bppArgb)
        $cut.Save((Join-Path $out "$($marks[$row].Name)-$s.png"), [Drawing.Imaging.ImageFormat]::Png)
        $cut.Dispose()
        $x += $s
      }
      WriteIco $marks[$row].Name @(16, 20, 24, 32, 48, 64, 128, 256) $marks[$row].Ico
      "rendered $($marks[$row].Name): $($sizes -join ', ') px + $($marks[$row].Ico)"
    }
  } finally { $sheet.Dispose() }
} finally {
  StopEdge
  Remove-Item $sheetPath -ErrorAction SilentlyContinue
  if ((Split-Path ([IO.Path]::GetFullPath($profile)) -Parent) -ne [IO.Path]::GetFullPath($env:TEMP).TrimEnd('\') -or
      (Split-Path $profile -Leaf) -ne "glaze-logo-edge-$PID") { throw 'Invalid logo profile path' }
  Remove-Item -LiteralPath $profile -Recurse -Force -ErrorAction SilentlyContinue
  Remove-Item (Join-Path $env:TEMP "glaze-logo-edge-$PID.log") -ErrorAction SilentlyContinue
}
