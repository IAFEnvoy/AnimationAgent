# Run from any directory with PowerShell 7. All build products stay under target.
[CmdletBinding()]
param(
    [string]$MakeNSIS,
    [string]$FFmpeg,
    [string]$OrtRoot = $env:AA_ORT_ROOT,
    [ValidatePattern('^[a-zA-Z0-9-]*$')][string]$Suffix = '',
    [ValidateSet('Both','Full','Lite')]
    [string]$Variant = 'Both',
    [switch]$AuditOnly,
    [switch]$Offline
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..\..").Path
Push-Location $root
try {
    if (!$MakeNSIS -and !$AuditOnly) {
        $MakeNSIS = (Get-Command makensis.exe -ErrorAction SilentlyContinue).Source
        if (!$MakeNSIS) {
            $MakeNSIS = @(
                "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe",
                "${env:ProgramFiles(x86)}\NSIS\makensis.exe",
                "$env:ProgramFiles\NSIS\makensis.exe"
            ) | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
        }
    }
    if (!$MakeNSIS -and !$AuditOnly) { throw '找不到 NSIS 3，请通过 -MakeNSIS 指定 makensis.exe。' }
    $pinned = !$FFmpeg
    if ($pinned) {
        $FFmpeg = "$PSScriptRoot\ffmpeg\ffmpeg.exe"
        if ((Get-FileHash -LiteralPath $FFmpeg).Hash -ne '2d8f4c580491f40599f96d851179af8b43dc2b492351efccaaaaf602ce4f51aa') { throw '内置 FFmpeg 校验失败' }
    }
    $FFmpeg = (Resolve-Path -LiteralPath $FFmpeg).Path
    $encoders = & $FFmpeg -hide_banner -encoders
    if ($LASTEXITCODE -ne 0 -or !($encoders -match '\blibx264\b') -or !($encoders -match '\baac\b')) {
        throw 'FFmpeg 需要支持 libx264 和 AAC。'
    }
    if ($AuditOnly) {
        $metadata = @{target_directory=(Resolve-Path -LiteralPath "$root/target").Path}
        $modules = @('aa_agent.dll','aa_audio.dll','aa_import.dll','aa_project.dll','aa_typography.dll')
    } else {
        $flags = @('--locked')
        if ($Offline) { $flags += '--offline' }
        $metadata = cargo metadata --format-version 1 --no-deps @flags | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0) { throw '无法读取 Cargo 工作区。' }
        $version = ($metadata.packages | Where-Object name -eq 'animation-agent').version
        $hostLine = rustc -vV | Select-String '^host: x86_64-pc-windows-msvc$'
        if (!$hostLine -or $env:CARGO_BUILD_TARGET) { throw '请用 Windows x64 MSVC 主机构建，清除交叉编译目标设置。' }
        cargo build --release --workspace @flags
        if ($LASTEXITCODE -ne 0) { throw 'Release 构建失败。' }
        # Keep the standalone Glow feature set, even after a workspace build.
        cargo build --release -p screenplay @flags
        if ($LASTEXITCODE -ne 0) { throw '剧本工作台构建失败。' }
    }
    $dist = Join-Path $metadata.target_directory 'dist'
    $build = Join-Path $metadata.target_directory ('nsis-' + [guid]::NewGuid())
    $stage = Join-Path $build 'payload'
    New-Item -ItemType Directory -Force -Path $stage,$dist,"$stage\licenses","$stage\skills\animationagent-effects\references","$stage\examples" | Out-Null
    if (!$AuditOnly) { $modules = @($metadata.packages | ForEach-Object { $_.targets } | Where-Object { $_.crate_types -contains 'cdylib' } | ForEach-Object { $_.name + '.dll' }) }
    if ($modules.Count -ne 5) { throw "预期五个 cdylib，实际找到 $($modules.Count)" }
    # CPU runtime from the Windows x64 onnxruntime 1.28.0 wheel, never copy model caches.
    if (!$OrtRoot) { $OrtRoot = python -c "import importlib.util; print(next(iter(importlib.util.find_spec('onnxruntime').submodule_search_locations)))" }
    $ort = Join-Path $OrtRoot 'capi/onnxruntime.dll'
    if ((Get-FileHash -LiteralPath $ort).Hash -ne 'E23E1D0CEF90BA2F10F48056FB8276B11C7FC714D1295AA4423C5ECD7A77A013') { throw '需要固定的 ONNX Runtime CPU 1.28.0 x64 运行库，见 packaging/windows/README.md' }
    Copy-Item -LiteralPath $ort,'crates/app/data/models.json' -Destination $stage
    foreach ($binary in (@('animation-agent.exe','screenplay.exe','infer.exe') + $modules)) {
        Copy-Item -LiteralPath "$($metadata.target_directory)\release\$binary" -Destination $stage
    }
    Copy-Item -LiteralPath 'LICENSE','NOTICE','mcp.example.json' -Destination $stage
    Copy-Item -LiteralPath "$PSScriptRoot/user-guide.md" -Destination "$stage/README.md"
    New-Item -ItemType Directory -Path "$stage/docs" | Out-Null
    Copy-Item -Path "$PSScriptRoot/help/*.md" -Destination "$stage/docs"
    foreach ($skill in 'animationagent-mcp','animationagent-effects') {
        $dir = Join-Path $stage "skills/$skill"
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        Copy-Item -LiteralPath "skills/$skill/SKILL.md" -Destination $dir
    }
    Copy-Item -LiteralPath 'crates\app\src\render\plugin.wgsl' -Destination "$stage\skills\animationagent-effects\references\host.wgsl"
    foreach ($shader in 'abi2','pixel','mesh','graph') {
        Copy-Item -LiteralPath "crates\app\src\render\$shader.wgsl" -Destination "$stage\skills\animationagent-effects\references\$shader.wgsl"
    }
    Copy-Item -Recurse -LiteralPath 'skills/animationagent-effects/templates' -Destination "$stage/skills/animationagent-effects"
    python tools/check-skills.py --payload $stage
    if ($LASTEXITCODE -ne 0) { throw 'Skill 或插件模板校验失败。' }
    $notices = @{
        'RasterLottie-LICENSE-MIT.txt' = "$PSScriptRoot/RasterLottie-LICENSE-MIT.txt"
        'ORT-LICENSE-MIT.txt' = "$OrtRoot/LICENSE"
        'ORT-THIRD-PARTY-NOTICES.txt' = "$OrtRoot/ThirdPartyNotices.txt"
        'AniCraft-LICENSE-MIT.txt' = 'crates/animate-core/AniCraft-MIT.txt'
        'AniCraft-LICENSE-Apache-2.0.txt' = 'crates/animate-core/AniCraft-APACHE.txt'
        'LangChainRS-LICENSE-MIT.txt' = 'vendor/langchain_rs/LICENSE'
        'FAA-LICENSE-Apache-2.0.txt' = 'crates/app/data/LICENSE'
        'FAA-NOTICE.txt' = 'crates/app/data/NOTICE'
        'PixiGlow-LICENSE-MIT.txt' = 'crates/app/data/calibration/LICENSE-glow'
        'PixiMotionBlur-LICENSE-MIT.txt' = 'crates/app/data/calibration/LICENSE-motion-blur'
    }
    foreach ($item in $notices.GetEnumerator()) {
        Copy-Item -LiteralPath $item.Value -Destination "$stage/licenses/$($item.Key)"
    }
    # Ship only the editable welcome project and its audio, not QA fixtures.
    Copy-Item -LiteralPath 'examples/stage.aaproj','examples/chimes.wav' -Destination "$stage/examples"
    foreach ($file in Get-ChildItem -LiteralPath 'effects' -File -Recurse) {
        if ($file.Name -match '\.(lock|tmp|bak|aaproj\.open)$') { continue }
        $dest = Join-Path $stage ([IO.Path]::GetRelativePath($root,$file.FullName))
        New-Item -ItemType Directory -Force -Path (Split-Path $dest) | Out-Null
        Copy-Item -LiteralPath $file.FullName -Destination $dest
    }
    New-Item -ItemType Directory -Path "$stage\tools" | Out-Null
    $licenseName = if ($pinned) { 'FFmpeg-LICENSE-GPL-3.0-or-later.txt' } else { 'FFmpeg-LICENSE.txt' }
    $license = Join-Path "$stage/licenses" $licenseName
    Copy-Item -LiteralPath $FFmpeg -Destination "$stage\tools\ffmpeg.exe"
    & $FFmpeg -version | Set-Content -Encoding utf8 "$stage\licenses\ffmpeg-build.txt"
    if ($pinned) {
        Copy-Item -LiteralPath "$PSScriptRoot/ffmpeg/libvpx-LICENSE.txt" -Destination "$stage/licenses/libvpx-LICENSE-BSD-3-Clause.txt"
        foreach ($notice in 'libvpx-PATENTS.txt','hardware-notices.txt') {
            Copy-Item -LiteralPath "$PSScriptRoot\ffmpeg\$notice" -Destination "$stage\licenses"
        }
        Get-Content -LiteralPath "$PSScriptRoot\ffmpeg\versions.txt" | Add-Content -Encoding utf8 "$stage\licenses\ffmpeg-build.txt"
    }
    & $FFmpeg -hide_banner -L | Set-Content -Encoding utf8 $license
    if ($LASTEXITCODE -ne 0) { throw 'FFmpeg 许可读取失败' }
    if ($pinned) {
        Get-Content -Raw -LiteralPath "$PSScriptRoot/COPYING.GPLv3" | Add-Content -Encoding utf8 $license
    } else {
        Copy-Item -LiteralPath "$PSScriptRoot/COPYING.GPLv3" -Destination "$stage/licenses/GNU-LICENSE-GPL-3.0.txt"
    }
    # Build Lite first, then add the optional fonts to the same payload.
    foreach ($edition in 'Lite','Full') {
        if ($Variant -ne 'Both' -and $Variant -ne $edition) { continue }
        $editionSuffix = '-lite'
        if ($edition -eq 'Full') {
            $editionSuffix = ''
            New-Item -ItemType Directory -Path "$stage/fonts" | Out-Null
            foreach ($font in 'LXGWWenKai','MaShanZheng','ZCOOLQingKeHuangYou') {
                Copy-Item -LiteralPath "fonts/$font-Regular.ttf" -Destination "$stage/fonts"
                Copy-Item -LiteralPath "fonts/$font-LICENSE-OFL-1.1.txt" -Destination "$stage/licenses"
            }
        }
        $remove = Join-Path $build 'remove.nsh'
        $output = Join-Path $dist "AnimationAgent-$version-windows-x64$editionSuffix$Suffix-setup.exe"
        $files = Get-ChildItem -LiteralPath $stage -Recurse -File
        $projectHash = (Get-FileHash -LiteralPath "$stage/examples/stage.aaproj").Hash
        $audioHash = (Get-FileHash -LiteralPath "$stage/examples/chimes.wav").Hash
        $lines = foreach ($file in $files) {
            if ($file.DirectoryName -eq (Join-Path $stage 'examples')) { continue }
            $rel = [IO.Path]::GetRelativePath($stage,$file.FullName).Replace('$','$$')
            'Delete "$INSTDIR\' + $rel + '"'
        }
        $lines += foreach ($folder in Get-ChildItem -LiteralPath $stage -Recurse -Directory | Sort-Object { $_.FullName.Length } -Descending) {
            'RMDir "$INSTDIR\' + [IO.Path]::GetRelativePath($stage,$folder.FullName).Replace('$','$$') + '"'
        }
        $lines | Set-Content -Encoding utf8BOM -LiteralPath $remove
        $auditFlags = @()
        if (!$pinned) { $auditFlags += '--custom-media' }
        python -B "$PSScriptRoot/audit-release.py" $stage --edition $edition @auditFlags
        if ($LASTEXITCODE) { throw '安装包内容审计失败' }
        if ($AuditOnly) { continue }
        & $MakeNSIS /V2 /INPUTCHARSET UTF8 "/DAA_PROJECT_HASH=$projectHash" "/DAA_AUDIO_HASH=$audioHash" "/DVERSION=$version" "/DEDITION=$edition" "/DOUTPUT=$output" "/DPAYLOAD=$stage" "/DREMOVE_LIST=$remove" "$PSScriptRoot\AnimationAgent.nsi"
        if ($LASTEXITCODE -ne 0) { throw 'NSIS 打包失败。' }
        $files | ForEach-Object {
            [PSCustomObject]@{path=[IO.Path]::GetRelativePath($stage,$_.FullName); sha256=(Get-FileHash -LiteralPath $_.FullName).Hash}
        } | ConvertTo-Json | Set-Content -LiteralPath "$output.files.json" -Encoding utf8
        Get-FileHash -LiteralPath $output,"$output.files.json" | ForEach-Object {
            "$($_.Hash)  $([IO.Path]::GetFileName($_.Path))"
        } | Set-Content -LiteralPath "$output.sha256" -Encoding ascii
        Write-Host "打包完成 $output ($($files.Count) 个文件)"
    }
} finally {
    if ($build -and (Test-Path -LiteralPath $build)) {
        $full = (Resolve-Path -LiteralPath $build).Path
        if ((Split-Path $full) -eq $metadata.target_directory -and (Split-Path $full -Leaf) -match '^nsis-[0-9a-f-]{36}$') {
            Remove-Item -LiteralPath $full -Force -Recurse
        }
    }
    Pop-Location
}
