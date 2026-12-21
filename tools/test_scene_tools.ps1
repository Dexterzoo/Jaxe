# Windows PowerShell 5 or PowerShell 7. Only synthetic configuration and shader records.
param([string]$Launcher = "$PSScriptRoot\..\release\jaxe.ps1")
$ErrorActionPreference = 'Stop'
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($Launcher,[ref]$null,[ref]$errors)
if ($errors) { throw $errors[0] }
foreach ($name in 'Get-RamNotice','Initialize-ShaderTransfer','Write-ProfileRecord','Get-PortablePaths',
    'Get-PortableSlots','Get-ProfileSlots','Export-PortableProfile','Import-PortableProfile',
    'Write-LauncherSettings','Import-LauncherSettings','Remove-Star') {
    $def = $ast.Find({param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name},$true)
    if (!$def) { throw "Missing $name" }
    . ([scriptblock]::Create($def.Extent.Text))
}
$m = [pscustomobject]@{ Capacity=8GB; ConfiguredClockSpeed=4800 }
if ((Get-RamNotice @($m)) -ne 'ram.one' -or (Get-RamNotice @($m,$m)) -or (Get-RamNotice @())) { throw 'RAM detection' }
if ((Get-RamNotice @($m,[pscustomobject]@{Capacity=4GB;ConfiguredClockSpeed=4800})) -ne 'ram.mixed') { throw 'Mixed modules' }
$temp = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
$Root = Join-Path $temp ('jaxe-scene-' + [guid]::NewGuid().ToString('N'))
$Bin = Join-Path $Root 'bin'
$TitleId = '1234'
$DataRoot = Join-Path $Root 'data'
$ProfFile = Join-Path $Root 'profiles.json'
$script:Ini = Join-Path $Root 'jaxe.ini'
$choices = @{ ShadowDistance=@('Auto','low'); ShadowCascades=@('Auto','1','2','3') }
$SeriesProfiles = @('Series X')
$settings = [ordered]@{Profile='Series X'; ShadowDistance='low'; ShadowCascades='2'; GameDir='private'; Extra='local'}
try {
    Write-ProfileRecord "$Bin\bindings.ini" 'Jump=Space'
    Write-ProfileRecord "$DataRoot\$TitleId\pad.ini" 'A=X'
    Write-ProfileRecord $ProfFile '{"Slot1":{"Settings":{"ShadowDistance":"low"},"Extra":"private"}}'
    $profile = Join-Path $Root 'export.jaxeprofile'
    Export-PortableProfile $profile $settings
    $raw = [IO.File]::ReadAllText($profile)
    if ($raw -match 'private|local') { throw 'Machine settings in export' }
    $settings.ShadowDistance = 'Auto'
    Write-ProfileRecord "$DataRoot\$TitleId\pad.ini" 'A=B'
    $backup = Import-PortableProfile $profile $settings
    if ($settings.ShadowDistance -ne 'low' -or $settings.Extra -ne 'local' -or
        [IO.File]::ReadAllText("$backup\pad.ini") -ne 'A=B' -or
        [IO.File]::ReadAllText("$DataRoot\$TitleId\pad.ini") -ne 'A=X') { throw 'Profile round trip' }
    Write-ProfileRecord $profile ($raw.Replace('pad.ini','../x.ini'))
    $failed = $false
    try { Import-PortableProfile $profile $settings } catch { $failed = $true }
    if (!$failed) { throw 'Unknown path accepted' }
    Initialize-ShaderTransfer
    $dir = "$Root\cache"
    $key = 'a' * 62
    $out = "$Root\backup.jaxeshaders"
    [void][IO.Directory]::CreateDirectory("$dir\00")
    $data = [byte[]]::new(44)
    [Text.Encoding]::ASCII.GetBytes('VSH1').CopyTo($data,0)
    [Text.Encoding]::ASCII.GetBytes('DXBC').CopyTo($data,12)
    $data[8] = 32
    [IO.File]::WriteAllBytes("$dir\00\$key",$data)
    if ([JaxeShaderTransfer]::Transfer($dir,$out,'engine-a',$false) -ne 1) { throw 'Export' }
    $dest = "$Root\restore"
    $failed = $false
    try { [JaxeShaderTransfer]::Transfer($dest,$out,'engine-b',$true) } catch { $failed = $true }
    if (!$failed -or (Test-Path "$dest\00\$key")) { throw 'Incompatible archive accepted' }
    if ([JaxeShaderTransfer]::Transfer($dest,$out,'engine-a',$true) -ne 1 -or
        [JaxeShaderTransfer]::Transfer($dest,$out,'engine-a',$true) -ne 0) { throw 'Shader restore or existing shard changed' }
    $bad = [IO.File]::ReadAllBytes($out)
    $bad[-10] = $bad[-10] -bxor 1
    [IO.File]::WriteAllBytes($out,$bad)
    $failed = $false
    try { [JaxeShaderTransfer]::Transfer("$Root\bad",$out,'engine-a',$true) } catch { $failed = $true }
    if (!$failed -or (Test-Path "$Root\bad\00\$key")) { throw 'Corrupt archive accepted' }
    'RAM, portable configuration and shader archive checks passed'
} finally {
    $checked = [IO.Path]::GetFullPath($Root)
    if ([IO.Path]::GetDirectoryName($checked) -eq $temp.TrimEnd('\') -and [IO.Path]::GetFileName($checked) -match '^jaxe-scene-[0-9a-f]{32}$' -and [IO.Directory]::Exists($checked)) {
        Remove-Item -LiteralPath $checked -Recurse -Force
    }
}
