# Exercise the launcher deployment path using only fake offline bundles.
$ErrorActionPreference = 'Stop'
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile(
    (Join-Path $PSScriptRoot '..\release\jaxe.ps1'), [ref]$null, [ref]$errors)
if ($errors) { throw $errors[0] }
$functions = 'Set-Vise','Update-ViseNow','Get-Sha256','Read-ViseMenuProfile','Initialize-ViseMenuKey','Set-StoryQuicksave'
$functions += 'Get-ViseInfo','Get-ViseMenuKey'
foreach ($node in $ast.FindAll({param($n)
    $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -in $functions
}, $true)) { . ([scriptblock]::Create($node.Extent.Text)) }

# Reproduce a file disappearing after the bundle check without downloading anything.
$ViseNeed = @('xinput1_4.dll', 'vise_core.dll', 'plugins\vise-menu.asi')
function Get-Vise { $true }
function Get-Process {}
function Show-Msg($text,$buttons,$icon) { $script:message = $text; $script:icon = $icon }
function Assert-Vise($ok, $case) { if (!$ok) { throw "$case ($script:viseNote)" } }
$Root = Join-Path $env:TEMP ('jaxe-vise-key-' + [guid]::NewGuid().ToString('N'))
$Bin = Join-Path $Root 'bin'
$ViseDir = Join-Path $Root 'vise'
$path = Join-Path $Bin 'plugins\vise-menu-settings.json'
$script:viseNote = ''
try {
    foreach ($sub in 'bin','vise\plugins','vise\scripts','vise\profiles','vise\licenses','vise-patched') {
        [void][IO.Directory]::CreateDirectory("$Root\$sub")
    }
    foreach ($name in 'vise_core.dll','xinput1_4.dll','plugins\vise-menu.asi','vise.ini') {
        [IO.File]::WriteAllText("$ViseDir\$name", 'upstream')
    }
    [IO.File]::WriteAllText("$Root\vise-patched\vise-menu-0.6.0.asi", 'patched')
    [void](Set-Vise $false)
    Assert-Vise (![IO.File]::Exists($path)) 'Disabled VISE must not create a profile'
    foreach ($version in '0.6.0','0.6.2','0.9.0','1.2.3') {
        [IO.File]::WriteAllText("$ViseDir\vise-bundle.json", ('{"version":"' + $version + '"}'))
        if ([IO.File]::Exists($path)) { [IO.File]::Delete($path) }
        Assert-Vise ((Set-Vise $true) -eq $true) "Install $version"
        $expected = if ($version -eq '0.6.0') { 'patched' } else { 'upstream' }
        Assert-Vise ([IO.File]::ReadAllText("$Bin\plugins\vise-menu.asi") -eq $expected) "Correct plugin for $version"
        Assert-Vise ([IO.File]::ReadAllBytes($path)[0] -eq 123) 'No BOM before opening brace'
        Assert-Vise ((ConvertFrom-Json ([IO.File]::ReadAllText($path))).ui.toggle_vk -eq 45) "Default Insert for $version"
        $lastWrite = [IO.File]::GetLastWriteTimeUtc($path)
        Initialize-ViseMenuKey
        Assert-Vise ([IO.File]::GetLastWriteTimeUtc($path) -eq $lastWrite) 'Second launch must not rewrite a saved binding'
    }
    [IO.File]::WriteAllText($path, '{"ui":{"toggle_vk":116}}')
    Assert-Vise ((Get-ViseInfo $true) -match 'menu key: F5;') 'Log the actual key if the old default has not migrated'
    Initialize-ViseMenuKey
    Assert-Vise ((Get-ViseInfo $true) -match 'menu key: Insert;') 'Log the migrated key after deployment'
    Assert-Vise ((Read-ViseMenuProfile $path).Toggle.Value -eq 45) 'Move the former launcher default from F5 to Insert'
    $settings = @{Mods='On'; Multiplayer='Off'}
    $vars = @{}
    Set-StoryQuicksave $vars $settings $true
    Assert-Vise (!$vars.JAXE_QUICKSAVE) 'No mod in this package'
    [void][IO.Directory]::CreateDirectory("$Root\mods")
    [IO.File]::WriteAllText("$Root\mods\quicksave.dll", 'fixture')
    [IO.File]::WriteAllText("$ViseDir\version.txt", 'v0.9.1')
    $keys = @{36='Home';45='Insert';115='F4';116='F5';117='Insert (saved F6)';119='F8';120='F9';222='Insert (saved VK 222)'}
    foreach ($saved in 36,45,115,116,117,119,120,222) {
        $json = '{"ui":{"toggle_vk":' + $saved + ',"theme":3},"other":[1,2]}'
        [IO.File]::WriteAllText($path, $json)
        Initialize-ViseMenuKey
        Assert-Vise ([IO.File]::ReadAllText($path) -ceq $json) "Keep saved key $saved"
        $vars = @{JAXE_QUICKSAVE='1'}
        Set-StoryQuicksave $vars $settings $true
        Assert-Vise ((Get-ViseInfo $true).Contains("menu key: $($keys[$saved]);")) "Logged binding for $saved"
        Assert-Vise (($vars.JAXE_QUICKSAVE -eq '1') -eq ($saved -notin 116,117)) "VISE collision handling for $saved"
    }
    [IO.File]::WriteAllText("$ViseDir\version.txt", 'v1.2.3')
    Assert-Vise ((Get-ViseInfo $true) -match 'menu key: VK 222;') 'Do not assume the key list for a different version'
    [IO.File]::WriteAllText($path, '{"ui":{"toggle_vk":"private"}}')
    Assert-Vise ((Get-ViseInfo $true) -match 'menu key: unknown;') 'Do not echo arbitrary profile data'
    foreach ($off in 'Mods','Multiplayer','_Bench') {
        $blocked = $settings.Clone()
        $blocked[$off] = if ($off -eq 'Mods') { 'Off' } else { 'On' }
        $vars = @{JAXE_QUICKSAVE='1'}
        Set-StoryQuicksave $vars $blocked $false
        Assert-Vise (!$vars.JAXE_QUICKSAVE) "No story actions with $off"
    }
    foreach ($vars in @(@{JAXE_QUICKSAVE='0'},@{JAXE_INPUT_SCRIPT='tune'},@{JAXE_NO_MODS='1'})) {
        Set-StoryQuicksave $vars $settings $false
        Assert-Vise ($vars.JAXE_QUICKSAVE -ne '1') 'Respect opt-out, scripted runs and disabled mods'
    }
    $json = '{"ui":{"theme":4},"bookmarks":[{"name":"Lookout"}],"future":1234567890123456789}'
    [IO.File]::WriteAllText($path, $json)
    Initialize-ViseMenuKey
    Assert-Vise ([IO.File]::ReadAllText($path) -ceq $json.Replace('"theme"', '"toggle_vk":45,"theme"')) 'Only add the missing field'
    foreach ($json in '{"ui": { }}','{"theme":3}','{}') {
        [IO.File]::WriteAllText($path, $json)
        Initialize-ViseMenuKey
        Assert-Vise ((Read-ViseMenuProfile $path).Toggle.Value -eq 45) "Partial settings $json"
    }
    foreach ($json in '{"toggle_vk":45,"theme":2}', '{"ui":', '{"ui":null}', '{"ui":"bad"}', '[]', '', ('x' * 524289)) {
        [IO.File]::WriteAllText($path, $json)
        Initialize-ViseMenuKey
        Assert-Vise ([IO.File]::ReadAllText($path) -ceq $json) 'Keep legacy bindings and invalid files unchanged'
    }
    [IO.File]::WriteAllText($path, '{"ui":{"toggle_vk":45}}')
    $locked = [IO.File]::Open($path, 'Open', 'Read', 'None')
    try {
        Assert-Vise ((Set-Vise $true) -eq $true) 'Locked menu profile must not prevent Play'
        Assert-Vise ((Get-ViseInfo $true) -match 'menu key: unknown;') 'Do not claim a locked key is Insert'
        $vars = @{}
        Set-StoryQuicksave $vars $settings $true
        Assert-Vise (!$vars.JAXE_QUICKSAVE) 'Unknown menu key must not also trigger a quickload'
        Set-StoryQuicksave $vars $settings $false
        Assert-Vise ($vars.JAXE_QUICKSAVE -eq '1') 'A disabled menu cannot conflict'
    }
    finally { $locked.Dispose() }
    [void](Set-Vise $false)
    [IO.File]::WriteAllText("$ViseDir\vise-bundle.json", '{"version":"1.2.4"}')
    Assert-Vise ((Set-Vise $true) -eq $true) 'Re-enable after update'
    Assert-Vise ((Read-ViseMenuProfile $path).Toggle.Value -eq 45) 'Update must preserve saved Insert'
    Assert-Vise (!(Get-ChildItem -LiteralPath "$Bin\plugins" -Filter '*.tmp')) 'No leftover staging files'
    $s = @{ModMenu='On'}
    [IO.File]::Delete("$ViseDir\plugins\vise-menu.asi")
    Update-ViseNow
    Assert-Vise ($script:icon -eq 'Warning' -and $script:message -match 'vise-menu\.asi') 'Manual repair reported success for a missing menu'
    [IO.File]::WriteAllText("$ViseDir\plugins\vise-menu.asi", 'restored')
    Update-ViseNow
    Assert-Vise ($script:icon -ne 'Warning') 'Manual repair still warns after recovery'
    foreach ($required in $ViseNeed) {
        $src = Join-Path $ViseDir $required
        [IO.File]::Delete($src)
        Assert-Vise ((Set-Vise $true) -eq $false) "Missing required file was ignored: $required"
        Assert-Vise ($script:viseWhy.Contains([IO.Path]::GetFileName($required))) 'Name the unavailable file'
        Assert-Vise (![IO.File]::Exists("$Bin\vise_core.dll") -and ![IO.File]::Exists("$Bin\xinput1_4.dll")) 'Partial menu disabled'
        [IO.File]::WriteAllText($src, 'restored')
        Assert-Vise ((Set-Vise $true) -eq $true) "Recovered $required"
        Assert-Vise ((Read-ViseMenuProfile $path).Toggle.Value -eq 45) 'Recovery must preserve Insert'
    }
    'VISE defaults, version changes, saved bindings, partial profiles and failure handling passed'
} finally {
    if ([IO.Path]::GetDirectoryName($Root) -eq $env:TEMP.TrimEnd('\') -and [IO.Path]::GetFileName($Root) -match '^jaxe-vise-key-[a-f0-9]{32}$') {
        Remove-Item -LiteralPath $Root -Recurse -Force -ErrorAction SilentlyContinue
    }
}
