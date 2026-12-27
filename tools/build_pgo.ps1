# Run Instrument once, exercise that binary, then run Optimize with the same Name.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Instrument','Optimize','Baseline')][string]$Phase,
    [ValidatePattern('^[a-zA-Z0-9][a-zA-Z0-9_-]{0,48}$')][string]$Name = 'gameplay',
    [string]$Profdata
)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
$before = $env:CARGO_ENCODED_RUSTFLAGS
try {
    $triple = 'x86_64-pc-windows-msvc'
    $build = [IO.Path]::GetFullPath((Join-Path $PWD "target\pgo\$Name"))
    $raw = Join-Path $build 'profiles'
    $stamp = Join-Path $build 'training.json'
    $merged = Join-Path $build 'merged.profdata'
    $compiler = (rustc -vV) -join "\n"
    if ($LASTEXITCODE -or $compiler -notmatch "host: $triple") { throw 'Expected a native Windows x64 Rust toolchain.' }
    $flags = if ($before) { $before } else { ($env:RUSTFLAGS -split '\s+' | Where-Object { $_ }) -join [char]31 }
    $revision = git rev-parse --verify HEAD
    if ($LASTEXITCODE -ne 0 -or (git status --porcelain --untracked-files=normal)) {
        throw 'PGO requires a clean revision so both phases use the same source.'
    }
    $meta = @{ revision = $revision; compiler = $compiler; flags = $flags; lock = (Get-FileHash Cargo.lock).Hash }
    if ($Phase -eq 'Baseline') {
        $option = ''
        $old = Get-Content -Raw -LiteralPath $stamp | ConvertFrom-Json
        foreach ($k in $meta.Keys) {
            if ($old.$k -cne $meta[$k]) { throw "Baseline mismatch in $k" }
        }
    } elseif ($Phase -eq 'Instrument') {
        if (Test-Path $stamp) { throw 'Use a fresh Name to keep training sessions separate.' }
        if (Get-ChildItem -LiteralPath $raw -Filter '*.profraw' -ErrorAction SilentlyContinue) { throw 'Stale training data.' }
        [void][IO.Directory]::CreateDirectory($raw)
        $option = "-Cprofile-generate=$raw"
    } else {
        $old = Get-Content -Raw -LiteralPath $stamp | ConvertFrom-Json
        foreach ($k in $meta.Keys) {
            if ($old.$k -cne $meta[$k]) { throw "Training mismatch in $k" }
        }
        if ((Get-FileHash -LiteralPath $old.engine).Hash -ne $old.hash) { throw 'Training engine changed.' }
        $profiles = @(Get-ChildItem -LiteralPath $raw -File -Filter '*.profraw')
        if (!$profiles.Count -or ($profiles | Where-Object { !$_.Length })) { throw 'Missing or empty gameplay profiles.' }
        if (!$Profdata) { $Profdata = Join-Path (rustc --print sysroot) "lib\rustlib\$triple\bin\llvm-profdata.exe" }
        if (!(Test-Path -LiteralPath $Profdata)) { throw 'Supply -Profdata or use the matching Rust llvm-tools-preview component.' }
        $version = (& $Profdata --version) -join ' '
        $llvm = [regex]::Match($compiler, 'LLVM version: (\d+\.\d+)').Groups[1].Value
        if (!$llvm -or !$version.Contains("LLVM version $llvm.")) { throw "LLVM version mismatch, expected $llvm and got $version" }
        & $Profdata merge --failure-mode=any -o $merged $raw
        if ($LASTEXITCODE -or !(Get-Item -LiteralPath $merged).Length) { throw 'Invalid or incompatible training data.' }
        & $Profdata show $merged
        if ($LASTEXITCODE) { throw 'Merged profile is unreadable.' }
        $option = "-Cprofile-use=$merged"
    }
    $env:CARGO_ENCODED_RUSTFLAGS = (@($flags, $option) | Where-Object { $_ }) -join [char]31
    $target = Join-Path $build $Phase
    & cargo build --locked --release --target $triple --target-dir $target -p jaxe --features bench
    if ($LASTEXITCODE) { throw "PGO $Phase failed." }
    $engine = Join-Path $target "$triple\release\jaxe.exe"
    $meta.engine = $engine
    $meta.hash = (Get-FileHash -LiteralPath $engine).Hash
    $meta | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $build "$Phase.json") -Encoding utf8
    if ($Phase -eq 'Instrument') {
        $meta | ConvertTo-Json | Set-Content -LiteralPath $stamp -Encoding utf8
        Write-Output "Use this executable in an isolated copy with 24 workers and exit normally. Raw profiles go to $raw"
    }
    Write-Output $engine
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $before
    Pop-Location
}
