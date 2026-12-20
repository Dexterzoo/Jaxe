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
    # Launcher N1 fields can use either decimal separator and a grouping
    # separator. Parse each field independently, even on a partial line.
    if ($text -match '(?m)^avg ([^\r\n|]*)\|([^\r\n|]*)') {
        $avg, $low = $Matches[1], $Matches[2]
        $number = '([0-9]+|[0-9]{1,3}(?:(?:,[0-9]{3})+(?=\.)|(?:\.[0-9]{3})+(?=,)|(?:[ \u00a0\u202f][0-9]{3})+))[.,]([0-9])'
        if ($avg -match "^$number fps[ \t]*$") {
            $row.FPS = [double](($Matches[1] -replace '[^0-9]', '') + '.' + $Matches[2])
        }
        if ($low -match "^[ \t]*1% low $number[ \t]*$") {
            $row.Low1 = [double](($Matches[1] -replace '[^0-9]', '') + '.' + $Matches[2])
        }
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

$outputPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
foreach ($inputPath in ($A + $B)) {
    if ((Get-Item -LiteralPath $inputPath).FullName -eq $outputPath) {
        throw 'Choose a report path different from the input summaries.'
    }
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
