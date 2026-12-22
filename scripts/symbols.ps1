# Names the functions behind "glaze_apps+0x12ab34" in glaze.log and in the opt-in reports.
#   scripts/symbols.ps1 -Symbols D:\releases\0.5.0\symbols 'glaze_apps+0x12ab34' 'glaze_shell+0x99f0'
#   scripts/symbols.ps1 -Symbols D:\releases\0.5.0\symbols (Get-Content $env:LOCALAPPDATA\glaze\glaze.log -Tail 200)
# `build-release.ps1` keeps the folder: the programs of that release with their .pdb files. A
# build's own folder works too (C:\glaze-targets\main\live).
param(
    [Parameter(Mandatory)][string]$Symbols,
    [Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Lines
)
$ErrorActionPreference = 'Stop'
$tool = Get-Command llvm-symbolizer.exe -ErrorAction SilentlyContinue
$symbolizer = if ($tool) { $tool.Source } else { Join-Path $env:ProgramFiles 'LLVM\bin\llvm-symbolizer.exe' }
if (-not (Test-Path -LiteralPath $symbolizer)) { throw 'Install LLVM: llvm-symbolizer.exe is missing.' }
# Modules are logged in lower case without their ending, with _ for -.
$modules = @{}
foreach ($file in Get-ChildItem -LiteralPath $Symbols -File | Where-Object { $_.Extension -in '.exe', '.dll' }) {
    $modules[$file.BaseName.ToLowerInvariant().Replace('-', '_')] = $file.FullName
}
foreach ($line in $Lines) {
    $line
    foreach ($place in [regex]::Matches($line, '(?<module>\w+)\+(?<at>0x[0-9a-f]+)')) {
        $binary = $modules[$place.Groups['module'].Value]
        if (-not $binary) { continue }
        # A return address is the instruction after the call.
        $at = '0x{0:x}' -f ([Convert]::ToInt64($place.Groups['at'].Value, 16) - 1)
        & $symbolizer "--obj=$binary" --relative-address --demangle --basenames --pretty-print $at |
            Where-Object { $_ } | ForEach-Object { "      $_" }
    }
}
