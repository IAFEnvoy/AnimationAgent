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
function Expect([string]$sub,[string]$name,$expected) {
    $actual = [Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$key\Classes\$sub",$name,$null)
    if ($actual -cne $expected) { throw "$sub [$name]: expected <$expected>, got <$actual>" }
}
try {
    New-Item -ItemType Directory "$work\payload" | Out-Null
    Copy-Item "$PSScriptRoot\..\..\LICENSE" "$work\payload"
    Set-Content "$work\remove.nsh" 'Delete "$INSTDIR\LICENSE"'
    & $MakeNSIS /V2 /INPUTCHARSET UTF8 /DVERSION=0.1 /DEDITION=NoFFmpeg "/DOUTPUT=$installer" "/DPAYLOAD=$work\payload" "/DREMOVE_LIST=$work\remove.nsh" "/DAA_TEST_ROOT=$key" "$PSScriptRoot\AnimationAgent.nsi"
    if ($LASTEXITCODE) { throw 'NSIS failed' }
    Run $installer "/S /NOINTEGRATION /D=$dest"
    if ($hk.OpenSubKey($key)) { throw 'Unexpected shell integration' }
    $hk.CreateSubKey("$key\Classes\.aapack").SetValue('', 'Other.Package')
    Run $installer "/S /D=$dest"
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
    Set-Content "$dest\aa_screenplay.exe" 'legacy'
    $legacy = "$dest\effects\org.animationagent.example.softlight-1.0.0"
    New-Item -ItemType Directory -Path $legacy,"$dest\examples" | Out-Null
    Copy-Item "$PSScriptRoot\..\..\effects\soft_light\*" $legacy
    Set-Content "$dest\animation-agent.exe" 'test'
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
    Copy-Item "$PSScriptRoot\..\..\effects\soft_light\*" $legacy
    Set-Content "$legacy\effect.wgsl" 'edited'
    Run $installer "/S /D=$dest"
    if (!(Test-Path -LiteralPath "$legacy\effect.xml") -or (Get-Content "$legacy\effect.wgsl") -ne 'edited') {
        throw 'Edited plug-in must keep both its shader and descriptor'
    }
    Expect .aaproj '' $null
    Expect .anime '' $null
    Expect '.anime\OpenWithProgids' AnimationAgent.Legacy ''
    $hk.CreateSubKey("$key\Classes\.aascript").SetValue('', 'Other.Script')
    Run "$dest\Uninstall.exe" "/S _?=$dest"
    Expect .aascript '' Other.Script
    Expect .aapack '' Other.Package
    Expect '.aapack\OpenWithProgids' AnimationAgent.Package $null
    Expect 'AnimationAgent.Screenplay' '' $null
    Expect 'AnimationAgent.Legacy' '' $null
    Write-Host 'Association tests passed'
} finally {
    $hk.DeleteSubKeyTree($key,$false)
    $path = (Resolve-Path -LiteralPath $work).Path
    if ($path -eq (Join-Path ([IO.Path]::GetTempPath()) $id) -and !(Get-Item -LiteralPath $path).LinkType) {
        Remove-Item -LiteralPath $path -Recurse -Force
    }
}
