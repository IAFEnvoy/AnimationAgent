# Run using cargo test --release --workspace artifacts and the DLL from the installed payload.
param([Parameter(Mandatory)][string]$Folder,[Parameter(Mandatory)][string]$Work)
$ErrorActionPreference = 'Stop'
$deps = Join-Path $PSScriptRoot '../../target/release/deps'
function Probe([string]$pattern,[string]$test) {
    foreach ($file in (Get-ChildItem -Path "$deps/$pattern.exe" | Sort-Object LastWriteTime -Descending)) {
        if ((& $file.FullName --list) -contains "${test}: test") { return $file.FullName }
    }
    throw "Build the release tests first: $test"
}
$serial = 'qa09::two_episodes'
$import = 'tests::screenplay_import::qa09_import_two_accepted_episodes'
$dir = (New-Item -ItemType Directory -Path "$Work/qa09").FullName
$runner = Join-Path $dir 'serial.exe'
Copy-Item -LiteralPath (Probe 'sp05_gui_e2e-*' $serial) -Destination $runner
Copy-Item -LiteralPath "$Folder/aa_agent.dll" -Destination $dir
$editorTest = Probe 'aa_core-*' $import
$old = @{}
try {
    foreach ($key in 'QA09_CHILD','QA09_EXPORT','SP05_DELIVERY_DIR','LOCALAPPDATA') { $old[$key] = [Environment]::GetEnvironmentVariable($key) }
    $env:LOCALAPPDATA = Join-Path $dir 'isolated-config'
    $env:QA09_CHILD = '1'
    $env:QA09_EXPORT = (New-Item -ItemType Directory -Path "$dir/export").FullName
    $env:SP05_DELIVERY_DIR = $dir
    & $runner --ignored --exact $serial
    if ($LASTEXITCODE -or !(Test-Path -LiteralPath "$dir/export/ep1.aascript")) { throw 'QA09 generation failed' }
    & $editorTest --ignored --exact $import
    if ($LASTEXITCODE) { throw 'QA09 import failed' }
} finally {
    foreach ($key in $old.Keys) { [Environment]::SetEnvironmentVariable($key, $old[$key]) }
}
