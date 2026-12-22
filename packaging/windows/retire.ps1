# Windows PowerShell 5.1. Only the installer's embedded retired payload is trusted.
param([Parameter(Mandatory)][string]$InstallDir)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\')
if (![IO.File]::Exists("$root\animation-agent.exe")) { return }
$old = Import-Csv -LiteralPath "$PSScriptRoot\retired.csv"
$folders = @{}
$matched = foreach ($item in ($old | Group-Object path)) {
    $rel = $item.Name
    if ($rel -notmatch '^(examples|effects|licenses|packaging|docs)\\[a-zA-Z0-9._\\-]+$' -or $rel.Contains('..')) { throw 'Invalid retirement entry' }
    $file = [IO.Path]::GetFullPath("$root\$rel")
    if (!$file.StartsWith("$root\",[StringComparison]::OrdinalIgnoreCase)) { throw 'Outside installation' }
    if (![IO.File]::Exists($file)) { continue }
    try {
        $p = $file
        while ($p) {
            if ([IO.File]::GetAttributes($p) -band [IO.FileAttributes]::ReparsePoint) { throw 'Link' }
            $p = [IO.Path]::GetDirectoryName($p)
        }
        $sha = [Security.Cryptography.SHA256]::Create()
        try {
            $stream = [IO.File]::OpenRead($file)
            try { $hash = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','') }
            finally { $stream.Dispose() }
        } finally { $sha.Dispose() }
        if ($item.Group.sha256 -contains $hash) { $file }
    } catch { Write-Verbose "Preserving $file" }
}
# Treat the old plug-in as one unit so editing a shader also preserves its descriptor.
$plugins = @($matched | Where-Object { $_.StartsWith("$root\effects\") })
foreach ($file in $matched) {
    if ($plugins -contains $file -and ($plugins.Count -ne 2 -or [IO.Directory]::GetFileSystemEntries([IO.Path]::GetDirectoryName($file)).Length -gt 2)) { continue }
    try {
        [IO.File]::Delete($file)
        $parent = [IO.Path]::GetDirectoryName($file)
        while ($parent -and $parent -ne $root) {
            $folders[$parent] = $true
            $parent = [IO.Path]::GetDirectoryName($parent)
        }
    } catch { Write-Verbose "Preserving $file" }
}
foreach ($dir in ($folders.Keys | Sort-Object Length -Descending)) {
    try { [IO.Directory]::Delete($dir, $false) } catch { Write-Verbose "Preserving $dir" }
}
