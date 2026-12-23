# PowerShell 7. Test the installer without registering a second copy of the app.
param([Parameter(Mandatory)][string]$Installer, [string]$ScriptFixture, [switch]$Serial)
$ErrorActionPreference='Stop'
$Installer=(Resolve-Path -LiteralPath $Installer).Path
if (Test-Path -LiteralPath "$Installer.sha256") {
    $checks = @(Get-Content -LiteralPath "$Installer.sha256")
    $index = 0
    foreach ($file in $Installer,"$Installer.files.json") {
        $expected = (Get-FileHash -LiteralPath $file).Hash + '  ' + [IO.Path]::GetFileName($file)
        if ($checks.Count -ne 2 -or $checks[$index++] -ne $expected) { throw "发行文件校验失败 $file" }
    }
}
$manifest=Get-Content -Raw -LiteralPath "$Installer.files.json" | ConvertFrom-Json
$work=Join-Path ([IO.Path]::GetFullPath([IO.Path]::GetTempPath())) ('aa-test-'+[guid]::NewGuid())
$dest=Join-Path $work '安装 test'
New-Item -ItemType Directory -Path $work | Out-Null
function Invoke-CheckedProcess([string]$exe,[string]$arguments) {
    $process=Start-Process -FilePath $exe -ArgumentList $arguments -Wait -PassThru -WindowStyle Hidden
    if ($process.ExitCode -ne 0) { throw "$exe 返回 $($process.ExitCode)" }
}
$local=$env:LOCALAPPDATA
$smoke=$env:ANIMATION_AGENT_SMOKE
$originalPath=$env:Path
try {
    Invoke-CheckedProcess $Installer "/S /NOINTEGRATION /D=$dest"
    $edition = if ([IO.Path]::GetFileName($Installer) -match '-x64-lite-') { 'Lite' } else { 'Full' }
    $auditFlags = @()
    if (Test-Path -LiteralPath "$dest/licenses/FFmpeg-LICENSE.txt") { $auditFlags += '--custom-media' }
    python -B "$PSScriptRoot/audit-release.py" $dest --edition $edition --manifest "$Installer.files.json" @auditFlags
    if ($LASTEXITCODE) { throw '安装目录审计失败' }
    if ([IO.Path]::GetFileName($Installer) -match '-x64-lite-') {
        if ((Test-Path -LiteralPath "$dest/fonts") -or (Get-ChildItem -LiteralPath "$dest/licenses" -Filter '*-LICENSE-OFL-1.1.txt')) {
            throw '精简版不应携带字体或字体许可'
        }
    } else {
        if (@(Get-ChildItem -LiteralPath "$dest/fonts" -File).Count -ne 3) { throw '字体数量异常' }
        foreach ($font in 'LXGWWenKai','MaShanZheng','ZCOOLQingKeHuangYou') {
            foreach ($rel in "fonts/$font-Regular.ttf","licenses/$font-LICENSE-OFL-1.1.txt") {
                $src = Join-Path "$PSScriptRoot/../../fonts" (Split-Path $rel -Leaf)
                if ((Get-FileHash -LiteralPath $src).Hash -ne (Get-FileHash -LiteralPath "$dest/$rel").Hash) { throw "字体或授权不匹配 $rel" }
            }
        }
    }
    if (Test-Path -LiteralPath "$dest/packaging") { throw '安装目录包含构建文件夹' }
    foreach ($link in [regex]::Matches((Get-Content -Raw -LiteralPath "$dest/README.md"), '\]\(([^)]+)\)')) {
        if (!(Test-Path -LiteralPath (Join-Path $dest $link.Groups[1].Value))) { throw "帮助链接失效 $link" }
    }
    foreach ($name in 'effect.xml','effect.wgsl') {
        if (!(Test-Path -LiteralPath "$dest/effects/soft_light/$name")) { throw "柔光特效缺失 $name" }
    }
    if (!(Test-Path -LiteralPath "$dest/docs/01-start.md") -or (Test-Path -LiteralPath "$dest/docs/TODO.md")) { throw '帮助中心文件异常' }
    foreach ($skill in 'animationagent-mcp','animationagent-effects') {
        $body = Get-Content -Raw -LiteralPath "$dest/skills/$skill/SKILL.md"
        if ($body -notmatch "(?m)^name: $skill\s*$" -or $body -notmatch '(?m)^description: .+') { throw "Skill 元数据错误 $skill" }
    }
    foreach ($shader in 'host','abi2','pixel','mesh','graph') {
        if (!(Test-Path -LiteralPath "$dest/skills/animationagent-effects/references/$shader.wgsl")) { throw "缺少插件接口 $shader" }
    }
    $examples = Get-ChildItem -LiteralPath "$dest/examples" -Force | Sort-Object Name
    if (($examples.Name -join ',') -ne 'chimes.wav,stage.aaproj') { throw '示例清单不符' }
    foreach ($name in 'RasterLottie-LICENSE-MIT','FAA-LICENSE-Apache-2.0','ORT-LICENSE-MIT','LangChainRS-LICENSE-MIT',
        'AniCraft-LICENSE-MIT','AniCraft-LICENSE-Apache-2.0','PixiGlow-LICENSE-MIT','PixiMotionBlur-LICENSE-MIT') {
        if (!(Test-Path -LiteralPath "$dest/licenses/$name.txt" -PathType Leaf)) { throw "许可缺失 $name" }
    }
    foreach ($rel in 'tools\ffmpeg.exe','licenses\ffmpeg-build.txt') {
        if (!(Test-Path -LiteralPath (Join-Path $dest $rel))) { throw "安装包与预期不符 $rel" }
    }
    $ffLicenses = @(Get-ChildItem -LiteralPath "$dest/licenses" -Filter 'FFmpeg-LICENSE*.txt')
    if ($ffLicenses.Count -ne 1) { throw 'FFmpeg 许可数量错误' }
    if ($ffLicenses.Name -contains 'FFmpeg-LICENSE-GPL-3.0-or-later.txt') {
        if (!(Select-String -LiteralPath $ffLicenses[0].FullName -SimpleMatch 'END OF TERMS AND CONDITIONS' -Quiet)) { throw '缺少 GPL 正文' }
    }
    $decoder = Join-Path $dest 'tools\ffmpeg.exe'
    # Exclude external FFmpeg even when installed in System32.
    $env:Path = (($originalPath -split ';' | Where-Object {
        $_ -and !(Test-Path -LiteralPath (Join-Path $_ 'ffmpeg.exe') -PathType Leaf)
    }) -join ';')
    if (Get-Command ffmpeg.exe -CommandType Application -ErrorAction SilentlyContinue) { throw '外部 FFmpeg 未隔离' }
    Write-Host "验证编码器 $decoder"
    Write-Host "文件一致 $($manifest.Count)"
    $env:LOCALAPPDATA=Join-Path $work 'user'
    $env:ANIMATION_AGENT_SMOKE='1'
    if (@(Get-ChildItem -LiteralPath $dest -Recurse -File -Filter aa_agent.dll).Count -ne 1) { throw '共享 Agent DLL 数量错误' }
    if (Get-ChildItem -LiteralPath $dest -File -Filter 'aa_*.exe') { throw '旧版程序残留' }
    foreach ($required in 'screenplay.exe','infer.exe','onnxruntime.dll','models.json') {
        if (!(Test-Path -LiteralPath (Join-Path $dest $required) -PathType Leaf)) {throw "AI 组件缺失 $required"}
    }
    if (Get-ChildItem -LiteralPath $dest -Recurse -File | Where-Object Extension -in '.onnx','.gguf','.safetensors','.pth') { throw '安装包不应包含模型权重' }
    $hello = '{"protocol":1,"id":1,"op":"hello"}' | & "$dest/infer.exe" --rpc | ConvertFrom-Json
    if ($LASTEXITCODE -or $hello.protocol -ne 1 -or $hello.result.provider -ne 'cpu' -or
        $hello.result.adapters -notcontains 'modnet' -or $hello.result.adapters -notcontains 'vits-zh') {
        throw '标准推理包握手失败或 CPU 适配器缺失'
    }
    $devices = '{"protocol":1,"id":2,"op":"devices"}' | & "$dest/infer.exe" --rpc | ConvertFrom-Json
    if ($LASTEXITCODE -or $devices.result -notcontains 'cpu:0') { throw '标准推理包无法加载 CPU 设备' }
    Invoke-CheckedProcess (Join-Path $dest 'screenplay.exe') '--version'
    $app=Join-Path $dest 'animation-agent.exe'
    foreach ($module in 'agent','project','audio','typography','import') {
        if (!(Test-Path -LiteralPath "$dest\aa_$module.dll" -PathType Leaf)) { throw "模块缺失 $module" }
    }
    if (Test-Path -LiteralPath "$dest\aa_editor.dll") { throw "安装包包含旧编辑器 DLL" }
    if (Test-Path -LiteralPath "$dest\aa_render.dll") { throw "安装包包含旧渲染 DLL" }
    if ($Serial) { & "$PSScriptRoot/test-serial.ps1" -Folder $dest -Work $work }
    if ($ScriptFixture) {
        $doc=Join-Path $dest '我的 剧本.aascript'
        Copy-Item -LiteralPath $ScriptFixture -Destination $doc
        $hash=(Get-FileHash -LiteralPath $doc).Hash
        & "$PSScriptRoot/test-workbench.ps1" -Folder $dest -Document $doc
    }
    foreach ($name in 'alpha.webm','alpha.mov','rotated.mp4') {
        $video = Join-Path $PSScriptRoot "../../crates/app/src/engine/media/video-fixtures/$name"
        $info = & $app import-info $video | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0 -or $info.items -ne 1) { throw "内置视频解码失败 $name" }
    }
    Write-Host '随包视频解码通过：透明 WebM、MOV 和旋转 MP4'
    $fixture=(Resolve-Path -LiteralPath "$PSScriptRoot/../../examples/animate-advanced").Path
    $report=& $app import-info $fixture | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $report.scenes -ne 1 -or $report.items -ne 1) { throw 'XFL 导入失败' }
    $import=Join-Path $dest 'aa_import.dll'
    $held=Join-Path $work 'aa_import.dll'
    Move-Item -LiteralPath $import -Destination $held
    try {
        $missing=Start-Process -FilePath $app -ArgumentList ('import-info "'+$fixture+'"') -WorkingDirectory $work -Wait -PassThru -WindowStyle Hidden -RedirectStandardError "$work\missing-import.log"
        if ($missing.ExitCode -eq 0 -or !(Select-String -LiteralPath "$work\missing-import.log" -SimpleMatch 'aa_import.dll' -Quiet)) {
            throw '导入模块缺失时应报错，且不能从工作目录加载'
        }
        Invoke-CheckedProcess $app ('estimate "'+$dest+'\examples\stage.aaproj"')
    } finally {
        Move-Item -LiteralPath $held -Destination $import
    }
    $env:ANIMATION_AGENT_SMOKE='about'
    Invoke-CheckedProcess $app ('desktop "'+$dest+'\examples\stage.aaproj"')
    $env:ANIMATION_AGENT_SMOKE='menu-文件'
    Invoke-CheckedProcess $app ('desktop "'+$dest+'\examples\stage.aaproj"')
    $env:ANIMATION_AGENT_SMOKE='ai-settings'
    Invoke-CheckedProcess $app ('desktop "'+$dest+'\examples\stage.aaproj"')
    $env:ANIMATION_AGENT_SMOKE='1'
    $audio=Join-Path $dest 'aa_audio.dll'
    $voice=Join-Path $work '测试 音频.wav'
    Copy-Item -LiteralPath "$dest\examples\chimes.wav" -Destination $voice
    $info=& $app audio-info $voice | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $info.audioDurationMs -ne 5600 -or $info.pauseSegments.Count -ne 2) {
        throw '音频 DLL 解码或停顿分析失败'
    }
    $held=Join-Path $work 'aa_audio.dll'
    Move-Item -LiteralPath $audio -Destination $held
    try {
        $missing=Start-Process -FilePath $app -ArgumentList ('audio-info "'+$voice+'"') -WorkingDirectory $work -Wait -PassThru -WindowStyle Hidden -RedirectStandardError "$work\missing-audio.log"
        if ($missing.ExitCode -eq 0 -or !(Select-String -LiteralPath "$work\missing-audio.log" -SimpleMatch 'aa_audio.dll' -Quiet)) {
            throw '缺少同目录音频 DLL 时应报告文件名，不应从工作目录加载'
        }
        Invoke-CheckedProcess $app ('estimate "'+$dest+'\examples\stage.aaproj"')
    } finally {
        Move-Item -LiteralPath $held -Destination $audio
    }
    Write-Host '音频 DLL、中文路径和缺失模块处理通过'
    # Keep test-only projects outside the installed payload and the source tree.
    foreach ($file in 'group-effects.aaproj','post-feedback.aaproj','chimes.wav') {
        Copy-Item -LiteralPath "$PSScriptRoot/../../examples/$file" -Destination $work
    }
    Invoke-CheckedProcess $app ('desktop "' + $work + '\group-effects.aaproj"')
    $env:ANIMATION_AGENT_SMOKE='feedback'
    $example=Join-Path $work 'post-feedback.aaproj'
    $before=(Get-FileHash -LiteralPath $example).Hash
    Invoke-CheckedProcess $app ('desktop "' + $example + '"')
    $feedback=Join-Path $env:LOCALAPPDATA 'AnimationAgent\cache\feedback-v1'
    if (!(Get-ChildItem -LiteralPath $feedback -Filter '*.aafb' -File)) { throw '未生成反馈检查点' }
    Invoke-CheckedProcess $app ('desktop "' + $example + '"')
    if ((Get-FileHash -LiteralPath $example).Hash -ne $before) { throw '预览修改了工程' }
    Write-Host '反馈定位、窗口缩放、磁盘检查点和重开通过'
    $env:ANIMATION_AGENT_SMOKE='1'
    $dir=Join-Path $env:LOCALAPPDATA 'AnimationAgent\effects\sepia'
    New-Item -ItemType Directory -Path $dir -Force | Out-Null
    Copy-Item -Path "$dest\effects\sepia\*" -Destination $dir
    function PluginDigest([string]$dir) {
        $sha=[Security.Cryptography.IncrementalHash]::CreateHash('SHA256')
        foreach ($file in 'effect.xml','effect.wgsl') {
            $text=[IO.File]::ReadAllText((Join-Path $dir $file)).Replace([string][char]13+[char]10,[string][char]10)
            $bytes=[Text.Encoding]::UTF8.GetBytes($text)
            $sha.AppendData([BitConverter]::GetBytes([uint64]$bytes.Length))
            $sha.AppendData($bytes)
        }
        $digest=[Convert]::ToHexString($sha.GetHashAndReset()).ToLowerInvariant()
        $sha.Dispose()
        return $digest
    }
    $digest=PluginDigest $dir
    $project=Join-Path $work 'plugin.anime'
    $out=Join-Path $work 'plugin.mp4'
    @"
{"meta":{"name":"test","version":"2.0.0","fps":25,"resolution":{"w":64,"h":64}},
"episodes":[{"id":"ep","scenes":[{"id":"s","script":[{"type":"action","duration":200}],
"setup":{"camera":{"x":0,"y":0,"width":64,"height":64},"objects":[
{"type":"prop","id":"p","color":"#ff0000","width":64,"height":64,"animations":{"a":{"tracks":[
{"trackType":"effect","effectParams":{"type":"aa_plugin","pluginId":"org.animationagent.example.sepia","pluginVersion":"1.0.0","api":1,"profile":"basic","digest":"$digest","values":{"amount":1}}}
]}},"initialAnimations":[{"name":"a"}]}]}}]}]}
"@ | Set-Content -Encoding utf8 -LiteralPath $project
    $native=Join-Path $work 'plugin.aaproj'
    $shared=Join-Path $work 'plugin.aapack'
    $extract=Join-Path $work '解包'
    Invoke-CheckedProcess $app ('pack "'+$project+'" "'+$native+'"')
    Invoke-CheckedProcess $app ('share "'+$native+'" "'+$shared+'"')
    Invoke-CheckedProcess $app ('extract "'+$shared+'" "'+$extract+'"')
    $restored=Join-Path $extract 'project.aaproj'
    if (!(Test-Path -LiteralPath $restored)) { throw '未解出工程文件' }
    $marker=Join-Path $dir 'disabled'
    New-Item -ItemType File -Path $marker | Out-Null
    $argsExport='export "'+$restored+'" "'+$out+'"'
    $blocked=Start-Process -FilePath $app -ArgumentList $argsExport -Wait -PassThru -WindowStyle Hidden -RedirectStandardError "$work\disabled.log"
    if ($blocked.ExitCode -eq 0 -or (Test-Path -LiteralPath $out) -or !(Select-String -LiteralPath "$work\disabled.log" -SimpleMatch 'org.animationagent.example.sepia' -Quiet)) {
        throw '停用依赖时应拒绝导出并指出插件 ID'
    }
    Remove-Item -LiteralPath $marker
    Invoke-CheckedProcess $app $argsExport
    Write-Host '原生工程、完整分享、解包和缺失依赖保护通过'
    $rgb=Join-Path $work 'frame.rgb'
    Invoke-CheckedProcess $decoder ('-v error -i "'+$out+'" -frames:v 1 -f rawvideo -pix_fmt rgb24 "'+$rgb+'"')
    $frame=[IO.File]::ReadAllBytes($rgb)
    if ($frame.Length -ne 12288 -or [Math]::Abs($frame[0]-100) -gt 6 -or [Math]::Abs($frame[1]-89) -gt 6 -or [Math]::Abs($frame[2]-69) -gt 6) { throw "插件导出颜色错误 $($frame[0..2])" }
    Write-Host "外部特效导出首像素 $($frame[0..2])"
    # Exercise the actual Markdown example, not a separate fixture.
    $skill=Get-Content -Raw -LiteralPath "$dest/skills/animationagent-effects/SKILL.md"
    $gray=Join-Path $env:LOCALAPPDATA 'AnimationAgent/effects/gray_mix'
    New-Item -ItemType Directory -Path $gray | Out-Null
    foreach ($ext in 'xml','wgsl') {
        $match=[regex]::Match($skill, '(?s)```'+$ext+'\r?\n(.+?)\r?\n```')
        if (!$match.Success) { throw "缺少插件示例 $ext" }
        Set-Content -LiteralPath "$gray/effect.$ext" -Value $match.Groups[1].Value -Encoding utf8
    }
    $sample=(Get-Content -Raw -LiteralPath $project).Replace('org.animationagent.example.sepia','org.example.graymix').Replace($digest,(PluginDigest $gray))
    Set-Content -LiteralPath "$work/gray.anime" -Value $sample -Encoding utf8
    Invoke-CheckedProcess $app ('export "'+$work+'\gray.anime" "'+$work+'\gray.mp4"')
    Invoke-CheckedProcess $decoder ('-v error -i "'+$work+'\gray.mp4" -frames:v 1 -f rawvideo -pix_fmt rgb24 "'+$work+'\gray.rgb"')
    $color=[IO.File]::ReadAllBytes("$work/gray.rgb")
    if ($color.Length -ne 12288 -or ($color[0..2] | Where-Object { [Math]::Abs($_ - 54) -gt 6 })) { throw "灰度示例输出错误 $($color[0..2])" }
    Write-Host "Skill 灰度示例首像素 $($color[0..2])"
    $env:LOCALAPPDATA=$local
    $sentinel=Join-Path $dest 'user-file.txt'
    'keep' | Set-Content -LiteralPath $sentinel
    Invoke-CheckedProcess "$dest\Uninstall.exe" "/S _?=$dest"
    foreach ($item in $manifest) {
        if (Test-Path -LiteralPath (Join-Path $dest $item.path)) { throw "卸载残留 $($item.path)" }
    }
    if (!(Test-Path -LiteralPath $sentinel) -or !(Test-Path -LiteralPath "$dir\effect.xml")) { throw '用户文件丢失' }
    if ($ScriptFixture -and (Get-FileHash -LiteralPath $doc).Hash -ne $hash) { throw '剧本被修改或丢失' }
    Write-Host '安装、启动、导出、卸载和用户文件保留均通过'
} finally {
    $env:Path=$originalPath
    $env:LOCALAPPDATA=$local
    $env:ANIMATION_AGENT_SMOKE=$smoke
    $resolved=(Resolve-Path -LiteralPath $work).Path
    if ($resolved -eq $work -and (Split-Path $resolved -Leaf) -match '^aa-test-[0-9a-f-]{36}$') {
        Remove-Item -LiteralPath $resolved -Force -Recurse
    }
}
