# Built against the same in-box Windows desktop framework as Setup.
param([Parameter(Mandatory)][string]$OutputDirectory, [switch]$Tests)
$ErrorActionPreference = 'Stop'
$fx = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319'
$compiler = Join-Path $fx 'csc.exe'
[void][IO.Directory]::CreateDirectory($OutputDirectory)
$ErrorActionPreference='Stop'
$common = @('/nologo','/target:winexe','/platform:x64','/optimize+','/codepage:65001',
    "/lib:$fx\WPF",'/reference:PresentationCore.dll','/reference:PresentationFramework.dll',
    '/reference:WindowsBase.dll','/reference:System.Xaml.dll','/reference:System.Drawing.dll',
    '/reference:System.Management.dll','/reference:System.Windows.Forms.dll','/reference:System.Web.Extensions.dll')
if (-not ('GlazeAppIcons' -as [type])) {
    Add-Type -Path "$PSScriptRoot\Icons.cs" -ReferencedAssemblies System.Drawing
}
$work=Join-Path ([IO.Path]::GetTempPath()) ("glaze-art-"+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($work)
$manifest=[IO.File]::ReadAllText("$PSScriptRoot\app.manifest")
$apps = @(
    @('desktop','Desktop','579DF8','353AB0','Desktop','Workspace'),
    @('tasks','Task Manager','5398EA','1663AA','Activity','Processes'),
    @('performance','Performance','20BFA5','056B60','Performance','Preferences','Processes','Indexing'),
    @('settings','Settings','8194B6','384260','Settings','Preferences'),
    @('capture','Capture','FB8072','AE2A54','Capture','Images'),
    @('media','Media','F17B50','8B2C70','Media'),
    @('photos','Photos','AF78EB','5C35C1','Photos','Images')
)
try {
    foreach ($app in $apps) {
        $key=$app[0]
        $name=$app[1]
        [GlazeAppIcons]::Write("$work\$key.ico",$key,$app[2],$app[3])
        [IO.File]::WriteAllText("$work\$key.manifest",$manifest.Replace('Glaze.Tools',"Glaze.$key"))
        [IO.File]::WriteAllText("$work\$key.cs",("[assembly: System.Reflection.AssemblyTitle(""Glaze $name"")]`r`n[assembly: System.Reflection.AssemblyProduct(""Glaze"")]"))
        $sources=@($app[4..($app.Length-1)]|ForEach-Object { "$PSScriptRoot\$_.cs" })
        $exe=Join-Path $OutputDirectory "glaze-$key.exe"
        & $compiler @common "/out:$exe" "/win32icon:$work\$key.ico" "/win32manifest:$work\$key.manifest" "$work\$key.cs" "$PSScriptRoot\Window.cs" @sources
        if ($LASTEXITCODE) { throw "Glaze $name did not compile." }
    }
    if ($Tests) {
        $sources=@(Get-ChildItem -LiteralPath $PSScriptRoot -Filter '*.cs' -File | Where-Object Name -ne 'Icons.cs' |ForEach-Object FullName)
        & $compiler @common "/out:$OutputDirectory\glaze-checks.exe" '/main:Glaze.Checks' '/define:TOOL_TESTS' "/win32manifest:$PSScriptRoot\app.manifest" @sources
        if ($LASTEXITCODE) { throw 'Desktop application tests did not compile.' }
    }
} finally {
    # This is a private, flat scratch directory. Never descend into child directories.
    Get-ChildItem -LiteralPath $work -File |ForEach-Object {Remove-Item -LiteralPath $_.FullName}
    [IO.Directory]::Delete($work)
}
