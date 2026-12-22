# Run after cargo test --release --locked -p animation-agent --lib.
param([int]$Rounds = 5, [string]$TestExe)
$ErrorActionPreference = 'Stop'
$dir = Join-Path $PSScriptRoot '../target'
if (!$TestExe) {
    $TestExe = (Get-ChildItem "$dir/release/deps/aa_core-*.exe" | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
}
$start = Get-Date
$out = New-Item -ItemType Directory -Path (Join-Path $dir ('gpu-check-' + $start.ToString('yyyyMMdd-HHmmss')))
Get-CimInstance Win32_VideoController | Select-Object Name,DriverVersion | Out-File "$out/driver.txt"
$filters = @('tests::render::','render::preview::tests::','render::stage::','feedback::composite::cases::real_png','storyboard::tests::gpu_poster','render::offscreen::tests::','gpu_nested_mask','psd::tests::blend_keys')
$failed = $false
for ($i=0; $i -le $Rounds; $i++) {
    $n = if ($i) {8} else {1}
    $file = "$out/round-$i.log"
    & $TestExe @filters "--test-threads=$n" *> $file
    $code = $LASTEXITCODE
    $summary = (Select-String -Path $file -Pattern 'test result:').Line
    "round=$i threads=$n exit=$code $summary" | Tee-Object -Append -FilePath "$out/results.txt"
    if ($code -ne 0 -or $summary -notmatch 'ok\. [1-9]') { $failed = $true }
}
Get-WinEvent -FilterHashtable @{LogName='Application';Id=1000;StartTime=$start} -ErrorAction SilentlyContinue | Where-Object Message -Match 'aa_core|vulkan-1' | Format-List TimeCreated,Message | Out-File "$out/events.txt"
Write-Output $out.FullName
if ($failed) {throw 'GPU test failures; inspect round logs.'}
