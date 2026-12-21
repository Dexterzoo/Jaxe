# Windows PowerShell -STA, after cargo build --locked --release -p jaxe.
param([string]$Engine = "$PSScriptRoot\..\target\release\jaxe.exe")
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
$ExeMain = (Resolve-Path -LiteralPath $Engine).Path
$ast = [Management.Automation.Language.Parser]::ParseFile(
    "$PSScriptRoot\..\release\jaxe.ps1", [ref]$null, [ref]$null)
foreach ($fn in $ast.FindAll({param($n)
    $n -is [Management.Automation.Language.FunctionDefinitionAst] -and
    $n.Name -in 'Repair-Pipelines','Invoke-Background'
}, $true)) { Invoke-Expression $fn.Extent.Text }

function TL($name,$default) { $default }
function Show-Msg($message) { $script:last = $message }
function Get-Process { if ($script:running) { 'game' } }
$Root = Join-Path $env:TEMP ('jaxe [repair] ' + [guid]::NewGuid())
$Cache = Join-Path $Root 'cache'
$shard = Join-Path $Cache 'pipelines\blobs\ab'
$bad = Join-Path $shard ('1' * 30)
$locked = Join-Path $shard ('2' * 30)
$recipe = Join-Path $Cache 'pipelines\created-pipelines.bin'
$old = $env:JAXE_CACHE_DIR
try {
    [void][IO.Directory]::CreateDirectory($shard)
    [IO.File]::WriteAllText($recipe,'keep')
    [IO.File]::WriteAllText($bad,'truncated')
    [IO.File]::WriteAllText($locked,'locked')
    $env:JAXE_CACHE_DIR = $Cache
    $preview = & $ExeMain repair-pipelines
    if ($LASTEXITCODE -or $preview -notmatch 'checked 2  damaged 2  isolated 0') { throw "Preview failed $preview" }
    $env:JAXE_CACHE_DIR = Join-Path $Root 'unrelated'
    $script:running = $true
    Repair-Pipelines
    if ($script:last -notlike 'Close*' -or ![IO.File]::Exists($bad)) { throw 'Live repair was allowed' }
    $script:running = $false
    $handle = [IO.File]::Open($locked,'Open','ReadWrite','None')
    try {
        Repair-Pipelines
        # Locked entries cannot be checked and count only as skipped.
        if ($script:last -notlike 'Checked 1*aside 1*Skipped 1*') { throw "Wrong repair summary $script:last" }
        if ([IO.File]::Exists($bad) -or [IO.File]::ReadAllText("$bad.damaged") -ne 'truncated' -or
            ![IO.File]::Exists($locked)) { throw 'Quarantine affected the wrong entry' }
    } finally { $handle.Dispose() }
    Repair-Pipelines
    if ($script:last -notlike 'Checked 1*aside 1*Skipped 0*' -or [IO.File]::ReadAllText($recipe) -ne 'keep') {
        throw "Retry failed $script:last"
    }
    Repair-Pipelines
    if ($script:last -notlike 'Checked 0*aside 0*Skipped 0*' -or [IO.Directory]::Exists($env:JAXE_CACHE_DIR)) {
        throw 'Repeated repair touched backups or the wrong cache'
    }
    'PASS preview, live process refusal, locked file, quarantine, retry and repeat'
} finally {
    $env:JAXE_CACHE_DIR = $old
    if ([IO.Directory]::Exists($Root)) { Remove-Item -LiteralPath $Root -Recurse -Force }
}
