# Builds through the one-build lock, then updates the per-user installation if present.
#   powershell -NoProfile -File scripts/live.ps1                         # everything
#   powershell -NoProfile -File scripts/live.ps1 -Only glaze-wallpaper   # one program
#   powershell -NoProfile -File scripts/live.ps1 -Only glaze-shell,glaze-studio
#   powershell -NoProfile -File scripts/live.ps1 -Release             # full release build and update
# -Only takes the names deploy-local.ps1 knows. The first deploy on a machine must be a full one.
# $Target is kept between runs: a wiped target directory is a cold build of every dependency.
# Shipped builds and performance measurements use the `release` profile instead.
param(
  [string[]]$Only,
  [string]$Target = $(if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "C:\glaze-targets\main" }),
  [switch]$NoDeploy,
  [switch]$Release
)
$ErrorActionPreference = "Stop"
# `powershell -File` passes "a,b" as one string.
$Only = @($Only | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
# The apps and the shell share one library, so they are one package.
$shared = & { . "$PSScriptRoot\release\release-common.ps1"; $GlazeLibraryPrograms }
# Programs whose package is named differently.
$packages = @{ "glaze-ctl" = "glaze-core"; "glaze-compat" = "glaze-core"; "glaze-guard" = "glaze-core"; "glaze-styler" = "glaze-app-styler"; "weather" = "glaze-plugin-weather"; "rss" = "glaze-plugin-rss" }
foreach ($program in $shared) { $packages[$program] = "glaze-apps" }
# Always an array: splatting a lone string would pass it one character at a time.
# glaze-assistant is a workspace of its own (see the root Cargo.toml).
$assistant = -not $Only -or $Only -contains 'glaze-assistant'
$members = @($Only | Where-Object { $_ -ne 'glaze-assistant' })
$selection = @(if ($Only) {
  $members | ForEach-Object { if ($packages[$_]) { $packages[$_] } else { $_ } } | Select-Object -Unique | ForEach-Object { "-p"; $_ }
} else { "--workspace" })

$Target = [IO.Path]::GetFullPath($Target)
$env:CARGO_TARGET_DIR = $Target
$buildProfile = if ($Release) { 'release' } else { 'live' }
$started = Get-Date
Push-Location (Split-Path $PSScriptRoot -Parent)
try {
  if ($selection.Count) {
    & "$PSScriptRoot\cargo1.ps1" build --profile $buildProfile @selection
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
  }
  if ($assistant) {
    # It has no `live` profile, and is small enough not to need one.
    & "$PSScriptRoot\cargo1.ps1" build --release --manifest-path crates\assistant\Cargo.toml
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed for glaze-assistant ($LASTEXITCODE)" }
    if (-not $Release) {
      Copy-Item -LiteralPath "$Target\release\glaze-assistant.exe", "$Target\release\glaze-assistant.d" -Destination "$Target\live" -Force
    }
  }
  if (-not $Only -and -not $NoDeploy) {
    & "$PSScriptRoot\build-plugins.ps1" -Target (Join-Path (Split-Path $Target -Parent) 'wasm-guests')
  }
} finally { Pop-Location }
Write-Host ("Built in {0:N0} s" -f ((Get-Date) - $started).TotalSeconds)
if ($NoDeploy) { return }
& "$PSScriptRoot\deploy-local.ps1" -From (Join-Path $Target $buildProfile) -Only $Only
