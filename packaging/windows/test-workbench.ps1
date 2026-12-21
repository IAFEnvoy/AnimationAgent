# Called by smoke.ps1 only with an isolated installation and disposable draft.
param([Parameter(Mandatory)][string]$Folder, [Parameter(Mandatory)][string]$Document)
$ErrorActionPreference='Stop'
$oldSmoke=$env:ANIMATION_AGENT_SMOKE
$children=@()
function Start-Window($name, $arguments) {
    $timer=[Diagnostics.Stopwatch]::StartNew()
    $p=Start-Process -FilePath (Join-Path $Folder $name) -ArgumentList $arguments -PassThru -WindowStyle Hidden
    $script:children+=$p
    do {
        Start-Sleep -Milliseconds 50
        $p.Refresh()
        if ($p.HasExited -or $timer.Elapsed.TotalSeconds -gt 25) { throw "$name window unavailable" }
    } until ($p.MainWindowHandle -and $p.Responding)
    Write-Host "$name responsive window $($timer.ElapsedMilliseconds) ms"
    return $p
}
function Close-Window($p) {
    if (!$p.CloseMainWindow() -or !$p.WaitForExit(15000) -or $p.ExitCode -ne 0) { throw "Close failed: $($p.Id)" }
}
function Measure-Window($p, $phase) {
    $p.Refresh()
    if ($p.HasExited -or !$p.Responding) { throw "Not responding: $phase" }
    if ($phase -like 'script*' -and $p.MainWindowTitle -notmatch '^(?!未命名剧本).+ - AnimationAgent 剧本工作台$') { throw "Missing document title: $phase" }
    Write-Host ("$phase WS={0:N1} MiB Private={1:N1} MiB" -f ($p.WorkingSet64/1MB),($p.PrivateMemorySize64/1MB))
}
try {
    $env:ANIMATION_AGENT_SMOKE=$null
    $arg='--open "'+$Document+'"'
    $writer=Start-Window screenplay.exe $arg
    Start-Sleep -Seconds 2
    Measure-Window $writer 'script solo'
    $editor=Start-Window animation-agent.exe ('desktop "'+$Folder+'\examples\stage.aaproj"')
    Start-Sleep -Seconds 3
    Measure-Window $writer 'script paired'
    Measure-Window $editor 'editor paired'
    Close-Window $editor
    Start-Sleep -Seconds 1
    Measure-Window $writer 'script after editor exit'
    Close-Window $writer
    $writer=Start-Window screenplay.exe $arg
    Start-Sleep -Seconds 2
    Measure-Window $writer 'script reopened offline'
    Close-Window $writer
} finally {
    $env:ANIMATION_AGENT_SMOKE=$oldSmoke
    foreach ($p in $children) { if (!$p.HasExited) { $p.Kill(); $p.WaitForExit() }; $p.Dispose() }
}
