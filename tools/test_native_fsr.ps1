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
            'ConvertFrom-GpuProbe','Update-ProfileAdapter','Sync-FromGameNow','Initialize-ProfileHardware','Resolve-NativeFsrPath','Get-Sha256','Set-OptiScaler','Update-OptiFile','Test-OwnOptiFg') {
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
    $Defaults.GameDir = $Root
    $s = Load-Settings
    if ($s.NativeFsrExact -ne 'Auto') { throw 'New installations must default to Auto' }
    [IO.File]::WriteAllText($Ini, "GameDir=$Root")
    $s = Load-Settings
    if ($s.NativeFsrExact -ne 'Auto') { throw 'Existing profiles must default to Auto' }
    $s.Upscaler = 'FSR'
    $s.FrameGen = 'Off'
    Save-Settings $s
    $s = Load-Settings
    $l = Get-Launch $hw $s -ForGame
    Assert-Route $stock 'missing files'
    if ($l.Summary -match 'FSR Exact files') { throw 'Auto reported an absent optional pack' }
    $s.NativeFsrExact = 'On'
    Assert-Route $stock 'missing with explicit On'
    if ($l.Summary -notmatch 'FSR Exact files') { throw 'On did not report the missing runtime' }
    $s.NativeFsrExact = 'Auto'
    [void][IO.Directory]::CreateDirectory($fast)
    foreach ($part in 'loader','framegeneration','upscaler') {
        $file = "amd_fidelityfx_${part}_dx12.dll"
        [IO.File]::WriteAllText("$stock\$file", $part)
        [IO.File]::WriteAllText("$fast\$file", $part)
    }
    $dll = "$fast\$file"
    [IO.File]::WriteAllText($dll, 'exact')
    Assert-Route $stock 'unknown DLL'
    $NativeFsrHashes['rx7000'] = Get-Sha256 $dll
    Assert-Route $fast 'Auto with matching RX 7000 runtime'
    $s.NativeFsrExact = 'Off'
    Save-Settings $s
    $s = Load-Settings
    $l = Get-Launch $hw $s -ForGame
    Assert-Route $stock 'saved opt-out survives restart'
    $s.NativeFsrExact = 'Auto'
    Save-Settings $s
    $s = Load-Settings
    $l = Get-Launch $hw $s -ForGame
    Assert-Route $fast 'restored Auto'
    $hw.IsAMD = $false
    Assert-Route $stock 'invalid vendor'
    $hw.IsAMD = $true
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
    $hw.Gpu = 'AMD Radeon RX 9070 XT'
    Assert-Route $stock 'FP8'
    $hw.Gen = 'RDNA3'
    $hw.Gpu = 'AMD Radeon 780M'
    Assert-Route $stock 'integrated GPU'
    $hw.Gpu = 'AMD Radeon RX 7600'
    $s.FsrVersion = '3.1 (FSR 3)'
    $l = Get-Launch $hw $s -ForGame
    Assert-Route $stock 'FSR 3'
    $s.Upscaler = 'FSR 4.1.2 Lite (Experimental)'
    $s.UpscaleQuality = 'Balanced'
    Save-Settings $s
    $s = Load-Settings
    $l = Get-Launch $hw $s -ForGame
    if ($l.Opti.Mode -ne 'lite' -or $l.Env.JAXE_UPSCALER -ne 'fsr' -or $l.Game.fsr_version -ne '4.1') { throw 'Lite must request FSR 4 through OptiScaler' }
    if ($l.Game.frame_gen -ne 'off' -or $l.Game.upscaler_mode -ne (Get-GameQuality 'Balanced')) { throw 'Lite changed FG or quality' }
    Assert-Route $stock 'Lite bypasses Exact'
    if (Set-OptiScaler $l.Opti) { throw 'Missing runtime accepted' }
    [void][IO.Directory]::CreateDirectory("$Root\optiscaler")
    [IO.File]::WriteAllText("$Root\optiscaler\OptiScaler.dll", 'inert')
    [IO.File]::WriteAllText("$Root\optiscaler\OptiScaler.ini", '[FSR]')
    if ((Set-OptiScaler $l.Opti) -or (Test-Path "$Bin\winmm.dll")) { throw 'Legacy template installed a proxy' }
    [IO.File]::WriteAllText("$Bin\winmm.dll", 'manual')
    Copy-Item -LiteralPath "$PSScriptRoot\..\release\optiscaler\OptiScaler.ini" -Destination "$Root\optiscaler"
    if ((Set-OptiScaler $l.Opti) -or [IO.File]::ReadAllText("$Bin\winmm.dll") -ne 'manual') { throw 'Manual proxy replaced' }
    Remove-Item -LiteralPath "$Bin\winmm.dll"
    if (!(Set-OptiScaler $l.Opti)) { throw 'Lite setup failed' }
    $lines = Get-Content "$Bin\OptiScaler.ini"
    foreach ($line in 'Fsr4GpuSupport=4','Fsr4Model=3','Dx12Upscaler=ffx','UpscalerIndex=0','UseFfxInputs=true','EnableFfxInputs=true','FGInput=nofg','LoadAsiPlugins=false') {
        if ($lines -notcontains $line) { throw "Missing $line" }
    }
    $s.FrameGen = 'FSR 2x'
    $l = Get-Launch $hw $s -ForGame
    if ($l.Game.frame_gen -ne 'fsr 3.1 2x' -or $l.Opti.Mode -ne 'lite') { throw 'Native FG lost' }
    $s.FrameGen = 'XeSS 3x (OptiScaler)'
    $l = Get-Launch $hw $s -ForGame
    if ($l.Opti.Mode -ne 'xefg' -or $l.Opti.Fsr31 -or $l.Summary -notmatch 'Lite skipped') { throw 'OptiScaler FG conflict' }
    $s.FrameGen = 'Off'
    $s.AmdNrEnabled = 'On'
    $l = Get-Launch $hw $s -ForGame
    if (!$l.AmdNr -or $l.Opti) { throw 'Lite displaced AMD-NR' }
    $s.AmdNrEnabled = 'Off'
    $s.AmdNrQuickNr = 'Native Mochi'
    $l = Get-Launch $hw $s -ForGame
    if (!$l.Env.JAXE_NATIVE_NR -or $l.Opti) { throw 'Lite displaced Native Mochi' }
    $s.AmdNrQuickNr = 'Off'
    $s.Upscaler = 'FSR'
    $l = Get-Launch $hw $s -ForGame
    [void](Set-OptiScaler $l.Opti)
    if ($l.Opti -or $l.Game.fsr_version -ne '3.1' -or (Test-Path "$Bin\OptiScaler.ini") -or (Test-Path "$Bin\winmm.dll")) { throw 'Switch back to FSR 3 failed' }
    $DataRoot = $Root
    $TitleId = 'fixture'
    [void][IO.Directory]::CreateDirectory("$Root\$TitleId")
    foreach ($version in '4.1','default','3.1','off') {
        $s.Upscaler = 'FSR 4.1.2 Lite (Experimental)'
        $s.FsrVersion = '3.1 (FSR 3)'
        [IO.File]::WriteAllLines("$Root\$TitleId\launcher-wrote.ini", [string[]]@('fsr_version=4.1',"pick_Upscaler=$($s.Upscaler)","pick_FsrVersion=$($s.FsrVersion)"))
        [IO.File]::WriteAllText("$Root\$TitleId\settings.ini", "fsr_version=$version")
        [void](Sync-FromGameNow)
        $next = Get-Launch $hw $s -ForGame
        if (($version -eq '4.1') -ne ($next.Opti.Mode -eq 'lite')) { throw "F10 $version did not sync Lite" }
        if ($version -eq 'default' -and $s.FsrVersion -ne 'Auto') { throw 'F10 default lost' }
        if ($version -ne 'default' -and $next.Game.fsr_version -ne $version) { throw "F10 $version lost" }
    }
    $s.Upscaler = 'FSR'
    'FSR Lite selection, configuration, F10 and switch back passed'
    $s.FsrVersion = '4.1 (FSR 4)'
    $l = Get-Launch $hw $s -ForGame
    Assert-Route $fast 'explicit 4.1'
    $l.Env.JAXE_UPSCALER = 'xess'
    Assert-Route $stock 'XeSS'
    $l.Env.JAXE_UPSCALER = 'fsr'
    $s.NativeFsrExact = 'Off'
    Assert-Route $stock 'disabled'
    $s.NativeFsrExact = 'On'
    Assert-Route $fast 'explicit On'
    $s.NativeFsrExact = 'Auto'
    [IO.File]::WriteAllText("$fast\amd_fidelityfx_loader_dx12.dll", 'stale')
    Assert-Route $stock 'stale loader'
    $hw = @{Gen='RDNA2'; IsAMD=$true; Gpu='AMD Radeon RX 6800 XT'}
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
