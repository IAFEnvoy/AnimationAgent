param([Parameter(Mandatory)][int]$ProcessId,[Parameter(Mandatory)][string]$OutFile,[int]$Seconds=30,[int]$IntervalMs=250)
$ErrorActionPreference='Stop'
if ($Seconds -lt 1 -or $IntervalMs -lt 50) {throw 'Invalid sampling interval'}
$p=Get-Process -Id $ProcessId
$timer=[Diagnostics.Stopwatch]::StartNew()
$rows=while (!$p.HasExited) {
 $p.Refresh()
 try {
  [pscustomobject]@{pid=$ProcessId;elapsed_ms=$timer.ElapsedMilliseconds;cpu_ms=$p.TotalProcessorTime.TotalMilliseconds;working_set_bytes=$p.WorkingSet64;private_bytes=$p.PrivateMemorySize64;threads=$p.Threads.Count;handles=$p.HandleCount}
 } catch {if(!$p.HasExited){throw};break}
 if ($timer.Elapsed.TotalSeconds -ge $Seconds){break}
 Start-Sleep -Milliseconds $IntervalMs
}
$rows | Export-Csv -LiteralPath $OutFile -NoClobber -Encoding utf8

