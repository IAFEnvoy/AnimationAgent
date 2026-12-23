# PowerShell 7. Exercise the actual NSIS sections against a disposable HKCU subtree.
param([string]$MakeNSIS = "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe")
$ErrorActionPreference = 'Stop'
$id = 'aa-assoc-' + [guid]::NewGuid()
$key = "Software\$id"
$hk = [Microsoft.Win32.Registry]::CurrentUser
$work = (New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) $id)).FullName
$dest = "$work\安装 test"
$installer = "$work\aa-association-test.exe"
function Run([string]$exe,[string]$arguments) {
    $p = Start-Process -WindowStyle Hidden -FilePath $exe -ArgumentList $arguments -PassThru -Wait
    if ($p.ExitCode) { throw "$exe returned $($p.ExitCode)" }
}
function CheckDesktop([bool]$editor,[bool]$scriptLink) {
    $shell=New-Object -ComObject WScript.Shell
    foreach ($name in 'AnimationAgent','AnimationAgent Script') {
        $file="$dest\test-desktop\$name.lnk"
        $expected=if($name -eq 'AnimationAgent'){$editor}else{$scriptLink}
        if ((Test-Path -LiteralPath $file) -ne $expected) {throw "Unexpected shortcut state: $name"}
        if ($expected) {
            $exe=if($name -eq 'AnimationAgent'){'animation-agent.exe'}else{'screenplay.exe'}
            if ($shell.CreateShortcut($file).TargetPath -ne "$dest\$exe") {throw "Bad target: $name"}
        }
    }
}
function Expect([string]$sub,[string]$name,$expected) {
    $actual = [Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$key\Classes\$sub",$name,$null)
    if ($actual -cne $expected) { throw "$sub [$name]: expected <$expected>, got <$actual>" }
}
function Write-LegacyPlugin {
    # Frozen retirement fixture, not today's effect API.
    $xml = @'
<effect api="3" kind="graph" id="org.animationagent.example.softlight" name="柔光 · 子图示例" version="1.0.0" editable="true">
  <pass id="soft" inputs="source" scale="0.25" op="4" amount="0.85" group="柔光"/>
  <pass id="mix" inputs="source,soft" op="1" amount="0.65" group="柔光"/>
</effect>
'@
    [IO.File]::WriteAllText("$legacy\effect.xml", $xml.Replace("`r",'')+"`n")
    Copy-Item "$PSScriptRoot\..\..\effects\soft_light\effect.wgsl" $legacy
}
try {
    New-Item -ItemType Directory "$work\payload" | Out-Null
    Copy-Item "$PSScriptRoot\..\..\LICENSE" "$work\payload"
    New-Item -ItemType Directory "$work\payload\examples" | Out-Null
    Set-Content "$work\payload\examples\stage.aaproj" 'original'
    Set-Content "$work\payload\examples\chimes.wav" 'audio'
    $projectHash=(Get-FileHash "$work\payload\examples\stage.aaproj").Hash
    $audioHash=(Get-FileHash "$work\payload\examples\chimes.wav").Hash
    Set-Content "$work\remove.nsh" 'Delete "$INSTDIR\LICENSE"'
    & $MakeNSIS /V2 /INPUTCHARSET UTF8 "/DAA_PROJECT_HASH=$projectHash" "/DAA_AUDIO_HASH=$audioHash" /DVERSION=0.1 /DEDITION=Lite "/DOUTPUT=$installer" "/DPAYLOAD=$work\payload" "/DREMOVE_LIST=$work\remove.nsh" "/DAA_TEST_ROOT=$key" "$PSScriptRoot\AnimationAgent.nsi"
    if ($LASTEXITCODE) { throw 'NSIS failed' }
    Run $installer "/S /NOINTEGRATION /D=$dest"
    CheckDesktop $false $false
    if ($hk.OpenSubKey($key)) { throw 'Unexpected shell integration' }
    $hk.CreateSubKey("$key\Classes\.aapack").SetValue('', 'Other.Package')
    Run $installer "/S /D=$dest"
    CheckDesktop $true $false
    Run $installer "/S /DESKTOP=1 /SCRIPTDESKTOP=1 /D=$dest"
    CheckDesktop $true $true
    Run $installer "/S /DESKTOP=0 /SCRIPTDESKTOP=1 /D=$dest"
    CheckDesktop $false $true
    Run $installer "/S /D=$dest"
    CheckDesktop $false $true
    Expect .aaproj '' AnimationAgent.Project
    Expect .aascript '' AnimationAgent.Screenplay
    Expect .aapack '' Other.Package
    Expect '.aapack\OpenWithProgids' AnimationAgent.Package ''
    Expect 'AnimationAgent.Project\shell\open\command' '' "`"$dest\animation-agent.exe`" desktop `"%1`""
    Expect 'AnimationAgent.Screenplay\shell\open\command' '' "`"$dest\screenplay.exe`" --open `"%1`""
    Expect 'AnimationAgent.Legacy' '' $null
    $prefs=$hk.CreateSubKey("$key\Install")
    $prefs.SetValue('Associate.anime',1)
    $prefs.SetValue('Associate.aaproj',0)
    $prefs.Close()
    Set-Content "$dest\examples\stage.aaproj" 'personal'
    Set-Content "$dest\aa_screenplay.exe" 'legacy'
    $legacy = "$dest\effects\org.animationagent.example.softlight-1.0.0"
    New-Item -ItemType Directory -Path $legacy | Out-Null
    Write-LegacyPlugin
    Set-Content "$dest\animation-agent.exe" 'test'
    $lock=[IO.File]::Open("$dest\animation-agent.exe",'Open','Read','None')
    try {
        $busy=Start-Process -WindowStyle Hidden -FilePath $installer -ArgumentList "/S /D=$dest" -Wait -PassThru
        if ($busy.ExitCode -ne 3 -or !(Test-Path -LiteralPath "$dest\aa_screenplay.exe")) { throw "Busy install was not blocked: $($busy.ExitCode)" }
    } finally { $lock.Dispose() }
    Set-Content "$dest\examples\feedback.aaproj" 'edited'
    New-Item -ItemType Directory -Path "$dest\docs\effects" | Out-Null
    Copy-Item "$PSScriptRoot\..\..\crates\app\src\render\plugin.wgsl" "$dest\docs\effects\host.wgsl"
    Set-Content "$dest\docs\TODO.md" 'my notes'
    Set-Content "$dest\aa_infer.exe" 'legacy'
    Run $installer "/S /D=$dest"
    if (Test-Path -LiteralPath "$dest\aa_screenplay.exe","$dest\aa_infer.exe" | Where-Object { $_ }) { throw 'Legacy executables left on upgrade' }
    if ((Test-Path -LiteralPath "$dest\docs\effects") -or (Get-Content "$dest\docs\TODO.md") -ne 'my notes') { throw 'Legacy docs retirement failed' }
    if (Test-Path -LiteralPath $legacy) { throw 'Old plug-in was not retired' }
    if ((Get-Content "$dest\examples\feedback.aaproj") -ne 'edited') { throw 'Edited example lost' }
    New-Item -ItemType Directory -Path $legacy | Out-Null
    Write-LegacyPlugin
    Set-Content "$legacy\effect.wgsl" 'edited'
    Run $installer "/S /D=$dest"
    if (!(Test-Path -LiteralPath "$legacy\effect.xml") -or (Get-Content "$legacy\effect.wgsl") -ne 'edited') {
        throw 'Edited plug-in must keep both its shader and descriptor'
    }
    Expect .aaproj '' $null
    Expect .anime '' $null
    Expect '.anime\OpenWithProgids' AnimationAgent.Legacy ''
    $hk.CreateSubKey("$key\Classes\.aascript").SetValue('', 'Other.Script')
    $profileRoot="$dest\test-profile"
    $cache="$profileRoot\cache\video-rgba-v1"
    New-Item -ItemType Directory $cache,"$profileRoot\library-v1","$profileRoot\recovery-v1" | Out-Null
    $proxy=Join-Path $cache (('a'*64)+'-3-320x180.aavp')
    $layout="$profileRoot\workspaces-v1.json"
    $keep=@("$cache\mine.aavp","$profileRoot\library-v1\catalog.sqlite","$profileRoot\recovery-v1\test.pending")
    foreach ($file in ($keep + @($proxy,$layout))) { Set-Content -LiteralPath $file 'keep' }
    Run "$dest\Uninstall.exe" "/S _?=$dest"
    CheckDesktop $false $false
    Expect .aascript '' Other.Script
    Expect .aapack '' Other.Package
    Expect '.aapack\OpenWithProgids' AnimationAgent.Package $null
    Expect 'AnimationAgent.Screenplay' '' $null
    Expect 'AnimationAgent.Legacy' '' $null
    if ((Get-Content "$dest\examples\stage.aaproj") -ne 'personal') { throw 'Edited project lost' }
    foreach ($file in ($keep + @($proxy,$layout))) { if (!(Test-Path -LiteralPath $file)) { throw "Default uninstall lost $file" } }
    Copy-Item "$work\payload\examples\stage.aaproj" "$dest\examples\stage.aaproj" -Force
    Run $installer "/S /D=$dest"
    if ((Get-FileHash "$dest\examples\stage.aaproj").Hash -ne $projectHash -or (Get-FileHash "$dest\examples\chimes.wav").Hash -ne $audioHash) {throw 'Pre-uninstall example mismatch'}
    $hk.CreateSubKey("$key\Classes\AnimationAgent.Project\shell\open\command").SetValue('', 'Other.Command')
    Run "$dest\Uninstall.exe" "/S /CLEARCACHE /RESETLAYOUT _?=$dest"
    Expect 'AnimationAgent.Project\shell\open\command' '' 'Other.Command'
    foreach ($file in $keep) { if (!(Test-Path -LiteralPath $file)) { throw "Optional cleanup lost $file" } }
    foreach ($file in $proxy,$layout,"$dest\examples\stage.aaproj","$dest\examples\chimes.wav") {
        if (Test-Path -LiteralPath $file) { throw "Cleanup failed: $file" }
    }
    Write-Host 'Association, upgrade, profile retention and cleanup tests passed'
} finally {
    $hk.DeleteSubKeyTree($key,$false)
    $path = (Resolve-Path -LiteralPath $work).Path
    if ($path -eq (Join-Path ([IO.Path]::GetTempPath()) $id) -and !(Get-Item -LiteralPath $path).LinkType) {
        Remove-Item -LiteralPath $path -Recurse -Force
    }
}
