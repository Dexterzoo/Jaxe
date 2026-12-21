# Offscreen fixture adapted from Jaxe tools/test_auto_profile.ps1 at f5d13d7. Use a trusted launcher source.
param([string]$Launcher = "$PSScriptRoot\..\release\jaxe.ps1")
$ErrorActionPreference = 'Stop'
$source = [IO.File]::ReadAllText((Resolve-Path -LiteralPath $Launcher))
$source = $source.Replace('[System.Windows.Forms.Screen]::PrimaryScreen.Bounds', '$script:screen')
# Run in a fresh STA process. Exercise real controls in a disposable, offline launcher.
$fixture = Join-Path $env:TEMP ('jaxe-profile-ui-' + [guid]::NewGuid().ToString('N'))
$oldLocal = $env:LOCALAPPDATA
try {
    $env:LOCALAPPDATA = $fixture
    foreach ($sub in 'logs','mods','bin\scripts','jaxe\cache') { [void][IO.Directory]::CreateDirectory("$fixture\$sub") }
    Add-Type -TypeDefinition 'namespace jaxeLauncher { public static class DiscordPresence {} }'
    $screen = @{Width=3840;Height=2160}
    $source = $source.Substring(0,$source.IndexOf('$script:uiWin.Show()'))
    $handler = $source.IndexOf('$script:uiApp.Add_DispatcherUnhandledException')
    $source = $source.Remove($handler,$source.IndexOf('$script:ready = $true',$handler) - $handler)
    $source = $source -replace '(?m)^if \(-not \$NoGui\) \{ \[void\]\[jaxeLauncher.Con\]::ShowWindow.*', ''
    $source = $source.Replace('New-DesktopShortcut $s','').Replace('try { Update-GameRunning } catch { }','')
    $source = $source.Replace('$hw = Get-Hardware', '$hw = @{Gpu="AMD Radeon RX 9070 XT"; Gen="RDNA4"; IsAMD=$true; VramGB=16; RamGB=16; Threads=12; VideoControllers=@(@{Name="GPU A"},@{Name="GPU B"})}')
    $source += [Environment]::NewLine + '} catch { throw }'
    [IO.File]::WriteAllText("$fixture\launcher.ps1",$source,[Text.UTF8Encoding]::new($true))
    . "$fixture\launcher.ps1"
    $script:gameTimer.Stop()
    $script:padTimer.Stop()
    $answer = 'Yes'
    function Show-Msg($text,$buttons) {
        if ($buttons -eq 'YesNo') { return $answer }
        $script:lastMessage = $text
    }
    $click = [Windows.Controls.Primitives.ButtonBase]::ClickEvent
    $TitleId='synthetic'
    if ([IO.Path]::GetFullPath($DataRoot) -ne "$fixture\jaxe\data"){throw 'data root'}
    $settingsFile = Join-Path $DataRoot "$TitleId\settings.ini"
    Select-Page $pGr.Index
    Select-Page $pDe.Index
    function Set-TestF10($key,$value) {
        $lines = [IO.File]::ReadAllText($settingsFile)
        if ($lines -notmatch "(?m)^$key = ") {throw "$key missing"}
        [IO.File]::WriteAllText($settingsFile,($lines -replace "(?m)^$key = [^\r\n]*", "$key = $value"))
    }
    function Select-TestPick($key,$value) {
        $s[$key] = $value
        Set-Val $key
        Read-Form
        if ((Remove-Star $s[$key]) -ne $value){throw "UI failed to set $key to $value"}
    }
    function Get-TestLaunch {
        Read-Form
        [void](Sync-FromGameNow)
        $l = Get-Launch $hw $s -ForGame
        $meta = Set-FlickerPlan $hw $s $l
        Set-GameSettings $l.Game
        $l | Add-Member NoteProperty TestMarker $meta
        $l
    }
    function Assert-FileValue($key, $value) {
        if ("$key = $value" -notin [IO.File]::ReadAllLines($settingsFile)) { throw "Expected $key = $value" }
    }
    function Invoke-TestClick($id) {
        $b = $flickerButtons[$id]
        if (!$b -or $b.Visibility -ne 'Visible') { throw "Missing $id action" }
        $b.RaiseEvent([Windows.RoutedEventArgs]::new($click))
    }
    Select-TestPick Console 'Series X'
    Select-TestPick D_directional_shadow_quality high
    Select-TestPick D_rt_directional_shadows medium
    Select-TestPick D_rt_dynamic_shadows on
    Select-TestPick D_global_illumination_quality low
    Select-TestPick D_reflection_quality high
    $null = Get-TestLaunch
    foreach ($k in 'directional_shadow_quality','rt_directional_shadows','rt_dynamic_shadows','global_illumination_quality') { Set-TestF10 $k default }
    $null = Get-TestLaunch
    foreach ($k in 'directional_shadow_quality','rt_directional_shadows','rt_dynamic_shadows','global_illumination_quality') {
        Assert-FileValue $k $(if ($k -eq 'directional_shadow_quality') { 'medium' } else { 'default' })
        if ((Load-Settings)["D_$k"] -ne 'Profile') { throw "Reset lost on reload for $k" }
    }
    Set-TestF10 rt_dynamic_shadows on
    [void](Sync-FromGameNow)
    Set-TestF10 rt_dynamic_shadows default
    $null = Get-TestLaunch
    Assert-FileValue rt_dynamic_shadows default
    Set-TestF10 rt_directional_shadows high
    Select-TestPick D_rt_directional_shadows low
    $null = Get-TestLaunch
    Assert-FileValue rt_directional_shadows low
    Assert-FileValue reflection_quality high
    'PASS F10 resets, repeat edits, reload and newer manual choice'

    Select-TestPick D_rt_directional_shadows Profile
    Select-TestPick Console 'PS5 Pro'
    $before = Get-TestLaunch
    if ($before.TestMarker -notlike 'shadowTest=* base' -or 'ps5-pro' -notin $before.Cmd) { throw 'No baseline marker' }
    Assert-FileValue rt_directional_shadows default
    $metaFile = "$fixture\logs\settings-20261221-120000.txt"
    $errFile = "$fixture\logs\run-20261221-120000.log.err"
    [IO.File]::WriteAllText($metaFile, $before.TestMarker)
    function Test-Dips($severity, $draws, $wanted) {
        $lines = foreach ($sec in '10','15','20') {
            $ts = "2026-12-21T12:00:$sec"
            $events = if ($sec -eq '20') { $severity } elseif ($sec -eq '15') { 1 } else { 0 }
            $count = if ($sec -eq '20') { $draws } else { 7000 }
            "$ts.000000Z  INFO jaxe_gpu::flash: AMD lighting: sampled frames samples=120 busy=0 candidates=12 severe=$events worst_dark=0.25"
            "$ts.010000Z  INFO jaxe_gpu::host: 30.0 fps, 33.3 ms/frame, $count draws/frame"
        }
        [IO.File]::WriteAllLines($errFile, [string[]]$lines)
        $ls = Get-LastSession $fixture
        if (!$ls -or $ls.Avg -ne 30 -or $ls.RepeatedDips -ne $wanted) { throw "Unexpected signal: $severity/$draws" }
        Set-LastSessionCard $ls
    }
    Test-Dips 0 7000 $false
    Test-Dips 1 10 $false
    Test-Dips 1 7000 $true
    if (!$script:sessionTip.Text.Contains((T 'shadow.detected'))) { throw 'Missing advice on Play' }
    Select-Page $pFx.Index
    Invoke-TestClick 'try'
    $trial = Get-TestLaunch
    Assert-FileValue rt_directional_shadows low
    Assert-FileValue directional_shadow_quality default
    if ($trial.TestMarker -notlike '* trial' -or $trial.Env.JAXE_RADEON_LIGHTING) { throw 'Wrong trial' }
    foreach ($k in $before.Game.Keys) {
        if ($k -ne 'rt_directional_shadows' -and $before.Game[$k] -ne $trial.Game[$k]) { throw "Changed $k" }
    }
    $script:flickerTrial = $null # successful process start covered in test_auto_tune
    $null = Get-TestLaunch
    Assert-FileValue rt_directional_shadows default
    [IO.File]::WriteAllText($metaFile, $trial.TestMarker)
    Test-Dips 0 7000 $false
    Invoke-TestClick keep
    $saved = Load-Settings
    $next = Get-Launch $hw $saved
    if ((Set-FlickerPlan $hw $saved $next) -notlike '* saved' -or $next.Game.rt_directional_shadows -ne 'low') {
        throw 'Confirmation did not survive reload'
    }
    $other = $hw.Clone()
    $other.Gpu = 'AMD Radeon RX 9060 XT'
    $l = Get-Launch $other $saved
    if ((Set-FlickerPlan $other $saved $l) -notlike '* base' -or $l.Game.rt_directional_shadows -ne 'default') {
        throw 'Confirmation leaked to a different GPU'
    }
    foreach ($extra in 'JAXE_RADEON_LIGHTING=1','JAXE_SHADER_REPLACE=custom') {
        $saved.Extra = $extra
        $l = Get-Launch $hw $saved
        if ((Set-FlickerPlan $hw $saved $l) -or $l.Game.rt_directional_shadows -ne 'default') { throw "Conflict with $extra" }
    }
    Select-TestPick Console 'Series X'
    $null = Get-TestLaunch
    Assert-FileValue rt_directional_shadows default
    $null = Show-Tier
    if ($script:sessionTip.Text -ne $script:sessionTip.Tag) { throw 'Stale advice on another profile' }
    Select-TestPick Console 'PS5 Pro'
    Show-Tier
    Invoke-TestClick Off
    $null = Get-TestLaunch
    Assert-FileValue rt_directional_shadows default
    Invoke-TestClick Auto
    Invoke-TestClick undo
    $null = Get-TestLaunch
    Assert-FileValue rt_directional_shadows default
    if ((Load-Settings).FlickerSaved) { throw 'Forgotten result still saved' }
    'PASS repeated severe events, Play hint, trial, keep, profile switch, off and undo'

    Invoke-TestClick Aggressive
    foreach ($case in @(@('RX 6700 XT','RDNA2',12), @('RX 7900 XTX','RDNA3',24), @('Radeon 890M','RDNA3.5',8), @('RX 9070 XT','RDNA4',16))) {
        $card = @{ Gpu=$case[0]; Gen=(Get-GpuGeneration $case[0]); VramGB=$case[2]; RamGB=32; Threads=12; IsAMD=$true }
        if ($card.Gen -ne $case[1]) { throw "Wrong generation for $($card.Gpu)" }
        $auto = Load-Settings
        $auto.FlickerProtection = 'Auto'
        $normal = Get-Launch $card $auto
        $plan = Get-FlickerPlan $card $auto $normal
        $action = if ($card.Gen -eq 'RDNA4') { 'sun' } else { 'both' }
        if ($plan.Action -ne $action -or (Set-FlickerPlan $card $auto $normal) -notlike '* base' -or
            $normal.Game.rt_directional_shadows -ne 'default' -or $normal.Game.directional_shadow_quality -ne 'default') {
            throw "Auto changed defaults or selected the wrong test for $($card.Gpu)"
        }
        $l = Get-Launch $card $s
        $mark = Set-FlickerPlan $card $s $l
        $ordinary = if ($card.Gen -eq 'RDNA4') { 'default' } else { 'medium' }
        if ($mark -notlike '* aggressive' -or $l.Game.rt_directional_shadows -ne 'low' -or
            $l.Game.directional_shadow_quality -ne $ordinary -or $l.Game.global_illumination_quality -ne 'default' -or
            ($l.Env.JAXE_LOAD_RESET -eq '0') -ne ($card.VramGB -lt 12) -or $l.Env.JAXE_RADEON_LIGHTING -or
            ($l.Env.JAXE_HEAP_FIRST_LANE -eq 1) -ne ($card.Gen -eq 'RDNA2')) { throw "Bad policy for $($card.Gpu)" }
    }
    Select-TestPick D_directional_shadow_quality high
    $older = @{ Gpu='RX 6700 XT'; Gen='RDNA2'; VramGB=12; IsAMD=$true; RamGB=32; Threads=12 }
    $l = Get-Launch $older $s
    if ((Set-FlickerPlan $older $s $l) -notlike '* aggressive' -or (Remove-Star $l.Game.directional_shadow_quality) -ne 'high') {
        throw 'Manual regular shadows were overwritten'
    }
    if ($ExeRx6000 -ne "$fixture\bin\jaxe-rx6000.exe" -or $Rx6000Stamp -ne "$fixture\bin\jaxe-rx6000.ver") {
        throw 'Unexpected RX 6000 test directory'
    }
    [IO.File]::WriteAllText($ExeRx6000,'fixture')
    [IO.File]::WriteAllText($Rx6000Stamp,$Rx6000Ver)
    $auto.Engine = 'Auto'
    $l = Get-Launch $older $auto
    $plan = Get-FlickerPlan $older $auto $l
    if ($l.LightingAvailable -or $l.FlickerEngine -ne 'newest-rx6000' -or $plan.Action -ne 'both') {
        throw 'RX 6000 Auto missed its bundled shader package'
    }
    $auto.FlickerSaved = $plan.Key
    $auto.Engine = 'Newest'
    $l = Get-Launch $older $auto
    if ((Set-FlickerPlan $older $auto $l) -notlike '* base') { throw 'Saved test crossed shader packages' }
    $auto.Engine = 'RX 6000 build'
    if (Get-FlickerPlan $older $auto (Get-Launch $older $auto)) { throw 'Trial on the legacy executable' }
    $auto.Engine = 'Auto'
    $auto.Extra = 'JAXE_SHADER_REPLACE=custom'
    if (Get-FlickerPlan $older $auto (Get-Launch $older $auto)) { throw 'Trial on custom RX 6000 shaders' }
    'PASS Auto hardware selection, bundled RX 6000, engine switch and custom shader fallback'
    Select-TestPick D_rt_directional_shadows high
    $null = Get-TestLaunch
    Assert-FileValue rt_directional_shadows high
    Show-Tier
    Invoke-TestClick 'try'
    $null = Get-TestLaunch
    Assert-FileValue rt_directional_shadows default
    Invoke-TestClick cancel
    $null = Get-TestLaunch
    Assert-FileValue rt_directional_shadows high
    Select-TestPick Console 'Series S'
    if ((Get-TestLaunch).TestMarker) { throw 'Unsupported console got a trial' }
    'PASS RDNA 2/3/3.5/4, manual override and scoped recovery'

    foreach ($lang in $LangShow.Keys) {
        foreach ($k in $i18n.English.Keys) {
            if ($k -like 'shadow.*' -and !$i18n[$lang][$k]) { throw "Missing $lang $k" }
        }
    }
    'PASS all flicker translations'
} finally {
    $env:LOCALAPPDATA = $oldLocal
    if ((Split-Path $fixture -Parent) -eq $env:TEMP.TrimEnd('\') -and (Split-Path $fixture -Leaf) -match '^jaxe-profile-ui-[a-f0-9]{32}$') {
        Remove-Item -LiteralPath $fixture -Recurse -Force
    }
}
