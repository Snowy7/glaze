# The big files of the wallpapers stay out of the download: glaze-core fetches them when a
# wallpaper is used (crates/theme/src/media.rs, which also says from which release).

# Every file a themes folder lists, by its path in the installation, with its SHA256.
function Get-WallpaperFiles([string]$Directory) {
    $listed = @{}
    $catalog = Join-Path $Directory 'themes\catalog.json'
    if (Test-Path -LiteralPath $catalog -PathType Leaf) {
        $json = Get-Content -LiteralPath $catalog -Raw -Encoding UTF8 | ConvertFrom-Json
        foreach ($file in @($json.themes | ForEach-Object { $_.assets }) + @($json.legacy_assets)) {
            if ($file) { $listed['themes\' + $file.path.Replace('/', '\')] = [string]$file.sha256 }
        }
    }
    $listed
}

# Takes the big files out of a payload, once it is sure that Glaze can fetch each one.
function Remove-FetchedWallpaperFiles([string]$Repo, [string]$Payload) {
    $source = Get-Content -LiteralPath (Join-Path $Repo 'crates\theme\src\media.rs') -Raw
    if ($source -notmatch 'IN_SETUP: u64 = (\d+) \* 1024;') { throw 'media.rs does not say which files stay in Setup.' }
    $largest = [int]$Matches[1] * 1024
    if ($source -notmatch 'RELEASE: &str = "([^"]+)";') { throw 'media.rs does not say which release has the files.' }
    $release = $Matches[1]
    $published = @{}
    foreach ($line in & git -C $Repo ls-tree -r $release -- themes) {
        if ($line -match '^\d+ blob ([0-9a-f]+)\t(.+)$') { $published[$Matches[2]] = $Matches[1] }
    }
    if (-not $published.Count) { throw "The tag $release is missing: fetch it first." }
    $listed = Get-WallpaperFiles $Payload
    $bytes = 0
    foreach ($file in Get-ChildItem -LiteralPath (Join-Path $Payload 'themes') -Recurse -File | Where-Object Length -gt $largest) {
        $relative = $file.FullName.Substring($Payload.Length + 1)
        if ($listed[$relative] -ine (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash) {
            throw "themes\catalog.json does not describe $relative."
        }
        $blob = & git -C $Repo hash-object --no-filters -- $file.FullName
        if ($published[$relative.Replace('\', '/')] -ne $blob) { throw "$release does not have this ${relative}: Glaze could not fetch it." }
        $bytes += $file.Length
        Remove-Item -LiteralPath $file.FullName
    }
    # A folder that held only such a file comes back with it.
    Get-ChildItem -LiteralPath (Join-Path $Payload 'themes') -Recurse -Directory | Sort-Object { $_.FullName.Length } -Descending |
        Where-Object { -not (Get-ChildItem -LiteralPath $_.FullName -Force) } | ForEach-Object { Remove-Item -LiteralPath $_.FullName }
    Write-Host ('{0:n1} MB of wallpapers left out; Glaze fetches them from {1}' -f ($bytes / 1MB), $release)
}
