# Inert text fixtures only. Exercise the launcher's actual environment assignment.
$ErrorActionPreference = 'Stop'
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile(
    (Join-Path $PSScriptRoot '..\release\jaxe.ps1'), [ref]$null, [ref]$errors)
if ($errors) { throw "$errors" }
foreach ($node in $ast.EndBlock.Statements) {
    if ($node -is [Management.Automation.Language.FunctionDefinitionAst]) {
        if ($node.Name -in 'Get-Profile','Get-Series','Get-SeriesProfile','Get-ProfileDisplay','Reset-AutoSettings',
            'Set-LearnedFsrScale','Get-Launch','Get-LinkedFrameGen','Set-UploadPolicy','Get-GameResolution','Get-GameUltrawide',
            'Get-GameQuality','Get-GameDisplay','Get-GameFsrVersion','Set-FrameGenKey','Set-StreamPolicy',
            'Set-LensEffects','Set-ReflectionSettings','Resolve-AmdNrQuick','Get-ThemeHex','Remove-Star',
            'Get-UserSwitches','Load-Settings','Save-Settings','Get-RamNotice','Get-Hardware','Get-GpuGeneration',
            'ConvertFrom-GpuProbe','Update-ProfileAdapter','Sync-FromGameNow','Initialize-ProfileHardware','Resolve-NativeFsrPath','Get-Sha256') {
            . ([scriptblock]::Create($node.Extent.Text.Replace('[System.Windows.Forms.Screen]::PrimaryScreen.Bounds', '$script:screen')))
        }
        if ($node.Name -eq 'Start-Game') {
            $assignment = $node.Body.Find({ param($x)
                $x -is [Management.Automation.Language.AssignmentStatementAst] -and
                    $x.Left.Extent.Text -eq '$env:JAXE_FSR_PATH'
            }, $false)
        }
    }
    if ($node.Extent.Text -match '^\$(Defaults|NativeFsrHashes|Linked\w+|GameKeys|HighGame|LowGame|UltraGame|SeriesProfiles) = ') {
        . ([scriptblock]::Create($node.Extent.Text.Replace('[System.Windows.Forms.Screen]::PrimaryScreen.Bounds', '$script:screen')))
    }
}
function Set-Title {}
function Assert-Route($expected, $case) {
    . ([scriptblock]::Create($assignment.Extent.Text))
    if ($env:JAXE_FSR_PATH -ne $expected) { throw "$case got $env:JAXE_FSR_PATH" }
}
$original = $env:JAXE_FSR_PATH
$Root = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
$Bin = "$Root\bin"
$stock = "$Bin\fsr"
$fast = "$Bin\fsr-exact\rx7000"
$script:Ini = "$Root\settings.ini"
$NoGui = $true
$script:screen = @{Width=2560;Height=1440}
function Test-WindowsHdr { $false }
function Test-Rx6000Package { $false }
function Test-OldEngine { $false }
function Get-UltrawideSize {}
function Get-CpuLayout {}
function TL($key,$fallback) { $fallback }
$hw = @{Gen='RDNA3'; VramGB=8; RamGB=32; Threads=16; IsAMD=$true; Gpu='AMD Radeon RX 7600'}

try {
    [void][IO.Directory]::CreateDirectory($stock)
    [void][IO.Directory]::CreateDirectory($fast)
    $Defaults.GameDir = $Root
    $s = Load-Settings
    if ($s.NativeFsrExact -ne 'Off') { throw 'New installations must default to Off' }
    [IO.File]::WriteAllText($Ini, "GameDir=$Root")
    $s = Load-Settings
    if ($s.NativeFsrExact -ne 'Off') { throw 'Existing profiles must default to Off' }
    $s.NativeFsrExact = 'On'
    $s.Upscaler = 'FSR'
    $s.FrameGen = 'Off'
    Save-Settings $s
    $s = Load-Settings
    $l = Get-Launch $hw $s -ForGame
    Assert-Route $stock 'missing files'
    foreach ($part in 'loader','framegeneration','upscaler') {
        $file = "amd_fidelityfx_${part}_dx12.dll"
        [IO.File]::WriteAllText("$stock\$file", $part)
        [IO.File]::WriteAllText("$fast\$file", $part)
    }
    $dll = "$fast\$file"
    [IO.File]::WriteAllText($dll, 'exact')
    Assert-Route $stock 'unknown DLL'
    $NativeFsrHashes['rx7000'] = Get-Sha256 $dll
    Assert-Route $fast 'saved On'
    foreach ($mode in 'Off (Stock)','Exact','Lossy') {
        $s.AmdNrEnabled = 'On'
        $s.AmdNrFsr4Fast = $mode
        $l = Get-Launch $hw $s -ForGame
        if ($l.AmdNr.Fsr4Fast -ne $mode) { throw "Lost AMD-NR $mode" }
        Assert-Route $stock "AMD-NR $mode"
    }
    $l.AmdNr = $null
    Assert-Route $stock 'AMD-NR setup cancelled'
    $s.AmdNrEnabled = 'Off'
    $l = Get-Launch $hw $s -ForGame
    Assert-Route $fast 'AMD-NR removed'
    $l.Opti = @{Mode='xefg'}
    Assert-Route $stock 'OptiScaler'
    $l.Opti = $null
    $script:OwnOpti = $true
    Assert-Route $stock 'external OptiScaler'
    $script:OwnOpti = $false
    [IO.File]::WriteAllText("$Bin\OptiScaler.ini", 'manual')
    Assert-Route $stock 'manual OptiScaler without a launcher selection'
    [IO.File]::Delete("$Bin\OptiScaler.ini")
    $l.Env.JAXE_RECOVERY_SESSION = '1'
    Assert-Route $stock 'recovery'
    $l.Env.Remove('JAXE_RECOVERY_SESSION')
    $hw.Gen = 'RDNA4'
    Assert-Route $stock 'FP8'
    $hw.Gen = 'RDNA3'
    $s.FsrVersion = '3.1 (FSR 3)'
    $l = Get-Launch $hw $s -ForGame
    Assert-Route $stock 'FSR 3'
    $s.FsrVersion = '4.1 (FSR 4)'
    $l = Get-Launch $hw $s -ForGame
    Assert-Route $fast 'explicit 4.1'
    $l.Env.JAXE_UPSCALER = 'xess'
    Assert-Route $stock 'XeSS'
    $l.Env.JAXE_UPSCALER = 'fsr'
    $s.NativeFsrExact = 'Off'
    Assert-Route $stock 'disabled'
    $s.NativeFsrExact = 'On'
    [IO.File]::WriteAllText("$fast\amd_fidelityfx_loader_dx12.dll", 'stale')
    Assert-Route $stock 'stale loader'
    $hw = @{Gen='RDNA2'; Gpu='AMD Radeon RX 6800 XT'}
    $other = "$Bin\fsr-exact\rx6000"
    [void][IO.Directory]::CreateDirectory($other)
    Copy-Item "$stock\*" -Destination $other
    Copy-Item -LiteralPath $dll -Destination $other
    Assert-Route $stock 'wrong family hash'
    $NativeFsrHashes['rx6000'] = Get-Sha256 $dll
    Assert-Route $other 'RX 6000'
    [IO.File]::WriteAllText("$other\extra.dll", 'extra')
    Assert-Route $stock 'unexpected sibling'
    'Native FSR Exact routing passed'
} finally {
    $env:JAXE_FSR_PATH = $original
    [IO.Directory]::Delete($Root, $true)
}
