# Verify the offline Win64 media profile, without searching PATH for another decoder.
param([string]$Exe = "$PSScriptRoot/ffmpeg/ffmpeg.exe", [string]$CoreTests)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path -LiteralPath $Exe).Path
function Check-List($option, $names) {
    $lines = & $Exe -hide_banner $option | Out-String
    if ($LASTEXITCODE) { throw "Cannot query $option" }
    foreach ($n in $names) {
        if ($lines -notmatch "(?m)^\s*\S+\s+$([regex]::Escape($n))\s") { throw "Missing $option $n" }
    }
}
Check-List '-encoders' @('libx264','libx265','prores_ks','h264_qsv','h264_amf','h264_nvenc','aac','rawvideo')
Check-List '-decoders' @('libvpx','libvpx-vp9','prores','h264','hevc','mpeg4','mjpeg','rawvideo','pcm_f32le')
Check-List '-decoders' @('aac','aac_latm','mp3float','opus','vorbis','flac','alac','ac3','eac3','pcm_s16le','pcm_s24le','pcm_s32le')
Check-List '-encoders' @('pcm_f32le','pcm_s16le')
Check-List '-muxers' @('f32le','wav')
Check-List '-filters' @('aresample','aformat','pan','atempo','afade','volume','asetpts')
Check-List '-filters' @('fps','tpad','scale','transpose','hflip','vflip')
$protocols = (& $Exe -hide_banner -protocols | Where-Object { $_ -match '^\s+\S' } | ForEach-Object { $_.Trim() } | Sort-Object -Unique) -join ','
if ($protocols -ne 'file,pipe') {throw "Unexpected protocols: $protocols"}
$version = & $Exe -version | Out-String
if ($version -match '--enable-nonfree' -or $version -notmatch '--disable-network') {throw 'Unexpected configure flags'}
if ((& $Exe -hide_banner -L | Out-String) -notmatch 'either version 3') {throw 'Unexpected license'}
$dir = [IO.Directory]::CreateTempSubdirectory('aa-media-').FullName
try {
    [IO.File]::WriteAllBytes("$dir/video.raw", [byte[]]::new(64*64*4*8))
    foreach ($job in @('libx264 yuv420p mp4','libx265 yuv420p10le mp4','prores_ks yuv422p10le mov')) {
        $codec,$pix,$ext = $job.Split(' ')
        $out = "$dir/$codec.$ext"
        & $Exe -nostdin -v error -f rawvideo -pix_fmt rgba -s 64x64 -r 30 -i "$dir/video.raw" -c:v $codec -pix_fmt $pix $out
        if ($LASTEXITCODE) {throw "$codec encode failed"}
        & $Exe -nostdin -v error -i $out -c:v rawvideo -pix_fmt rgba -f rawvideo "$out.raw"
        if ($LASTEXITCODE -or (Get-Item "$out.raw").Length -ne 131072) {throw "$codec decode failed"}
        Write-Host "$codec round-trip OK"
    }
    foreach ($fixture in @('tone.mp4','opus.webm')) {
        $source = "$PSScriptRoot/../../crates/app/src/audio/fixtures/$fixture"
        & $Exe -nostdin -v error -i $source -vn -af 'aresample=48000:async=1:first_pts=0,aformat=channel_layouts=mono|stereo,pan=stereo|FL=FL+FC|FR=FR+FC' -f f32le "$dir/$fixture.pcm"
        if ($LASTEXITCODE -or (Get-Item "$dir/$fixture.pcm").Length -lt 3840) {throw "$fixture audio decode failed"}
        Write-Host "$fixture stereo PCM OK"
    }
    if ($CoreTests) {
        $prevExe, $prevBundle = $env:AA_EXT05_FFMPEG, $env:AA_EXT05_BUNDLED
        $env:AA_EXT05_FFMPEG = $Exe
        $env:AA_EXT05_BUNDLED = $null
        try {
            & $CoreTests --ignored actual_alpha_and_seeking_with_ffmpeg --test-threads=1
            if ($LASTEXITCODE) {throw 'Video fixture test failed'}
        } finally {
            $env:AA_EXT05_FFMPEG, $env:AA_EXT05_BUNDLED = $prevExe, $prevBundle
        }
    }
} finally {
    Get-ChildItem -LiteralPath $dir -File | Remove-Item
    Remove-Item -LiteralPath $dir
}
