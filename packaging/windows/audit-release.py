"""Read-only audit of an unpacked Windows payload. Python 3.11+, no external modules."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import stat
import struct

ROOT = Path(__file__).resolve().parents[2]
BINS = set('animation-agent.exe screenplay.exe infer.exe aa_agent.dll aa_audio.dll aa_import.dll aa_project.dll aa_typography.dll onnxruntime.dll tools/ffmpeg.exe'.split())
VC = set('vcruntime140.dll vcruntime140_1.dll msvcp140.dll msvcp140_1.dll'.split())
FONTS = ['LXGWWenKai', 'MaShanZheng', 'ZCOOLQingKeHuangYou']
META = {
    'LICENSE': 'LICENSE', 'NOTICE': 'NOTICE',
    'licenses/AniCraft-LICENSE-MIT.txt': 'crates/animate-core/AniCraft-MIT.txt',
    'licenses/AniCraft-LICENSE-Apache-2.0.txt': 'crates/animate-core/AniCraft-APACHE.txt',
    'licenses/RasterLottie-LICENSE-MIT.txt': 'packaging/windows/RasterLottie-LICENSE-MIT.txt',
    'licenses/LangChainRS-LICENSE-MIT.txt': 'vendor/langchain_rs/LICENSE',
    'licenses/FAA-LICENSE-Apache-2.0.txt': 'crates/app/data/LICENSE',
    'licenses/FAA-NOTICE.txt': 'crates/app/data/NOTICE',
    'licenses/PixiGlow-LICENSE-MIT.txt': 'crates/app/data/calibration/LICENSE-glow',
    'licenses/PixiMotionBlur-LICENSE-MIT.txt': 'crates/app/data/calibration/LICENSE-motion-blur',
}


def require(ok, msg):
    if not ok:
        raise ValueError(msg)


def digest(path):
    with path.open('rb') as src:
        return hashlib.file_digest(src, 'sha256').hexdigest()


def imports(path):
    """Read AMD64 PE32+ ordinary imports, without running or loading the binary."""
    data = path.read_bytes()
    def read(fmt, off):
        return struct.unpack_from('<' + fmt, data, off)
    pe, = read('I', 60)
    sig, machine, count = read('4sHH', pe)
    opt = pe + 24
    require(data[:2] == b'MZ' and sig == b'PE\0\0' and machine == 0x8664 and
            read('H', opt)[0] == 0x20b, f'Not x64 PE32+: {path}')
    sections = opt + read('H', pe + 20)[0]
    def offset(rva):
        for i in range(count):
            base, size, raw = read('III', sections + 40*i + 12)
            if base <= rva < base + size:
                return raw + rva - base
        raise ValueError(f'Invalid RVA in {path}')
    table, size = read('II', opt + 120)
    for i in range(size // 20):
        name, = read('I', offset(table + 20*i) + 12)
        if not name:
            return
        start = offset(name)
        yield data[start:data.index(b'\0', start, start+260)].decode('ascii').lower()


def audit(args):
    root = args.root.absolute()
    files = {}
    for folder, dirs, names in os.walk(root, onerror=raise_io):
        for name in dirs + names:
            path = Path(folder, name)
            info = path.lstat()
            require(not (info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT), f'Link: {path}')
            if name in dirs:
                continue
            rel = path.relative_to(root).as_posix()
            require(info.st_size and info.st_nlink == 1, f'Empty or linked: {rel}')
            files[rel] = path
    if args.manifest:
        manifest = json.loads(args.manifest.read_text(encoding='utf-8-sig'))
        expected = {row['path'].replace('\\', '/'): row['sha256'].lower() for row in manifest}
        require(len(expected) == len(manifest) and set(files) == set(expected) | {'Uninstall.exe'},
                f'Manifest mismatch: {set(files) ^ (set(expected) | {"Uninstall.exe"})}')
        for name, value in expected.items():
            require(digest(files[name]) == value, f'Hash mismatch: {name}')
        files.pop('Uninstall.exe')
    required = set('models.json mcp.example.json README.md examples/stage.aaproj examples/chimes.wav licenses/ORT-LICENSE-MIT.txt licenses/ORT-THIRD-PARTY-NOTICES.txt licenses/ffmpeg-build.txt skills/animationagent-effects/SKILL.md skills/animationagent-mcp/SKILL.md'.split())
    meta = META.copy()
    help_files = {'docs/' + f.name: f for f in (ROOT/'packaging/windows/help').glob('*.md')}
    require('docs/01-start.md' in help_files and {n for n in files if n.startswith('docs/')} == set(help_files), 'Unexpected help files')
    meta.update(help_files)
    if args.edition == 'Full':
        for font in FONTS:
            meta[f'fonts/{font}-Regular.ttf'] = f'fonts/{font}-Regular.ttf'
            meta[f'licenses/{font}-LICENSE-OFL-1.1.txt'] = f'fonts/{font}-LICENSE-OFL-1.1.txt'
    if args.custom_media:
        required.add('licenses/FFmpeg-LICENSE.txt')
        meta['licenses/GNU-LICENSE-GPL-3.0.txt'] = 'packaging/windows/COPYING.GPLv3'
    else:
        meta['tools/ffmpeg.exe'] = 'packaging/windows/ffmpeg/ffmpeg.exe'
        meta['licenses/libvpx-LICENSE-BSD-3-Clause.txt'] = 'packaging/windows/ffmpeg/libvpx-LICENSE.txt'
        for name in ['hardware-notices.txt', 'libvpx-PATENTS.txt']:
            meta['licenses/' + name] = 'packaging/windows/ffmpeg/' + name
        license_text = files['licenses/FFmpeg-LICENSE-GPL-3.0-or-later.txt'].read_text(encoding='utf-8-sig')
        require((ROOT/'packaging/windows/COPYING.GPLv3').read_text(encoding='utf8').strip() in license_text, 'GPL text missing')
        require(digest(files['tools/ffmpeg.exe']) in files['licenses/ffmpeg-build.txt'].read_text(encoding='utf-8-sig').lower(), 'FFmpeg build mismatch')
    require(not required.difference(files), f'Missing: {required.difference(files)}')
    require('MIT License' in files['licenses/ORT-LICENSE-MIT.txt'].read_text(encoding='utf-8-sig'), 'ORT license missing')
    require(files['licenses/ORT-THIRD-PARTY-NOTICES.txt'].stat().st_size > 1024, 'ORT notices incomplete')
    for name, source in meta.items():
        require(digest(files[name]) == digest(ROOT/source), f'Payload differs: {name}')
    require(digest(files['onnxruntime.dll']) == 'e23e1d0cef90ba2f10f48056fb8276b11c7fc714d1295aa4423c5ecd7a77a013', 'ORT mismatch')
    require({n for n in files if n.startswith('fonts/') or 'OFL-' in n} ==
            {n for n in meta if n.startswith('fonts/') or 'OFL-' in n}, 'Font edition mismatch')
    require({n for n in files if n.startswith('examples/')} == {'examples/stage.aaproj','examples/chimes.wav'}, 'Unexpected examples')
    for name in files:
        require(not name.startswith('packaging/') and Path(name).suffix.lower() not in
                {'.pdb','.zip','.onnx','.key','.pem','.ps1','.bat','.cmd','.py','.log','.tmp','.bak','.lock'}, f'Unexpected file: {name}')
    require({n for n in files if Path(n).suffix.lower() in {'.dll','.exe'}} == BINS, 'Unexpected executable set')
    runtime = set()
    for name in sorted(BINS):
        for dll in imports(files[name]):
            require(Path(dll).name == dll and ':' not in dll, f'Invalid import: {dll}')
            if dll in VC:
                runtime.add(dll)
            elif not dll.startswith(('api-ms-', 'ext-ms-')):
                require(dll in BINS or (Path(os.environ['SystemRoot'])/'System32'/dll).is_file(), f'{name}: missing {dll}')
    print(f'{args.edition}: {len(files)} files, {len(BINS)} x64 binaries; external VC runtime: {sorted(runtime)}')


def raise_io(error):
    raise error


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path)
    parser.add_argument('--edition', choices=['Full', 'Lite'], required=True)
    parser.add_argument('--manifest', type=Path, help='Installed folder: verify exact setup.exe.files.json contents')
    parser.add_argument('--custom-media', action='store_true')
    audit(parser.parse_args())
