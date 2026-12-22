# Run in a fresh PowerShell process with a built engine and a matching shader-replace folder.
param(
    [Parameter(Mandatory)][string]$Engine,
    [Parameter(Mandatory)][string]$Pack
)
$ErrorActionPreference = 'Stop'
$source = (Resolve-Path -LiteralPath $Pack).Path
if ((Split-Path -Leaf $source) -ne 'shader-replace') { throw 'Expected a shader-replace directory.' }
$launcher = (Resolve-Path "$PSScriptRoot\..\release\jaxe.ps1").Path
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($launcher, [ref]$null, [ref]$errors)
if ($errors) { throw $errors[0] }
foreach ($node in $ast.FindAll({param($n)
    $n -is [Management.Automation.Language.FunctionDefinitionAst] -and
    $n.Name -in 'Invoke-ShaderUpdate','Assert-LauncherIdle'
}, $true)) { . ([scriptblock]::Create($node.Extent.Text)) }

function Get-Process { }
function Show-Msg($text,$buttons,$icon) { return 'Yes' }
function Get-LauncherReleasePage {
    [pscustomobject]@{ Rows = @([pscustomobject]@{ assets = @($asset); draft = $false; prerelease = $false }) }
}
function Invoke-WebRequest($Url,[switch]$UseBasicParsing,$OutFile,$TimeoutSec,$ErrorAction) {
    if ($Url -ne $asset.browser_download_url) { throw 'Unexpected release URL' }
    Copy-Item -LiteralPath $zipfile -Destination $OutFile
}
function Assert-Selection([string]$expected) {
    $active = [IO.File]::ReadAllLines("$Root\bin\shader-packs\active-v1")
    if ($active.Length -ne 2 -or $active[0] -cnotmatch $expected) { throw "Unexpected active pack $active" }
    if ($active[0] -ne 'bundled' -and !(Test-Path -LiteralPath "$Root\bin\shader-packs\$($active[0])")) {
        throw 'Missing active pack'
    }
}

$parent = [IO.Path]::GetFullPath($env:TEMP).TrimEnd('\')
$Root = Join-Path $parent ('jaxe-pack-' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory("$Root\bin")
try {
    Copy-Item -LiteralPath $Engine -Destination "$Root\bin\jaxe.exe"
    Copy-Item -LiteralPath $source -Destination "$Root\bin\shader-replace" -Recurse
    $env:JAXE_LAUNCHER_DIR = $Root
    $env:JAXE_DATA_DIR = "$Root\data"
    $env:JAXE_CACHE_DIR = "$Root\cache"
    Invoke-ShaderUpdate -Folder $source
    Assert-Selection '^[0-9a-f]{64}$'
    Invoke-ShaderUpdate -Rollback
    Assert-Selection '^bundled$'

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zipfile = Join-Path $Root 'test.zip'
    [IO.Compression.ZipFile]::CreateFromDirectory($source,$zipfile,[IO.Compression.CompressionLevel]::Fastest,$true)
    $asset = [pscustomobject]@{
        name = 'jaxe-shaders-v1.2.zip'
        browser_download_url = 'https://github.com/JaxeMaster/Jaxe/releases/download/test/jaxe-shaders-v1.2.zip'
        digest = 'sha256:' + (Get-FileHash $zipfile).Hash
        size = (Get-Item $zipfile).Length
    }
    Invoke-ShaderUpdate
    Assert-Selection '^[0-9a-f]{64}$'
    Invoke-ShaderUpdate -Rollback
    Assert-Selection '^bundled$'
    $asset.digest = 'sha256:' + ('1' * 64)
    try { Invoke-ShaderUpdate; throw 'Invalid digest accepted' }
    catch { if ($_.Exception.Message -notlike '*incomplete or damaged*') { throw } }
    Assert-Selection '^bundled$'

    # The native ZIP writer chooses different separators on 5.1 and 7.
    # Exercise both formats on either host using the same real pack.
    foreach ($separator in '/', '\') {
        $zipfile = Join-Path $Root ("pack-" + [guid]::NewGuid() + ".zip")
        $zip = [IO.Compression.ZipFile]::Open($zipfile, 'Create')
        try {
            foreach ($file in Get-ChildItem -LiteralPath $source -File -Recurse) {
                $name = 'shader-replace' + $file.FullName.Substring($source.Length)
                $name = $name.Replace('\', $separator).Replace('/', $separator)
                [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $file.FullName, $name)
            }
        } finally { $zip.Dispose() }
        $asset.digest = 'sha256:' + (Get-FileHash $zipfile).Hash
        $asset.size = (Get-Item $zipfile).Length
        Invoke-ShaderUpdate
        Assert-Selection '^[0-9a-f]{64}$'
        Invoke-ShaderUpdate -Rollback
        Assert-Selection '^bundled$'
    }
    foreach ($bad in 'other\bad.dxil','shader-replace\bad.txt','shader-replace/duplicate.dxil') {
        $zipfile = Join-Path $Root ("invalid-" + [guid]::NewGuid() + ".zip")
        $zip = [IO.Compression.ZipFile]::Open($zipfile, 'Create')
        try {
            [void]$zip.CreateEntry('shader-replace\duplicate.dxil')
            [void]$zip.CreateEntry($bad)
        } finally { $zip.Dispose() }
        $asset.digest = 'sha256:' + (Get-FileHash $zipfile).Hash
        $asset.size = (Get-Item $zipfile).Length
        try { Invoke-ShaderUpdate; throw 'Invalid package accepted' }
        catch { if ($_.Exception.Message -notmatch 'Invalid shader package layout|Duplicate shader package entry') { throw } }
        Assert-Selection '^bundled$'
    }
    'PASS engine pack selection, local folder, simulated release ZIP, rollback and bad digest'
} finally {
    $resolved = (Resolve-Path -LiteralPath $Root).Path
    if ($resolved -eq $Root -and [IO.Path]::GetDirectoryName($resolved) -eq $parent) {
        Remove-Item -LiteralPath $resolved -Force -Recurse
    }
}
