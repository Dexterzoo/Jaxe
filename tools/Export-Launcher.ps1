# Expand the launcher's literal dot-sources without executing any launcher code.
# With no OutputPath, return the same script text to the off-screen tests.
param(
    [string]$Launcher = "$PSScriptRoot\..\release\jaxe.ps1",
    [string]$OutputPath
)
$ErrorActionPreference = 'Stop'
$entry = (Resolve-Path -LiteralPath $Launcher).ProviderPath
$directory = Join-Path ([IO.Path]::GetDirectoryName($entry)) 'launcher'
$source = [IO.File]::ReadAllText($entry)
$include = '(?m)^[ \t]*\. "\$PSScriptRoot\\launcher\\([a-z0-9-]+\.ps1)"[ \t]*(?=\r?$)'
$source = [regex]::Replace($source, $include, [Text.RegularExpressions.MatchEvaluator]{
    param($match)
    $file = Join-Path $directory $match.Groups[1].Value
    [IO.File]::ReadAllText($file).TrimEnd([char[]]"`r`n")
})
if ($source.Contains('$PSScriptRoot\launcher\')) { throw 'Unresolved launcher source include' }
$errors = $null
$null = [Management.Automation.Language.Parser]::ParseInput($source, [ref]$null, [ref]$errors)
if ($errors) { throw $errors[0] }
if (!$OutputPath) { return $source }
$target = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputPath)
if ($target -eq $entry -or [IO.Path]::GetDirectoryName($target) -eq $directory) {
    throw 'Choose an output path outside the launcher sources'
}
[IO.File]::WriteAllText($target, $source, [Text.UTF8Encoding]::new($true))
