# Run in PowerShell, where -A and -B accept arrays of paths.
# .\tools\compare_perf.ps1 -A a1.txt,a2.txt,a3.txt -B b1.txt,b2.txt,b3.txt -Out ab.md
# bench-watch.ps1 reports average FPS and 1% lows. Its 5% low and worst p99
# are different statistics from a 0.1% low and average frame time.
param(
    [Parameter(Mandatory=$true)][string[]]$A,
    [Parameter(Mandatory=$true)][string[]]$B,
    [string]$Out = 'ab.md'
)

$ErrorActionPreference = 'Stop'
$invariant = [cultureinfo]::InvariantCulture

function Read-Summary([string]$Path) {
    $text = Get-Content -LiteralPath $Path -Raw
    $label = [IO.Path]::GetFileName($Path)
    if ($label -eq 'result.txt' -and [IO.Path]::GetDirectoryName($Path)) {
        $label = [IO.Path]::GetFileName([IO.Path]::GetDirectoryName($Path)) + '/' + $label
    }
    $row = [ordered]@{ Path = $label }
    $fields = [ordered]@{
        FPS = 'FPS average'
        Low1 = '1% low'
        Low01 = '0.1% low'
        FrameMs = 'frame time ms: average'
        GPU = 'card busy'
        VRAM = 'VRAM'
    }
    foreach ($key in $fields.Keys) {
        $label = [regex]::Escape($fields[$key])
        $unit = switch ($key) {
            'FrameMs' { '(?:ms)?' }
            'GPU' { '%?' }
            'VRAM' { '(?:MiB)?' }
            default { '(?:fps)?' }
        }
        $row[$key] = if ($text -match "(?m)^$($label):[ \t]*([0-9]+(?:\.[0-9]+)?)[ \t]*$unit[ \t]*\r?$") {
            [double]$Matches[1]
        }
    }
    # The launcher uses the current locale and N1 formatting.
    if ($text -match '(?m)^avg ([0-9]+[.,][0-9]) fps \| 1% low ([0-9]+[.,][0-9]) \|') {
        $row.FPS = [double]$Matches[1].Replace(',', '.')
        $row.Low1 = [double]$Matches[2].Replace(',', '.')
    }
    [pscustomobject]$row
}

function Get-Median($Rows, [string]$Name) {
    $sorted = @($Rows | ForEach-Object { $_.$Name } | Where-Object { $null -ne $_ } | Sort-Object)
    if (!$sorted.Count) { return $null }
    $middle = $sorted.Count -shr 1
    if ($sorted.Count % 2) { return $sorted[$middle] }
    ($sorted[$middle - 1] + $sorted[$middle]) / 2
}

function Format-Median($Value) {
    if ($null -eq $Value) { return 'n/a' }
    $Value.ToString('F2', $invariant)
}

$aRows = @($A | ForEach-Object { Read-Summary $_ })
$bRows = @($B | ForEach-Object { Read-Summary $_ })
$lines = @('# A/B benchmark comparison', '', '| Metric | A median | B median | Change |', '|---|---:|---:|---:|')
foreach ($name in 'FPS', 'Low1', 'Low01', 'FrameMs', 'GPU', 'VRAM') {
    $av = Get-Median $aRows $name
    $bv = Get-Median $bRows $name
    $delta = 'n/a'
    if ($null -ne $av -and $av -ne 0 -and $null -ne $bv) {
        $delta = (($bv - $av) / $av * 100).ToString('+0.0;-0.0;0.0', $invariant) + '%'
    }
    $lines += "| $name | $(Format-Median $av) | $(Format-Median $bv) | $delta |"
}
$lines += '', '## Runs', '', '### A'
foreach ($r in $aRows) { $lines += '- ' + $r.Path }
$lines += '', '### B'
foreach ($r in $bRows) { $lines += '- ' + $r.Path }
$lines += '', 'Medians use available numeric samples per metric. Missing values are excluded.',
    'Use repeated, completed runs with matched hardware, driver, settings, route, units and cache state before drawing performance conclusions.'
Set-Content -LiteralPath $Out -Value ($lines -join "`n") -Encoding UTF8
"Wrote $Out"
