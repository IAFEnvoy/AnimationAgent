"""Smoke-test legacy coordinates through the real project DLL, editor and CPU export."""
import argparse
import base64
import json
import os
from pathlib import Path
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]


def preview(exe, path):
    def invoke(*requests):
        lines = [dict(jsonrpc='2.0', id=1, method='initialize', params={
            'protocolVersion': '2025-06-18', 'capabilities': {},
            'clientInfo': {'name': 'audit', 'version': '1'}}),
            dict(jsonrpc='2.0', method='notifications/initialized', params={})]
        for i, (name, args) in enumerate(requests, 2):
            lines.append(dict(jsonrpc='2.0', id=i, method='tools/call',
                              params=dict(name=name, arguments=args)))
        run = subprocess.run([exe, 'mcp-editor', path], input=''.join(
            json.dumps(msg) + '\n' for msg in lines), capture_output=True, text=True,
            encoding='utf8', timeout=30, check=True, env={**os.environ, 'AA_MCP_SELF_TEST': '1'})
        result = json.loads(run.stdout.splitlines()[-1])['result']
        assert not result.get('isError'), str(result)[:200]
        return json.loads(result['content'][0]['text'])

    original = path.read_bytes()
    snapshot = invoke(('read_scene', {'scene': 's'}))
    result = invoke(('preview_scene', dict(scene='s', revision=snapshot['revision'],
                                          mode='performance', time_ms=500, include_frame=True)))
    assert result['kind'] == 'layout' and result['objects']
    assert base64.b64decode(result['frame']['data']).startswith(b'\x89PNG\r\n\x1a\n')
    assert original == path.read_bytes()


def panel_matrix(exe, path, folder, narrow):
    # Optional dependency only for the screenshot matrix, not the base smoke run.
    from PIL import Image
    folder.mkdir(parents=True, exist_ok=True)
    for mode in ('project', 'layers', 'audit-assets', 'cast', 'audit-motion',
                 'audit-preview', 'audit-character', 'chat', 'export-dialog'):
        output = folder / (mode + '.png')
        with tempfile.TemporaryDirectory() as temp:
            image = Path(temp) / 'capture.png'
            env = dict(os.environ, ANIMATION_AGENT_SMOKE=mode,
                       ANIMATION_AGENT_CAPTURE=str(image))
            env.pop('ANIMATION_AGENT_NARROW', None)
            if narrow:
                env['ANIMATION_AGENT_NARROW'] = '1'
            subprocess.run([exe, 'desktop', path], env=env, check=True, timeout=45)
            output.write_bytes(image.read_bytes())
        with Image.open(output) as shot:
            print(mode, shot.size)
            if mode == 'export-dialog':
                # Centered 754-point dialog: the right preview contains the white
                # rectangle in the upper-left of the 320x180 fixture. An incorrect
                # stride used to render a flat background (or no preview at 1080p).
                scale = shot.width / (1000 if narrow else 1360)
                x = shot.width / 2 + 100 * scale
                y = shot.height / 2 - 168 * scale
                region = shot.crop((x, y, x + 210 * scale, y + 68 * scale))
                white = sum(region.convert('L').histogram()[225:])
                assert white > 120 * scale**2, f'Blank export preview: {output}'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--app', type=Path, default=ROOT/'target/release/animation-agent.exe')
    parser.add_argument('--capture', type=Path, default=ROOT/'target/audit-script.png')
    parser.add_argument('--matrix', type=Path, help='Also capture 9 panels at two sizes (Pillow)')
    args = parser.parse_args()
    exe = args.app.resolve()
    with tempfile.TemporaryDirectory() as d:
        root = Path(d)
        src, dst = root/'test.anime', root/'copy.aaproj'
        scene = {
            'type': 'scene_container', 'id': 's', 'title': '测试',
            'setup': {
                'camera': {'x': 160, 'y': 90, 'width': 320, 'height': 180},
                'objects': [
                    {'id': 'p', 'type': 'prop', 'x': 10, 'y': 20, 'width': 100,
                     'height': 40, 'color': '#ffffff'},
                    {'id': 't', 'type': 'text', 'x': 160, 'y': 90, 'width': 300,
                     'height': 90, 'content': '中文 English', 'fontSize': 32,
                     'dropShadow': True, 'dropShadowBlur': 4},
                ],
            },
            'script': [{'id': 'b', 'type': 'action', 'duration': 1000, 'actions': [
                {'id': 'act', 'type': 'tween_transform', 'category': 'duration',
                 'slotIndex': 0, 'slotSpan': 1, 'target': 'p', 'params': {'x': 130}},
            ]}],
        }
        project = {
            'meta': {'version': '1.0.0', 'name': '迁移回归',
                     'resolution': {'w': 320, 'h': 180}, 'fps': 10},
            'episodes': [{'id': 'ep', 'scenes': [scene]}],
        }
        if args.matrix:
            from PIL import Image, ImageDraw
            props = []
            for i, color in enumerate(['#6e96dc', '#53bdad', '#f4bd66', '#ba83d6']):
                file = root / f'prop-{i}.png'
                tile = Image.new('RGBA', (80, 80))
                ImageDraw.Draw(tile).rounded_rectangle((6, 6, 74, 74), 15, fill=color)
                tile.save(file)
                props.append(dict(id=f'prop-{i}', name=f'道具 {i + 1}', url=file.name))
            project['assets'] = dict(props=props)
            scene['setup']['objects'][0]['animations'] = {'a': {
                'id': 'a', 'type': 'track', 'name': '向右移动', 'tracks': [
                    {'trackType': 'transform', 'duration': 1000,
                     'keyframes': [{'time': 0, 'x': 0}, {'time': 1, 'x': 50}]},
                    {'trackType': 'alpha', 'duration': 1000,
                     'keyframes': [{'time': 0, 'alpha': 1}, {'time': 1, 'alpha': 0.5}]}]}}
            scene['setup']['objects'][1]['name'] = '长中文图层名称及文字截断' * 5
        src.write_text(json.dumps(project), encoding='utf8')
        before = src.read_bytes()
        subprocess.run([exe, 'pack', src, dst], check=True, timeout=40)
        assert before == src.read_bytes()
        preview(exe, dst)
        with zipfile.ZipFile(dst) as z:
            xml = z.read(next(n for n in z.namelist() if n.startswith('scenes/')))
            for x in [60, 180]:
                assert f'<string>x</string><number>{x}.0</number>'.encode() in xml
            assert b'2.0.0' in z.read('project.xml')
        out = root/'test.mp4'
        subprocess.run([exe, 'export', dst, out, '1', 'cpu'], check=True, timeout=50)
        assert out.stat().st_size > 0
        capture = root/'capture.png'
        env = dict(os.environ, ANIMATION_AGENT_SMOKE='inspector-script',
                   ANIMATION_AGENT_CAPTURE=str(capture))
        subprocess.run([exe, 'desktop', dst], env=env, check=True, timeout=45)
        assert capture.read_bytes().startswith(b'\x89PNG')
        args.capture.write_bytes(capture.read_bytes())
        if args.matrix:
            for narrow in (True, False):
                panel_matrix(exe, dst, args.matrix / ('narrow' if narrow else 'normal'), narrow)
        print(f'Legacy migration, MCP layout PNG, export and editor passed: {args.capture}')


if __name__ == '__main__':
    main()
