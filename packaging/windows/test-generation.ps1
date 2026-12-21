# Verify a smoke-only workbench against the installed editor and production Agent DLL.
param([Parameter(Mandatory)][string]$Installer)
$ErrorActionPreference='Stop'
$root=(Resolve-Path "$PSScriptRoot/../..").Path
$installerPath=(Resolve-Path -LiteralPath $Installer).Path
$work=Join-Path $root ('target/sp06-'+[guid]::NewGuid())
$dest=Join-Path $work 'installed'
$vars='SP05_DELIVERY_DIR','SP05_SCREENPLAY_EXE','SP06_EDITOR','LOCALAPPDATA'
$old=@{}
foreach ($key in $vars) { $old[$key]=[Environment]::GetEnvironmentVariable($key) }
New-Item -ItemType Directory -Path $work | Out-Null
Write-Host "SP06 evidence: $work"
Push-Location $root
try {
    $p=Start-Process -FilePath $installerPath -ArgumentList "/S /NOINTEGRATION /D=$dest" -WindowStyle Hidden -PassThru -Wait
    if ($p.ExitCode) { throw 'Installation failed' }
    $env:SP05_DELIVERY_DIR=Join-Path $work 'results'
    $env:SP06_EDITOR=Join-Path $dest 'animation-agent.exe'
    $testTarget=Join-Path $work 'test-target'
    $bin=New-Item -ItemType Directory -Path "$testTarget/release" -Force
    $env:SP05_SCREENPLAY_EXE=Join-Path $bin.FullName 'screenplay.exe'
    Copy-Item -LiteralPath "$dest/aa_agent.dll" -Destination $bin.FullName
    $before=(Get-FileHash "$dest/screenplay.exe").Hash
    try {
        cargo test --offline --locked --release --target-dir $testTarget -p screenplay --features smoke-sp06 --test sp05_gui_e2e sp06_editor_exit_during_generation -- --ignored --exact --nocapture
        if ($LASTEXITCODE) { throw 'Generation test failed' }
        if ((Get-FileHash "$dest/screenplay.exe").Hash -ne $before) { throw 'Installed workbench changed' }
    } finally {
        if ((Resolve-Path -LiteralPath $testTarget).Path -eq "$work\test-target" -and
            (Split-Path $work -Parent) -eq "$root\target" -and !(Get-Item $testTarget).LinkType -and !(Get-Item $work).LinkType) {
            cargo clean --offline --target-dir $testTarget
        }
    }
} finally {
    foreach ($key in $vars) { [Environment]::SetEnvironmentVariable($key,$old[$key]) }
    Pop-Location
    if (Test-Path "$dest/Uninstall.exe") {
        $p=Start-Process -FilePath "$dest/Uninstall.exe" -ArgumentList "/S _?=$dest" -WindowStyle Hidden -PassThru -Wait
        if ($p.ExitCode) { throw 'Uninstall failed' }
    }
}
