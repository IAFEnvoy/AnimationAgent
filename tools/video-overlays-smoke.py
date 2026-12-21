"""Release end-to-end smoke for VID01/02; the supplied decoder must decode H.264."""
import argparse
import json
from pathlib import Path
import struct
import subprocess
import tempfile
import zlib

ROOT = Path(__file__).resolve().parents[1]


def solid_png(path, color):
    def chunk(kind, data):
        return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))
    header = struct.pack('>IIBBBBB', 8, 8, 8, 6, 0, 0, 0)
    rows = (b'\0' + bytes(color) * 8) * 8
    path.write_bytes(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', header)
                     + chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b''))


def test(root, decoder, bundled, source, mode, preset=None):
    w, h = source
    solid_png(root / 'watermark.png', (255, 0, 0, 255))
    solid_png(root / 'cursor.png', (0, 255, 0, 255))
    sid = 'overlay-' + mode + ('-' + preset if preset else '')
    path = root / (sid + '.anime')
    out = root / (sid + '.mp4')
    scene = lambda id: {'id': id, 'setup': {'objects': []}, 'script': [
        {'type': 'dialogue', 'id': 'caption-' + id, 'text': 'TEST', 'ttsConfig': {'duration': 1000}}]}
    project = {'meta': {'version': '2.0.0', 'resolution': {'w': w, 'h': h}, 'fps': 10,
        'aaSubtitles': {'anchor': 'bc', 'margin': 0, 'fontSize': 78, 'color': '#fefefe'},
        'aaVideo': {'watermark': {'enabled': True, 'kind': 'image', 'url': 'watermark.png',
                                  'motion': mode, 'size': 8, 'opacity': 65, 'speed': 75},
                    'progress': {'enabled': True, 'kind': 'image', 'url': 'cursor.png',
                                 'band': 17, 'thickness': 2, 'fill': '#0000ff', 'track': '#0000a0'}}},
        'episodes': [{'id': 'episode', 'scenes': [scene('scene1'), scene('scene2')]}]}
    path.write_text(json.dumps(project), encoding='utf8')
    cmd = [bundled, 'export', path, out, '1', 'cpu']
    fps = 10
    if preset == 'weibo':
        cmd.append(preset)
        w, h, fps = 720, 1280, 24
    subprocess.run(cmd, check=True, timeout=90)
    last = fps * 2 - 1
    decoded = subprocess.check_output([decoder, '-v', 'error', '-i', out, '-an', '-f', 'rawvideo',
                                       '-pix_fmt', 'rgb24', 'pipe:1'], timeout=45)
    stride = w * h * 3
    assert len(decoded) == fps * 2 * stride, len(decoded)

    def find(i, predicate):
        raw = decoded[i * stride:(i + 1) * stride]
        return [(j % w, j // w) for j in range(w*h) if predicate(*raw[j*3:j*3+3])]

    def center(points):
        assert len(points) > 10, points
        return sum(x for x, _ in points) / len(points), sum(y for _, y in points) / len(points)

    green = lambda r, g, b: g > 135 and g > max(r, b) * 1.5
    positions = [center(find(i, green))[0] for i in (0, fps - 1, fps, last)]
    assert min(x for x, _ in find(0, green)) <= 3, positions
    assert max(x for x, _ in find(last, green)) >= w - 4, positions
    assert positions[1] < positions[2], positions
    for i in (0, fps, last):
        bottom_pixel = decoded[(i + 1)*stride - (w//2)*3: (i + 1)*stride - (w//2)*3 + 3]
        assert bottom_pixel[2] > 108 and bottom_pixel[2] > bottom_pixel[0] * 2, list(bottom_pixel)
    white = find(3, lambda r,g,b: min(r,g,b) > 185 and max(r,g,b)-min(r,g,b) < 30)
    assert white and max(y for _,y in white) < h*.83, white[-10:]
    red = lambda r,g,b: r > 105 and r > max(g,b)*1.7
    a, b = (center(find(i, red)) for i in (3, last))
    if mode == 'fixed':
        assert abs(a[0] - b[0]) < 2 and abs(a[1] - b[1]) < 2 and a[0] > w*.8
    else:
        assert abs(a[0]-b[0]) + abs(a[1]-b[1]) > 20
    print(f'{w}x{h} {mode}: bottom row filled; cursor x {positions}; subtitle above band; watermark verified')


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('decoder', type=lambda p: Path(p).resolve())
    p.add_argument('--app', type=lambda p: Path(p).resolve(), default=ROOT/'target/release/animation-agent.exe')
    args = p.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        for size, mode in [((320,180), 'fixed'), ((180,320), 'bounce')]:
            test(Path(tmp), args.decoder, args.app, size, mode)
        test(Path(tmp), args.decoder, args.app, (320, 180), 'fixed', 'weibo')


if __name__ == '__main__':
    main()
