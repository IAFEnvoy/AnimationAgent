"""Exercise selected native imports and MCP extensions against local Release binaries. No external APIs or user projects."""
import base64
from contextlib import closing
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import zipfile
from PIL import Image

spec = importlib.util.spec_from_file_location('agent', Path(__file__).with_name('agent-acceptance.py'))
agent = importlib.util.module_from_spec(spec)
spec.loader.exec_module(agent)


def run(*args):
    proc = subprocess.run([agent.EXE, *args], check=False, capture_output=True, timeout=45)
    if proc.returncode:
        raise RuntimeError((args, proc.returncode, proc.stderr.decode('utf8', 'replace')))
    return proc.stdout


def inputs(root):
    svg = root / 'badge.svg'
    svg.write_text('<svg xmlns="http://www.w3.org/2000/svg" width="32" height="16"><rect width="32" height="16" fill="#ff0000"/></svg>')
    im = Image.new('RGBA', (32, 16), 'green')
    im.save(root / 'tile.png')
    im.save(root / 'face.gif', save_all=True, append_images=[Image.new('RGBA', im.size, 'red')], loop=2, duration=100)
    with zipfile.ZipFile(root / 'set.zip', 'w') as z:
        for n in [2, 10]:
            z.write(root / 'tile.png', f'hero/walk/{n}.png')
    atlas = {'meta': {'image': 'tile.png'}, 'frames': {f'walk-{n}.png': {'frame': dict(x=n*16, y=0, w=16, h=16)} for n in range(2)}}
    (root / 'tile.json').write_text(json.dumps(atlas))
    for f, count in [('badge.svg', 1), ('tile.json', 1), ('face.gif', 1), ('set.zip', 2)]:
        report = json.loads(run('import-info', root / f))
        assert report['items'] == count, report
    print('Release import DLL: SVG, atlas, GIF, ZIP passed')
    fixtures = agent.ROOT / 'crates/app/src/engine/media/video-fixtures'
    for name in ['opaque.mp4', 'alpha.mov', 'alpha.webm']:
        assert json.loads(run('import-info', fixtures / name))['items'] == 1
    print('Release video import: MP4, MOV, WebM passed')


def project_document():
    camera = dict(x=160, y=90, width=320, height=180, zoom=1)
    obj = dict(id='o', type='prop', refId='p', x=160, y=90, width=100, height=50)
    scene = dict(type='scene_container', id='s', title='Demo', setup=dict(camera=camera, objects=[obj]),
                 script=[dict(id='b', type='action', duration=1000, actions=[])])
    track = dict(trackType='transform', targetObjectId='_self', duration=1000, keyframes=[dict(time=0, x=0), dict(time=1, x=10)])
    prop = dict(id='p', name='Badge', type='static', url='badge.svg', animations={'walk': dict(name='Walk', tracks=[track])})
    doc = dict(meta=dict(version='2.0.0', name='Demo', resolution=dict(w=320,h=180),fps=25),
               episodes=[dict(id='ep', scenes=[scene])], assets=dict(props=[prop]),
               actors=[dict(id='hero', name='Hero', models=[dict(id='m', name='Hero', characterId='hero1')])],
               compositeCharacters=[dict(id='hero1', name='Hero', rootCompositeId='o', objects=[obj])])
    return doc


def project(root):
    doc = project_document()
    src = root / 'project.anime'
    src.write_text(json.dumps(doc))
    path = root / 'project.aaproj'
    run('pack', src, path)
    return path


def verify(client, path):
    def call(name, **args):
        return agent.data(client.tool(name, args))
    before = path.read_bytes()
    rev = call('read_scene', scene='s')['revision']
    scope = dict(scene='s', revision=rev)
    assert call('validate_scene', **scope)['project_checks']
    for name, times in [('render_scene_frame', dict(time_ms=0)), ('render_scene_contact_sheet',dict(times_ms=[500,0,500]))]:
        result = client.tool(name, dict(**scope, mode='performance', **times))
        info = agent.data(result)
        block = result['content'][1]
        assert block['type'] == 'image' and block['mimeType'] == 'image/png'
        with Image.open(io.BytesIO(base64.b64decode(block['data']))) as image:
            assert image.width == info['frame_image']['width']
            assert any(r>200 and g<50 and b<50 for _,(r,g,b) in image.convert('RGB').getcolors(maxcolors=image.width*image.height)), info
        if 'times_ms' in times:
            assert [t['time_ms'] for t in info['tiles']] == times['times_ms']
    assert path.read_bytes() == before
    target = dict(scope='asset',kind='prop',asset='p',animation='walk')
    revision = call('inspect_animation',target=target)['revision']
    patch = dict(target=target, revision=revision, edits=[dict(op='patch_key',index=0,key=0,values=dict(x=23))])
    call('apply_shared_track_edits', **patch)
    assert client.tool('apply_shared_track_edits',patch)['isError']
    assert call('inspect_animation',target=target)['definitions']['walk']['tracks'][0]['keyframes'][0]['x']==23
    for op in ['cast','hide']:
        actor = call('inspect_character_model',actor='hero',scene='s')
        args = dict(actor='hero',scene='s',op=op,revision=actor['revision'],scene_revision=actor['scene_revision'])
        if op=='cast':
            args['model']='m'
        call('apply_character_model',**args)
        assert client.tool('apply_character_model',args)['isError']
    print(type(client).__name__, 'composite, sheet, validation, animation and character transactions passed')


if __name__ == '__main__':
    for cls, mode in [(agent.Stdio,'mcp-editor'),(agent.Http,'editor')]:
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            inputs(root)
            path = project(root)
            with closing(cls(mode, path, dict(os.environ,AA_MCP_SELF_TEST='1'))) as client:
                verify(client,path)
