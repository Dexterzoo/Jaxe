# Compare Jaxe benchmark summaries side by side.
# Usage:
# powershell -File tools\compare_perf.ps1 -A a1.txt,a2.txt,a3.txt -B b1.txt,b2.txt,b3.txt -Out ab.md

param(
    [Parameter(Mandatory=$true)][string[]]$A,
    [Parameter(Mandatory=$true)][string[]]$B,
    [string]$Out = 'ab.md'
)

$ErrorActionPreference = 'Stop'

function Read-Summary([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) { throw "Missing benchmark summary: $path" }
    $text = Get-Content -LiteralPath $path -Raw
    $get = {
        param([string]$name)
        if ($text -match "(?m)^${name}:\s*([0-9.]+)") {
            [double]$Matches[1]
        } else { $null }
    }
    [pscustomobject]@{
        Path = $path
        FPS = & $get 'FPS average'
        Low1 = & $get '1% low'
        Low01 = & $get '0.1% low'
        FrameMs = & $get 'frame time ms: average'
        GPU = & $get 'card busy'
        VRAM = & $get 'VRAM'
    }
}

function Median([double[]]$values) {
    $s = @($values | Where-Object { $_ -ne $null } | Sort-Object)
    if (!$s.Count) { return $null }
    if ($s.Count % 2) { [double]$s[$s.Count / 2] } else { ([double]$s[$s.Count / 2 - 1] + [double]$s[$s.Count / 2]) / 2 }
}

$aRows = @($A | ForEach-Object { Read-Summary $_ })
$bRows = @($B | ForEach-Object { Read-Summary $_ })

function Metric([string]$name, $aRows, $bRows) {
    $av = @($aRows | ForEach-Object { $_.$name } | Where-Object { $_ -ne $null })
    $bv = @($bRows | ForEach-Object { $_.$name } | Where-Object { $_ -ne $null })
    [pscustomobject]@{ Name=$name; A=Median $av; B=Median $bv }
}

$metrics = @(
    Metric 'FPS' $aRows $bRows
    Metric 'Low1' $aRows $bRows
    Metric 'Low01' $aRows $bRows
    Metric 'FrameMs' $aRows $bRows
    Metric 'GPU' $aRows $bRows
    Metric 'VRAM' $aRows $bRows
)

$lines = @('# A/B benchmark comparison', '', '| Metric | A median | B median | Change |', '|---|---:|---:|---:|')
foreach ($m in $metrics) {
    if ($m.A -eq $null -or $m.B -eq $null) {
        $lines += '| ' + $m.Name + ' | n/a | n/a | n/a |'
    } else {
        $change = if ($m.A -ne 0) { (($m.B - $m.A) / $m.A * 100) } else { $null }
        $changeText = if ($change -eq $null) { 'n/a' } else { ('{0:+0.0;-0.0;0.0}%') -f $change }
        $lines += '| ' + $m.Name + ' | ' + ('{0:N2}' -f $m.A) + ' | ' + ('{0:N2}' -f $m.B) + ' | ' + $changeText + ' |'
    }
}
$lines += '', '## Runs', '', '### A'
foreach ($r in $aRows) { $lines += '- ' + $r.Path }
$lines += '', '### B'
foreach ($r in $bRows) { $lines += '- ' + $r.Path }
$lines += '', 'No performance gain should be claimed without matched hardware, route, cache state and repeated runs.'
Set-Content -LiteralPath $Out -Value ($lines -join "`n") -Encoding UTF8
"Wrote $Out"
