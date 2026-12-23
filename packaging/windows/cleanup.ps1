# Windows PowerShell 5.1. Never enumerate projects, libraries or recovery records.
param([Parameter(Mandatory)][string]$Root,
      [ValidateSet('Cache','Layout','Examples')][string]$Mode,
      [string]$ProjectHash, [string]$AudioHash)
$ErrorActionPreference = 'Stop'
function Plain([string]$Path) {
    while ($Path) {
        if ([IO.File]::GetAttributes($Path) -band [IO.FileAttributes]::ReparsePoint) { return $false }
        $Path = [IO.Path]::GetDirectoryName($Path)
    }
    return $true
}
$Root = [IO.Path]::GetFullPath($Root)
if (![IO.Directory]::Exists($Root) -or !(Plain $Root)) { return }
if ($Mode -eq 'Examples') {
    # Preserve the pair together if either was edited or is missing.
    $pair = @{'stage.aaproj'=$ProjectHash; 'chimes.wav'=$AudioHash}
    foreach ($name in $pair.Keys) {
        $path = Join-Path $Root $name
        if (![IO.File]::Exists($path) -or !(Plain $path)) { return }
        $sha = [Security.Cryptography.SHA256]::Create()
        try {
            $stream = [IO.File]::OpenRead($path)
            try { $hash = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','') }
            finally { $stream.Dispose() }
        } finally { $sha.Dispose() }
        if ($hash -ne $pair[$name]) { return }
    }
    foreach ($name in $pair.Keys) { [IO.File]::Delete((Join-Path $Root $name)) }
} elseif ($Mode -eq 'Layout') {
    $path = Join-Path $Root 'workspaces-v1.json'
    if ([IO.File]::Exists($path) -and (Plain $path)) { [IO.File]::Delete($path) }
} else {
    $patterns = @{'feedback-v1'='^[a-f0-9]{64}-[a-f0-9]{16}\.aafb$'; 'video-rgba-v1'='^[a-f0-9]{64}-[0-9]+-[0-9]+x[0-9]+\.aavp$'}
    foreach ($name in $patterns.Keys) {
        $dir = Join-Path $Root "cache\$name"
        if (![IO.Directory]::Exists($dir) -or !(Plain $dir)) { continue }
        foreach ($file in [IO.Directory]::EnumerateFiles($dir)) {
            if ([IO.Path]::GetFileName($file) -cmatch $patterns[$name] -and (Plain $file)) { [IO.File]::Delete($file) }
        }
    }
}
