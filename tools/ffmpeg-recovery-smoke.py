"""PK01: isolate encoder discovery without touching the installed app or system PATH."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / 'target/release'
ENCODER = ROOT / 'packaging/windows/ffmpeg/ffmpeg.exe'
SHA = '2d8f4c580491f40599f96d851179af8b43dc2b492351efccaaaaf602ce4f51aa'


def verify_install(installer, install, bundled):
    subprocess.run([installer, '/S', '/NOINTEGRATION', f'/D={install}'], check=True, timeout=120)
    manifest = json.loads(installer.with_name(installer.name + '.files.json').read_text(encoding='utf-8-sig'))
    for item in manifest:
        path = install / item['path']
        assert hashlib.sha256(path.read_bytes()).hexdigest().lower() == item['sha256'].lower(), path
    for item in ['tools/ffmpeg.exe', 'licenses/ffmpeg-build.txt',
                 'licenses/FFmpeg-LICENSE-GPL-3.0-or-later.txt', 'licenses/libvpx-LICENSE-BSD-3-Clause.txt',
                 'licenses/libvpx-PATENTS.txt', 'licenses/hardware-notices.txt']:
        assert (install / item).is_file() == bundled, item
    print(f'{installer.name}: {len(manifest)} installed files verified')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--no-ffmpeg', type=lambda p: Path(p).resolve())
    parser.add_argument('--with-ffmpeg', type=lambda p: Path(p).resolve())
    parser.add_argument('--probe', type=lambda p: Path(p).resolve(), help='Optional external ffprobe for stream validation')
    args = parser.parse_args()
    assert hashlib.sha256(ENCODER.read_bytes()).hexdigest() == SHA
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        local = root / 'bin'
        if args.no_ffmpeg:
            verify_install(args.no_ffmpeg, local, False)
        else:
            local.mkdir()
            for name in ['animation-agent.exe', 'aa_project.dll', 'aa_audio.dll', 'aa_typography.dll', 'aa_import.dll']:
                shutil.copy2(BIN / name, local / name)
        for name in ['stage.aaproj', 'chimes.wav']:
            shutil.copy2(ROOT / 'examples' / name, root / name)
        fake_path = root / 'external ffmpeg'
        fake_path.mkdir()
        (local / 'tools').mkdir(exist_ok=True)
        env = dict(os.environ, PATH=str(fake_path), LOCALAPPDATA=tmp, APPDATA=tmp)
        output = root / 'video.mp4'
        cmd = [local / 'animation-agent.exe', 'export', root / 'stage.aaproj', output, '1', 'cpu']

        def export():
            return subprocess.run(cmd, cwd=root, env=env, timeout=120, capture_output=True)

        def verify_video(label):
            ok = export()
            assert ok.returncode == 0, ok.stderr
            video = output.read_bytes()
            assert video[4:8] == b'ftyp' and b'avc1' in video and b'mp4a' in video and b'mdat' in video
            if args.probe:
                report = subprocess.check_output([args.probe, '-v', 'error', '-count_packets',
                                                  '-show_streams', '-of', 'json', output], timeout=60)
                codecs = {stream['codec_name'] for stream in json.loads(report)['streams']
                          if int(stream.get('nb_read_packets', 0)) > 0}
                assert {'aac', 'h264'} <= codecs, codecs
            print(f'{label}: H.264/AAC MP4, {len(video)} bytes')
            output.unlink()

        missing = export()
        assert missing.returncode and '未找到 FFmpeg'.encode() in missing.stderr, missing.stderr
        assert not output.exists()
        print(missing.stderr.decode('utf8').strip())
        for folder in [fake_path, local / 'tools']:
            restored = shutil.copy2(ENCODER, folder / 'ffmpeg.exe')
            verify_video(folder.name)
            Path(restored).unlink()
        if args.with_ffmpeg:
            complete = root / 'complete'
            verify_install(args.with_ffmpeg, complete, True)
            cmd[0] = complete / 'animation-agent.exe'
            verify_video('bundled edition, no PATH encoder')


if __name__ == '__main__':
    main()
